use std::{collections::HashSet, time::Duration};

use chrono::{DateTime, TimeDelta, Utc};
use serde::Serialize;

use crate::cache;

use super::{
    client::ClockifyClient,
    types::{NewTimeEntry, Project, TimeEntry, User, Workspace},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The user rarely changes (only `id` and `defaultWorkspace` are used).
const USER_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub async fn get_user(client: &ClockifyClient) -> Result<User> {
    let scope = client.cache_scope();
    if client.use_cache()
        && let Some(user) = cache::read(scope, cache::USER, "user", USER_TTL)
            .and_then(|json| serde_json::from_str::<User>(&json).ok())
    {
        return Ok(user);
    }

    let user = client.get("/user").await?.json::<User>().await?;
    eprintln!("User: fetched from API (1 request)");
    if let Ok(json) = serde_json::to_string(&user) {
        cache::write(scope, cache::USER, "user", &json);
    }
    Ok(user)
}

#[allow(dead_code)]
pub async fn get_workspaces(client: &ClockifyClient) -> Result<Vec<Workspace>> {
    let workspaces = client
        .get("/workspaces")
        .await?
        .json::<Vec<Workspace>>()
        .await?;
    Ok(workspaces)
}

pub async fn get_projects(
    client: &ClockifyClient,
    workspace_id: &str,
) -> Result<Vec<Project>> {
    let projects = client
        .get(&format!("/workspaces/{workspace_id}/projects"))
        .await?
        .json::<Vec<Project>>()
        .await?;
    Ok(projects)
}

/// Entries older than this are frozen (org rule) and cached for `FROZEN_TTL`.
const FROZEN_AGE_DAYS: i64 = 14;
const FROZEN_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// Entries older than this (but not frozen) are cached for `RECENT_TTL`.
const RECENT_AGE_DAYS: i64 = 2;
const RECENT_TTL: Duration = Duration::from_secs(15 * 60);

const ISO_FMT: &str = "%Y-%m-%dT%H:%M:%SZ";

/// A sub-range of a time-entry query together with how long it may be cached.
#[derive(Debug, PartialEq)]
struct Segment {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    ttl: Option<Duration>,
}

/// Splits `[start, end)` at day-aligned (UTC midnight) age cutoffs, so cache keys
/// stay stable for a whole day.
fn split_range(start: DateTime<Utc>, end: DateTime<Utc>, now: DateTime<Utc>) -> Vec<Segment> {
    let today = now.date_naive().and_hms_opt(0, 0, 0).unwrap().and_utc();
    let frozen_cutoff = today - TimeDelta::days(FROZEN_AGE_DAYS);
    let recent_cutoff = today - TimeDelta::days(RECENT_AGE_DAYS);

    [
        (start, end.min(frozen_cutoff), Some(FROZEN_TTL)),
        (start.max(frozen_cutoff), end.min(recent_cutoff), Some(RECENT_TTL)),
        (start.max(recent_cutoff), end, None),
    ]
    .into_iter()
    .filter(|(s, e, _)| s < e)
    .map(|(start, end, ttl)| Segment { start, end, ttl })
    .collect()
}

/// Fetches all time entries for a user on a workspace, optionally filtered by project.
/// Handles pagination automatically. With both `start` and `end` given, older parts of
/// the range are served from the local cache (see `FROZEN_*` / `RECENT_*`).
pub async fn get_time_entries(
    client: &ClockifyClient,
    workspace_id: &str,
    user_id: &str,
    project_id: Option<&str>,
    start: Option<&str>,
    end: Option<&str>,
) -> Result<Vec<TimeEntry>> {
    let parse = |s: Option<&str>| {
        s.and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Utc))
    };
    let (Some(range_start), Some(range_end)) = (parse(start), parse(end)) else {
        let (entries, _) =
            fetch_time_entries(client, workspace_id, user_id, project_id, start, end).await?;
        return Ok(entries);
    };

    let segments = split_range(range_start, range_end, Utc::now());
    let key = |seg: &Segment| {
        format!(
            "{workspace_id}_{user_id}_{}_{}_{}",
            project_id.unwrap_or("all"),
            seg.start.format(ISO_FMT),
            seg.end.format(ISO_FMT),
        )
    };

    // Look up every cacheable segment first.
    let mut per_segment: Vec<Option<Vec<TimeEntry>>> = segments
        .iter()
        .map(|seg| {
            let ttl = seg.ttl.filter(|_| client.use_cache())?;
            let json = cache::read(client.cache_scope(), cache::TIME_ENTRIES, &key(seg), ttl)?;
            serde_json::from_str(&json).ok()
        })
        .collect();

    let cached: Vec<bool> = per_segment.iter().map(Option::is_some).collect();
    let span_range = fetch_span(&cached, &segments);

    let now = Utc::now();
    // Report adjacent cache hits (that are not refetched anyway) as one range.
    let mut run: Option<(DateTime<Utc>, DateTime<Utc>)> = None;
    for (i, seg) in segments.iter().enumerate() {
        let refetched = span_range.is_some_and(|(first, last)| (first..=last).contains(&i));
        if cached[i] && !refetched {
            run = Some((run.map_or(seg.start, |(start, _)| start), seg.end));
        } else if let Some((start, end)) = run.take() {
            eprintln!("Time entries {}: from cache", describe(start, end, now));
        }
    }
    if let Some((start, end)) = run {
        eprintln!("Time entries {}: from cache", describe(start, end, now));
    }

    if let Some((first, last)) = span_range {
        let span = &segments[first..=last];
        let (fetch_start, fetch_end) = (span[0].start, span[span.len() - 1].end);
        let (entries, requests) = fetch_time_entries(
            client, workspace_id, user_id, project_id,
            Some(&fetch_start.format(ISO_FMT).to_string()),
            Some(&fetch_end.format(ISO_FMT).to_string()),
        )
        .await?;
        let plural = if requests == 1 { "" } else { "s" };
        eprintln!(
            "Time entries {}: fetched from API ({requests} request{plural})",
            describe(fetch_start, fetch_end, now)
        );

        for (i, entries) in assign_to_segments(entries, span).into_iter().enumerate() {
            let seg = &span[i];
            if seg.ttl.is_some()
                && let Ok(json) = serde_json::to_string(&entries)
            {
                cache::write(client.cache_scope(), cache::TIME_ENTRIES, &key(seg), &json);
            }
            per_segment[first + i] = Some(entries);
        }
    }

    let mut all_entries: Vec<TimeEntry> = per_segment.into_iter().flatten().flatten().collect();
    // Guard against duplicates from overlapping cached segments.
    let mut seen = HashSet::new();
    all_entries.retain(|e| seen.insert(e.id.clone()));
    // Match the API's newest-first order.
    all_entries.sort_by(|a, b| b.time_interval.start.cmp(&a.time_interval.start));
    Ok(all_entries)
}

