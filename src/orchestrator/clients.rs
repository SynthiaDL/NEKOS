//! Explicit per-function clients. Similar defaults never imply a runtime fallback.
use crate::components::planning::PlanningTask;
use crate::components::review::AuditId;
use crate::inference::types::StructuredClient;
use std::collections::BTreeMap;

pub struct Clients<W, R, P> {
    pub draft: W,
    pub revision: W,
    pub audits: BTreeMap<AuditId, R>,
    pub verification: R,
    pub revision_continuity: R,
    pub expression_tasks: BTreeMap<String, Box<dyn StructuredClient>>,
    pub repetition: Option<Box<dyn StructuredClient>>,
    pub options: Option<Box<dyn StructuredClient>>,
    pub planning: BTreeMap<PlanningTask, P>,
}
impl<W: StructuredClient, R: StructuredClient, P: StructuredClient> Clients<W, R, P> {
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
        for client in self.expression_tasks.values() {
            if let Some(r) = client.runtime() {
                runtimes.push(r);
            }
        }
        if let Some(c) = &self.repetition
            && let Some(r) = c.runtime()
        {
            runtimes.push(r);
        }
        if let Some(c) = &self.options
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
