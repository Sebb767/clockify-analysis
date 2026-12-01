use serde::{Deserialize, Serialize};

/// A timesheet as returned by the collection endpoint (`GET /api/timesheets`).
#[derive(Debug, Deserialize)]
pub struct Timesheet {
    pub id: u64,
    /// e.g. `2026-11-03T09:00:00+0100`
    pub begin: String,
    pub end: Option<String>,
    pub description: Option<String>,
    pub activity: Option<u64>,
    #[serde(default)]
    pub exported: bool,
}

/// The subset of `POST /api/timesheets`' response that is used.
#[derive(Debug, Deserialize)]
pub struct CreatedTimesheet {
    pub id: u64,
    pub begin: String,
    pub end: Option<String>,
}

/// Body of `POST /api/timesheets`. `begin`/`end` are local wall-clock times in the
/// Kimai user's timezone (`YYYY-MM-DDTHH:MM:SS`, no offset).
#[derive(Debug, Serialize)]
pub struct NewTimesheet {
    pub begin: String,
    pub end: String,
    pub project: u64,
    pub activity: u64,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<u64>,
}