/// Formats `[start, end)` as an inclusive date range, capped at today (nothing exists
/// in the future, even if the queried range extends there).
fn describe(start: DateTime<Utc>, end: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let first = start.date_naive();
    let last = (end - TimeDelta::seconds(1)).date_naive().min(now.date_naive()).max(first);
    if first == last {
        first.format("%Y-%m-%d").to_string()
    } else {
        format!("{} to {}", first.format("%Y-%m-%d"), last.format("%Y-%m-%d"))
    }
}

/// Picks the contiguous segment range `(first, last)` to fetch, or `None` if all are cached.
/// A single request returns up to 5000 entries, so once anything has to be fetched the
/// fetch is extended back over all non-frozen segments at no extra cost, refreshing them.
/// Frozen segments are only fetched if they are not cached (or lie between missing ones).
fn fetch_span(cached: &[bool], segments: &[Segment]) -> Option<(usize, usize)> {
    let first_missing = cached.iter().position(|c| !c)?;
    let last_missing = cached.iter().rposition(|c| !c)?;
    let first_unfrozen = segments
        .iter()
        .position(|s| s.ttl != Some(FROZEN_TTL))
        .unwrap_or(first_missing);
    Some((first_missing.min(first_unfrozen), last_missing))
}

/// Distributes entries by start time onto contiguous `segments`. Entries outside the
/// covered range (or with an unparsable start) go to the first/last segment.
fn assign_to_segments(entries: Vec<TimeEntry>, segments: &[Segment]) -> Vec<Vec<TimeEntry>> {
    let mut out: Vec<Vec<TimeEntry>> = segments.iter().map(|_| Vec::new()).collect();
    for entry in entries {
        let idx = match DateTime::parse_from_rfc3339(&entry.time_interval.start) {
            Ok(start) => {
                let start = start.with_timezone(&Utc);
                segments
                    .iter()
                    .position(|seg| start < seg.end)
                    .unwrap_or(segments.len() - 1)
            }
            Err(_) => segments.len() - 1,
        };
        out[idx].push(entry);
    }
    out
}

