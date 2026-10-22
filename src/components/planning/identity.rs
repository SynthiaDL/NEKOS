//! Process-local identities for accepted planning work. These never enter requests or archives.
use std::sync::atomic::{AtomicU64, Ordering};

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    // Only uniqueness is needed; state synchronization remains owned by the caller.
    // Exhaustion must fail instead of wrapping and reusing a live identity.
    NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("planning identity space exhausted")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PlanningBoundaryId(u64);
impl PlanningBoundaryId {
    pub(super) fn new() -> Self {
        Self(next_id())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BackgroundAcceptanceId(u64);
impl BackgroundAcceptanceId {
    pub(super) fn new() -> Self {
        Self(next_id())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CreativePreparationId(u64);
impl CreativePreparationId {
    pub(super) fn new() -> Self {
        Self(next_id())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OpeningRevisionId(u64);
impl OpeningRevisionId {
    pub(super) fn new() -> Self {
        Self(next_id())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ProposalCatalogId(u64);
impl ProposalCatalogId {
    pub(super) fn new() -> Self {
        Self(next_id())
    }
}

#[cfg(test)]
mod tests {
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
}
