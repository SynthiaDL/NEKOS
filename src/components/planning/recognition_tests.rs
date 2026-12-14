use super::PlanningBoundaryId;
use super::{CharacterizationsResult, DrawChecked, DrawVerdicts};

#[test]
fn checked_verdicts_are_consumed_only_by_their_draw_boundary() {
    let origin = PlanningBoundaryId::new();
    let checked = |origin| DrawVerdicts {
        value: CharacterizationsResult {
            characterizations: vec!["drawn-candidate".into()],
        },
        state: DrawChecked { origin },
    };
    let verdicts = checked(origin).into_values_for(origin).unwrap();
    assert_eq!(verdicts.characterizations, ["drawn-candidate"]);
    assert!(
        checked(origin)
            .into_values_for(PlanningBoundaryId::new())
            .is_err()
    );
}
