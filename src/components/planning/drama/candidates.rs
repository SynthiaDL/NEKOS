//! Recognition facts and temporary selection permissions are separate values.
use super::{Eligibility, Exclusion};

#[derive(Debug, Clone)]
pub struct Candidate {
    facts: Eligibility,
    present: bool,
    initiate: bool,
    approach: bool,
    exclusions: Vec<Exclusion>,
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
    pub fn exclusions(&self) -> &[Exclusion] {
        &self.exclusions
    }
    pub(super) fn restrict_initiation(&mut self) {
        self.initiate = false;
    }
    pub(super) fn exclude(&mut self) {
        self.initiate = false;
        self.approach = false;
    }
    pub(super) fn exclude_facet(&mut self, exclusion: Exclusion) {
        self.exclusions.push(exclusion);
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
mod tests {
    use super::*;
    #[test]
    fn restrictions_preserve_facts_and_distinguish_initiation_from_approach() {
        let facts = Eligibility {
            actor: "a".into(),
            available: true,
            present: false,
            exclusions: vec![],
            active_facets: vec![],
        };
        let original = facts.clone();
        let mut candidate = Candidate::at_boundary(&facts, true);
        candidate.restrict_initiation();
        assert!(!candidate.can_initiate());
        assert!(candidate.approachable());
        assert!(candidate.present());
        candidate.exclude();
        assert!(!candidate.approachable());
        assert!(candidate.present());
        assert!(!candidate.projection().present);
        assert_eq!(candidate.facts(), &original);
        assert_eq!(facts, original);
        let absent = Candidate::at_boundary(&facts, false);
        assert!(!absent.can_initiate());
        assert!(!absent.approachable());
        let unable = Eligibility {
            available: false,
            ..facts
        };
        let candidate = Candidate::at_boundary(&unable, true);
        assert!(!candidate.can_initiate());
        assert!(candidate.approachable());
    }
}
