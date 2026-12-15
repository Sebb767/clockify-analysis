//! Authoritative per-month mirror of Clockify work entries to Kimai.
//!
//! Kimai timesheets of the configured user + project in the month are diffed against
//! Clockify by (begin, end, description, activity): identical ones are kept, all others
//! are deleted, and missing ones are created.

use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::{
    clockify::{api as clockify_api, client::ClockifyClient},
    config,
    date::{self, YearMonth},
    kimai::{
        api as kimai_api,
        client::KimaiClient,
        types::{NewTimesheet, Timesheet},
    },
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// One timesheet, as UTC unix seconds plus normalized description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub begin: i64,
    pub end: i64,
    pub description: String,
}

#[derive(Debug)]
pub struct Plan<'a> {
    pub keep: usize,
    pub delete: Vec<&'a Timesheet>,
    pub create: Vec<Slot>,
}

/// Kimai rounds to minutes by default, so Clockify times are rounded to the nearest
/// minute before comparing and sending.
fn round_to_minute(secs: i64) -> i64 {
    (secs + 30).div_euclid(60) * 60
}

fn normalize_description(d: Option<&str>) -> String {
    d.unwrap_or("").trim().to_string()
}

/// Parses Kimai's `2026-11-03T09:00:00+0100` (or RFC 3339) into unix seconds.
fn parse_kimai_time(s: &str) -> Option<i64> {
    DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%z")
        .or_else(|_| DateTime::parse_from_rfc3339(s))
        .ok()
        .map(|d| d.timestamp())
}

fn sheet_slot(sheet: &Timesheet) -> Option<Slot> {
    Some(Slot {
        begin: parse_kimai_time(&sheet.begin)?,
        end: parse_kimai_time(sheet.end.as_deref()?)?,
        description: normalize_description(sheet.description.as_deref()),
    })
}

/// Computes which Kimai timesheets to keep/delete and which slots to create.
/// Timesheets that are running, unparsable or on another activity never match.
pub fn plan<'a>(desired: Vec<Slot>, existing: &'a [Timesheet], activity: u64) -> Plan<'a> {
    let mut remaining = desired;
    let mut keep = 0;
    let mut delete = Vec::new();
    for sheet in existing {
        let slot = sheet_slot(sheet).filter(|_| sheet.activity == Some(activity));
        match slot.and_then(|s| remaining.iter().position(|d| *d == s)) {
            Some(i) => {
                remaining.remove(i);
                keep += 1;
            }
            None => delete.push(sheet),
        }
    }
    delete.sort_by_key(|s| parse_kimai_time(&s.begin));
    remaining.sort_by_key(|s| s.begin);
    Plan {
        keep,
        delete,
        create: remaining,
    }
}

fn local(secs: i64, tz: Tz) -> DateTime<Tz> {
    DateTime::from_timestamp(secs, 0)
        .unwrap_or_default()
        .with_timezone(&tz)
}

fn describe_slot(slot: &Slot, tz: Tz) -> String {
    format!(
        "{}–{}  {}",
        local(slot.begin, tz).format("%Y-%m-%d %H:%M"),
        local(slot.end, tz).format("%H:%M"),
        if slot.description.is_empty() {
            "(no description)"
        } else {
            &slot.description
        },
    )
}

fn describe_sheet(sheet: &Timesheet, tz: Tz) -> String {
    let fmt = |s: Option<&str>, f: &str| {
        s.and_then(parse_kimai_time)
            .map(|t| local(t, tz).format(f).to_string())
            .unwrap_or_else(|| "?".into())
    };
    let desc = normalize_description(sheet.description.as_deref());
    format!(
        "{}–{}  {}  (Kimai #{}{})",
        fmt(Some(&sheet.begin), "%Y-%m-%d %H:%M"),
        fmt(sheet.end.as_deref(), "%H:%M"),
        if desc.is_empty() {
            "(no description)"
        } else {
            &desc
        },
        sheet.id,
        if sheet.exported { ", exported" } else { "" },
    )
}

fn local_midnight(date: NaiveDate, tz: Tz) -> Result<(NaiveDateTime, DateTime<Utc>)> {
    let naive = date.and_hms_opt(0, 0, 0).unwrap();
    let utc = tz
        .from_local_datetime(&naive)
        .earliest()
        .ok_or_else(|| format!("{naive} does not exist in {tz}"))?
        .with_timezone(&Utc);
    Ok((naive, utc))
}

