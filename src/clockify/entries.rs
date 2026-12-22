//! Shared time-entry cache. Entries of a workspace/user are stored per UTC month and
//! tracked per UTC day (by entry start), independent of project and query range, so
//! every command reads from and refills the same data.
//!
//! A cached day is valid depending on its age (see `FROZEN_*` / `RECENT_*`); the last
//! `RECENT_AGE_DAYS` days are always fetched. If only those are missing, just they are
//! fetched; otherwise the newest `PAGE_SIZE` entries are fetched in one request, which
//! usually refreshes the whole range of interest at once.

use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::{cache, verbose::verbose};

use super::{
    api::{self, PAGE_SIZE},
    client::ClockifyClient,
    types::TimeEntry,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Days older than this are frozen (org rule) and stay valid for `FROZEN_TTL_SECS`.
const FROZEN_AGE_DAYS: i64 = 14;
const FROZEN_TTL_SECS: i64 = 24 * 60 * 60;
/// Days older than this (but not frozen) stay valid for `RECENT_TTL_SECS`.
const RECENT_AGE_DAYS: i64 = 2;
const RECENT_TTL_SECS: i64 = 15 * 60;

const ISO_FMT: &str = "%Y-%m-%dT%H:%M:%SZ";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Age {
    Frozen,
    Recent,
    Fresh,
}

fn age(day: NaiveDate, today: NaiveDate) -> Age {
    if day < today - TimeDelta::days(FROZEN_AGE_DAYS) {
        Age::Frozen
    } else if day < today - TimeDelta::days(RECENT_AGE_DAYS) {
        Age::Recent
    } else {
        Age::Fresh
    }
}

/// Whether a day fetched at `fetched_at` may still be served at `now`.
fn is_valid(day: NaiveDate, fetched_at: i64, now: DateTime<Utc>) -> bool {
    let ttl = match age(day, now.date_naive()) {
        Age::Frozen => FROZEN_TTL_SECS,
        Age::Recent => RECENT_TTL_SECS,
        Age::Fresh => return false,
    };
    (0..=ttl).contains(&(now.timestamp() - fetched_at))
}

/// UTC day an entry belongs to (by its start).
fn entry_day(entry: &TimeEntry) -> Option<NaiveDate> {
    DateTime::parse_from_rfc3339(&entry.time_interval.start)
        .ok()
        .map(|d| d.with_timezone(&Utc).date_naive())
}

fn midnight(day: NaiveDate) -> DateTime<Utc> {
    day.and_hms_opt(0, 0, 0).unwrap().and_utc()
}

/// Inclusive day range `[first, last]`.
fn days(first: NaiveDate, last: NaiveDate) -> impl Iterator<Item = NaiveDate> {
    first.iter_days().take_while(move |d| *d <= last)
}

/// One cached UTC month.
#[derive(Default, Serialize, Deserialize)]
struct Month {
    /// Day of month → unix time it was last fetched completely.
    fetched: BTreeMap<u32, i64>,
    entries: Vec<TimeEntry>,
}

type MonthKey = (i32, u32);

fn month_of(day: NaiveDate) -> MonthKey {
    (day.year(), day.month())
}

/// The cached months of one workspace/user, loaded on demand.
struct Store<'a> {
    client: &'a ClockifyClient,
    workspace_id: &'a str,
    user_id: &'a str,
    months: BTreeMap<MonthKey, Month>,
    dirty: HashSet<MonthKey>,
    /// Day ranges recorded in this run, for logging.
    recorded: Vec<(NaiveDate, NaiveDate)>,
}

impl<'a> Store<'a> {
    fn new(client: &'a ClockifyClient, workspace_id: &'a str, user_id: &'a str) -> Self {
        Self {
            client,
            workspace_id,
            user_id,
            months: BTreeMap::new(),
            dirty: HashSet::new(),
            recorded: Vec::new(),
        }
    }

    fn key(&self, (year, month): MonthKey) -> String {
        format!(
            "{}_{}_{year:04}-{month:02}",
            self.workspace_id, self.user_id
        )
    }

    /// Loads a month from disk if needed. Unreadable months start empty.
    fn month(&mut self, key: MonthKey) -> &mut Month {
        if !self.months.contains_key(&key) {
            let month = cache::load(
                self.client.cache_scope(),
                cache::TIME_ENTRIES,
                &self.key(key),
            )
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
            self.months.insert(key, month);
        }
        self.months.get_mut(&key).unwrap()
    }

    /// Whether the day was fetched at all, regardless of when.
    fn is_cached(&mut self, day: NaiveDate) -> bool {
        self.month(month_of(day)).fetched.contains_key(&day.day())
    }

