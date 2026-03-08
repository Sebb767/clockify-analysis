use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(name = "clockify", about = "Clockify time-tracking CLI")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args)]
pub struct MonthArgs {
    /// Month name (e.g. January, Sep) or 'last' for last month. Defaults to current month.
    #[arg(long)]
    pub month: Option<String>,
    /// Year (e.g. 2025). Defaults to the most recent past occurrence of the given month.
    #[arg(long)]
    pub year: Option<i32>,
}

#[derive(Subcommand)]
pub enum Command {
    /// List all projects in the workspace
    ShowProjects,
    /// Export a time report for a project
    ExportReport,
    /// Create default time entries for a given day
    CreateDefaultEntries {
        /// Day to create entries for (e.g. today, yesterday, 2024-01-15)
        #[arg(long)]
        day: String,
    },
    /// Show a summary of hours worked for a given month
    Summary {
        #[command(flatten)]
        period: MonthArgs,
    },
}
