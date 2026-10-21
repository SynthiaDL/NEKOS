//! Explicit per-function clients. Similar defaults never imply a runtime fallback.
use crate::components::planning::PlanningTask;
use crate::components::review::AuditId;
use crate::components::review::client::CorrectorClient;
use crate::components::writing::client::WriterClient;
use crate::inference::types::StructuredClient;
use std::{collections::BTreeMap, sync::Arc};

pub struct Clients<W, C, P> {
    pub draft: W,
    pub revision: W,
    pub audits: BTreeMap<AuditId, C>,
    pub verification: C,
    pub revision_continuity: C,
    pub balance: Option<Arc<dyn crate::components::balance::client::BalanceClient>>,
    pub voice: Option<Arc<dyn crate::components::voice::client::VoiceClient>>,
    pub planning: BTreeMap<PlanningTask, P>,
}
impl<W: WriterClient, C: CorrectorClient, P: StructuredClient> Clients<W, C, P> {
    pub(crate) fn runtimes(&self) -> Vec<&crate::inference::Runtime> {
        let mut runtimes = Vec::new();
        for c in [&self.draft, &self.revision] {
            if let Some(r) = c.runtime() {
                runtimes.push(r);
            }
        }
        for c in self
            .audits
            .values()
            .chain([&self.verification, &self.revision_continuity])
        {
            if let Some(r) = c.runtime() {
                runtimes.push(r);
            }
        }
        if let Some(c) = &self.balance
            && let Some(r) = c.runtime()
        {
            runtimes.push(r);
        }
        if let Some(c) = &self.voice
            && let Some(r) = c.runtime()
        {
            runtimes.push(r);
        }
        for c in self.planning.values() {
            if let Some(r) = c.runtime() {
                runtimes.push(r);
            }
        }
        runtimes
    }
}
