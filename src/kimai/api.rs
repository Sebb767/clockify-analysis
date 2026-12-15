use super::{
    client::KimaiClient,
    types::{CreatedTimesheet, NewTimesheet, Timesheet},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PAGE_SIZE: u32 = 500;

/// Fetches all timesheets of `project` that begin within `[begin, end]`.
/// `begin`/`end` are local times (`YYYY-MM-DDTHH:MM:SS`) in the Kimai user's timezone.
/// Without `user`, the token's own user is queried.
pub async fn get_timesheets(
    client: &KimaiClient,
    user: Option<u64>,
    project: u64,
    begin: &str,
    end: &str,
) -> Result<Vec<Timesheet>> {
    let mut all = Vec::new();
    let mut page = 1u32;
    loop {
        let mut query = format!(
            "/timesheets?project={project}&begin={begin}&end={end}&size={PAGE_SIZE}&page={page}"
        );
        if let Some(u) = user {
            query.push_str(&format!("&user={u}"));
        }
        let response = client.get(&query).await?;
        let total_pages = response
            .headers()
            .get("X-Total-Pages")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u32>().ok());
        let sheets = response.json::<Vec<Timesheet>>().await?;
        let done = match total_pages {
            Some(total) => page >= total,
            None => sheets.len() < PAGE_SIZE as usize,
        };
        all.extend(sheets);
        if done {
            break;
        }
        page += 1;
    }
    Ok(all)
}

pub async fn create_timesheet(
    client: &KimaiClient,
    sheet: &NewTimesheet,
) -> Result<CreatedTimesheet> {
    Ok(client.post("/timesheets", sheet).await?.json().await?)
}

pub async fn delete_timesheet(client: &KimaiClient, id: u64) -> Result<()> {
    client.delete(&format!("/timesheets/{id}")).await?;
    Ok(())
}