    fn is_valid(&mut self, day: NaiveDate, now: DateTime<Utc>) -> bool {
        self.month(month_of(day))
            .fetched
            .get(&day.day())
            .is_some_and(|&at| is_valid(day, at, now))
    }

    /// Replaces the cached contents of `[first, last]` with `entries` (those outside the
    /// range are ignored) and marks these days as fetched at `now`.
    fn record(
        &mut self,
        first: NaiveDate,
        last: NaiveDate,
        entries: Vec<TimeEntry>,
        now: DateTime<Utc>,
    ) {
        let in_range = |d: Option<NaiveDate>| d.is_some_and(|d| first <= d && d <= last);
        self.recorded.push((first, last));
        for day in days(first, last) {
            let month = self.month(month_of(day));
            month.fetched.insert(day.day(), now.timestamp());
            self.dirty.insert(month_of(day));
        }
        for key in self.dirty.clone() {
            self.month(key).entries.retain(|e| !in_range(entry_day(e)));
        }
        for entry in entries {
            if let Some(day) = entry_day(&entry).filter(|d| in_range(Some(*d))) {
                self.month(month_of(day)).entries.push(entry);
            }
        }
    }

    fn invalidate(&mut self, day: NaiveDate) {
        self.month(month_of(day)).fetched.remove(&day.day());
        self.dirty.insert(month_of(day));
    }

    fn save(&mut self) {
        for key in std::mem::take(&mut self.dirty) {
            if let Ok(json) = serde_json::to_string(&self.months[&key]) {
                cache::write(
                    self.client.cache_scope(),
                    cache::TIME_ENTRIES,
                    &self.key(key),
                    &json,
                );
            }
        }
    }

    /// All cached entries of the months covering `[first, last]`.
    fn into_entries(mut self, first: NaiveDate, last: NaiveDate) -> Vec<TimeEntry> {
        let mut keys: Vec<MonthKey> = days(first, last).map(month_of).collect();
        keys.dedup();
        keys.into_iter()
            .flat_map(|k| std::mem::take(&mut self.month(k).entries))
            .collect()
    }
}

/// Fetches all entries of `[first, last]` (paginated) into the store.
async fn fetch_days(
    store: &mut Store<'_>,
    first: NaiveDate,
    last: NaiveDate,
    now: DateTime<Utc>,
) -> Result<()> {
    let (entries, requests) = api::fetch_time_entries(
        store.client,
        store.workspace_id,
        store.user_id,
        Some(&midnight(first).format(ISO_FMT).to_string()),
        Some(
            &midnight(last + TimeDelta::days(1))
                .format(ISO_FMT)
                .to_string(),
        ),
        false,
    )
    .await?;
    log_fetch(first, last, requests, now);
    store.record(first, last, entries, now);
    Ok(())
}

/// First day completely covered by a newest-first page ending at the requested end:
/// the oldest returned day may be cut off if the page is full, otherwise everything
/// before is empty, so at least `floor` is covered.
fn complete_from(entries: &[TimeEntry], floor: NaiveDate) -> NaiveDate {
    match entries.iter().filter_map(entry_day).min() {
        Some(oldest) if entries.len() >= PAGE_SIZE as usize => oldest + TimeDelta::days(1),
        Some(oldest) => oldest.min(floor),
        None => floor,
    }
}

/// Which request to send for the `missing` days (ascending).
#[derive(Debug, PartialEq)]
enum Plan {
    /// Only the last days are missing: fetch just `[first, last]`.
    Days(NaiveDate, NaiveDate),
    /// Older days are missing: fetch the newest page up to `last`; days from `floor`
    /// that it does not cover are fetched separately.
    Latest { floor: NaiveDate, last: NaiveDate },
}

fn plan(missing: &[NaiveDate], today: NaiveDate) -> Option<Plan> {
    let (&first, &last) = (missing.first()?, missing.last()?);
    if missing.iter().all(|&d| age(d, today) == Age::Fresh) {
        Some(Plan::Days(first, last))
    } else {
        Some(Plan::Latest {
            floor: first,
            last: last.max(today),
        })
    }
}

/// Fetches the newest `PAGE_SIZE` entries up to `last` in one request into the store.
/// Returns the first day that is now completely cached (`floor` if nothing was cut off).
async fn fetch_latest(
    store: &mut Store<'_>,
    floor: NaiveDate,
    last: NaiveDate,
    now: DateTime<Utc>,
) -> Result<NaiveDate> {
    let (entries, requests) = api::fetch_time_entries(
        store.client,
        store.workspace_id,
        store.user_id,
        None,
        Some(
            &midnight(last + TimeDelta::days(1))
                .format(ISO_FMT)
                .to_string(),
        ),
        true,
    )
    .await?;
    let first = complete_from(&entries, floor);
    if first <= last {
        log_fetch(first, last, requests, now);
        store.record(first, last, entries, now);
    }
    Ok(first)
}

