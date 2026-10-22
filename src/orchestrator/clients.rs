//! Explicit per-function clients. Similar defaults never imply a runtime fallback.
use crate::components::planning::PlanningTask;
use crate::components::review::AuditId;
use crate::components::review::client::AuditFormat;
use crate::inference::types::StructuredClient;
use std::{collections::BTreeMap, sync::Arc};

pub struct Clients<W, C, P> {
    pub draft: W,
    pub revision: W,
    pub audits: BTreeMap<AuditId, (C, AuditFormat)>,
    pub verification: (C, AuditFormat),
    pub revision_continuity: (C, AuditFormat),
    pub balance: Option<Arc<dyn StructuredClient>>,
    pub voice: Option<Arc<dyn StructuredClient>>,
    pub planning: BTreeMap<PlanningTask, P>,
}
impl<W: StructuredClient, C: StructuredClient, P: StructuredClient> Clients<W, C, P> {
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
            if let Some(r) = c.0.runtime() {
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
