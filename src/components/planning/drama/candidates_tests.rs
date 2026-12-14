use super::*;
#[test]
fn restrictions_preserve_facts_and_distinguish_initiation_from_approach() {
    let facts = Eligibility {
        actor: "a".into(),
        available: true,
        present: false,
        exclusions: vec![],
        active_facets: vec![],
    };
    let original = facts.clone();
    let mut candidate = Candidate::at_boundary(&facts, true);
    candidate.restrict_initiation();
    assert!(!candidate.can_initiate());
    assert!(candidate.approachable());
    assert!(candidate.present());
    candidate.exclude();
    assert!(!candidate.approachable());
    assert!(candidate.present());
    assert!(!candidate.projection().present);
    assert_eq!(candidate.facts(), &original);
    assert_eq!(facts, original);
    let absent = Candidate::at_boundary(&facts, false);
    assert!(!absent.can_initiate());
    assert!(!absent.approachable());
    let unable = Eligibility {
        available: false,
        ..facts
    };
    let candidate = Candidate::at_boundary(&unable, true);
    assert!(!candidate.can_initiate());
    assert!(candidate.approachable());
}