/// Returns the time entries starting in `[start, end)` (RFC 3339), optionally filtered
/// by project, newest first. Served from the shared cache where valid (see module docs).
pub async fn get_time_entries(
    client: &ClockifyClient,
    workspace_id: &str,
    user_id: &str,
    project_id: Option<&str>,
    start: &str,
    end: &str,
) -> Result<Vec<TimeEntry>> {
    let parse = |s: &str| {
        DateTime::parse_from_rfc3339(s)
            .map(|d| d.with_timezone(&Utc))
            .map_err(|e| format!("Invalid time '{s}': {e}"))
    };
    let (start, end) = (parse(start)?, parse(end)?);
    if end <= start {
        return Ok(Vec::new());
    }
    let now = Utc::now();
    let today = now.date_naive();
    let (first, last) = (
        start.date_naive(),
        (end - TimeDelta::seconds(1)).date_naive(),
    );

    let mut store = Store::new(client, workspace_id, user_id);
    let missing: Vec<NaiveDate> = days(first, last)
        .filter(|&d| {
            let cached = if client.force_cache() {
                store.is_cached(d)
            } else {
                client.use_cache() && store.is_valid(d, now)
            };
            !cached
        })
        .collect();
    match plan(&missing, today) {
        Some(Plan::Days(lo, hi)) => fetch_days(&mut store, lo, hi, now).await?,
        Some(Plan::Latest { floor, last: up_to }) => {
            let complete_from = fetch_latest(&mut store, floor, up_to, now).await?;
            if floor < complete_from {
                let hi = missing[missing.len() - 1].min(complete_from - TimeDelta::days(1));
                fetch_days(&mut store, floor, hi, now).await?;
            }
        }
        None => {}
    }
    store.save();
    let from_cache: Vec<NaiveDate> = days(first, last)
        .filter(|d| !store.recorded.iter().any(|(a, b)| a <= d && d <= b))
        .collect();
    for (a, b) in runs(&from_cache) {
        verbose!("Time entries {}: from cache", describe(a, b, today));
    }

    Ok(select(
        store.into_entries(first, last),
        start,
        end,
        project_id,
    ))
}

/// Entries starting in `[start, end)` of the given project, without duplicates,
/// newest first (like the API).
fn select(
    entries: Vec<TimeEntry>,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    project_id: Option<&str>,
) -> Vec<TimeEntry> {
    let mut seen = HashSet::new();
    let mut entries: Vec<TimeEntry> = entries
        .into_iter()
        .filter(|e| {
            DateTime::parse_from_rfc3339(&e.time_interval.start)
                .is_ok_and(|s| start <= s && s < end)
        })
        .filter(|e| project_id.is_none_or(|p| e.project_id.as_deref() == Some(p)))
        .filter(|e| seen.insert(e.id.clone()))
        .collect();
    entries.sort_by(|a, b| b.time_interval.start.cmp(&a.time_interval.start));
    entries
}

/// Marks the day of a changed entry as stale, so the next query refetches it.
pub fn invalidate(client: &ClockifyClient, workspace_id: &str, user_id: &str, entry: &TimeEntry) {
    match entry_day(entry) {
        Some(day) => {
            let mut store = Store::new(client, workspace_id, user_id);
            store.invalidate(day);
            store.save();
        }
        None => cache::clear(client.cache_scope(), cache::TIME_ENTRIES),
    }
}

fn log_fetch(first: NaiveDate, last: NaiveDate, requests: u32, now: DateTime<Utc>) {
    let plural = if requests == 1 { "" } else { "s" };
    verbose!(
        "Time entries {}: fetched from API ({requests} request{plural})",
        describe(first, last, now.date_naive())
    );
}

/// Groups ascending days into inclusive runs of adjacent days.
fn runs(days: &[NaiveDate]) -> Vec<(NaiveDate, NaiveDate)> {
    let mut runs: Vec<(NaiveDate, NaiveDate)> = Vec::new();
    for &day in days {
        match runs.last_mut() {
            Some((_, last)) if *last + TimeDelta::days(1) == day => *last = day,
            _ => runs.push((day, day)),
        }
    }
    runs
}

