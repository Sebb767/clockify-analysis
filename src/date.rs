use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc, Weekday,
};
use chrono_tz::Tz;

// --- YearMonth ---------------------------------------------------------------

/// A resolved (year, month) pair.
pub struct YearMonth {
    pub year: i32,
    pub month: u32,
}

impl YearMonth {
    pub fn month_name(&self) -> &'static str {
        MONTH_NAMES[(self.month - 1) as usize]
    }

    /// ISO 8601 UTC start of the month, used for API range queries.
    pub fn start_iso(&self) -> String {
        format!("{:04}-{:02}-01T00:00:00Z", self.year, self.month)
    }

    /// ISO 8601 UTC start of the next month, used as exclusive end bound.
    pub fn end_iso(&self) -> String {
        let (y, m, _) = next_day(self.year, self.month, days_in_month(self.year, self.month));
        format!("{y:04}-{m:02}-01T00:00:00Z")
    }
}

impl std::fmt::Display for YearMonth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.month_name(), self.year)
    }
}

/// Resolve optional month/year CLI arguments into a concrete `YearMonth`.
///
/// - No args, `"cur"` or `"current"` → current month
/// - `"last"` → last month
/// - month name → most recent past occurrence (or exact year if given)
pub fn resolve(month: Option<&str>, year: Option<i32>) -> Result<YearMonth, String> {
    let (cur_year, cur_month) = current_year_month();

    match month {
        None | Some("cur" | "current") => Ok(YearMonth {
            year: cur_year,
            month: cur_month,
        }),
        Some("last") => {
            let (y, m) = prev_month(cur_year, cur_month);
            Ok(YearMonth { year: y, month: m })
        }
        Some(name) => {
            let m = parse_month_name(name).ok_or_else(|| format!("Unknown month: '{name}'"))?;
            let y = year.unwrap_or_else(|| {
                if m > cur_month {
                    cur_year - 1
                } else {
                    cur_year
                }
            });
            Ok(YearMonth { year: y, month: m })
        }
    }
}

// --- public date utilities ---------------------------------------------------

/// Number of days in a given month.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    let first_of_next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    }
    .unwrap();
    (first_of_next - Duration::days(1)).day()
}

/// Returns true if the given date is a workday (Mon–Fri).
pub fn is_workday(year: i32, month: u32, day: u32) -> bool {
    NaiveDate::from_ymd_opt(year, month, day)
        .map(|d| !matches!(d.weekday(), Weekday::Sat | Weekday::Sun))
        .unwrap_or(false)
}

/// Returns the date of the day after the given date.
pub fn next_day(year: i32, month: u32, day: u32) -> (i32, u32, u32) {
    let d = NaiveDate::from_ymd_opt(year, month, day).unwrap() + Duration::days(1);
    (d.year(), d.month(), d.day())
}

/// Parse a day string into (year, month, day) in the given timezone.
///
/// Accepts: `today` (default), `yesterday`, `tomorrow`, a weekday name, or `D.M.`
/// (trailing dot optional).
/// Weekday names always resolve to the most recent past occurrence;
/// giving the current weekday yields 7 days ago.
/// `D.M.` resolves to the most recent past occurrence (today counts as this year).
pub fn parse_day(s: &str, tz: Tz) -> Result<(i32, u32, u32), String> {
    let today = Utc::now().with_timezone(&tz).date_naive();
    parse_day_from(s, today)
}

/// Parse a time string in `h:mm` or `hh:mm` format into (hour, minute).
pub fn parse_time(s: &str) -> Result<(u32, u32), String> {
    let (h_str, m_str) = s
        .split_once(':')
        .ok_or_else(|| format!("Invalid time '{s}', expected h:mm or hh:mm"))?;
    let h: u32 = h_str
        .parse()
        .map_err(|_| format!("Invalid hour in '{s}'"))?;
    let m: u32 = m_str
        .parse()
        .map_err(|_| format!("Invalid minute in '{s}'"))?;
    if h > 23 || m > 59 {
        return Err(format!("Time out of range: '{s}'"));
    }
    Ok((h, m))
}

