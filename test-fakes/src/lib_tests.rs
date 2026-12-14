use super::*;

#[test]
fn concurrent_turns_claim_distinct_indices() {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("fake");
    let start = std::sync::Barrier::new(16);
    let mut indices = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..16)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    next_counter(&binary, "turn-count")
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().unwrap())
            .collect::<Vec<_>>()
    });
    indices.sort_unstable();
    assert_eq!(indices, (0..16).collect::<Vec<_>>());
}
