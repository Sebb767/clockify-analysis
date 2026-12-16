//! Listing of recently booked tickets, parsed from entry descriptions of the form
//! `ABC-123 (short description) task description`.

use std::{collections::HashMap, io::IsTerminal};

use chrono::{Duration, NaiveDate, Utc};
use chrono_tz::Tz;

use crate::{
    clockify::{api, client::ClockifyClient},
    date,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Ticket ID and optional short description at the start of an entry description.
#[derive(Debug, PartialEq)]
struct Ticket<'a> {
    id: &'a str,
    short: Option<&'a str>,
}

/// Parses `ABC-123 (short) ...`: 3–4 ASCII letters, dash, 1–5 digits, followed by
/// whitespace or the end. The parenthesised short description is optional.
fn parse_ticket(desc: &str) -> Option<Ticket<'_>> {
    let desc = desc.trim_start();
    let letters = desc.bytes().take_while(u8::is_ascii_alphabetic).count();
    if !(3..=4).contains(&letters) || desc.as_bytes().get(letters) != Some(&b'-') {
        return None;
    }
    let digits = desc[letters + 1..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    if !(1..=5).contains(&digits) {
        return None;
    }
    let id_len = letters + 1 + digits;
    let rest = &desc[id_len..];
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let short = rest
        .trim_start()
        .strip_prefix('(')
        .and_then(|r| r.find(')').map(|end| r[..end].trim()))
        .filter(|s| !s.is_empty());
    Some(Ticket {
        id: &desc[..id_len],
        short,
    })
}

struct Row {
    id: String,
    short: Option<String>,
    last_start: i64,
    last_iso: String,
}

impl Row {
    /// `ID (short description)` as at the start of an entry description.
    fn prefix(&self) -> String {
        match &self.short {
            Some(short) => format!("{} ({short})", self.id),
            None => self.id.clone(),
        }
    }
}

/// Tickets booked within the last `days` days (plus today), most recent first.
async fn collect(client: &ClockifyClient, tz: Tz, today: NaiveDate, days: u32) -> Result<Vec<Row>> {
    let first = today - Duration::days(days as i64);
    let (start, end) = date::range_bounds(first, today + Duration::days(1), tz)?;
    let user = api::get_user(client).await?;
    let entries = api::get_time_entries(
        client,
        &user.default_workspace,
        &user.id,
        None,
        &start,
        &end,
    )
    .await?;

    let mut rows: HashMap<String, Row> = HashMap::new();
    for e in &entries {
        let Some(t) = e.description.as_deref().and_then(parse_ticket) else {
            continue;
        };
        let Some(secs) = date::parse_iso_to_secs(&e.time_interval.start) else {
            continue;
        };
        let id = t.id.to_ascii_uppercase();
        let row = rows.entry(id.clone()).or_insert_with(|| Row {
            id,
            short: None,
            last_start: i64::MIN,
            last_iso: String::new(),
        });
        if secs > row.last_start {
            row.last_start = secs;
            row.last_iso = e.time_interval.start.clone();
            if t.short.is_some() {
                row.short = t.short.map(str::to_string);
            }
        } else if row.short.is_none() {
            row.short = t.short.map(str::to_string);
        }
    }

    let mut rows: Vec<Row> = rows.into_values().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.last_start));
    Ok(rows)
}

/// Lists tickets booked within the last `days` days (plus today) with the days since
/// their last entry, most recent first.
pub async fn list(client: &ClockifyClient, tz: Tz, days: u32) -> Result<()> {
    let today = Utc::now().with_timezone(&tz).date_naive();
    let rows = collect(client, tz, today, days).await?;
    if rows.is_empty() {
        println!("No tickets since {}", today - Duration::days(days as i64));
        return Ok(());
    }
    let italic = std::io::stdout().is_terminal();
    for r in &rows {
        let ago = date::local_date(&r.last_iso, tz)
            .map(|d| days_ago((today - d).num_days()))
            .unwrap_or_default();
        let ago = if italic {
            format!("\x1b[3m{ago}\x1b[0m")
        } else {
            ago
        };
        println!("{} {ago}", r.prefix());
    }
    Ok(())
}

/// Prints the description prefixes of recent tickets, one per line, for shell completion.
pub async fn complete(client: &ClockifyClient, tz: Tz, days: u32) -> Result<()> {
    let today = Utc::now().with_timezone(&tz).date_naive();
    for r in collect(client, tz, today, days).await? {
        println!("{}", r.prefix());
    }
    Ok(())
}

/// `today`, `yesterday` or `N days ago`.
fn days_ago(days: i64) -> String {
    match days {
        ..=0 => "today".into(),
        1 => "yesterday".into(),
        n => format!("{n} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t<'a>(id: &'a str, short: Option<&'a str>) -> Option<Ticket<'a>> {
        Some(Ticket { id, short })
    }

    #[test]
    fn parses_full_format() {
        assert_eq!(
            parse_ticket("ABC-123 (Login bug) fix redirect"),
            t("ABC-123", Some("Login bug"))
        );
        assert_eq!(parse_ticket("ABCD-12345 (x)"), t("ABCD-12345", Some("x")));
    }

    #[test]
    fn short_description_optional() {
        assert_eq!(parse_ticket("ABC-1 review"), t("ABC-1", None));
        assert_eq!(parse_ticket("ABC-1"), t("ABC-1", None));
        assert_eq!(parse_ticket("ABC-1 () x"), t("ABC-1", None));
        assert_eq!(parse_ticket("ABC-1 (unclosed"), t("ABC-1", None));
    }

    #[test]
    fn rejects_non_tickets() {
        for s in [
            "",
            "Meeting",
            "AB-1 x",
            "ABCDE-1 x",
            "ABC- x",
            "ABC-123456 x",
            "ABC-12x",
            "ABC1-2",
            "ÄBC-1",
        ] {
            assert_eq!(parse_ticket(s), None, "{s}");
        }
    }

    #[test]
    fn formats_days_ago() {
        assert_eq!(days_ago(0), "today");
        assert_eq!(days_ago(1), "yesterday");
        assert_eq!(days_ago(5), "5 days ago");
    }
}
