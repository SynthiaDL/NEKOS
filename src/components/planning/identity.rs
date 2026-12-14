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
#[path = "identity_tests.rs"]
mod tests;
