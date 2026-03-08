mod cli;
mod clockify;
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
        Command::CreateDefaultEntries { day } => {
            todo!("create-default-entries --day={day}")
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
