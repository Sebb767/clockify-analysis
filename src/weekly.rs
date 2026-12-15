//! Weekly statistics: logged work hours and an estimate per calendar week (ISO, Mon–Sun).

use std::collections::{BTreeMap, HashSet};
use std::io::IsTerminal;

use chrono::{Datelike, Duration, NaiveDate};
use chrono_tz::Tz;

use crate::{
    clockify::{api, client::ClockifyClient},
    config::Config,
    date,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const DAY_SECS: i64 = 8 * 3600;
/// Today or yesterday with less than this logged is assumed to be unfinished.
const SHORT_DAY_SECS: i64 = 3 * 3600;

pub struct Options {
    pub week: Option<String>,
    pub month: Option<String>,
    pub year: Option<i32>,
}

pub async fn run(
    client: &ClockifyClient,
    cfg: &Config,
    public_holidays: &HashSet<NaiveDate>,
    tz: Tz,
    opts: Options,
) -> Result<()> {
    let today = chrono::Utc::now().with_timezone(&tz).date_naive();
    let (mondays, month) = resolve_weeks(
        opts.week.as_deref(),
        opts.month.as_deref(),
        opts.year,
        today,
    )?;
    let work_project_id = cfg
        .general
        .work_project_id
        .as_deref()
        .ok_or("'work_project_id' is not set in [general] section of config.toml")?;
    let mut free_days = cfg.time_off_dates()?;
    free_days.extend(public_holidays);

    let first = mondays[0];
    let after_last = *mondays.last().unwrap() + Duration::days(7);
    let start_iso = date::local_to_utc_iso(first.year(), first.month(), first.day(), 0, 0, tz)?;
    let end_iso = date::local_to_utc_iso(
        after_last.year(),
        after_last.month(),
        after_last.day(),
        0,
        0,
        tz,
    )?;

    let user = api::get_user(client).await?;
    let entries = api::get_time_entries(
        client,
        &user.default_workspace,
        &user.id,
        Some(work_project_id),
        &start_iso,
        &end_iso,
    )
    .await?;

    let mut logged: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    for e in &entries {
        let start = date::parse_iso_to_secs(&e.time_interval.start);
        let end = e
            .time_interval
            .end
            .as_deref()
            .and_then(date::parse_iso_to_secs);
        let (Some(s), Some(en)) = (start, end) else {
            continue;
        };
        let Ok(day) = NaiveDate::parse_from_str(
            &date::format_date_local(&e.time_interval.start, tz),
            "%Y-%m-%d",
        ) else {
            continue;
        };
        *logged.entry(day).or_insert(0) += en - s;
    }

    let weeks: Vec<(NaiveDate, Vec<DayEstimate>)> = mondays
        .iter()
        .map(|&m| (m, estimate_week(m, &logged, &free_days, today)))
        .collect();
    for (i, (monday, week)) in weeks.iter().filter(|(m, _)| *m <= today).enumerate() {
        if i > 0 {
            println!();
        }
        print_week(*monday, week);
    }

    if let Some((year, month)) = month {
        let in_month = weeks
            .iter()
            .flat_map(|(_, w)| w)
            .filter(|d| d.date.year() == year && d.date.month() == month);
        let (l, e) = in_month.fold((0, 0), |(l, e), d| (l + d.logged, e + d.estimated));
        let name = NaiveDate::from_ymd_opt(year, month, 1)
            .unwrap()
            .format("%B %Y");
        println!("\n{}", "═".repeat(36));
        println!("{:<16}{}", format!("{name}"), fmt_total(l, e, true));
    }
    Ok(())
}

/// Logged hours, followed by the total incl. estimation in brackets if it differs.
/// With `strong`, the logged sum is bold.
fn fmt_total(logged: i64, estimated: i64, strong: bool) -> String {
    let sum = format!("{:>8}", date::format_duration(logged));
    let mut s = if strong { bold(&sum) } else { sum };
    if estimated != logged {
        s += &format!("  ({})", date::format_duration(estimated));
    }
    s
}

/// Bold when printing to a terminal.
fn bold(s: &str) -> String {
    if std::io::stdout().is_terminal() {
        format!("\x1b[1m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

type Weeks = (Vec<NaiveDate>, Option<(i32, u32)>);

/// Resolves the arguments into the Mondays of the weeks to show, plus the (year, month)
/// if a month was requested. Future weeks are rejected for a single week only.
fn resolve_weeks(
    week: Option<&str>,
    month: Option<&str>,
    year: Option<i32>,
    today: NaiveDate,
) -> std::result::Result<Weeks, String> {
    let monday_of = |d: NaiveDate| d - Duration::days(d.weekday().num_days_from_monday() as i64);

    if let Some(month) = month {
        let ym = date::resolve(Some(month), year)?;
        let first = NaiveDate::from_ymd_opt(ym.year, ym.month, 1).unwrap();
        let last =
            NaiveDate::from_ymd_opt(ym.year, ym.month, date::days_in_month(ym.year, ym.month))
                .unwrap();
        let mut mondays = Vec::new();
        let mut m = monday_of(first);
        while m <= last {
            mondays.push(m);
            m += Duration::days(7);
        }
        return Ok((mondays, Some((ym.year, ym.month))));
    }

    let monday = match week.map(str::to_lowercase).as_deref() {
        None | Some("current") if year.is_none() => Ok(monday_of(today)),
        Some("last") if year.is_none() => Ok(monday_of(today) - Duration::days(7)),
        None | Some("current") | Some("last") => {
            Err("--year can only be used with a week number or --month".into())
        }
        Some(w) => {
            let n: u32 = w.parse().map_err(|_| {
                format!("Invalid week '{w}', expected a number, 'last' or 'current'")
            })?;
            let y = year.unwrap_or_else(|| today.iso_week().year());
            NaiveDate::from_isoywd_opt(y, n, chrono::Weekday::Mon)
                .ok_or_else(|| format!("Week {n} does not exist in {y}"))
        }
    }?;
    if monday > today {
        return Err(format!(
            "Week {} / {} is in the future",
            monday.iso_week().week(),
            monday.iso_week().year()
        ));
    }
    Ok((vec![monday], None))
}

struct DayEstimate {
    date: NaiveDate,
    logged: i64,
    estimated: i64,
    /// Today/yesterday with less than 3h logged: counted as 8h.
    short: bool,
}

fn estimate_week(
    monday: NaiveDate,
    logged: &BTreeMap<NaiveDate, i64>,
    free_days: &HashSet<NaiveDate>,
    today: NaiveDate,
) -> Vec<DayEstimate> {
    (0..7)
        .map(|i| {
            let d = monday + Duration::days(i);
            let secs = logged.get(&d).copied().unwrap_or(0);
            let workday = date::is_workday(d.year(), d.month(), d.day()) && !free_days.contains(&d);
            let assumed = workday && d > today;
            let short =
                workday && (d == today || d == today - Duration::days(1)) && secs < SHORT_DAY_SECS;
            let estimated = if assumed || short {
                secs.max(DAY_SECS)
            } else {
                secs
            };
            DayEstimate {
                date: d,
                logged: secs,
                estimated,
                short,
            }
        })
        .collect()
}

fn print_week(monday: NaiveDate, days: &[DayEstimate]) {
    let sunday = monday + Duration::days(6);
    println!(
        "# Week {} / {}  ({} – {})",
        monday.iso_week().week(),
        monday.iso_week().year(),
        monday.format("%Y-%m-%d"),
        sunday.format("%Y-%m-%d"),
    );

    let mut months: BTreeMap<(i32, u32), (i64, i64)> = BTreeMap::new();
    for d in days {
        let m = months
            .entry((d.date.year(), d.date.month()))
            .or_insert((0, 0));
        m.0 += d.logged;
        m.1 += d.estimated;
    }
    let total_logged: i64 = days.iter().map(|d| d.logged).sum();
    let total_estimated: i64 = days.iter().map(|d| d.estimated).sum();

    let weekend =
        |d: &NaiveDate| matches!(d.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun);
    for d in days.iter().filter(|d| !weekend(&d.date) || d.logged > 0) {
        let note = if d.estimated != d.logged {
            "  (estimated)"
        } else {
            ""
        };
        println!(
            "{:<16}{:>8}{note}",
            d.date.format("%a %Y-%m-%d").to_string(),
            date::format_duration(d.estimated),
        );
    }
    if months.len() > 1 {
        for (&(y, m), &(l, e)) in &months {
            let name = NaiveDate::from_ymd_opt(y, m, 1)
                .unwrap()
                .format("%B")
                .to_string();
            println!("{name:<16}{}", fmt_total(l, e, false));
        }
    }
    println!(
        "{:<16}{}",
        "Total",
        fmt_total(total_logged, total_estimated, true)
    );

    for d in days.iter().filter(|d| d.short) {
        println!(
            "Warning: {} has only {} logged, assuming 8h",
            d.date.format("%a %Y-%m-%d"),
            date::format_duration(d.logged),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    // 2026-12-15 is a Tuesday in week 51.
    const TODAY: (i32, u32, u32) = (2026, 12, 15);
    fn today() -> NaiveDate {
        d(TODAY.0, TODAY.1, TODAY.2)
    }

    #[test]
    fn resolve_current_and_last() {
        assert_eq!(
            resolve_weeks(None, None, None, today()).unwrap().0,
            vec![d(2026, 12, 14)]
        );
        assert_eq!(
            resolve_weeks(Some("last"), None, None, today()).unwrap().0,
            vec![d(2026, 12, 7)]
        );
        // Sunday still belongs to the week starting on the previous Monday.
        assert_eq!(
            resolve_weeks(Some("last"), None, None, d(2026, 12, 20))
                .unwrap()
                .0,
            vec![d(2026, 12, 7)]
        );
    }

    #[test]
    fn resolve_week_number() {
        assert_eq!(
            resolve_weeks(Some("51"), None, None, today()).unwrap().0,
            vec![d(2026, 12, 14)]
        );
        assert_eq!(
            resolve_weeks(Some("1"), None, None, today()).unwrap().0,
            vec![d(2025, 12, 29)]
        );
        assert_eq!(
            resolve_weeks(Some("52"), None, Some(2025), today())
                .unwrap()
                .0,
            vec![d(2025, 12, 22)]
        );
        // Future weeks are rejected.
        assert!(resolve_weeks(Some("52"), None, None, today()).is_err());
        assert!(resolve_weeks(Some("1"), None, Some(2027), today()).is_err());
        assert!(resolve_weeks(Some("54"), None, None, today()).is_err());
        assert!(resolve_weeks(Some("x"), None, None, today()).is_err());
        assert!(resolve_weeks(None, None, Some(2026), today()).is_err());
    }

    #[test]
    fn resolve_month() {
        // March 2026: Sun 1st … Tue 31st → weeks starting Feb 23 … Mar 30.
        let weeks = resolve_weeks(None, Some("march"), Some(2026), today())
            .unwrap()
            .0;
        assert_eq!(weeks.first(), Some(&d(2026, 2, 23)));
        assert_eq!(weeks.last(), Some(&d(2026, 3, 30)));
        assert_eq!(weeks.len(), 6);
    }

    #[test]
    fn estimate_rules() {
        let mut logged = BTreeMap::new();
        logged.insert(d(2026, 12, 14), 2 * 3600); // yesterday, short
        logged.insert(d(2026, 12, 15), 5 * 3600); // today, fine
        let mut free = HashSet::new();
        free.insert(d(2026, 12, 17)); // day off
        let week = estimate_week(d(2026, 12, 14), &logged, &free, today());
        let est: Vec<i64> = week.iter().map(|w| w.estimated / 3600).collect();
        assert_eq!(est, vec![8, 5, 8, 0, 8, 0, 0]);
        assert!(week[0].short && !week[1].short);
        assert_eq!(week.iter().filter(|w| w.estimated != w.logged).count(), 3);
    }

    #[test]
    fn short_rule_only_for_today_and_yesterday() {
        let mut logged = BTreeMap::new();
        logged.insert(d(2026, 12, 7), 3600);
        let week = estimate_week(d(2026, 12, 7), &logged, &HashSet::new(), today());
        assert_eq!(week[0].estimated, 3600);
        assert!(week.iter().all(|w| !w.short && w.estimated == w.logged));
    }
}
