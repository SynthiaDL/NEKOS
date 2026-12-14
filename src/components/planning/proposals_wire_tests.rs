use super::*;
use serde_json::json;

#[test]
fn scope_wire_rejects_missing_and_irrelevant_impact() {
    let mut wire = json!({"proposal_ref":"p", "scope":"current_proposal", "faulty_premise":"premise", "basis":"evidence", "future_impact":null});
    let current: ProposalRejection = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(current).unwrap(), wire);
    wire["future_impact"] = json!("impact");
    assert!(serde_json::from_value::<ProposalRejection>(wire.clone()).is_err());
    wire["scope"] = json!("future_plan");
    let future: ProposalRejection = serde_json::from_value(wire.clone()).unwrap();
    assert!(future.scope.is_future());
    assert_eq!(serde_json::to_value(future).unwrap(), wire);
    wire["future_impact"] = json!(null);
    assert!(serde_json::from_value::<ProposalRejection>(wire).is_err());
}

#[test]
fn proposal_wire_dispatches_content_by_kind() {
    let mut wire = json!({"reference":"p","kind":"opening","owner_id":"d","content":{"mode":"closing","buildup":"begin","punch":"line","aftershock":"after","actors":["a"],"selection_actors":["a"],"unresolved":null,"gag_premise":null}});
    let opening: Proposal = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(opening.owner_id(), "d");
    assert_eq!(serde_json::to_value(opening).unwrap(), wire);
    wire["kind"] = json!("payoff");
    assert!(serde_json::from_value::<Proposal>(wire.clone()).is_err());
    wire["kind"] = json!("setup");
    assert!(serde_json::from_value::<Proposal>(wire).is_err());
}

#[test]
fn proposal_wire_and_rejection_record_deny_unknown_fields() {
    let mut proposal_wire = json!({"reference":"p","kind":"opening","owner_id":"d","content":{"mode":"closing","buildup":"begin","punch":"line","aftershock":"after","actors":["a"],"selection_actors":["a"],"unresolved":null,"gag_premise":null}});
    let record_wire = json!({
        "turn": 1,
        "sources": ["continuity"],
        "rejection": {"proposal_ref":"p", "scope":"current_proposal", "faulty_premise":"premise", "basis":"evidence", "future_impact":null},
        "original": proposal_wire.clone()
    });
    assert!(serde_json::from_value::<RejectionRecord>(record_wire.clone()).is_ok());
    let mut extra_record = record_wire;
    extra_record["legacy"] = json!(1);
    assert!(serde_json::from_value::<RejectionRecord>(extra_record).is_err());

    proposal_wire["legacy"] = json!(1);
    assert!(serde_json::from_value::<Proposal>(proposal_wire).is_err());
}

#[test]
fn payoff_origin_is_explicit_and_an_archived_cue_is_never_an_active_instruction() {
    let mut wire = json!({"reference":"payoff:a:turn-1","kind":"payoff","owner_id":"a","content":{"source":"writer"}});
    for content in [
        json!({"source":"writer"}),
        json!({"source":"archived","cue":"old cue","actors":["a"],"selection_actors":[]}),
    ] {
        wire["content"] = content;
        let proposal: Proposal = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&proposal).unwrap(), wire);
        let out = serde_json::to_value(active_catalog(&[proposal], &[], None)).unwrap();
        assert_eq!(out[0]["reference"], "payoff:a:turn-1");
        assert!(out[0].get("content").is_none());
    }
    for invalid in [
        json!({"source":"writer","cue":"old"}),
        json!({"source":"archived"}),
        json!({"cue":"old","actors":[],"selection_actors":[]}),
    ] {
        wire["content"] = invalid;
        assert!(serde_json::from_value::<Proposal>(wire.clone()).is_err());
    }
}
