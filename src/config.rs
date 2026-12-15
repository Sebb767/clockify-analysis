use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use serde::Deserialize;

#[derive(Default, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub general: General,
    #[serde(rename = "default-tasks")]
    pub default_tasks: Option<DefaultTasks>,
    #[serde(rename = "time-off", default)]
    pub time_off: BTreeMap<String, Vec<String>>,
    #[serde(rename = "time-budget", default)]
    pub time_budget: Vec<TimeBudget>,
    pub kimai: Option<Kimai>,
}

#[derive(Deserialize)]
pub struct Kimai {
    /// Instance URL, e.g. "https://kimai.example.com"
    pub url: String,
    pub project_id: u64,
    pub activity_id: u64,
    /// Kimai user to mirror to; defaults to the API token's own user.
    pub user_id: Option<u64>,
}

impl Config {
    /// Returns all time-off dates across all configured years as a flat set.
    pub fn time_off_dates(&self) -> Result<HashSet<NaiveDate>, String> {
        let mut all = HashSet::new();
        for (year_str, days) in &self.time_off {
            let year: i32 = year_str
                .parse()
                .map_err(|_| format!("Invalid year in [time-off]: '{year_str}'"))?;
            all.extend(resolve_time_off(days, year)?);
        }
        Ok(all)
    }
}

#[derive(Deserialize)]
pub struct General {
    #[serde(default = "default_timezone")]
    pub timezone: String,
    pub work_project_id: Option<String>,
    pub pause_project_id: Option<String>,
    #[serde(default = "default_minimum_work_hour_warning_threshold")]
    pub minimum_work_hour_warning_threshold: u32,
    pub public_holiday_file: Option<String>,
}

impl Default for General {
    fn default() -> Self {
        Self {
            timezone: default_timezone(),
            work_project_id: None,
            pause_project_id: None,
            minimum_work_hour_warning_threshold: default_minimum_work_hour_warning_threshold(),
            public_holiday_file: None,
        }
    }
}

fn default_timezone() -> String {
    "Europe/Berlin".to_string()
}

fn default_minimum_work_hour_warning_threshold() -> u32 {
    7
}

#[derive(Deserialize)]
pub struct TimeBudget {
    /// Start month in "M-YYYY" format, e.g. "1-2025"
    pub start: String,
    /// End month in "M-YYYY" format, e.g. "3-2025"
    pub end: String,
    pub hours: u32,
}

#[derive(Deserialize)]
pub struct DefaultTasks {
    pub entries: Vec<DefaultEntry>,
}

#[derive(Deserialize)]
pub struct DefaultEntry {
    pub description: String,
    pub minutes: u32,
}

fn resolve_time_off(days: &[String], year: i32) -> Result<HashSet<NaiveDate>, String> {
    let mut dates = HashSet::new();
    for entry in days {
        let entry = entry.trim();
        if let Some((start_str, end_str)) = entry.split_once(" - ") {
            let start = parse_day_month(start_str, year)?;
            let end = parse_day_month(end_str, year)?;
            if start > end {
                return Err(format!("Time-off range end is before start: '{entry}'"));
            }
            let mut d = start;
            while d <= end {
                dates.insert(d);
                d += chrono::Duration::days(1);
            }
        } else {
            dates.insert(parse_day_month(entry, year)?);
        }
    }
    Ok(dates)
}

fn parse_day_month(s: &str, year: i32) -> Result<NaiveDate, String> {
    let s = s.trim().trim_end_matches('.');
    let mut parts = s.split('.');
    let day: u32 = parts
        .next()
        .unwrap_or("")
        .trim()
        .parse()
        .map_err(|_| format!("Invalid day in time-off date: '{s}'"))?;
    let month: u32 = parts
        .next()
        .unwrap_or("")
        .trim()
        .parse()
        .map_err(|_| format!("Invalid month in time-off date: '{s}'"))?;
    NaiveDate::from_ymd_opt(year, month, day)
        .ok_or_else(|| format!("Invalid time-off date: {day}.{month}.{year}"))
}

const EMBEDDED_HOLIDAYS: &str = include_str!("../nuremberg-public-holidays.txt");

/// Load public holidays from the configured file path, or fall back to the embedded list.
pub fn load_public_holidays(path: Option<&str>) -> Result<HashSet<NaiveDate>, String> {
    let owned;
    let text = if let Some(p) = path {
        owned = std::fs::read_to_string(p)
            .map_err(|e| format!("Failed to read public holiday file '{p}': {e}"))?;
        owned.as_str()
    } else {
        EMBEDDED_HOLIDAYS
    };
    parse_holiday_lines(text)
}

fn parse_holiday_lines(text: &str) -> Result<HashSet<NaiveDate>, String> {
    let mut dates = HashSet::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let date_str = line.split_whitespace().next().unwrap_or("");
        let date = NaiveDate::parse_from_str(date_str, "%Y-%m-%d")
            .map_err(|_| format!("Invalid date in holiday file: '{date_str}'"))?;
        dates.insert(date);
    }
    Ok(dates)
}

pub fn load() -> Result<Config, Box<dyn std::error::Error>> {
    let local = std::path::Path::new("config.toml");
    let global = std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".config/clockify-analysis/config.toml"));

    let local_exists = local.exists();
    let global_exists = global.as_deref().is_some_and(|p| p.exists());

    if local_exists {
        if global_exists {
            eprintln!("Warning: local config.toml found — global config will be ignored.");
        }
        return Ok(toml::from_str(&std::fs::read_to_string(local)?)?);
    }

    if let Some(ref path) = global
        && global_exists
    {
        return Ok(toml::from_str(&std::fs::read_to_string(path)?)?);
    }

    eprintln!(
        "Warning: no config.toml found. You can create one with the 'create-config' command."
    );
    Ok(Config::default())
}
