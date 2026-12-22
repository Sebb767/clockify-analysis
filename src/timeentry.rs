//! Creation of a single time entry (work or break) with validation, and listing a day's entries.

use std::io::IsTerminal;

use chrono::{DateTime, Timelike};
use chrono_tz::Tz;

use crate::{
    clockify::{
        api,
        client::ClockifyClient,
        types::{NewTimeEntry, TimeEntry},
    },
    config::Config,
    date,
};

mod insert;

use insert::{InsertionPlan, plan_insertion};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const EARLIEST_START_MIN: u32 = 6 * 60;
const LATEST_END_MIN: u32 = 21 * 60;
const MAX_DURATION_MIN: u32 = 120;
const DURATION_STEP_MIN: u32 = 30;

pub struct Options {
    pub day: String,
    pub time: Option<String>,
    pub start: String,
    pub is_break: bool,
    pub description: Option<String>,
    pub force: bool,
    pub insert: bool,
}

pub async fn run(client: &ClockifyClient, cfg: &Config, tz: Tz, opts: Options) -> Result<()> {
    if opts.insert && opts.start.eq_ignore_ascii_case("next") {
        return Err("--insert requires an explicit --start time".into());
    }
    let (year, month, day_n) = date::parse_day(&opts.day, tz)?;
    let duration = match &opts.time {
        Some(t) => date::parse_duration_minutes(t)?,
        None if opts.is_break => 30,
        None => 120,
    };
    let description = opts.description.as_deref().unwrap_or("").trim().to_string();

    let project_key = if opts.is_break {
        "pause_project_id"
    } else {
        "work_project_id"
    };
    let project_id = if opts.is_break {
        cfg.general.pause_project_id.as_deref()
    } else {
        cfg.general.work_project_id.as_deref()
    }
    .ok_or_else(|| format!("'{project_key}' is not set in [general] section of config.toml"))?
    .to_string();

    // Fetch all existing entries for the local day.
    let user = api::get_user(client).await?;
    let (day_start, day_end) = date::day_bounds(year, month, day_n, tz)?;
    let existing = api::get_time_entries(
        client,
        &user.default_workspace,
        &user.id,
        None,
        &day_start,
        &day_end,
    )
    .await?;

    // Resolve the start time as minutes since local midnight.
    let start_min = if opts.start.eq_ignore_ascii_case("next") {
        let last_end = existing
            .iter()
            .filter_map(|e| e.time_interval.end.as_deref())
            .filter_map(|s| DateTime::parse_from_rfc3339(s).ok())
            .max()
            .ok_or_else(|| {
                format!(
                    "No entries on {year:04}-{month:02}-{day_n:02} to append to, use --start HH:MM"
                )
            })?
            .with_timezone(&tz);
        if last_end.date_naive() != chrono::NaiveDate::from_ymd_opt(year, month, day_n).unwrap() {
            return Err("The last entry of the day ends past midnight".into());
        }
        last_end.hour() * 60 + last_end.minute()
    } else {
        let (h, m) = date::parse_time(&opts.start)?;
        h * 60 + m
    };

    let end_min = start_min + duration;
    if end_min > 24 * 60 {
        return Err("Entry would extend past midnight".into());
    }

    let start_iso = date::local_to_utc_iso(year, month, day_n, start_min / 60, start_min % 60, tz)?;
    let end_iso = if end_min == 24 * 60 {
        day_end.clone()
    } else {
        date::local_to_utc_iso(year, month, day_n, end_min / 60, end_min % 60, tz)?
    };

    let insertion_plan = if opts.insert {
        let start_secs = date::parse_iso_to_secs(&start_iso)
            .ok_or_else(|| format!("Invalid start timestamp '{start_iso}'"))?;
        let end_secs = date::parse_iso_to_secs(&end_iso)
            .ok_or_else(|| format!("Invalid end timestamp '{end_iso}'"))?;
        plan_insertion(start_secs, end_secs, &existing)?
    } else {
        InsertionPlan::default()
    };
    let mut violations = validate(start_min, duration, opts.is_break, &description);
    if !date::is_workday(year, month, day_n) {
        violations.push(format!(
            "{year:04}-{month:02}-{day_n:02} is not a workday (Mon–Fri)"
        ));
    }

    if !opts.insert {
        for ex in overlapping(&start_iso, &end_iso, &existing) {
            violations.push(format!(
                "overlaps with existing entry '{}' ({})",
                ex.description.as_deref().unwrap_or("(no description)"),
                local_range(ex, tz),
            ));
        }
    }

    if !violations.is_empty() {
        let label = if opts.force { "Warning" } else { "Error" };
        for v in &violations {
            eprintln!("{label}: {v}");
        }
        if !opts.force {
            return Err("Entry not created (use --force to ignore restrictions)".into());
        }
    }

    if opts.insert && !insertion_plan.has_conflicts {
        eprintln!("Warning: no existing entry conflicts with the insertion; creating anyway");
    }

    for update in &insertion_plan.updates {
        api::update_time_entry(
            client,
            &user.default_workspace,
            &user.id,
            &update.previous,
            &update.entry,
        )
        .await?;
    }
    for entry in &insertion_plan.creates {
        api::create_time_entry(client, &user.default_workspace, &user.id, entry).await?;
    }

    let entry = NewTimeEntry {
        start: start_iso.clone(),
        end: end_iso.clone(),
        project_id,
        description: (!description.is_empty()).then(|| description.clone()),
        billable: !opts.is_break,
    };
    let created = api::create_time_entry(client, &user.default_workspace, &user.id, &entry).await?;
    println!(
        "Created {}: {} {year:04}-{month:02}-{day_n:02} ({}–{})",
        if opts.is_break { "break" } else { "entry" },
        if description.is_empty() {
            "(no description)"
        } else {
            &description
        },
        date::format_time_local(&start_iso, tz),
        date::format_time_local(&end_iso, tz),
    );

    // Creating an entry invalidates its cached day, so this fetch includes it.
    let mut entries = api::get_time_entries(
        client,
        &user.default_workspace,
        &user.id,
        None,
        &day_start,
        &day_end,
    )
    .await?;
    println!();
    print_day(
        &mut entries,
        Some(&created.id),
        cfg.general.work_project_id.as_deref(),
        cfg.general.pause_project_id.as_deref(),
        tz,
    );
    Ok(())
}

