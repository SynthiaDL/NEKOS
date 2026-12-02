//! Physical model transports.
use std::time::Instant;

pub mod antigravity;
pub mod claude_code;
mod cli;
pub mod codex_app_server;
pub mod environment;
mod schema;
pub mod version;

pub(super) fn elapsed_ms(started_at: Instant) -> u64 {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "u64 milliseconds span over 584 million years; this measures one operation"
    )]
    let millis = started_at.elapsed().as_millis() as u64;
    millis
}

#[cfg(test)]
mod tests {
    use super::elapsed_ms;
    use std::time::Instant;

    #[test]
    fn elapsed_ms_measures_instants() {
        let _ = elapsed_ms(Instant::now());
    }
}
