//! `jiff` (Unlicense OR MIT): deterministic civil dates, instants, and bundled IANA timezones
//! with zero OS access (`tzdb-bundle-always`, no `std` system clock/tz).

#[oxi_bindgen::module(name = "jiff")]
pub mod bindings {
    use alloc::format;
    use alloc::string::{String, ToString};
    use jiff::civil::Date;
    use jiff::tz::TimeZone;
    use jiff::{SignedDuration, Span, Timestamp, Zoned};

    /// Decomposed civil date/time fields returned by timezone conversion helpers.
    #[oxi::export(eq)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct DateTimeParts {
        pub year: i16,
        pub month: i8,
        pub day: i8,
        pub hour: i8,
        pub minute: i8,
        pub second: i8,
        pub weekday: i8,
    }

    /// Parse an RFC 3339 timestamp string and format it in IANA timezone `tz` (bundled tzdb).
    #[oxi::export]
    pub fn convert_tz(timestamp_str: &str, tz: &str) -> Result<String, String> {
        let ts: Timestamp = timestamp_str
            .parse()
            .map_err(|e| format!("invalid timestamp: {e}"))?;
        let zone = TimeZone::get(tz).map_err(|e| format!("unknown timezone `{tz}`: {e}"))?;
        Ok(ts.to_zoned(zone).to_string())
    }

    /// Return decomposed local date/time fields of an RFC 3339 timestamp in `tz`.
    #[oxi::export]
    pub fn parts_in_tz(timestamp_str: &str, tz: &str) -> Result<DateTimeParts, String> {
        let ts: Timestamp = timestamp_str
            .parse()
            .map_err(|e| format!("invalid timestamp: {e}"))?;
        let zone = TimeZone::get(tz).map_err(|e| format!("unknown timezone `{tz}`: {e}"))?;
        let z = ts.to_zoned(zone);
        Ok(DateTimeParts {
            year: z.year(),
            month: z.month(),
            day: z.day(),
            hour: z.hour(),
            minute: z.minute(),
            second: z.second(),
            weekday: z.weekday().to_monday_one_offset(),
        })
    }

    /// Add `seconds` to an RFC 3339 timestamp string and return canonical RFC 3339 string.
    #[oxi::export]
    pub fn add_seconds(timestamp_str: &str, seconds: i64) -> Result<String, String> {
        let ts: Timestamp = timestamp_str
            .parse()
            .map_err(|e| format!("invalid timestamp: {e}"))?;
        let next = ts
            .checked_add(SignedDuration::from_secs(seconds))
            .map_err(|e| format!("timestamp overflow: {e}"))?;
        Ok(next.to_string())
    }

    /// Signed difference `(b - a)` in whole seconds between two RFC 3339 timestamps.
    #[oxi::export]
    pub fn diff_seconds(a: &str, b: &str) -> Result<i64, String> {
        let ta: Timestamp = a.parse().map_err(|e| format!("invalid timestamp `a`: {e}"))?;
        let tb: Timestamp = b.parse().map_err(|e| format!("invalid timestamp `b`: {e}"))?;
        Ok(ta.duration_until(tb).as_secs())
    }

    /// Parse a zoned datetime string (e.g. `2026-06-15T12:00:00+02:00[Europe/Warsaw]`) and format as RFC 2822.
    #[oxi::export]
    pub fn format_rfc2822(zoned_str: &str) -> Result<String, String> {
        let z: Zoned = zoned_str
            .parse()
            .map_err(|e| format!("invalid zoned datetime: {e}"))?;
        jiff::fmt::rfc2822::to_string(&z).map_err(|e| format!("rfc2822 format error: {e}"))
    }

    /// Add `days` to an ISO `YYYY-MM-DD` civil date.
    #[oxi::export]
    pub fn date_add_days(date_str: &str, days: i32) -> Result<String, String> {
        let d: Date = date_str
            .parse()
            .map_err(|e| format!("invalid date: {e}"))?;
        let next = d
            .checked_add(Span::new().days(days))
            .map_err(|e| format!("date overflow: {e}"))?;
        Ok(next.to_string())
    }

    /// ISO weekday (Monday = 1 .. Sunday = 7) for a civil `YYYY-MM-DD` date.
    #[oxi::export]
    pub fn weekday_iso(date_str: &str) -> Result<i8, String> {
        let d: Date = date_str
            .parse()
            .map_err(|e| format!("invalid date: {e}"))?;
        Ok(d.weekday().to_monday_one_offset())
    }

    /// Validate an ISO civil date `year-month-day` and format canonically as `YYYY-MM-DD`.
    #[oxi::export]
    pub fn civil_date(year: i16, month: i8, day: i8) -> Result<String, String> {
        let d = Date::new(year, month, day).map_err(|e| format!("invalid civil date: {e}"))?;
        Ok(d.to_string())
    }

    /// Whether IANA timezone `tz` exists in the bundled database.
    #[oxi::export]
    pub fn tz_available(tz: &str) -> bool {
        TimeZone::get(tz).is_ok()
    }
}

pub use bindings::*;