/// Shows all entries of the given day like after creating an entry.
pub async fn show(client: &ClockifyClient, cfg: &Config, tz: Tz, day: &str) -> Result<()> {
    let (year, month, day_n) = date::parse_day(day, tz)?;
    let user = api::get_user(client).await?;
    let (day_start, day_end) = date::day_bounds(year, month, day_n, tz)?;
    let mut entries = api::get_time_entries(
        client,
        &user.default_workspace,
        &user.id,
        None,
        &day_start,
        &day_end,
    )
    .await?;
    if entries.is_empty() {
        println!("No entries on {year:04}-{month:02}-{day_n:02}");
        return Ok(());
    }
    println!("Entries on {year:04}-{month:02}-{day_n:02}:");
    print_day(
        &mut entries,
        None,
        cfg.general.work_project_id.as_deref(),
        cfg.general.pause_project_id.as_deref(),
        tz,
    );
    Ok(())
}

/// Finished entries of `existing` that overlap the interval [`start_iso`, `end_iso`).
pub fn overlapping<'a>(
    start_iso: &str,
    end_iso: &str,
    existing: &'a [TimeEntry],
) -> impl Iterator<Item = &'a TimeEntry> {
    let new = date::parse_iso_to_secs(start_iso).zip(date::parse_iso_to_secs(end_iso));
    existing.iter().filter(move |ex| {
        let es = date::parse_iso_to_secs(&ex.time_interval.start);
        let ee = ex
            .time_interval
            .end
            .as_deref()
            .and_then(date::parse_iso_to_secs);
        matches!((new, es, ee), (Some((ns, ne)), Some(es), Some(ee)) if ns < ee && ne > es)
    })
}

/// Local `HH:MM–HH:MM` range of an entry (`?` as end of a running one).
pub fn local_range(e: &TimeEntry, tz: Tz) -> String {
    format!(
        "{}–{}",
        date::format_time_local(&e.time_interval.start, tz),
        e.time_interval
            .end
            .as_deref()
            .map(|s| date::format_time_local(s, tz))
            .unwrap_or_else(|| "?".into()),
    )
}

