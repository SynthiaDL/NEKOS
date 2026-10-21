//! Mechanical narrative time advancement.
use crate::components::error::Error as ComponentError;
use crate::components::error::Result;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
pub fn advance_time(current: &str, elapsed_minutes: u32) -> Result<String> {
    let current = OffsetDateTime::parse(current, &Rfc3339)
        .map_err(|error| ComponentError::InvalidWorldTime(format!("{error:#}")))?;
    current
        .checked_add(Duration::minutes(i64::from(elapsed_minutes)))
        .ok_or_else(|| {
            ComponentError::InvalidWorldTime("elapsed time overflows RFC 3339 range".into())
        })?
        .format(&Rfc3339)
        .map_err(|error| ComponentError::InvalidWorldTime(format!("{error:#}")))
}

/// Parse a timeline value at a business boundary.
pub fn timestamp(value: &str) -> Result<OffsetDateTime> {
    OffsetDateTime::parse(value, &Rfc3339)
        .map_err(|_| ComponentError::InvalidModelOutput("time must be an RFC3339 timestamp".into()))
}

#[cfg(test)]
mod tests {
    use super::advance_time;

    #[test]
    fn elapsed_minutes_advance_mechanically() {
        assert_eq!(
            advance_time("2026-09-03T12:59:00+09:00", 2).unwrap(),
            "2026-09-03T13:01:00+09:00"
        );
    }
}
