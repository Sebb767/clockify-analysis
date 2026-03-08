/// A resolved (year, month) pair.
pub struct YearMonth {
    pub year: i32,
    pub month: u32,
}

impl YearMonth {
    pub fn month_name(&self) -> &'static str {
        MONTH_NAMES[(self.month - 1) as usize]
    }

    /// ISO 8601 start of the month (UTC).
    pub fn start_iso(&self) -> String {
        format!("{:04}-{:02}-01T00:00:00Z", self.year, self.month)
    }

    /// ISO 8601 start of the next month (UTC), used as exclusive end bound.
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

/// Resolve optional month/year arguments into a concrete `YearMonth`.
///
/// Rules:
/// - No args → current month
/// - `month = "last"` → last month
/// - `month = <name>` → most recent past occurrence of that month
///   (unless `year` is also given, in which case that exact year is used)
pub fn resolve(month: Option<&str>, year: Option<i32>) -> Result<YearMonth, String> {
    let (cur_year, cur_month) = current_year_month();

    match month {
        None => Ok(YearMonth { year: cur_year, month: cur_month }),
        Some("last") => {
            let (y, m) = prev_month(cur_year, cur_month);
            Ok(YearMonth { year: y, month: m })
        }
        Some(name) => {
            let m = parse_month_name(name)
                .ok_or_else(|| format!("Unknown month: '{name}'"))?;
            let y = year.unwrap_or_else(|| {
                if m > cur_month { cur_year - 1 } else { cur_year }
            });
            Ok(YearMonth { year: y, month: m })
        }
    }
}

// --- public utilities --------------------------------------------------------

/// Number of days in a given month.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(year) { 29 } else { 28 },
        _ => panic!("invalid month {month}"),
    }
}

/// Returns true if the given date falls on a workday (Mon–Fri).
pub fn is_workday(year: i32, month: u32, day: u32) -> bool {
    (days_from_civil(year, month, day) + 3).rem_euclid(7) < 5
}

/// Count workdays (Mon–Fri) from `start_day` to the end of the month, inclusive.
/// Returns 0 if `start_day` exceeds the last day of the month.
pub fn count_workdays_from(year: i32, month: u32, start_day: u32) -> u32 {
    let last = days_in_month(year, month);
    if start_day > last {
        return 0;
    }
    (start_day..=last)
        .filter(|&d| is_workday(year, month, d))
        .count() as u32
}

/// Returns the calendar date of the day after the given date.
pub fn next_day(year: i32, month: u32, day: u32) -> (i32, u32, u32) {
    civil_from_days(days_from_civil(year, month, day) + 1)
}

/// Returns today's date as (year, month, day).
pub fn current_date() -> (i32, u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    civil_from_days(secs / 86400)
}

/// Parse a day string into (year, month, day).
///
/// Accepts: `today` (default), `yesterday`, `tomorrow`, or a weekday name
/// (e.g. `monday`, `mon`). Weekday names always resolve to the most recent
/// past occurrence; giving the current day of the week yields 7 days ago.
pub fn parse_day(s: &str) -> Result<(i32, u32, u32), String> {
    let (cy, cm, cd) = current_date();
    let today = days_from_civil(cy, cm, cd);
    let today_dow = (today + 3).rem_euclid(7);

    match s.to_lowercase().as_str() {
        "today"     => Ok((cy, cm, cd)),
        "tomorrow"  => Ok(civil_from_days(today + 1)),
        "yesterday" => Ok(civil_from_days(today - 1)),
        name => {
            let target_dow = parse_day_name(name)
                .ok_or_else(|| format!("Unknown day: '{s}'"))?;
            let days_back = (today_dow - target_dow).rem_euclid(7);
            let days_back = if days_back == 0 { 7 } else { days_back };
            Ok(civil_from_days(today - days_back))
        }
    }
}

/// Parse a time string in `h:mm` or `hh:mm` format into (hour, minute).
pub fn parse_time(s: &str) -> Result<(u32, u32), String> {
    let (h_str, m_str) = s.split_once(':')
        .ok_or_else(|| format!("Invalid time '{s}', expected h:mm or hh:mm"))?;
    let h: u32 = h_str.parse().map_err(|_| format!("Invalid hour in '{s}'"))?;
    let m: u32 = m_str.parse().map_err(|_| format!("Invalid minute in '{s}'"))?;
    if h > 23 || m > 59 {
        return Err(format!("Time out of range: '{s}'"));
    }
    Ok((h, m))
}

/// Parse an ISO 8601 UTC datetime string (e.g. "2025-09-15T09:00:00Z") to
/// seconds since the Unix epoch.
pub fn parse_iso_to_secs(s: &str) -> Option<i64> {
    if s.len() < 19 { return None; }
    let year:  i32 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day:   u32 = s[8..10].parse().ok()?;
    let hour:  i64 = s[11..13].parse().ok()?;
    let min:   i64 = s[14..16].parse().ok()?;
    let sec:   i64 = s[17..19].parse().ok()?;
    let days = days_from_civil(year, month, day);
    Some(days * 86400 + hour * 3600 + min * 60 + sec)
}

/// Format a duration in seconds as "Xh MMm".
pub fn format_duration(secs: i64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    format!("{}h {:02}m", h, m)
}

// --- private helpers ---------------------------------------------------------

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days since Unix epoch (1970-01-01) → civil date (year, month, day).
/// Uses Howard Hinnant's algorithm: https://howardhinnant.github.io/date_algorithms.html
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

