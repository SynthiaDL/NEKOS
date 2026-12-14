#[test]
fn ids_remain_unique_across_threads_and_copy_preserves_identity() {
    let batches: Vec<_> = (0..8)
        .map(|_| {
            std::thread::spawn(|| {
                (0..256)
                    .map(|_| super::PlanningBoundaryId::new().0)
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let ids: std::collections::BTreeSet<_> = batches
        .into_iter()
        .flat_map(|thread| thread.join().unwrap())
        .collect();
    assert_eq!(ids.len(), 8 * 256);
    let original = super::PlanningBoundaryId::new();
    let copied = original;
    assert_eq!(original, copied);
    assert_ne!(original, super::PlanningBoundaryId::new());
}
