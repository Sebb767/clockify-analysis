use std::time::Duration;

use serde::Serialize;

use crate::{cache, verbose::verbose};

use super::{
    client::ClockifyClient,
    entries,
    types::{Project, TimeEntry, UpdateTimeEntry, User, Workspace},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The user rarely changes (only `id` and `defaultWorkspace` are used).
const USER_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn user_ttl(client: &ClockifyClient) -> Duration {
    if client.force_cache() {
        Duration::MAX
    } else {
        USER_TTL
    }
}

pub async fn get_user(client: &ClockifyClient) -> Result<User> {
    let scope = client.cache_scope();
    if client.use_cache()
        && let Some(user) = cache::read(scope, cache::USER, "user", user_ttl(client))
            .and_then(|json| serde_json::from_str::<User>(&json).ok())
    {
        return Ok(user);
    }

    let user = client.get("/user").await?.json::<User>().await?;
    verbose!("User: fetched from API (1 request)");
    if let Ok(json) = serde_json::to_string(&user) {
        cache::write(scope, cache::USER, "user", &json);
    }
    Ok(user)
}

#[allow(dead_code)]
pub async fn get_workspaces(client: &ClockifyClient) -> Result<Vec<Workspace>> {
    let workspaces = client
        .get("/workspaces")
        .await?
        .json::<Vec<Workspace>>()
        .await?;
    Ok(workspaces)
}

pub async fn get_projects(client: &ClockifyClient, workspace_id: &str) -> Result<Vec<Project>> {
    let projects = client
        .get(&format!("/workspaces/{workspace_id}/projects"))
        .await?
        .json::<Vec<Project>>()
        .await?;
    Ok(projects)
}

/// Maximum entries per request. The API accepts up to 5000, but ~1000 already cover
/// years of entries and keep responses small.
pub(super) const PAGE_SIZE: u32 = 1000;

pub use super::entries::get_time_entries;

/// Fetches time entries of all projects (newest first) and returns them with the number
/// of API requests needed.
/// With `first_page_only`, at most `PAGE_SIZE` entries are returned.
pub(super) async fn fetch_time_entries(
    client: &ClockifyClient,
    workspace_id: &str,
    user_id: &str,
    start: Option<&str>,
    end: Option<&str>,
    first_page_only: bool,
) -> Result<(Vec<TimeEntry>, u32)> {
    let mut all_entries = Vec::new();
    let mut page = 1u32;

    loop {
        let mut query = format!(
            "/workspaces/{workspace_id}/user/{user_id}/time-entries?page={page}&page-size={PAGE_SIZE}"
        );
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
        // `X-Last-Page` is not always sent; a short page is the last one as well.
        let done = first_page_only || is_last || entries.len() < PAGE_SIZE as usize;
        all_entries.extend(entries);

        if done {
            break;
        }
        page += 1;
    }

    Ok((all_entries, page))
}

#[derive(Serialize)]
struct ReportBody<'a> {
    #[serde(rename = "dateRangeStart")]
    date_range_start: &'a str,
    #[serde(rename = "dateRangeEnd")]
    date_range_end: &'a str,
    #[serde(rename = "exportType")]
    export_type: &'a str,
    #[serde(rename = "summaryFilter")]
    summary_filter: SummaryFilter<'a>,
    users: IdFilter<'a>,
    projects: IdFilter<'a>,
    #[serde(rename = "amountShown")]
    amount_shown: &'a str,
}

#[derive(Serialize)]
struct SummaryFilter<'a> {
    groups: &'a [&'a str],
    #[serde(rename = "sortColumn")]
    sort_column: &'a str,
    #[serde(rename = "summaryChartType")]
    summary_chart_type: &'a str,
}

#[derive(Serialize)]
struct IdFilter<'a> {
    ids: &'a [&'a str],
    contains: &'a str,
    status: &'a str,
}

pub async fn create_report_pdf(
    client: &ClockifyClient,
    workspace_id: &str,
    user_id: &str,
    project_id: &str,
    start: &str,
    end: &str,
) -> Result<Vec<u8>> {
    let body = ReportBody {
        date_range_start: start,
        date_range_end: end,
        export_type: "PDF",
        summary_filter: SummaryFilter {
            groups: &["PROJECT", "TIMEENTRY"],
            sort_column: "GROUP",
            summary_chart_type: "BILLABILITY",
        },
        users: IdFilter {
            ids: &[user_id],
            contains: "CONTAINS",
            status: "ACTIVE_WITH_PENDING",
        },
        projects: IdFilter {
            ids: &[project_id],
            contains: "CONTAINS",
            status: "ACTIVE",
        },
        amount_shown: "HIDE_AMOUNT",
    };
    let bytes = client
        .post_reports(
            &format!("/workspaces/{workspace_id}/reports/summary"),
            &body,
        )
        .await?
        .bytes()
        .await?;
    Ok(bytes.to_vec())
}

pub async fn create_time_entry(
    client: &ClockifyClient,
    workspace_id: &str,
    user_id: &str,
    entry: &impl serde::Serialize,
) -> Result<TimeEntry> {
    let created = client
        .post(&format!("/workspaces/{workspace_id}/time-entries"), entry)
        .await?
        .json::<TimeEntry>()
        .await?;
    // The cached day of this entry is now incomplete.
    entries::invalidate(client, workspace_id, user_id, &created);
    Ok(created)
}

pub async fn update_time_entry(
    client: &ClockifyClient,
    workspace_id: &str,
    user_id: &str,
    previous: &TimeEntry,
    entry: &UpdateTimeEntry,
) -> Result<TimeEntry> {
    let updated = client
        .put(
            &format!("/workspaces/{workspace_id}/time-entries/{}", previous.id),
            entry,
        )
        .await?
        .json::<TimeEntry>()
        .await?;
    // Moving an entry can change its day, so invalidate both versions.
    entries::invalidate(client, workspace_id, user_id, previous);
    entries::invalidate(client, workspace_id, user_id, &updated);
    Ok(updated)
}
