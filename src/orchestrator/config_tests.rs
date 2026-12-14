use super::*;

#[test]
fn execution_policy_requires_a_positive_bounded_revision_budget() {
    for max_revision_rounds in [0, 11, usize::MAX] {
        assert!(
            WorkflowConfig::new(WorkflowConfigData {
                max_revision_rounds
            })
            .check()
            .is_err()
        );
    }
    for max_revision_rounds in [1, 10] {
        assert_eq!(
            WorkflowConfig::new(WorkflowConfigData {
                max_revision_rounds
            })
            .check()
            .unwrap()
            .max_revision_rounds,
            max_revision_rounds
        );
    }
}
