use super::{
    client::ClockifyClient,
    types::{NewTimeEntry, Project, TimeEntry, User, Workspace},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub async fn get_user(client: &ClockifyClient) -> Result<User> {
    let user = client.get("/user").await?.json::<User>().await?;
    Ok(user)
}

pub async fn get_workspaces(client: &ClockifyClient) -> Result<Vec<Workspace>> {
    let workspaces = client
        .get("/workspaces")
        .await?
        .json::<Vec<Workspace>>()
        .await?;
    Ok(workspaces)
}

pub async fn get_projects(
    client: &ClockifyClient,
    workspace_id: &str,
) -> Result<Vec<Project>> {
    let projects = client
        .get(&format!("/workspaces/{workspace_id}/projects"))
        .await?
        .json::<Vec<Project>>()
        .await?;
    Ok(projects)
}

/// Fetches all time entries for a user on a workspace, optionally filtered by project.
/// Handles pagination automatically.
pub async fn get_time_entries(
    client: &ClockifyClient,
    workspace_id: &str,
    user_id: &str,
    project_id: Option<&str>,
    start: Option<&str>,
    end: Option<&str>,
) -> Result<Vec<TimeEntry>> {
    let mut all_entries = Vec::new();
    let mut page = 1u32;
    const PAGE_SIZE: u32 = 50;

    loop {
        let mut query = format!(
            "/workspaces/{workspace_id}/user/{user_id}/time-entries?page={page}&page-size={PAGE_SIZE}"
        );
        if let Some(pid) = project_id {
            query.push_str(&format!("&project={pid}"));
        }
        if let Some(s) = start {
            query.push_str(&format!("&start={s}"));
        }
        if let Some(e) = end {
            query.push_str(&format!("&end={e}"));
        }

        let response = client.get(&query).await?;
        let is_last = response
            .headers()
            .get("X-Last-Page")
            .and_then(|v| v.to_str().ok())
            .map(|v| v == "true")
            .unwrap_or(false);

        let entries = response.json::<Vec<TimeEntry>>().await?;
        let done = entries.is_empty() || is_last;
        all_entries.extend(entries);

        if done {
            break;
        }
        page += 1;
    }

    Ok(all_entries)
}

pub async fn create_time_entry(
    client: &ClockifyClient,
    workspace_id: &str,
    entry: &NewTimeEntry,
) -> Result<TimeEntry> {
    let created = client
        .post(&format!("/workspaces/{workspace_id}/time-entries"), entry)
        .await?
        .json::<TimeEntry>()
        .await?;
    Ok(created)
}
