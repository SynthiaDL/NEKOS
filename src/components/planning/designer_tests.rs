use super::*;
use crate::components::planning::drama::events::{ComedyWriterContracts, ContinuationMode};

fn config() -> ComedyEscalationConfig {
    ComedyEscalationConfig {
        enabled: true,
        soft_beats: 3,
        hard_max_beats: 5,
        writer_contracts: Some(ComedyWriterContracts {
            advance: "advance".into(),
            soft_limit: "soft".into(),
            closing_only: "close".into(),
        }),
    }
}

#[test]
fn writer_mode_respects_configured_limits_and_empty_input() {
    use ContinuationMode::*;
    let mut c = config();
    for (next, input, want) in [
        (2, "", Advance),
        (3, "  ", ClosingOnly),
        (3, "yes", PlayerLed),
        (4, "yes", PlayerLed),
        (5, "yes", ClosingOnly),
        (6, "yes", ClosingOnly),
    ] {
        assert_eq!(c.continuation_mode(next, input), want);
    }
    c.soft_beats = 4;
    assert_eq!(c.continuation_mode(3, ""), Advance);
    c.hard_max_beats = 4;
    assert_eq!(c.continuation_mode(4, "more"), ClosingOnly);
}

#[test]
fn writer_receives_only_actual_beats_and_the_applicable_contract() {
    let c = config();
    let actors = vec!["actor".into()];
    let beats = vec!["shown".to_owned(); 4];
    for (n, closing_only, expected) in [
        (1, false, "advance"),
        (2, false, "advance\nsoft"),
        (2, true, "close"),
        (4, false, "close"),
    ] {
        let brief = running_gag_brief(&c, "premise", &actors, &beats[..n], closing_only).unwrap();
        assert_eq!(
            serde_json::to_value(brief).unwrap(),
            serde_json::json!({
                "actors":actors, "premise":"premise", "next_beat":n+1,"prior_beats":&beats[..n],"contract":expected
            })
        );
    }
}

#[test]
fn missing_or_disabled_writer_contract_is_not_a_silent_fallback() {
    let mut c = config();
    c.enabled = false;
    assert!(running_gag_brief(&c, "x", &["a".into()], &["one".into()], false).is_err());
    c.enabled = true;
    c.writer_contracts = None;
    assert!(running_gag_brief(&c, "x", &["a".into()], &["one".into()], false).is_err());
}
