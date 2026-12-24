use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(name = "clockify", about = "Clockify time-tracking CLI")]
pub struct Cli {
    /// Ignore cached data and fetch everything from the API (refreshes the cache)
    #[arg(long, global = true)]
    pub no_cache: bool,
    /// Use cached data regardless of its age; only data never fetched before is requested
    #[arg(long, global = true, conflicts_with = "no_cache")]
    pub cached: bool,
    /// Print diagnostic details, e.g. whether data came from the cache or the API
    #[arg(short, long, global = true)]
    pub verbose: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args)]
pub struct MonthArgs {
    /// Month name (e.g. January, Sep), 'cur'/'current' or 'last' for last month. Defaults to current month
    /// (last month for create-report and mirror-kimai).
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
    /// Generate a PDF report for a given month
    CreateReport {
        #[command(flatten)]
        period: MonthArgs,
        /// Output file path (default: "Report {month}-{year}.pdf")
        #[arg(long)]
        output: Option<String>,
    },
    /// Create default time entries for a given day
    CreateDefaultEntries {
        /// Day: today (default), yesterday, tomorrow, a weekday name, or D.M. (e.g. 24.12.).
        /// Weekday names and D.M. always resolve to the most recent past occurrence.
        #[arg(long, default_value = "today")]
        day: String,
        /// Start time in h:mm or hh:mm format (default: 9:00)
        #[arg(long, default_value = "9:00")]
        start: String,
    },
    /// Create a single time entry (or break) for a given day
    #[command(alias = "create-timeentry")] // hidden, for backwards compatibility
    CreateEntry {
        /// Day: today (default), yesterday, tomorrow, a weekday name, or D.M. (e.g. 24.12.).
        /// Weekday names and D.M. always resolve to the most recent past occurrence.
        #[arg(long, default_value = "today")]
        day: String,
        /// Length, e.g. 2h or 30m (default: 2h, 30m for breaks). Multiples of 30m, max 2h.
        #[arg(long)]
        time: Option<String>,
        /// Start time in h:mm or hh:mm format, or 'next' to append to the day's last entry
        #[arg(long, default_value = "next")]
        start: String,
        /// Insert at --start, moving conflicting entries and splitting containing entries
        #[arg(long)]
        insert: bool,
        /// Create a break (pause project) instead of a work entry
        #[arg(long = "break")]
        is_break: bool,
        /// Ignore creation restrictions (workday, duration, 6:00–21:00 window, overlaps, description)
        #[arg(long)]
        force: bool,
        /// Description of the entry (must be empty for breaks). Several words are joined
        /// with spaces, so quoting is optional.
        description: Vec<String>,
    },
    /// Show all time entries of a given day
    ShowEntries {
        /// Day: today (default), yesterday, tomorrow, a weekday name, or D.M. (e.g. 24.12.).
        /// Weekday names and D.M. always resolve to the most recent past occurrence.
        #[arg(long, default_value = "today")]
        day: String,
    },
    /// List recently booked tickets ("ABC-123 (short description) ...") with their last entry
    ListTickets {
        /// Number of days to look back (today is always included)
        #[arg(long, default_value_t = 14)]
        days: u32,
    },
    /// Print recent ticket prefixes ("ABC-123 (short description)") for shell completion
    #[command(hide = true)]
    CompleteTickets {
        /// Number of days to look back (today is always included)
        #[arg(long, default_value_t = 30)]
        days: u32,
    },
    /// Show a summary of hours worked for a given month
    Summary {
        #[command(flatten)]
        period: MonthArgs,
    },
    /// Show logged hours and an estimate (remaining workdays as 8h) per calendar week
    Weekly {
        /// Calendar week number (ISO, weeks start on Monday), 'current' (default) or 'last'. Future weeks are rejected
        week: Option<String>,
        /// Show all weeks that are (partially) in this month instead: month name, 'cur'/'current' or 'last'
        #[arg(long, conflicts_with = "week")]
        month: Option<String>,
        /// Year of the week number (default: current) or month (default: most recent past occurrence)
        #[arg(long)]
        year: Option<i32>,
    },
    /// Lint time entries for a given month
    Lint {
        #[command(flatten)]
        period: MonthArgs,
    },
    /// Mirror a month's work entries to Kimai (Clockify is authoritative)
    MirrorKimai {
        #[command(flatten)]
        period: MonthArgs,
        /// Only show the planned changes
        #[arg(long)]
        dry_run: bool,
    },
    /// Create the config directory and place default config files there
    CreateConfig,
    /// Report time budget planning and constraints
    TimeBudget {
        /// List all configured time budgets in descending chronological order
        #[arg(long)]
        list: bool,
        /// Budget to inspect: 'current' (default), 'prev'/'previous', or a numeric ID from --list
        #[arg(long)]
        id: Option<String>,
    },
}