/// Returns the entries and the number of API requests needed.
async fn fetch_time_entries(
    client: &ClockifyClient,
    workspace_id: &str,
    user_id: &str,
    project_id: Option<&str>,
    start: Option<&str>,
    end: Option<&str>,
) -> Result<(Vec<TimeEntry>, u32)> {
    let mut all_entries = Vec::new();
    let mut page = 1u32;
    // Maximum accepted by the API (5001 is rejected with HTTP 400).
    const PAGE_SIZE: u32 = 5000;

    loop {
        let mut query = format!(
            "/workspaces/{workspace_id}/user/{user_id}/time-entries?page={page}&page-size={PAGE_SIZE}"
        );
        if let Some(pid) = project_id {
            query.push_str(&format!("&project={pid}"));
        }
        if let Some(s) = start {
            query.push_str(&format!("&start={s}"));
        }
        if let Some(e) = end {
            query.push_str(&format!("&end={e}"));
        }

        let response = client.get(&query).await?;
        let is_last = response
            .headers()
            .get("X-Last-Page")
            .and_then(|v| v.to_str().ok())
            .map(|v| v == "true")
            .unwrap_or(false);

        let entries = response.json::<Vec<TimeEntry>>().await?;
        // `X-Last-Page` is not always sent; a short page is the last one as well.
        let done = is_last || entries.len() < PAGE_SIZE as usize;
        all_entries.extend(entries);

        if done {
            break;
        }
        page += 1;
    }

    Ok((all_entries, page))
}

#[derive(Serialize)]
struct ReportBody<'a> {
    #[serde(rename = "dateRangeStart")]
    date_range_start: &'a str,
    #[serde(rename = "dateRangeEnd")]
    date_range_end: &'a str,
    #[serde(rename = "exportType")]
    export_type: &'a str,
    #[serde(rename = "summaryFilter")]
    summary_filter: SummaryFilter<'a>,
    users: IdFilter<'a>,
    projects: IdFilter<'a>,
    #[serde(rename = "amountShown")]
    amount_shown: &'a str,
}

#[derive(Serialize)]
struct SummaryFilter<'a> {
    groups: &'a [&'a str],
    #[serde(rename = "sortColumn")]
    sort_column: &'a str,
    #[serde(rename = "summaryChartType")]
    summary_chart_type: &'a str,
}

#[derive(Serialize)]
struct IdFilter<'a> {
    ids: &'a [&'a str],
    contains: &'a str,
    status: &'a str,
}

pub async fn create_report_pdf(
    client: &ClockifyClient,
    workspace_id: &str,
    user_id: &str,
    project_id: &str,
    start: &str,
    end: &str,
) -> Result<Vec<u8>> {
    let body = ReportBody {
        date_range_start: start,
        date_range_end: end,
        export_type: "PDF",
        summary_filter: SummaryFilter {
            groups: &["PROJECT", "TIMEENTRY"],
            sort_column: "GROUP",
            summary_chart_type: "BILLABILITY",
        },
        users: IdFilter { ids: &[user_id], contains: "CONTAINS", status: "ACTIVE_WITH_PENDING" },
        projects: IdFilter { ids: &[project_id], contains: "CONTAINS", status: "ACTIVE" },
        amount_shown: "HIDE_AMOUNT",
    };
    let bytes = client
        .post_reports(&format!("/workspaces/{workspace_id}/reports/summary"), &body)
        .await?
        .bytes()
        .await?;
    Ok(bytes.to_vec())
}