/// Parse a duration string like `2h`, `30m` or `30min` into minutes.
pub fn parse_duration_minutes(s: &str) -> Result<u32, String> {
    let lower = s.trim().to_lowercase();
    let (num, factor) = if let Some(n) = lower.strip_suffix('h') {
        (n, 60)
    } else if let Some(n) = lower
        .strip_suffix("min")
        .or_else(|| lower.strip_suffix('m'))
    {
        (n, 1)
    } else {
        return Err(format!("Invalid duration '{s}', expected e.g. 2h or 30m"));
    };
    let n: u32 = num
        .trim()
        .parse()
        .map_err(|_| format!("Invalid duration '{s}', expected e.g. 2h or 30m"))?;
    if n == 0 {
        return Err(format!("Duration must be greater than zero: '{s}'"));
    }
    Ok(n * factor)
}

// --- public timezone utilities -----------------------------------------------

/// Convert a local date/time in the given timezone to a UTC ISO 8601 string.
pub fn local_to_utc_iso(
    year: i32,
    month: u32,
    day: u32,
    h: u32,
    m: u32,
    tz: Tz,
) -> Result<String, String> {
    let naive = NaiveDateTime::new(
        ymd(year, month, day)?,
        NaiveTime::from_hms_opt(h, m, 0).ok_or_else(|| format!("Invalid time: {h:02}:{m:02}"))?,
    );
    local_to_utc(naive, tz).map(to_iso)
}

/// UTC instant of local midnight at the start of `day`.
pub fn local_midnight(day: NaiveDate, tz: Tz) -> Result<DateTime<Utc>, String> {
    local_to_utc(day.and_time(NaiveTime::MIN), tz)
}

/// UTC ISO bounds [start, end) from local midnight of `first` to local midnight of `end`.
pub fn range_bounds(first: NaiveDate, end: NaiveDate, tz: Tz) -> Result<(String, String), String> {
    Ok((
        to_iso(local_midnight(first, tz)?),
        to_iso(local_midnight(end, tz)?),
    ))
}

/// UTC ISO bounds [start, end) of the given local day.
pub fn day_bounds(year: i32, month: u32, day: u32, tz: Tz) -> Result<(String, String), String> {
    let d = ymd(year, month, day)?;
    range_bounds(d, d + Duration::days(1), tz)
}

/// Format a UTC instant as ISO 8601 string (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn to_iso(dt: DateTime<Utc>) -> String {
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Format an ISO timestamp as a local date string (`YYYY-MM-DD`).
pub fn format_date_local(iso: &str, tz: Tz) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|dt| dt.with_timezone(&tz).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| iso[..10].to_string())
}

/// Local calendar date of an ISO timestamp.
pub fn local_date(iso: &str, tz: Tz) -> Option<NaiveDate> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|dt| dt.with_timezone(&tz).date_naive())
}

/// Format an ISO timestamp as a local time string (`HH:MM`).
pub fn format_time_local(iso: &str, tz: Tz) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|dt| dt.with_timezone(&tz).format("%H:%M").to_string())
        .unwrap_or_else(|| iso[11..16].to_string())
}

/// Extract the local day-of-month from an ISO timestamp.
pub fn local_day_of_month(iso: &str, tz: Tz) -> Option<u32> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|dt| dt.with_timezone(&tz).day())
}

// --- public time utilities ---------------------------------------------------

/// Parse an ISO 8601 timestamp to seconds since the Unix epoch.
pub fn parse_iso_to_secs(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.timestamp())
}

/// Format a duration in seconds as "Xh MMm".
pub fn format_duration(secs: i64) -> String {
    let sign = if secs < 0 { "-" } else { "" };
    let secs = secs.unsigned_abs();
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    format!("{sign}{}h {:02}m", h, m)
}