/// Formats the inclusive range `[first, last]`, capped at today (nothing exists in the
/// future, even if the queried range extends there).
fn describe(first: NaiveDate, last: NaiveDate, today: NaiveDate) -> String {
    let last = last.min(today).max(first);
    if first == last {
        first.format("%Y-%m-%d").to_string()
    } else {
        format!(
            "{} to {}",
            first.format("%Y-%m-%d"),
            last.format("%Y-%m-%d")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::client::CacheMode;
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn entry(id: &str, start: &str) -> TimeEntry {
        TimeEntry {
            id: id.into(),
            description: None,
            project_id: None,
            time_interval: crate::clockify::types::TimeInterval {
                start: start.into(),
                end: None,
                duration: None,
            },
            billable: false,
            entry_type: Some("REGULAR".into()),
        }
    }

    #[test]
    fn classifies_day_age() {
        let today = d("2026-11-26");
        assert_eq!(age(d("2026-11-11"), today), Age::Frozen);
        assert_eq!(age(d("2026-11-12"), today), Age::Recent);
        assert_eq!(age(d("2026-11-23"), today), Age::Recent);
        assert_eq!(age(d("2026-11-24"), today), Age::Fresh);
        assert_eq!(age(d("2026-11-30"), today), Age::Fresh);
    }

    #[test]
    fn validity_depends_on_age() {
        let now = t("2026-11-26T14:00:00Z");
        let ago = |secs: i64| now.timestamp() - secs;
        assert!(is_valid(d("2026-11-01"), ago(23 * 3600), now));
        assert!(!is_valid(d("2026-11-01"), ago(25 * 3600), now));
        assert!(is_valid(d("2026-11-20"), ago(10 * 60), now));
        assert!(!is_valid(d("2026-11-20"), ago(20 * 60), now));
        assert!(!is_valid(d("2026-11-26"), now.timestamp(), now));
        // Fetched "in the future" (clock skew): not trusted.
        assert!(!is_valid(d("2026-11-01"), ago(-60), now));
    }

    #[test]
    fn record_replaces_only_the_fetched_days() {
        let client = ClockifyClient::new("test".into(), CacheMode::Normal);
        let mut store = Store::new(&client, "ws", "user");
        // Avoid touching the real cache: pre-seed the months in memory.
        store.months.insert((2026, 10), Month::default());
        store.months.insert((2026, 11), Month::default());
        let now = t("2026-11-26T14:00:00Z");

        store.record(
            d("2026-10-31"),
            d("2026-11-02"),
            vec![
                entry("a", "2026-10-31T10:00:00Z"),
                entry("b", "2026-11-02T10:00:00Z"),
                entry("outside", "2026-11-03T10:00:00Z"),
                entry("bad", "garbage"),
            ],
            now,
        );
        store.record(
            d("2026-11-02"),
            d("2026-11-02"),
            vec![entry("c", "2026-11-02T11:00:00Z")],
            now,
        );

        assert_eq!(
            store.months[&(2026, 10)].fetched.keys().collect::<Vec<_>>(),
            vec![&31]
        );
        assert_eq!(
            store.months[&(2026, 11)].fetched.keys().collect::<Vec<_>>(),
            vec![&1, &2]
        );
        assert!(store.is_valid(d("2026-11-01"), now));
        assert!(!store.is_valid(d("2026-11-03"), now));
        let ids: Vec<String> = store
            .into_entries(d("2026-10-01"), d("2026-11-30"))
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(ids, vec!["a", "c"]);
    }

    fn with_project(mut e: TimeEntry, project: &str) -> TimeEntry {
        e.project_id = Some(project.into());
        e
    }

    #[test]
    fn plans_narrow_fetch_only_for_fresh_days() {
        let today = d("2026-11-26");
        assert_eq!(plan(&[], today), None);
        assert_eq!(
            plan(
                &[
                    d("2026-11-24"),
                    d("2026-11-25"),
                    d("2026-11-26"),
                    d("2026-11-27")
                ],
                today
            ),
            Some(Plan::Days(d("2026-11-24"), d("2026-11-27")))
        );
        // A stale recent day widens to the newest page, up to at least today.
        assert_eq!(
            plan(&[d("2026-11-20"), d("2026-11-24")], today),
            Some(Plan::Latest {
                floor: d("2026-11-20"),
                last: d("2026-11-26")
            })
        );
        assert_eq!(
            plan(&[d("2026-10-01"), d("2026-10-31")], today),
            Some(Plan::Latest {
                floor: d("2026-10-01"),
                last: d("2026-11-26")
            })
        );
    }

    #[test]
    fn complete_from_respects_cut_off_page() {
        let floor = d("2026-10-01");
        assert_eq!(complete_from(&[], floor), floor);
        // Short page: everything before is empty, including history before `floor`.
        let short = vec![
            entry("a", "2026-11-03T10:00:00Z"),
            entry("b", "2026-09-15T10:00:00Z"),
        ];
        assert_eq!(complete_from(&short, floor), d("2026-09-15"));
        assert_eq!(complete_from(&short[..1], floor), floor);
        // Full page: the oldest day may be partial.
        let full: Vec<TimeEntry> = (0..PAGE_SIZE)
            .map(|i| {
                entry(
                    &i.to_string(),
                    if i == 0 {
                        "2026-10-05T08:00:00Z"
                    } else {
                        "2026-11-03T10:00:00Z"
                    },
                )
            })
            .collect();
        assert_eq!(complete_from(&full, floor), d("2026-10-06"));
    }

    #[test]
    fn select_filters_range_and_project_and_dedups() {
        let entries = || {
            vec![
                with_project(entry("early", "2026-11-02T22:59:59Z"), "p"),
                with_project(entry("a", "2026-11-02T23:00:00Z"), "p"),
                with_project(entry("other", "2026-11-03T10:00:00Z"), "q"),
                with_project(entry("b", "2026-11-03T12:00:00Z"), "p"),
                with_project(entry("b", "2026-11-03T12:00:00Z"), "p"),
                with_project(entry("end", "2026-11-03T23:00:00Z"), "p"),
                entry("bad", "garbage"),
            ]
        };
        let start = t("2026-11-02T23:00:00Z");
        let end = t("2026-11-03T23:00:00Z");
        let ids = |v: Vec<TimeEntry>| v.into_iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(
            ids(select(entries(), start, end, Some("p"))),
            vec!["b", "a"]
        );
        assert_eq!(
            ids(select(entries(), start, end, None)),
            vec!["b", "other", "a"]
        );
    }

    #[test]
    fn groups_adjacent_days() {
        let days = [
            d("2026-11-01"),
            d("2026-11-02"),
            d("2026-11-04"),
            d("2026-11-30"),
            d("2026-12-01"),
        ];
        assert_eq!(
            runs(&days),
            vec![
                (d("2026-11-01"), d("2026-11-02")),
                (d("2026-11-04"), d("2026-11-04")),
                (d("2026-11-30"), d("2026-12-01")),
            ]
        );
        assert_eq!(runs(&[]), vec![]);
    }

    #[test]
    fn month_round_trips_through_json() {
        let mut month = Month::default();
        month.fetched.insert(3, 1_700_000_000);
        month.entries.push(entry("a", "2026-11-03T10:00:00Z"));
        let back: Month = serde_json::from_str(&serde_json::to_string(&month).unwrap()).unwrap();
        assert_eq!(back.fetched, month.fetched);
        assert_eq!(back.entries[0].id, "a");
    }

    #[test]
    fn invalidate_marks_day_stale() {
        let client = ClockifyClient::new("test".into(), CacheMode::Normal);
        let mut store = Store::new(&client, "ws", "user");
        store.months.insert((2026, 11), Month::default());
        let now = t("2026-11-26T14:00:00Z");
        store.record(d("2026-11-19"), d("2026-11-20"), vec![], now);
        store.invalidate(d("2026-11-20"));
        assert!(store.is_valid(d("2026-11-19"), now));
        assert!(!store.is_valid(d("2026-11-20"), now));
    }

    #[test]
    fn cached_days_ignore_age() {
        let client = ClockifyClient::new("test".into(), CacheMode::Forced);
        let mut store = Store::new(&client, "ws", "user");
        store.months.insert((2026, 11), Month::default());
        let fetched = t("2026-11-01T14:00:00Z");
        store.record(d("2026-11-19"), d("2026-11-19"), vec![], fetched);
        let now = t("2026-11-19T14:00:00Z");
        assert!(!store.is_valid(d("2026-11-19"), now));
        assert!(store.is_cached(d("2026-11-19")));
        assert!(!store.is_cached(d("2026-11-20")));
    }

    #[test]
    fn describe_is_inclusive_and_capped_at_today() {
        let today = d("2026-12-14");
        assert_eq!(
            describe(d("2026-12-01"), d("2026-12-31"), today),
            "2026-12-01 to 2026-12-14"
        );
        assert_eq!(
            describe(d("2026-11-01"), d("2026-11-11"), today),
            "2026-11-01 to 2026-11-11"
        );
        assert_eq!(
            describe(d("2026-12-14"), d("2026-12-14"), today),
            "2026-12-14"
        );
    }
}
