//! Recognition facts and temporary selection permissions are separate values.
use super::Eligibility;

#[derive(Debug, Clone)]
pub struct Candidate {
    facts: Eligibility,
    present: bool,
    initiate: bool,
    approach: bool,
    exclusions: Vec<String>,
}
impl Candidate {
    pub fn at_boundary(facts: &Eligibility, present: bool) -> Self {
        Self {
            facts: facts.clone(),
            present,
            initiate: facts.available && present,
            approach: present,
            exclusions: facts.exclusions.clone(),
        }
    }
    /// Decode the existing pending-allocation/diagnostic representation at its boundary.
    pub fn from_projection(value: &Eligibility) -> Self {
        Self {
            facts: value.clone(),
            present: value.present,
            initiate: value.available,
            approach: value.available || value.present,
            exclusions: value.exclusions.clone(),
        }
    }
    pub fn facts(&self) -> &Eligibility {
        &self.facts
    }
    pub fn present(&self) -> bool {
        self.present
    }
    pub fn can_initiate(&self) -> bool {
        self.initiate
    }
    pub fn approachable(&self) -> bool {
        self.approach
    }
    pub fn exclusions(&self) -> &[String] {
        &self.exclusions
    }
    pub(super) fn restrict_initiation(&mut self) {
        self.initiate = false;
    }
    pub(super) fn exclude(&mut self) {
        self.initiate = false;
        self.approach = false;
    }
    pub(super) fn exclude_facet(&mut self, facet_id: String) {
        self.exclusions.push(facet_id);
    }
    pub fn projection(&self) -> Eligibility {
        let mut value = self.facts.clone();
        value.available = self.initiate;
        value.present = self.present && self.approach;
        value.exclusions.clone_from(&self.exclusions);
        value
    }
}

#[cfg(test)]
#[path = "candidates_tests.rs"]
mod tests;