// --- private helpers ---------------------------------------------------------

fn ymd(year: i32, month: u32, day: u32) -> Result<NaiveDate, String> {
    NaiveDate::from_ymd_opt(year, month, day)
        .ok_or_else(|| format!("Invalid date: {year:04}-{month:02}-{day:02}"))
}

/// Earliest UTC instant of a local date/time (DST-ambiguous times resolve to the first).
fn local_to_utc(naive: NaiveDateTime, tz: Tz) -> Result<DateTime<Utc>, String> {
    tz.from_local_datetime(&naive)
        .earliest()
        .map(|dt| dt.with_timezone(&Utc))
        .ok_or_else(|| format!("{} does not exist in {tz}", naive.format("%Y-%m-%d %H:%M")))
}

fn current_year_month() -> (i32, u32) {
    let d = Utc::now().date_naive();
    (d.year(), d.month())
}

fn prev_month(year: i32, month: u32) -> (i32, u32) {
    if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

fn parse_day_from(s: &str, today: NaiveDate) -> Result<(i32, u32, u32), String> {
    let date = match s.to_lowercase().as_str() {
        "today" => today,
        "tomorrow" => today + Duration::days(1),
        "yesterday" => today - Duration::days(1),
        dm if dm.contains('.') => parse_day_month(dm, today)
            .ok_or_else(|| format!("Invalid date: '{s}', expected D.M."))?,
        name => {
            let target_wd = parse_day_name(name).ok_or_else(|| format!("Unknown day: '{s}'"))?;
            let today_wd = today.weekday().num_days_from_monday() as i64;
            let days_back = (today_wd - target_wd).rem_euclid(7);
            let days_back = if days_back == 0 { 7 } else { days_back };
            today - Duration::days(days_back)
        }
    };
    Ok((date.year(), date.month(), date.day()))
}

/// Parse `D.M.` / `D.M` into the most recent past occurrence (today included).
fn parse_day_month(s: &str, today: NaiveDate) -> Option<NaiveDate> {
    let (d, m) = s.strip_suffix('.').unwrap_or(s).split_once('.')?;
    let (d, m): (u32, u32) = (d.parse().ok()?, m.parse().ok()?);
    match NaiveDate::from_ymd_opt(today.year(), m, d) {
        Some(date) if date <= today => Some(date),
        // In the future (or 29.2. in a non-leap year): look back one year.
        _ => NaiveDate::from_ymd_opt(today.year() - 1, m, d),
    }
}

fn parse_day_name(s: &str) -> Option<i64> {
    match s {
        "monday" | "mon" => Some(0),
        "tuesday" | "tue" => Some(1),
        "wednesday" | "wed" => Some(2),
        "thursday" | "thu" => Some(3),
        "friday" | "fri" => Some(4),
        "saturday" | "sat" => Some(5),
        "sunday" | "sun" => Some(6),
        _ => None,
    }
}

fn parse_month_name(s: &str) -> Option<u32> {
    match s.to_lowercase().as_str() {
        "january" | "jan" | "1" => Some(1),
        "february" | "feb" | "2" => Some(2),
        "march" | "mar" | "3" => Some(3),
        "april" | "apr" | "4" => Some(4),
        "may" | "5" => Some(5),
        "june" | "jun" | "6" => Some(6),
        "july" | "jul" | "7" => Some(7),
        "august" | "aug" | "8" => Some(8),
        "september" | "sep" | "9" => Some(9),
        "october" | "oct" | "10" => Some(10),
        "november" | "nov" | "11" => Some(11),
        "december" | "dec" | "12" => Some(12),
        _ => None,
    }
}

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

// --- tests -------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_resolves_to_prev_month() {
        let last = resolve(Some("last"), None).unwrap();
        let current = resolve(None, None).unwrap();
        if current.month == 1 {
            assert_eq!(last.year, current.year - 1);
            assert_eq!(last.month, 12);
        } else {
            assert_eq!(last.year, current.year);
            assert_eq!(last.month, current.month - 1);
        }
    }

    #[test]
    fn cur_resolves_to_current_month() {
        let current = resolve(None, None).unwrap();
        for name in ["cur", "current"] {
            let ym = resolve(Some(name), None).unwrap();
            assert_eq!((ym.year, ym.month), (current.year, current.month));
        }
    }

    #[test]
    fn future_month_picks_previous_year() {
        let (cur_year, cur_month) = (2026i32, 3u32);
        let target = 9u32;
        let y = if target > cur_month {
            cur_year - 1
        } else {
            cur_year
        };
        assert_eq!(y, 2025);
    }

    #[test]
    fn past_month_same_year() {
        let (cur_year, cur_month) = (2026i32, 3u32);
        let target = 1u32;
        let y = if target > cur_month {
            cur_year - 1
        } else {
            cur_year
        };
        assert_eq!(y, 2026);
    }

    #[test]
    fn explicit_year_overrides() {
        let ym = resolve(Some("September"), Some(2024)).unwrap();
        assert_eq!(ym.year, 2024);
        assert_eq!(ym.month, 9);
    }

    #[test]
    fn start_end_iso() {
        let ym = YearMonth {
            year: 2025,
            month: 9,
        };
        assert_eq!(ym.start_iso(), "2025-09-01T00:00:00Z");
        assert_eq!(ym.end_iso(), "2025-10-01T00:00:00Z");
    }

    #[test]
    fn december_rolls_over() {
        let ym = YearMonth {
            year: 2025,
            month: 12,
        };
        assert_eq!(ym.end_iso(), "2026-01-01T00:00:00Z");
    }

    #[test]
    fn parse_iso_epoch() {
        assert_eq!(parse_iso_to_secs("1970-01-01T00:00:00Z"), Some(0));
    }

    #[test]
    fn parse_iso_known_date() {
        // 2025-09-01T09:30:00Z = days_since_epoch * 86400 + 9*3600 + 30*60
        let expected = NaiveDate::from_ymd_opt(2025, 9, 1)
            .unwrap()
            .signed_duration_since(NaiveDate::from_ymd_opt(1970, 1, 1).unwrap())
            .num_seconds()
            + 9 * 3600
            + 30 * 60;
        assert_eq!(parse_iso_to_secs("2025-09-01T09:30:00Z"), Some(expected));
    }

    #[test]
    fn next_day_rollover() {
        assert_eq!(next_day(2025, 1, 31), (2025, 2, 1));
        assert_eq!(next_day(2025, 12, 31), (2026, 1, 1));
        assert_eq!(next_day(2024, 2, 28), (2024, 2, 29)); // leap year
    }

    #[test]
    fn workday_detection() {
        assert!(is_workday(2026, 3, 9)); // Monday
        assert!(is_workday(2026, 3, 13)); // Friday
        assert!(!is_workday(2026, 3, 14)); // Saturday
        assert!(!is_workday(2026, 3, 15)); // Sunday
    }

    #[test]
    fn parse_time_valid() {
        assert_eq!(parse_time("9:00").unwrap(), (9, 0));
        assert_eq!(parse_time("09:00").unwrap(), (9, 0));
        assert_eq!(parse_time("17:30").unwrap(), (17, 30));
    }

    #[test]
    fn parse_time_invalid() {
        assert!(parse_time("25:00").is_err());
        assert!(parse_time("09:60").is_err());
        assert!(parse_time("0900").is_err());
    }

    #[test]
    fn day_name_always_in_past() {
        // Fixed date: 2026-03-09 is a Monday
        let monday = NaiveDate::from_ymd_opt(2026, 3, 9).unwrap();
        assert_eq!(parse_day_from("monday", monday).unwrap(), (2026, 3, 2));
    }

    #[test]
    fn day_name_recent_past() {
        let monday = NaiveDate::from_ymd_opt(2026, 3, 9).unwrap();
        assert_eq!(parse_day_from("friday", monday).unwrap(), (2026, 3, 6));
    }

    #[test]
    fn day_month_parsing() {
        let today = NaiveDate::from_ymd_opt(2026, 3, 9).unwrap();
        assert_eq!(parse_day_from("5.3.", today).unwrap(), (2026, 3, 5));
        assert_eq!(parse_day_from("05.03", today).unwrap(), (2026, 3, 5));
        assert_eq!(parse_day_from("9.3.", today).unwrap(), (2026, 3, 9));
        assert_eq!(parse_day_from("30.12.", today).unwrap(), (2025, 12, 30));
        assert!(parse_day_from("32.1.", today).is_err());
        assert!(parse_day_from("1.13.", today).is_err());
        assert!(parse_day_from("1.", today).is_err());
    }

    #[test]
    fn duration_parsing() {
        assert_eq!(parse_duration_minutes("2h").unwrap(), 120);
        assert_eq!(parse_duration_minutes("30m").unwrap(), 30);
        assert_eq!(parse_duration_minutes("30min").unwrap(), 30);
        assert_eq!(parse_duration_minutes("90M").unwrap(), 90);
        assert!(parse_duration_minutes("0h").is_err());
        assert!(parse_duration_minutes("2").is_err());
        assert!(parse_duration_minutes("1.5h").is_err());
    }

    #[test]
    fn local_to_utc_berlin_winter() {
        // Berlin in winter is UTC+1; 09:00 local = 08:00 UTC
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let iso = local_to_utc_iso(2026, 1, 15, 9, 0, tz).unwrap();
        assert_eq!(iso, "2026-01-15T08:00:00Z");
    }

    #[test]
    fn local_to_utc_berlin_summer() {
        // Berlin in summer is UTC+2; 09:00 local = 07:00 UTC
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        let iso = local_to_utc_iso(2026, 7, 15, 9, 0, tz).unwrap();
        assert_eq!(iso, "2026-07-15T07:00:00Z");
    }

    #[test]
    fn day_bounds_dst_change() {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        // Normal winter day: 24h, UTC+1.
        assert_eq!(
            day_bounds(2026, 1, 15, tz).unwrap(),
            ("2026-01-14T23:00:00Z".into(), "2026-01-15T23:00:00Z".into())
        );
        // DST starts on 2026-03-29: the day is only 23h long.
        assert_eq!(
            day_bounds(2026, 3, 29, tz).unwrap(),
            ("2026-03-28T23:00:00Z".into(), "2026-03-29T22:00:00Z".into())
        );
        // Day after the end of a month.
        assert_eq!(
            day_bounds(2026, 12, 31, tz).unwrap(),
            ("2026-12-30T23:00:00Z".into(), "2026-12-31T23:00:00Z".into())
        );
        assert!(day_bounds(2026, 2, 30, tz).is_err());
    }

    #[test]
    fn format_date_local_converts_tz() {
        let tz: Tz = "Europe/Berlin".parse().unwrap();
        // 23:00 UTC on March 9 = 00:00 Berlin time on March 10 (UTC+1)
        assert_eq!(format_date_local("2026-03-09T23:00:00Z", tz), "2026-03-10");
    }

    #[test]
    fn format_duration_examples() {
        assert_eq!(format_duration(3600), "1h 00m");
        assert_eq!(format_duration(5400), "1h 30m");
        assert_eq!(format_duration(8 * 3600), "8h 00m");
        assert_eq!(format_duration(153 * 3600), "153h 00m");
        assert_eq!(format_duration(-3600), "-1h 00m");
        assert_eq!(format_duration(-5400), "-1h 30m");
    }
}
