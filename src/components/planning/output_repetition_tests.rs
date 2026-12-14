use super::*;
use crate::components::planning::{
    drama::events::Opening,
    proposals::{Proposal, ProposalContent},
};

#[test]
fn only_concrete_uncommitted_openings_grant_opening_edit_scope() {
    let opening = Opening {
        cue: "香草伸手拨弄小旗".into(),
        actors: vec!["香草".into()],
        selection_actors: vec!["香草".into()],
    };
    let proposals = [
        Proposal {
            reference: "opening:d1:turn-4".into(),
            content: ProposalContent::Opening {
                direction_id: "d1".into(),
                opening: crate::components::planning::drama::events::ComedyOpening {
                    mode: crate::components::planning::drama::events::ComedyBeatMode::Closing,
                    buildup: "起手".into(),
                    punch: "爆点".into(),
                    aftershock: Some("反响".into()),
                    actors: vec!["香草".into()],
                    selection_actors: vec!["香草".into()],
                    unresolved: None,
                    gag_premise: None,
                },
            },
        },
        Proposal {
            reference: "payoff:h1:turn-4".into(),
            content: ProposalContent::Payoff {
                hook_id: "h1".into(),
                opening,
            },
        },
    ];
    let view = RepetitionView {
        writing: None,
        proposals: proposals.iter().map(Proposal::reference_view).collect(),
        active_running_gag: None,
    };
    assert_eq!(
        view.references(),
        vec!["opening:d1:turn-4", "payoff:h1:turn-4"]
    );
    assert_eq!(
        view.pending_opening_references(),
        vec!["opening:d1:turn-4", "payoff:h1:turn-4"]
    );
    let payload = serde_json::to_value(&view).unwrap();
    assert_eq!(payload["proposals"][0]["reference"], "opening:d1:turn-4");
    assert!(payload["proposals"][0].get("content").is_none());
    assert!(payload.get("writing").is_none());
}