/// Lists all entries of the day and the work total (pause total in brackets). The one
/// with `highlight_id` (if any) is bold, pauses are italic and labelled "(pause)", gaps between
/// entries are listed in red as "(gap)".
fn print_day(
    entries: &mut [TimeEntry],
    highlight_id: Option<&str>,
    work_project_id: Option<&str>,
    pause_project_id: Option<&str>,
    tz: Tz,
) {
    entries.sort_by_key(|e| date::parse_iso_to_secs(&e.time_interval.start).unwrap_or(0));
    let styled = std::io::stdout().is_terminal();
    let in_project =
        |e: &TimeEntry, id: Option<&str>| id.is_some() && e.project_id.as_deref() == id;

    let mut work_secs = 0;
    let mut pause_secs = 0;
    let mut prev_end: Option<(i64, &str)> = None;
    for e in entries.iter() {
        let start = date::parse_iso_to_secs(&e.time_interval.start);
        let end = e
            .time_interval
            .end
            .as_deref()
            .and_then(date::parse_iso_to_secs);
        if let (Some((pe, pe_iso)), Some(s)) = (prev_end, start)
            && s > pe
        {
            let line = format!(
                "{}–{}  {:<9}  (gap)",
                date::format_time_local(pe_iso, tz),
                date::format_time_local(&e.time_interval.start, tz),
                date::format_duration(s - pe),
            );
            if styled {
                println!("\x1b[31m{line}\x1b[0m");
            } else {
                println!("{line}");
            }
        }
        // Keep the latest end so far, so an entry nested in a longer one doesn't fake a gap.
        if let Some(cur) = end.zip(e.time_interval.end.as_deref())
            && prev_end.is_none_or(|(pe, _)| cur.0 > pe)
        {
            prev_end = Some(cur);
        }
        let secs = start.zip(end).map(|(s, e)| e - s);
        if in_project(e, work_project_id) {
            work_secs += secs.unwrap_or(0);
        }
        let is_pause = in_project(e, pause_project_id);
        if is_pause {
            pause_secs += secs.unwrap_or(0);
        }
        let description = if is_pause {
            "(pause)"
        } else {
            e.description
                .as_deref()
                .filter(|d| !d.is_empty())
                .unwrap_or("(no description)")
        };
        let line = format!(
            "{}–{}  {:<9}  {}",
            date::format_time_local(&e.time_interval.start, tz),
            e.time_interval
                .end
                .as_deref()
                .map(|s| date::format_time_local(s, tz))
                .unwrap_or_else(|| "now".into()),
            secs.map(date::format_duration)
                .unwrap_or_else(|| "running".into()),
            description,
        );
        let mut codes = Vec::new();
        if styled && Some(e.id.as_str()) == highlight_id {
            codes.push("1");
        }
        if styled && is_pause {
            codes.push("3");
        }
        if codes.is_empty() {
            println!("{line}");
        } else {
            println!("\x1b[{}m{line}\x1b[0m", codes.join(";"));
        }
    }
    let pause = if pause_secs == 0 {
        "no pause".to_string()
    } else {
        format!("pause: {}", date::format_duration(pause_secs))
    };
    println!("Work: {} ({pause})", date::format_duration(work_secs));
}

/// Checks the creation restrictions (except overlaps); returns all violations.
fn validate(start_min: u32, duration: u32, is_break: bool, description: &str) -> Vec<String> {
    let fmt = |min: u32| format!("{:02}:{:02}", min / 60, min % 60);
    let mut v = Vec::new();
    if !duration.is_multiple_of(DURATION_STEP_MIN) {
        v.push(format!(
            "duration {duration}m is not a multiple of {DURATION_STEP_MIN}m"
        ));
    }
    if duration > MAX_DURATION_MIN {
        v.push(format!(
            "duration {duration}m exceeds the maximum of {MAX_DURATION_MIN}m"
        ));
    }
    if start_min < EARLIEST_START_MIN {
        v.push(format!(
            "start {} is before {}",
            fmt(start_min),
            fmt(EARLIEST_START_MIN)
        ));
    }
    if start_min + duration > LATEST_END_MIN {
        v.push(format!(
            "end {} is after {}",
            fmt(start_min + duration),
            fmt(LATEST_END_MIN)
        ));
    }
    match (is_break, description.is_empty()) {
        (true, false) => v.push("breaks must have an empty description".into()),
        (false, true) => v.push("description must not be empty".into()),
        _ => {}
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_entries() {
        assert!(validate(9 * 60, 120, false, "Work").is_empty());
        assert!(validate(12 * 60, 30, true, "").is_empty());
        assert!(validate(6 * 60, 30, false, "Early").is_empty());
        assert!(validate(19 * 60, 120, false, "Late").is_empty());
    }

    #[test]
    fn duration_restrictions() {
        assert_eq!(validate(9 * 60, 45, false, "x").len(), 1);
        assert_eq!(validate(9 * 60, 150, false, "x").len(), 1);
    }

    #[test]
    fn time_window_restrictions() {
        assert_eq!(validate(5 * 60 + 30, 60, false, "x").len(), 1);
        assert_eq!(validate(20 * 60, 90, false, "x").len(), 1);
    }

    #[test]
    fn description_restrictions() {
        assert_eq!(validate(9 * 60, 30, true, "Lunch").len(), 1);
        assert_eq!(validate(9 * 60, 30, false, "").len(), 1);
    }
}
