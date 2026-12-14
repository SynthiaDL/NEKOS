use super::elapsed_ms;
use std::time::Instant;

#[test]
fn elapsed_ms_measures_instants() {
    let _ = elapsed_ms(Instant::now());
}