pub async fn run(
    clockify: &ClockifyClient,
    kimai: &KimaiClient,
    kimai_cfg: &config::Kimai,
    work_project_id: &str,
    period: &YearMonth,
    tz: Tz,
    dry_run: bool,
) -> Result<()> {
    // Month bounds in local time.
    let first = NaiveDate::from_ymd_opt(period.year, period.month, 1).ok_or("Invalid month")?;
    let (ny, nm, _) = date::next_day(
        period.year,
        period.month,
        date::days_in_month(period.year, period.month),
    );
    let next_first = NaiveDate::from_ymd_opt(ny, nm, 1).ok_or("Invalid month")?;
    let (start_local, start_utc) = local_midnight(first, tz)?;
    let (end_local, end_utc) = local_midnight(next_first, tz)?;
    let in_month = |t: i64| t >= start_utc.timestamp() && t < end_utc.timestamp();

    // Desired state from Clockify.
    let user = clockify_api::get_user(clockify).await?;
    const ISO: &str = "%Y-%m-%dT%H:%M:%SZ";
    let entries = clockify_api::get_time_entries(
        clockify,
        &user.default_workspace,
        &user.id,
        Some(work_project_id),
        &start_utc.format(ISO).to_string(),
        &end_utc.format(ISO).to_string(),
    )
    .await?;

    let mut desired = Vec::new();
    for entry in &entries {
        let Some(begin) = date::parse_iso_to_secs(&entry.time_interval.start) else {
            continue;
        };
        if !in_month(begin) {
            continue;
        }
        let Some(end) = entry
            .time_interval
            .end
            .as_deref()
            .and_then(date::parse_iso_to_secs)
        else {
            eprintln!(
                "Warning: skipping running Clockify entry started {} ('{}')",
                local(begin, tz).format("%Y-%m-%d %H:%M"),
                entry.description.as_deref().unwrap_or(""),
            );
            continue;
        };
        desired.push(Slot {
            begin: round_to_minute(begin),
            end: round_to_minute(end),
            description: normalize_description(entry.description.as_deref()),
        });
    }

    // Current state in Kimai.
    const KIMAI_FMT: &str = "%Y-%m-%dT%H:%M:%S";
    let last_second = end_local - chrono::Duration::seconds(1);
    let existing: Vec<Timesheet> = kimai_api::get_timesheets(
        kimai,
        kimai_cfg.user_id,
        kimai_cfg.project_id,
        &start_local.format(KIMAI_FMT).to_string(),
        &last_second.format(KIMAI_FMT).to_string(),
    )
    .await?
    .into_iter()
    .filter(|s| parse_kimai_time(&s.begin).is_none_or(in_month))
    .collect();

    let plan = plan(desired, &existing, kimai_cfg.activity_id);

    println!(
        "Mirroring {period} → Kimai (project {}, activity {})",
        kimai_cfg.project_id, kimai_cfg.activity_id
    );
    for sheet in &plan.delete {
        println!("- {}", describe_sheet(sheet, tz));
    }
    for slot in &plan.create {
        println!("+ {}", describe_slot(slot, tz));
    }
    println!(
        "{} unchanged, {} to delete, {} to create.",
        plan.keep,
        plan.delete.len(),
        plan.create.len()
    );

    let locked = plan.delete.iter().filter(|s| s.exported).count();
    if locked > 0 {
        return Err(format!(
            "{locked} exported (locked) Kimai timesheet(s) would have to be deleted. Nothing was changed."
        )
        .into());
    }

    if dry_run || (plan.delete.is_empty() && plan.create.is_empty()) {
        if dry_run {
            println!("Dry run — nothing was changed.");
        }
        return Ok(());
    }

    // Delete first, so changed entries don't collide with Kimai's overlap check.
    for sheet in &plan.delete {
        kimai_api::delete_timesheet(kimai, sheet.id).await?;
    }

    for slot in &plan.create {
        let new = NewTimesheet {
            begin: local(slot.begin, tz).format(KIMAI_FMT).to_string(),
            end: local(slot.end, tz).format(KIMAI_FMT).to_string(),
            project: kimai_cfg.project_id,
            activity: kimai_cfg.activity_id,
            description: slot.description.clone(),
            user: kimai_cfg.user_id,
        };
        let created = kimai_api::create_timesheet(kimai, &new).await?;

        // Kimai interprets times in its user's timezone and may apply rounding rules;
        // either would make every future run see a diff, so stop instead.
        let stored = (
            parse_kimai_time(&created.begin),
            created.end.as_deref().and_then(parse_kimai_time),
        );
        if stored != (Some(slot.begin), Some(slot.end)) {
            kimai_api::delete_timesheet(kimai, created.id).await?;
            return Err(format!(
                "Kimai stored {}–{} instead of {}–{} (entry removed again). \
                 Check that the Kimai user's timezone is '{tz}' and that no rounding rules apply.",
                created.begin,
                created.end.as_deref().unwrap_or("?"),
                new.begin,
                new.end,
            )
            .into());
        }
    }

    println!("Done.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(
        id: u64,
        begin: &str,
        end: Option<&str>,
        desc: Option<&str>,
        activity: u64,
    ) -> Timesheet {
        Timesheet {
            id,
            begin: begin.into(),
            end: end.map(Into::into),
            description: desc.map(Into::into),
            activity: Some(activity),
            exported: false,
        }
    }

    fn slot(begin: &str, end: &str, desc: &str) -> Slot {
        Slot {
            begin: parse_kimai_time(begin).unwrap(),
            end: parse_kimai_time(end).unwrap(),
            description: desc.into(),
        }
    }

    #[test]
    fn parses_kimai_offsets() {
        assert_eq!(
            parse_kimai_time("2026-11-03T09:00:00+0100"),
            parse_kimai_time("2026-11-03T08:00:00Z"),
        );
        assert!(parse_kimai_time("garbage").is_none());
    }

    #[test]
    fn rounds_to_nearest_minute() {
        assert_eq!(round_to_minute(89), 60);
        assert_eq!(round_to_minute(90), 120);
        assert_eq!(round_to_minute(120), 120);
    }

    #[test]
    fn diffs_by_content() {
        let existing = vec![
            sheet(
                1,
                "2026-11-03T09:00:00+0100",
                Some("2026-11-03T12:00:00+0100"),
                Some("A"),
                7,
            ),
            sheet(
                2,
                "2026-11-03T13:00:00+0100",
                Some("2026-11-03T17:00:00+0100"),
                Some("B"),
                7,
            ),
            // Same as desired but wrong activity.
            sheet(
                3,
                "2026-11-04T09:00:00+0100",
                Some("2026-11-04T10:00:00+0100"),
                None,
                9,
            ),
            // Running.
            sheet(4, "2026-11-05T09:00:00+0100", None, Some("C"), 7),
        ];
        let desired = vec![
            slot("2026-11-03T08:00:00Z", "2026-11-03T11:00:00Z", "A"),
            slot("2026-11-03T12:00:00Z", "2026-11-03T16:30:00Z", "B"),
            slot("2026-11-04T08:00:00Z", "2026-11-04T09:00:00Z", ""),
        ];
        let p = plan(desired, &existing, 7);
        assert_eq!(p.keep, 1);
        assert_eq!(
            p.delete.iter().map(|s| s.id).collect::<Vec<_>>(),
            vec![2, 3, 4]
        );
        assert_eq!(
            p.create,
            vec![
                slot("2026-11-03T12:00:00Z", "2026-11-03T16:30:00Z", "B"),
                slot("2026-11-04T08:00:00Z", "2026-11-04T09:00:00Z", ""),
            ]
        );
    }

    #[test]
    fn duplicates_are_matched_one_to_one() {
        let existing = vec![
            sheet(
                1,
                "2026-11-03T09:00:00+0100",
                Some("2026-11-03T10:00:00+0100"),
                Some("A"),
                7,
            ),
            sheet(
                2,
                "2026-11-03T09:00:00+0100",
                Some("2026-11-03T10:00:00+0100"),
                Some("A"),
                7,
            ),
        ];
        let desired = vec![slot("2026-11-03T08:00:00Z", "2026-11-03T09:00:00Z", "A")];
        let p = plan(desired, &existing, 7);
        assert_eq!(p.keep, 1);
        assert_eq!(p.delete.iter().map(|s| s.id).collect::<Vec<_>>(), vec![2]);
        assert!(p.create.is_empty());
    }

    #[test]
    fn identical_state_is_noop() {
        let existing = vec![sheet(
            1,
            "2026-11-03T09:00:00+0100",
            Some("2026-11-03T10:00:00+0100"),
            Some(" A "),
            7,
        )];
        let desired = vec![slot("2026-11-03T08:00:00Z", "2026-11-03T09:00:00Z", "A")];
        let p = plan(desired, &existing, 7);
        assert_eq!((p.keep, p.delete.len(), p.create.len()), (1, 0, 0));
    }
}
