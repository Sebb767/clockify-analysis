#![allow(dead_code)]
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
pub struct User {
    pub id: String,
    pub name: String,
    pub email: String,
    #[serde(rename = "defaultWorkspace")]
    pub default_workspace: String,
}

#[derive(Debug, Deserialize)]
pub struct Workspace {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TimeInterval {
    pub start: String,
    pub end: Option<String>,
    pub duration: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TimeEntry {
    pub id: String,
    pub description: Option<String>,
    #[serde(rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(rename = "timeInterval")]
    pub time_interval: TimeInterval,
    /// Required on purpose: cached entries written before this field existed fail to
    /// deserialize and are therefore refetched.
    pub billable: bool,
    #[serde(rename = "type", default)]
    pub entry_type: Option<String>,
}

/// Used to create a new time entry.
#[derive(Debug, Serialize)]
pub struct NewTimeEntry {
    pub start: String,
    pub end: String,
    #[serde(rename = "projectId")]
    pub project_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub billable: bool,
}

/// Used to update or insert an existing time entry.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateTimeEntry {
    pub start: String,
    pub end: String,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub billable: bool,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub entry_type: Option<String>,
}
