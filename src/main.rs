mod cache;
mod cli;
mod clockify;
mod config;
mod date;
mod kimai;
mod mirror;
mod timeentry;
mod verbose;
mod weekly;

use chrono::Datelike;
use std::collections::BTreeMap;

use clap::Parser;
use cli::{Cli, Command};
use clockify::{api, client::ClockifyClient};

#[tokio::main]
async fn main() {
    // Load global config-dir .env first so local .env takes priority over it.
    if let Some(home) = std::env::var_os("HOME") {
        let global_env = std::path::PathBuf::from(home).join(".config/clockify-analysis/env");
        dotenvy::from_path(global_env).ok();
    }
    dotenvy::dotenv().ok();

    if let Err(e) = run().await {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

const CONFIG_EXAMPLE: &str = include_str!("../config.toml.example");
const ENV_EXAMPLE: &str = include_str!("../.env.example");

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    verbose::set(cli.verbose);

    if let Command::CreateConfig = cli.command {
        let home = std::env::var_os("HOME").ok_or("$HOME is not set")?;
        let config_dir = std::path::PathBuf::from(home).join(".config/clockify-analysis");
        std::fs::create_dir_all(&config_dir)?;

        let config_path = config_dir.join("config.toml");
        if config_path.exists() {
            eprintln!(
                "Warning: {} already exists, skipping.",
                config_path.display()
            );
        } else {
            std::fs::write(&config_path, CONFIG_EXAMPLE)?;
        }

        let env_path = config_dir.join("env");
        if env_path.exists() {
            eprintln!("Warning: {} already exists, skipping.", env_path.display());
        } else {
            std::fs::write(&env_path, ENV_EXAMPLE)?;
        }

        println!("New config created in {}", config_dir.display());
        println!(
            "Remember to insert a Clockify API key, run the `show-projects` command and update the config.toml :-)"
        );
        println!("Clockify API keys can be created here: https://app.clockify.me/manage-api-keys");
        return Ok(());
    }

    let api_key = require_env("CLOCKIFY_API_KEY")?;
    let client = ClockifyClient::new(api_key, !cli.no_cache);

    let cfg = config::load()?;
    let public_holidays = config::load_public_holidays(cfg.general.public_holiday_file.as_deref())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tz: chrono_tz::Tz = cfg.general.timezone.parse().map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("Unknown timezone '{}' in config.toml", cfg.general.timezone),
        )
    })?;

    match cli.command {
        Command::ShowProjects => {
            let user = api::get_user(&client).await?;
            let projects = api::get_projects(&client, &user.default_workspace).await?;
            let name_width = projects
                .iter()
                .map(|p| p.name.len())
                .max()
                .unwrap_or(4)
                .max(4);
            println!("{:<24}  {:<width$}", "ID", "NAME", width = name_width);
            println!("{}", "-".repeat(24 + 2 + name_width));
            for project in projects {
                println!(
                    "{:<24}  {:<width$}",
                    project.id,
                    project.name,
                    width = name_width
                );
            }
        }

        Command::CreateReport { period, output } => {
            let period =
                date::resolve(Some(period.month.as_deref().unwrap_or("last")), period.year)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
            let project_id = cfg.general.work_project_id.as_deref().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "'work_project_id' is not set in [general] section of config.toml",
                )
            })?;
            let user = api::get_user(&client).await?;

            let last_day = date::days_in_month(period.year, period.month);
            let end = format!(
                "{:04}-{:02}-{:02}T23:59:59.000Z",
                period.year, period.month, last_day
            );

            let pdf = api::create_report_pdf(
                &client,
                &user.default_workspace,
                &user.id,
                project_id,
                &period.start_iso(),
                &end,
            )
            .await?;

            let output_path =
                output.unwrap_or_else(|| format!("Report {:02}-{}.pdf", period.month, period.year));
            std::fs::write(&output_path, &pdf)?;
            println!("Report saved to {output_path}");
        }

        Command::Lint { period } => {
            let period = date::resolve(period.month.as_deref(), period.year)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

            let work_project_id = cfg.general.work_project_id.as_deref().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "'work_project_id' is not set in [general] section of config.toml",
                )
            })?;
            let pause_project_id = cfg.general.pause_project_id.as_deref().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "'pause_project_id' is not set in [general] section of config.toml",
                )
            })?;

            let user = api::get_user(&client).await?;

            // Single fetch for all entries; filter locally.
            let all_entries = api::get_time_entries(
                &client,
                &user.default_workspace,
                &user.id,
                None,
                &period.start_iso(),
                &period.end_iso(),
            )
            .await?;

            // Sum seconds per local day, split by project.
            let mut work_by_day: BTreeMap<String, i64> = BTreeMap::new();
            let mut pause_by_day: BTreeMap<String, i64> = BTreeMap::new();
            let mut entries_by_day: BTreeMap<String, Vec<&clockify::types::TimeEntry>> =
                BTreeMap::new();

            for entry in &all_entries {
                let day = date::format_date_local(&entry.time_interval.start, tz);
                entries_by_day.entry(day.clone()).or_default().push(entry);

                let Some(secs) = entry_duration(entry) else {
                    continue;
                };
                if entry.project_id.as_deref() == Some(work_project_id) {
                    *work_by_day.entry(day.clone()).or_insert(0) += secs;
                } else if entry.project_id.as_deref() == Some(pause_project_id) {
                    *pause_by_day.entry(day).or_insert(0) += secs;
                }
            }

            let mut messages: Vec<String> = Vec::new();

            // Check 1: pause time per day.
            for (day, &work_secs) in &work_by_day {
                let pause_secs = pause_by_day.get(day).copied().unwrap_or(0);
                let required_secs = if work_secs > 9 * 3600 {
                    60 * 60
                } else if work_secs > 5 * 3600 {
                    30 * 60
                } else {
                    0
                };

                if pause_secs < required_secs {
                    let reason = if work_secs > 9 * 3600 {
                        "worked > 9h — need ≥ 60 min pause"
                    } else {
                        "worked > 5h — need ≥ 30 min pause"
                    };
                    messages.push(format!(
                        "{day}  work: {:<10}  pause: {:<10}  {}",
                        date::format_duration(work_secs),
                        date::format_duration(pause_secs),
                        reason,
                    ));
                }
            }

            // Check 2: overlapping entries within a day.
            for (day, day_entries) in &mut entries_by_day {
                day_entries
                    .sort_by_key(|e| date::parse_iso_to_secs(&e.time_interval.start).unwrap_or(0));

                for pair in day_entries.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let a_end = a
                        .time_interval
                        .end
                        .as_deref()
                        .and_then(date::parse_iso_to_secs);
                    let b_start = date::parse_iso_to_secs(&b.time_interval.start);

                    if let (Some(a_end), Some(b_start)) = (a_end, b_start)
                        && b_start < a_end
                    {
                        messages.push(format!(
                            "{day}  overlap: '{}' ({}–{}) and '{}' ({}–{})",
                            a.description.as_deref().unwrap_or("(no description)"),
                            date::format_time_local(&a.time_interval.start, tz),
                            a.time_interval
                                .end
                                .as_deref()
                                .map(|s| date::format_time_local(s, tz))
                                .unwrap_or_else(|| "?".into()),
                            b.description.as_deref().unwrap_or("(no description)"),
                            date::format_time_local(&b.time_interval.start, tz),
                            b.time_interval
                                .end
                                .as_deref()
                                .map(|s| date::format_time_local(s, tz))
                                .unwrap_or_else(|| "?".into()),
                        ));
                    }
                }
            }

            // Check 3: each day with work hours must meet the minimum.
            let min_work_secs = cfg.general.minimum_work_hour_warning_threshold as i64 * 3600;
            for (day, &work_secs) in &work_by_day {
                if work_secs < min_work_secs {
                    messages.push(format!(
                        "{day}  work: {:<10}  less than {}h tracked",
                        date::format_duration(work_secs),
                        cfg.general.minimum_work_hour_warning_threshold,
                    ));
                }
            }

            // Check 4: work entries must have a description.
            for entry in &all_entries {
                if entry.project_id.as_deref() != Some(work_project_id) {
                    continue;
                }
                if entry.description.as_deref().unwrap_or("").trim().is_empty() {
                    let day = date::format_date_local(&entry.time_interval.start, tz);
                    let time = date::format_time_local(&entry.time_interval.start, tz);
                    messages.push(format!("{day}  {time}  work entry has no description"));
                }
            }

            // Check 5: entries not assigned to work or pause project.
            for entry in &all_entries {
                let pid = entry.project_id.as_deref();
                if pid != Some(work_project_id) && pid != Some(pause_project_id) {
                    let day = date::format_date_local(&entry.time_interval.start, tz);
                    let time = date::format_time_local(&entry.time_interval.start, tz);
                    let desc = entry.description.as_deref().unwrap_or("(no description)");
                    let project = pid.unwrap_or("(no project)");
                    messages.push(format!(
                        "{day}  {time}  entry '{desc}' is not assigned to work or pause project (project: {project})",
                    ));
                }
            }

            // Check 6: pause entries must have no description.
            for entry in &all_entries {
                if entry.project_id.as_deref() != Some(pause_project_id) {
                    continue;
                }
                if !entry.description.as_deref().unwrap_or("").trim().is_empty() {
                    let day = date::format_date_local(&entry.time_interval.start, tz);
                    let time = date::format_time_local(&entry.time_interval.start, tz);
                    messages.push(format!(
                        "{day}  {time}  pause entry has unexpected description: '{}'",
                        entry.description.as_deref().unwrap_or(""),
                    ));
                }
            }

            // Check 6b: work entries must be billable, pause entries must not be.
            for entry in &all_entries {
                let pid = entry.project_id.as_deref();
                let problem = if pid == Some(work_project_id) && !entry.billable {
                    "work entry is not billable"
                } else if pid == Some(pause_project_id) && entry.billable {
                    "pause entry is billable"
                } else {
                    continue;
                };
                let day = date::format_date_local(&entry.time_interval.start, tz);
                let time = date::format_time_local(&entry.time_interval.start, tz);
                messages.push(format!(
                    "{day}  {time}  {problem}: '{}'",
                    entry.description.as_deref().unwrap_or("(no description)"),
                ));
            }

            // Check 7: workdays with no tracked time that are not marked as time-off.
            let time_off = cfg
                .time_off_dates()
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
            let today = chrono::Utc::now().with_timezone(&tz).date_naive();
            for day_n in 1..=date::days_in_month(period.year, period.month) {
                let date =
                    chrono::NaiveDate::from_ymd_opt(period.year, period.month, day_n).unwrap();
                if date >= today {
                    break;
                }
                if !date::is_workday(period.year, period.month, day_n) {
                    continue;
                }
                if time_off.contains(&date) || public_holidays.contains(&date) {
                    continue;
                }
                let day_str = format!("{:04}-{:02}-{:02}", period.year, period.month, day_n);
                if !work_by_day.contains_key(&day_str) {
                    messages.push(format!("{day_str}  no time tracked"));
                }
            }

            // Check 8: time logged on a non-workday or time-off day.
            for day_str in work_by_day.keys() {
                if let Ok(date) = chrono::NaiveDate::parse_from_str(day_str, "%Y-%m-%d") {
                    if time_off.contains(&date) {
                        messages.push(format!("{day_str}  time logged on a time-off day"));
                    } else if !date::is_workday(date.year(), date.month(), date.day()) {
                        messages.push(format!("{day_str}  time logged on a non-workday"));
                    }
                }
            }

            println!("Linting {period}");
            let work_total: i64 = work_by_day.values().sum();
            println!("Work hours: {}", date::format_duration(work_total));
            if messages.is_empty() {
                println!("✓ No issues found. ({} days checked)", work_by_day.len());
            } else {
                let sep = "─".repeat(60);
                println!("{sep}");
                for msg in &messages {
                    println!("{msg}");
                }
                println!("{sep}");
                println!(
                    "{} violation(s) found in {} days checked.",
                    messages.len(),
                    work_by_day.len()
                );
                std::process::exit(2);
            }
        }

        Command::CreateDefaultEntries { day, start } => {
            let tasks = cfg.default_tasks.ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "No [default-tasks] section found in config.toml",
                )
            })?;

            let (year, month, day_n) = date::parse_day(&day, tz)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

            if !date::is_workday(year, month, day_n) {
                eprintln!("Error: {year:04}-{month:02}-{day_n:02} is not a workday (Mon–Fri).");
                std::process::exit(1);
            }

            let (mut h, mut m) = date::parse_time(&start)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

            // Build the list of new entry intervals (times are local, stored as UTC).
            let mut intervals: Vec<(String, String, String)> = Vec::new();
            for entry in &tasks.entries {
                let start_iso = date::local_to_utc_iso(year, month, day_n, h, m, tz)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

                let total_min = h * 60 + m + entry.minutes;
                let end_h = total_min / 60;
                let end_m = total_min % 60;
                if end_h >= 24 {
                    eprintln!(
                        "Error: entry '{}' would extend past midnight.",
                        entry.description
                    );
                    std::process::exit(1);
                }

                let end_iso = date::local_to_utc_iso(year, month, day_n, end_h, end_m, tz)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

                intervals.push((start_iso, end_iso, entry.description.clone()));
                h = end_h;
                m = end_m;
            }

            // Fetch all existing entries for the local day.
            let project_id = cfg
                .general
                .work_project_id
                .as_deref()
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "'work_project_id' is not set in [general] section of config.toml",
                    )
                })?
                .to_string();
            let user = api::get_user(&client).await?;
            let day_start = date::local_to_utc_iso(year, month, day_n, 0, 0, tz)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
            let (ny, nm, nd) = date::next_day(year, month, day_n);
            let day_end = date::local_to_utc_iso(ny, nm, nd, 0, 0, tz)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
            let existing = api::get_time_entries(
                &client,
                &user.default_workspace,
                &user.id,
                None,
                &day_start,
                &day_end,
            )
            .await?;

            // Check each new interval against all existing entries.
            for (new_start, new_end, desc) in &intervals {
                let ns = date::parse_iso_to_secs(new_start).unwrap();
                let ne = date::parse_iso_to_secs(new_end).unwrap();
                for ex in &existing {
                    let es = date::parse_iso_to_secs(&ex.time_interval.start);
                    let ee = ex
                        .time_interval
                        .end
                        .as_deref()
                        .and_then(date::parse_iso_to_secs);
                    if let (Some(es), Some(ee)) = (es, ee)
                        && ns < ee
                        && ne > es
                    {
                        eprintln!(
                            "Error: '{}' ({}–{}) overlaps with existing entry '{}' ({}–{}).",
                            desc,
                            date::format_time_local(new_start, tz),
                            date::format_time_local(new_end, tz),
                            ex.description.as_deref().unwrap_or("(no description)"),
                            date::format_time_local(&ex.time_interval.start, tz),
                            ex.time_interval
                                .end
                                .as_deref()
                                .map(|s| date::format_time_local(s, tz))
                                .unwrap_or_else(|| "?".into()),
                        );
                        std::process::exit(1);
                    }
                }
            }

            // All clear — create the entries.
            for (start_iso, end_iso, desc) in &intervals {
                let entry = clockify::types::NewTimeEntry {
                    start: start_iso.clone(),
                    end: end_iso.clone(),
                    project_id: project_id.clone(),
                    description: Some(desc.clone()),
                    billable: true,
                };
                api::create_time_entry(&client, &user.default_workspace, &user.id, &entry).await?;
                println!(
                    "Created: {} ({}–{})",
                    desc,
                    date::format_time_local(start_iso, tz),
                    date::format_time_local(end_iso, tz),
                );
            }
        }

        Command::CreateEntry {
            day,
            time,
            start,
            is_break,
            force,
            description,
        } => {
            let opts = timeentry::Options {
                day,
                time,
                start,
                is_break,
                description,
                force,
            };
            timeentry::run(&client, &cfg, tz, opts).await?;
        }

        Command::ShowEntries { day } => {
            timeentry::show(&client, &cfg, tz, &day).await?;
        }

        Command::TimeBudget { list, id } => {
            let mut budgets: Vec<&config::TimeBudget> = cfg.time_budget.iter().collect();
            budgets.sort_by(|a, b| parse_month_year(&b.start).cmp(&parse_month_year(&a.start)));

            if list {
                for (i, budget) in budgets.iter().enumerate() {
                    println!(
                        "{}. {} – {}  {} h",
                        i + 1,
                        fmt_month_year(&budget.start),
                        fmt_month_year(&budget.end),
                        budget.hours
                    );
                }
            } else {
                let today = chrono::Utc::now().with_timezone(&tz).date_naive();
                let idx: usize = match id.as_deref().unwrap_or("current") {
                    "current" => budgets
                        .iter()
                        .position(|b| {
                            let Some((sy, sm)) = parse_month_year(&b.start) else {
                                return false;
                            };
                            let Some((ey, em)) = parse_month_year(&b.end) else {
                                return false;
                            };
                            let Some(start) = chrono::NaiveDate::from_ymd_opt(sy, sm, 1) else {
                                return false;
                            };
                            let last = date::days_in_month(ey, em);
                            let Some(end) = chrono::NaiveDate::from_ymd_opt(ey, em, last) else {
                                return false;
                            };
                            today >= start && today <= end
                        })
                        .unwrap_or(0),
                    "prev" | "previous" => 1,
                    "next" => {
                        // budgets is sorted descending, so rposition finds the nearest future start
                        budgets
                            .iter()
                            .rposition(|b| {
                                let Some((sy, sm)) = parse_month_year(&b.start) else {
                                    return false;
                                };
                                let Some(start) = chrono::NaiveDate::from_ymd_opt(sy, sm, 1) else {
                                    return false;
                                };
                                start > today
                            })
                            .unwrap_or_else(|| {
                                eprintln!("Error: no time budget defined for the future.");
                                std::process::exit(1);
                            })
                    }
                    s => {
                        let n: usize = s.parse().map_err(|_| {
                            std::io::Error::new(
                                std::io::ErrorKind::InvalidInput,
                                format!("Invalid --id value: '{s}'"),
                            )
                        })?;
                        if n == 0 {
                            return Err(Box::new(std::io::Error::new(
                                std::io::ErrorKind::InvalidInput,
                                "ID must be >= 1",
                            )));
                        }
                        n - 1
                    }
                };
                let budget = budgets.get(idx).copied().ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!("No budget at position {}", idx + 1),
                    )
                })?;

                let (start_year, start_month) =
                    parse_month_year(&budget.start).ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "Invalid budget start",
                        )
                    })?;
                let (end_year, end_month) = parse_month_year(&budget.end).ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid budget end")
                })?;

                let budget_start = chrono::NaiveDate::from_ymd_opt(start_year, start_month, 1)
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "Invalid budget start date",
                        )
                    })?;
                let last_day = date::days_in_month(end_year, end_month);
                let budget_end = chrono::NaiveDate::from_ymd_opt(end_year, end_month, last_day)
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "Invalid budget end date",
                        )
                    })?;

                let start_iso = format!("{:04}-{:02}-01T00:00:00Z", start_year, start_month);
                let end_iso = format!("{:04}-{:02}-{:02}T23:59:59Z", end_year, end_month, last_day);

                let project_id = cfg
                    .general
                    .work_project_id
                    .as_deref()
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            "'work_project_id' is not set in [general] section of config.toml",
                        )
                    })?
                    .to_string();

                let time_off = cfg
                    .time_off_dates()
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

                let user = api::get_user(&client).await?;
                let entries = api::get_time_entries(
                    &client,
                    &user.default_workspace,
                    &user.id,
                    Some(&project_id),
                    &start_iso,
                    &end_iso,
                )
                .await?;

                let total_secs: i64 = entries.iter().filter_map(entry_duration).sum();

                // All time-off days within the budget period.
                let time_off_in_budget = time_off
                    .iter()
                    .filter(|d| **d >= budget_start && **d <= budget_end)
                    .count() as u32;

                // Remaining workdays from tomorrow to budget end, excluding time-off and holidays.
                let remaining_start = (today + chrono::Duration::days(1)).max(budget_start);
                let (
                    remaining_workdays,
                    raw_remaining_weekdays,
                    remaining_time_off_days,
                    remaining_holiday_days,
                ) = {
                    let mut d = remaining_start;
                    let (mut count, mut raw, mut off, mut hol) = (0u32, 0u32, 0u32, 0u32);
                    while d <= budget_end {
                        if date::is_workday(d.year(), d.month(), d.day()) {
                            raw += 1;
                            if time_off.contains(&d) {
                                off += 1;
                            } else if public_holidays.contains(&d) {
                                hol += 1;
                            } else {
                                count += 1;
                            }
                        }
                        d += chrono::Duration::days(1);
                    }
                    (count, raw, off, hol)
                };

                let remaining_secs = remaining_workdays as i64 * 8 * 3600;
                let budget_secs = budget.hours as i64 * 3600;

                let time_off_future = time_off
                    .iter()
                    .filter(|d| **d > today && **d >= budget_start && **d <= budget_end)
                    .count() as u32;

                let overflow_secs = total_secs + remaining_secs - budget_secs;
                let overflow_days = overflow_secs as f64 / (8.0 * 3600.0);

                let sep = "─".repeat(52);
                println!(
                    "Budget: {} – {}  ({}h)",
                    fmt_month_year(&budget.start),
                    fmt_month_year(&budget.end),
                    budget.hours
                );
                println!("{sep}");
                let logged_days = total_secs as f64 / (8.0 * 3600.0);
                println!(
                    "{:<10}{}  (~{:.1} workdays)",
                    "Logged:",
                    date::format_duration(total_secs),
                    logged_days
                );
                if remaining_workdays == 0 {
                    println!("{:<10}None", "Planned:");
                } else {
                    let detail = match (remaining_time_off_days, remaining_holiday_days) {
                        (0, 0) => String::new(),
                        (k, 0) => {
                            format!(" ({raw_remaining_weekdays} weekdays, minus {k} days off)")
                        }
                        (0, i) => format!(
                            " ({raw_remaining_weekdays} weekdays, minus {i} public holidays)"
                        ),
                        (k, i) => format!(
                            " ({raw_remaining_weekdays} weekdays, minus {k} days off and {i} public holidays)"
                        ),
                    };
                    println!(
                        "{:<10}{} workdays{}",
                        "Planned:", remaining_workdays, detail
                    );
                }
                let time_off_str = if time_off_future == time_off_in_budget {
                    format!("{} workdays", time_off_in_budget)
                } else {
                    format!(
                        "{} workdays ({} in the future :-)",
                        time_off_in_budget, time_off_future
                    )
                };
                println!("{:<10}{}", "Time off:", time_off_str);
                println!(
                    "{:<10}{}  (~{:.1} workdays)",
                    "Overflow:",
                    date::format_duration(overflow_secs),
                    overflow_days
                );
            }
        }

        Command::Summary { period } => {
            let period = date::resolve(period.month.as_deref(), period.year)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
            let project_id = cfg
                .general
                .work_project_id
                .as_deref()
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "'work_project_id' is not set in [general] section of config.toml",
                    )
                })?
                .to_string();
            let user = api::get_user(&client).await?;
            let entries = api::get_time_entries(
                &client,
                &user.default_workspace,
                &user.id,
                Some(&project_id),
                &period.start_iso(),
                &period.end_iso(),
            )
            .await?;

            println!("Summary for {period}");
            let sep = "─".repeat(52);
            println!("{sep}");

            let mut total_secs: i64 = 0;
            for entry in &entries {
                let Some(secs) = entry_duration(entry) else {
                    continue;
                };
                total_secs += secs;

                let date = date::format_date_local(&entry.time_interval.start, tz);
                let desc = entry.description.as_deref().unwrap_or("-");
                println!("{date}  {desc:<32}  {}", date::format_duration(secs));
            }

            let last_worked_day = entries
                .iter()
                .filter_map(|e| date::local_day_of_month(&e.time_interval.start, tz))
                .max()
                .unwrap_or(0);

            let time_off = cfg
                .time_off_dates()
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
            let remaining_workdays = (last_worked_day + 1
                ..=date::days_in_month(period.year, period.month))
                .filter(|&d| {
                    if !date::is_workday(period.year, period.month, d) {
                        return false;
                    }
                    let date =
                        chrono::NaiveDate::from_ymd_opt(period.year, period.month, d).unwrap();
                    !time_off.contains(&date) && !public_holidays.contains(&date)
                })
                .count() as u32;
            let remaining_secs = remaining_workdays as i64 * 8 * 3600;

            println!("{sep}");
            println!(
                "Worked:    {:<10}  ({} entries)",
                date::format_duration(total_secs),
                entries.len()
            );
            if remaining_workdays == 0 {
                println!("Remaining: None");
            } else {
                println!(
                    "Remaining: {:<10}  ({remaining_workdays} workdays × 8h)",
                    date::format_duration(remaining_secs)
                );
                println!(
                    "Estimated: {}",
                    date::format_duration(total_secs + remaining_secs)
                );
            }
        }

        Command::Weekly { week, month, year } => {
            let opts = weekly::Options { week, month, year };
            weekly::run(&client, &cfg, &public_holidays, tz, opts).await?;
        }

        Command::MirrorKimai { period, dry_run } => {
            let period =
                date::resolve(Some(period.month.as_deref().unwrap_or("last")), period.year)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
            let work_project_id = cfg.general.work_project_id.as_deref().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "'work_project_id' is not set in [general] section of config.toml",
                )
            })?;
            let kimai_cfg = cfg.kimai.as_ref().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "No [kimai] section found in config.toml",
                )
            })?;
            let kimai =
                kimai::client::KimaiClient::new(&kimai_cfg.url, require_env("KIMAI_API_TOKEN")?);
            mirror::run(
                &client,
                &kimai,
                kimai_cfg,
                work_project_id,
                &period,
                tz,
                dry_run,
            )
            .await?;
        }

        Command::CreateConfig => unreachable!(),
    }

    Ok(())
}

/// Parses "M-YYYY" into (year, month).
fn parse_month_year(s: &str) -> Option<(i32, u32)> {
    let (m, y) = s.split_once('-')?;
    Some((y.parse().ok()?, m.parse().ok()?))
}

fn fmt_month_year(s: &str) -> String {
    parse_month_year(s)
        .and_then(|(year, month)| {
            let date = chrono::NaiveDate::from_ymd_opt(year, month, 1)?;
            Some(date.format("%B %Y").to_string())
        })
        .unwrap_or_else(|| s.to_string())
}

fn entry_duration(entry: &clockify::types::TimeEntry) -> Option<i64> {
    let s = date::parse_iso_to_secs(&entry.time_interval.start)?;
    let e = date::parse_iso_to_secs(entry.time_interval.end.as_deref()?)?;
    Some(e - s)
}

fn require_env(key: &str) -> Result<String, std::io::Error> {
    std::env::var(key).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("'{key}' is not set — add it to your .env file (see .env.example)"),
        )
    })
}
