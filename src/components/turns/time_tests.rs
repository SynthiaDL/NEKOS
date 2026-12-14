use super::advance_time;

#[test]
fn elapsed_minutes_advance_mechanically() {
    assert_eq!(
        advance_time("2026-09-03T12:59:00+09:00", 2).unwrap(),
        "2026-09-03T13:01:00+09:00"
    );
}
