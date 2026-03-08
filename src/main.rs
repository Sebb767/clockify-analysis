mod cli;
mod clockify;
mod config;
mod date;

use clap::Parser;
use cli::{Cli, Command};
use clockify::{api, client::ClockifyClient};

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();

    if let Err(e) = run().await {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let api_key = require_env("CLOCKIFY_API_KEY")?;
    let client = ClockifyClient::new(api_key);

    let cli = Cli::parse();

    match cli.command {
        Command::ShowProjects => {
            let user = api::get_user(&client).await?;
            let projects = api::get_projects(&client, &user.default_workspace).await?;
            let name_width = projects.iter().map(|p| p.name.len()).max().unwrap_or(4).max(4);
            println!("{:<24}  {:<width$}", "ID", "NAME", width = name_width);
            println!("{}", "-".repeat(24 + 2 + name_width));
            for project in projects {
                println!("{:<24}  {:<width$}", project.id, project.name, width = name_width);
            }
        }
        Command::ExportReport => {
            todo!("export-report")
        }
        Command::CreateDefaultEntries { day, start } => {
            let cfg = config::load()?;

            let (year, month, day_n) = date::parse_day(&day)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

            if !date::is_workday(year, month, day_n) {
                eprintln!(
                    "Error: {year:04}-{month:02}-{day_n:02} is not a workday (Mon–Fri)."
                );
                std::process::exit(1);
            }

            let (mut h, mut m) = date::parse_time(&start)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

            // Build the list of new entry intervals.
            let mut intervals: Vec<(String, String, String)> = Vec::new();
            for entry in &cfg.default_tasks.entries {
                let start_iso =
                    format!("{year:04}-{month:02}-{day_n:02}T{h:02}:{m:02}:00Z");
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
                let end_iso =
                    format!("{year:04}-{month:02}-{day_n:02}T{end_h:02}:{end_m:02}:00Z");
                intervals.push((start_iso, end_iso, entry.description.clone()));
                h = end_h;
                m = end_m;
            }

            // Fetch all existing entries for the day (any project).
            let project_id = require_env("WORK_PROJECT_ID")?;
            let user = api::get_user(&client).await?;
            let day_start = format!("{year:04}-{month:02}-{day_n:02}T00:00:00Z");
            let (ny, nm, nd) = date::next_day(year, month, day_n);
            let day_end = format!("{ny:04}-{nm:02}-{nd:02}T00:00:00Z");
            let existing = api::get_time_entries(
                &client,
                &user.default_workspace,
                &user.id,
                None,
                Some(&day_start),
                Some(&day_end),
            )
            .await?;

            // Check each new interval against all existing entries.
            for (new_start, new_end, desc) in &intervals {
                let ns = date::parse_iso_to_secs(new_start).unwrap();
                let ne = date::parse_iso_to_secs(new_end).unwrap();
                for ex in &existing {
                    let es = date::parse_iso_to_secs(&ex.time_interval.start);
                    let ee = ex.time_interval.end.as_deref().and_then(date::parse_iso_to_secs);
                    if let (Some(es), Some(ee)) = (es, ee) {
                        if ns < ee && ne > es {
                            eprintln!(
                                "Error: '{}' ({}) overlaps with existing entry '{}' ({}–{}).",
                                desc,
                                &new_start[11..16],
                                ex.description.as_deref().unwrap_or("(no description)"),
                                &ex.time_interval.start[11..16],
                                ex.time_interval.end.as_deref()
                                    .map(|s| &s[11..16])
                                    .unwrap_or("?"),
                            );
                            std::process::exit(1);
                        }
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
                    billable: false,
                };
                api::create_time_entry(&client, &user.default_workspace, &entry).await?;
                println!("Created: {} ({}–{})", desc, &start_iso[11..16], &end_iso[11..16]);
            }
        }
        Command::Summary { period } => {
            let period = date::resolve(period.month.as_deref(), period.year)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
            let project_id = require_env("WORK_PROJECT_ID")?;
            let user = api::get_user(&client).await?;
            let entries = api::get_time_entries(
                &client,
                &user.default_workspace,
                &user.id,
                Some(&project_id),
                Some(&period.start_iso()),
                Some(&period.end_iso()),
            )
            .await?;

            println!("Summary for {period}");
            let sep = "─".repeat(52);
            println!("{sep}");

            let mut total_secs: i64 = 0;
            for entry in &entries {
                let secs = match (
                    date::parse_iso_to_secs(&entry.time_interval.start),
                    entry.time_interval.end.as_deref().and_then(date::parse_iso_to_secs),
                ) {
                    (Some(s), Some(e)) => e - s,
                    _ => continue,
                };
                total_secs += secs;

                let date = &entry.time_interval.start[..10];
                let desc = entry.description.as_deref().unwrap_or("-");
                println!("{date}  {desc:<32}  {}", date::format_duration(secs));
            }

            let last_worked_day = entries
                .iter()
                .filter_map(|e| e.time_interval.start[8..10].parse::<u32>().ok())
                .max()
                .unwrap_or(0);

            let remaining_workdays =
                date::count_workdays_from(period.year, period.month, last_worked_day + 1);
            let remaining_secs = remaining_workdays as i64 * 8 * 3600;

            println!("{sep}");
            println!("Worked:    {:<10}  ({} entries)", date::format_duration(total_secs), entries.len());
            println!("Remaining: {:<10}  ({remaining_workdays} workdays × 8h)", date::format_duration(remaining_secs));
            println!("Estimated: {}", date::format_duration(total_secs + remaining_secs));
        }
    }

    Ok(())
}

fn require_env(key: &str) -> Result<String, std::io::Error> {
    std::env::var(key).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("'{key}' is not set — add it to your .env file (see .env.example)"),
        )
    })
}
