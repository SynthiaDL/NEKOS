//! Physical model transports.
use std::time::{Duration, Instant};

pub mod antigravity;
pub mod claude_code;
mod cli;
pub mod codex_app_server;
pub mod environment;
pub mod http;
pub mod version;

pub(super) fn elapsed_ms(started_at: Instant) -> u64 {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "u64 milliseconds span over 584 million years; this measures one operation"
    )]
    let millis = started_at.elapsed().as_millis() as u64;
    millis
}

pub(super) fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::{duration_ms, elapsed_ms};
    use std::time::{Duration, Instant};

    #[test]
    fn duration_ms_saturates_overflowing_durations_and_elapsed_ms_measures_instants() {
        assert_eq!(duration_ms(Duration::ZERO), 0);
        assert_eq!(duration_ms(Duration::from_millis(250)), 250);
        assert_eq!(
            duration_ms(Duration::from_secs(18_446_744_073_709_552)),
            u64::MAX
        );
        assert_eq!(duration_ms(Duration::MAX), u64::MAX);
        let _ = elapsed_ms(Instant::now());
    }
}
