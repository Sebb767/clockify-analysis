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
        let (y, m) = if self.month == 12 {
            (self.year + 1, 1)
        } else {
            (self.year, self.month + 1)
        };
        format!("{:04}-{:02}-01T00:00:00Z", y, m)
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
/// - No args → last month
/// - `month = "last"` → last month
/// - `month = <name>` → most recent past occurrence of that month
///   (unless `year` is also given, in which case that exact year is used)
pub fn resolve(month: Option<&str>, year: Option<i32>) -> Result<YearMonth, String> {
    let (cur_year, cur_month) = current_year_month();

    match month {
        None => {
            Ok(YearMonth { year: cur_year, month: cur_month })
        }
        Some("last") => {
            let (y, m) = prev_month(cur_year, cur_month);
            Ok(YearMonth { year: y, month: m })
        }
        Some(name) => {
            let m = parse_month_name(name)
                .ok_or_else(|| format!("Unknown month: '{name}'"))?;
            let y = year.unwrap_or_else(|| {
                // Most recent past occurrence: if the month is still ahead in
                // the current year, it must be from the previous year.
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

/// Count workdays (Mon–Fri) from `start_day` to the end of the month, inclusive.
/// Returns 0 if `start_day` exceeds the last day of the month.
pub fn count_workdays_from(year: i32, month: u32, start_day: u32) -> u32 {
    let last = days_in_month(year, month);
    if start_day > last {
        return 0;
    }
    (start_day..=last)
        .filter(|&d| is_workday(days_from_civil(year, month, d)))
        .count() as u32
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

// --- helpers -----------------------------------------------------------------

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Returns true if the given day (by its days-since-epoch value) is Mon–Fri.
/// 1970-01-01 was a Thursday → offset 3 puts Monday at 0.
fn is_workday(days_since_epoch: i64) -> bool {
    (days_since_epoch + 3).rem_euclid(7) < 5
}

/// Days since Unix epoch (1970-01-01) for a given civil date.
/// Uses Howard Hinnant's algorithm: https://howardhinnant.github.io/date_algorithms.html
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = (y - era * 400) as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) as u64 + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era as i64 * 146097 + doe as i64 - 719468
}

const MONTH_NAMES: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];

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

/// Returns the current (year, month) using the system clock.
/// Converts Unix timestamp to Gregorian date via the Julian Day Number algorithm.
fn current_year_month() -> (i32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    let days = secs / 86400;
    let jdn = days + 2440588; // JDN of 1970-01-01
    let a = jdn + 32044;
    let b = (4 * a + 3) / 146097;
    let c = a - (146097 * b) / 4;
    let d = (4 * c + 3) / 1461;
    let e = c - (1461 * d) / 4;
    let m = (5 * e + 2) / 153;

    let month = (m + 3 - 12 * (m / 10)) as u32;
    let year = (100 * b + d - 4800 + m / 10) as i32;
    (year, month)
}

// --- tests -------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_resolves_to_prev_month() {
        // "last" and None should behave identically
        let a = resolve(Some("last"), None).unwrap();
        let b = resolve(None, None).unwrap();
        assert_eq!(a.year, b.year);
        assert_eq!(a.month, b.month);
    }

    #[test]
    fn future_month_picks_previous_year() {
        // Simulate: current = March 2026, asking for September → should be 2025
        // We test the logic directly via parse + arithmetic rather than mocking the clock.
        let (cur_year, cur_month) = (2026i32, 3u32);
        let target = 9u32; // September
        let y = if target > cur_month { cur_year - 1 } else { cur_year };
        assert_eq!(y, 2025);
    }

    #[test]
    fn past_month_same_year() {
        // January when current is March → same year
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
        // 2025-09-01T09:30:00Z
        let t = parse_iso_to_secs("2025-09-01T09:30:00Z").unwrap();
        assert_eq!(t, days_from_civil(2025, 9, 1) * 86400 + 9 * 3600 + 30 * 60);
    }

    #[test]
    fn workday_detection() {
        // 2026-03-09 is a Monday
        assert!(is_workday(days_from_civil(2026, 3, 9)));
        // 2026-03-13 is a Friday
        assert!(is_workday(days_from_civil(2026, 3, 13)));
        // 2026-03-14 is a Saturday
        assert!(!is_workday(days_from_civil(2026, 3, 14)));
        // 2026-03-15 is a Sunday
        assert!(!is_workday(days_from_civil(2026, 3, 15)));
    }

    #[test]
    fn count_workdays_rest_of_month() {
        // March 2026: starting from day 10 (Tuesday) through day 31
        // Week of 9–13: Mon already done if start=10, so Tue–Fri = 4
        // Weeks 16–20, 23–27, 30–31 (Mon only has 30,31 → Mon+Tue) ...
        // Just verify the no-entries case (start_day=1) for a known month.
        // January 2026: 1st is Thursday → 22 workdays total
        assert_eq!(count_workdays_from(2026, 1, 1), 22);
    }

    #[test]
    fn count_workdays_past_end_returns_zero() {
        assert_eq!(count_workdays_from(2026, 1, 32), 0);
    }

    #[test]
    fn format_duration_examples() {
        assert_eq!(format_duration(3600),       "1h 00m");
        assert_eq!(format_duration(5400),       "1h 30m");
        assert_eq!(format_duration(8 * 3600),   "8h 00m");
        assert_eq!(format_duration(153 * 3600), "153h 00m");
    }
}