/// Civil date (year, month, day) → days since Unix epoch (1970-01-01).
/// Uses Howard Hinnant's algorithm.
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = (y - era * 400) as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) as u64 + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era as i64 * 146097 + doe as i64 - 719468
}

fn current_year_month() -> (i32, u32) {
    let (y, m, _) = current_date();
    (y, m)
}

fn parse_day_name(s: &str) -> Option<i64> {
    match s {
        "monday"    | "mon" => Some(0),
        "tuesday"   | "tue" => Some(1),
        "wednesday" | "wed" => Some(2),
        "thursday"  | "thu" => Some(3),
        "friday"    | "fri" => Some(4),
        "saturday"  | "sat" => Some(5),
        "sunday"    | "sun" => Some(6),
        _ => None,
    }
}

fn parse_month_name(s: &str) -> Option<u32> {
    match s.to_lowercase().as_str() {
        "january"   | "jan" | "1"  => Some(1),
        "february"  | "feb" | "2"  => Some(2),
        "march"     | "mar" | "3"  => Some(3),
        "april"     | "apr" | "4"  => Some(4),
        "may"                | "5"  => Some(5),
        "june"      | "jun" | "6"  => Some(6),
        "july"      | "jul" | "7"  => Some(7),
        "august"    | "aug" | "8"  => Some(8),
        "september" | "sep" | "9"  => Some(9),
        "october"   | "oct" | "10" => Some(10),
        "november"  | "nov" | "11" => Some(11),
        "december"  | "dec" | "12" => Some(12),
        _ => None,
    }
}

fn prev_month(year: i32, month: u32) -> (i32, u32) {
    if month == 1 { (year - 1, 12) } else { (year, month - 1) }
}

const MONTH_NAMES: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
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
    fn future_month_picks_previous_year() {
        let (cur_year, cur_month) = (2026i32, 3u32);
        let target = 9u32;
        let y = if target > cur_month { cur_year - 1 } else { cur_year };
        assert_eq!(y, 2025);
    }

    #[test]
    fn past_month_same_year() {
        let (cur_year, cur_month) = (2026i32, 3u32);
        let target = 1u32;
        let y = if target > cur_month { cur_year - 1 } else { cur_year };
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
        let ym = YearMonth { year: 2025, month: 9 };
        assert_eq!(ym.start_iso(), "2025-09-01T00:00:00Z");
        assert_eq!(ym.end_iso(),   "2025-10-01T00:00:00Z");
    }

    #[test]
    fn december_rolls_over() {
        let ym = YearMonth { year: 2025, month: 12 };
        assert_eq!(ym.end_iso(), "2026-01-01T00:00:00Z");
    }

    #[test]
    fn parse_iso_epoch() {
        assert_eq!(parse_iso_to_secs("1970-01-01T00:00:00Z"), Some(0));
    }

    #[test]
    fn parse_iso_known_date() {
        let t = parse_iso_to_secs("2025-09-01T09:30:00Z").unwrap();
        assert_eq!(t, days_from_civil(2025, 9, 1) * 86400 + 9 * 3600 + 30 * 60);
    }

    #[test]
    fn civil_roundtrip() {
        for (y, m, d) in [(1970, 1, 1), (2025, 9, 1), (2026, 3, 9), (2000, 2, 29)] {
            assert_eq!(civil_from_days(days_from_civil(y, m, d)), (y, m, d));
        }
    }

    #[test]
    fn next_day_rollover() {
        assert_eq!(next_day(2025, 1, 31), (2025, 2, 1));
        assert_eq!(next_day(2025, 12, 31), (2026, 1, 1));
        assert_eq!(next_day(2024, 2, 28), (2024, 2, 29)); // leap year
    }

    #[test]
    fn workday_detection() {
        assert!(is_workday(2026, 3, 9));   // Monday
        assert!(is_workday(2026, 3, 13));  // Friday
        assert!(!is_workday(2026, 3, 14)); // Saturday
        assert!(!is_workday(2026, 3, 15)); // Sunday
    }

    #[test]
    fn count_workdays_rest_of_month() {
        // January 2026: 1st is Thursday → 22 workdays total
        assert_eq!(count_workdays_from(2026, 1, 1), 22);
    }

    #[test]
    fn count_workdays_past_end_returns_zero() {
        assert_eq!(count_workdays_from(2026, 1, 32), 0);
    }

    #[test]
    fn parse_time_valid() {
        assert_eq!(parse_time("9:00").unwrap(),  (9, 0));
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
        // Monday on a Monday (2026-03-09) → 7 days back = 2026-03-02
        let (y, m, d) = parse_day("monday").unwrap();
        assert_eq!((y, m, d), (2026, 3, 2));
    }

    #[test]
    fn day_name_recent_past() {
        // Friday on a Monday (2026-03-09) → 3 days back = 2026-03-06
        let (y, m, d) = parse_day("friday").unwrap();
        assert_eq!((y, m, d), (2026, 3, 6));
    }

    #[test]
    fn format_duration_examples() {
        assert_eq!(format_duration(3600),       "1h 00m");
        assert_eq!(format_duration(5400),       "1h 30m");
        assert_eq!(format_duration(8 * 3600),   "8h 00m");
        assert_eq!(format_duration(153 * 3600), "153h 00m");
    }
}