pub async fn create_time_entry(
    client: &ClockifyClient,
    workspace_id: &str,
    entry: &NewTimeEntry,
) -> Result<TimeEntry> {
    let created = client
        .post(&format!("/workspaces/{workspace_id}/time-entries"), entry)
        .await?
        .json::<TimeEntry>()
        .await?;
    // Cached ranges may now be missing this entry.
    cache::clear(client.cache_scope(), cache::TIME_ENTRIES);
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn splits_range_spanning_all_ages() {
        let now = t("2026-11-26T14:00:00Z");
        let segs = split_range(t("2026-11-01T00:00:00Z"), t("2026-12-01T00:00:00Z"), now);
        assert_eq!(
            segs,
            vec![
                Segment { start: t("2026-11-01T00:00:00Z"), end: t("2026-11-12T00:00:00Z"), ttl: Some(FROZEN_TTL) },
                Segment { start: t("2026-11-12T00:00:00Z"), end: t("2026-11-24T00:00:00Z"), ttl: Some(RECENT_TTL) },
                Segment { start: t("2026-11-24T00:00:00Z"), end: t("2026-12-01T00:00:00Z"), ttl: None },
            ]
        );
    }

    #[test]
    fn old_range_is_single_frozen_segment() {
        let now = t("2026-11-26T14:00:00Z");
        let segs = split_range(t("2026-09-01T00:00:00Z"), t("2026-10-01T00:00:00Z"), now);
        assert_eq!(
            segs,
            vec![Segment { start: t("2026-09-01T00:00:00Z"), end: t("2026-10-01T00:00:00Z"), ttl: Some(FROZEN_TTL) }]
        );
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
        }
    }

    #[test]
    fn assigns_entries_by_start() {
        let now = t("2026-11-26T14:00:00Z");
        let segs = split_range(t("2026-11-01T00:00:00Z"), t("2026-12-01T00:00:00Z"), now);
        let entries = vec![
            entry("before", "2026-10-31T23:30:00Z"),
            entry("frozen", "2026-11-11T23:59:59Z"),
            entry("recent", "2026-11-12T00:00:00Z"),
            entry("fresh", "2026-11-26T08:00:00Z"),
            entry("bad", "garbage"),
        ];
        let ids: Vec<Vec<String>> = assign_to_segments(entries, &segs)
            .into_iter()
            .map(|v| v.into_iter().map(|e| e.id).collect())
            .collect();
        assert_eq!(ids, vec![vec!["before", "frozen"], vec!["recent"], vec!["fresh", "bad"]]);
    }

    #[test]
    fn fetch_extends_back_to_frozen_cutoff() {
        let now = t("2026-11-26T14:00:00Z");
        let segs = split_range(t("2026-11-01T00:00:00Z"), t("2026-12-01T00:00:00Z"), now);
        // Only the fresh segment is missing: refetch recent too, keep frozen from cache.
        assert_eq!(fetch_span(&[true, true, false], &segs), Some((1, 2)));
        // Frozen missing: fetch everything.
        assert_eq!(fetch_span(&[false, true, false], &segs), Some((0, 2)));
        assert_eq!(fetch_span(&[false, true, true], &segs), Some((0, 0)));
        // All cached: nothing to fetch.
        assert_eq!(fetch_span(&[true, true, true], &segs), None);
    }

    #[test]
    fn describe_is_inclusive_and_capped_at_today() {
        let now = t("2026-12-14T10:00:00Z");
        assert_eq!(
            describe(t("2026-12-01T00:00:00Z"), t("2027-01-01T00:00:00Z"), now),
            "2026-12-01 to 2026-12-14"
        );
        assert_eq!(
            describe(t("2026-11-01T00:00:00Z"), t("2026-11-12T00:00:00Z"), now),
            "2026-11-01 to 2026-11-11"
        );
        assert_eq!(
            describe(t("2026-12-14T00:00:00Z"), t("2026-12-15T00:00:00Z"), now),
            "2026-12-14"
        );
    }

    #[test]
    fn current_day_is_uncached() {
        let now = t("2026-11-26T14:00:00Z");
        let segs = split_range(t("2026-11-26T00:00:00Z"), t("2026-11-27T00:00:00Z"), now);
        assert_eq!(
            segs,
            vec![Segment { start: t("2026-11-26T00:00:00Z"), end: t("2026-11-27T00:00:00Z"), ttl: None }]
        );
    }
}
