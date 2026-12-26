use super::{Change, Checked, Data, Error, Result, Unchecked};
pub(crate) use cache::{CacheSnapshot, ImageLease};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::{NonZeroU64, NonZeroUsize},
};
use uuid::Uuid;
mod cache;
pub use cache::Cache;

pub(super) const EXPANDED: &str = "nekos.adv.scenery";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Limits {
    predict: bool,
    max_places: NonZeroUsize,
    max_new: NonZeroUsize,
    concurrency: NonZeroUsize,
    capacity: NonZeroUsize,
    budget: NonZeroUsize,
    forecast_budget: NonZeroUsize,
    max_attempts: NonZeroUsize,
    retry_seconds: NonZeroU64,
    timeout_seconds: NonZeroU64,
    wait_seconds: NonZeroU64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(transparent)]
pub struct Policy<S = Unchecked> {
    limits: Limits,
    #[serde(skip)]
    _state: S,
}

impl<'de> Deserialize<'de> for Policy {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(Self {
            limits: Limits::deserialize(d)?,
            _state: Unchecked,
        })
    }
}

impl Policy<Checked> {
    pub fn predict(&self) -> bool {
        self.limits.predict
    }
    pub fn max_places(&self) -> NonZeroUsize {
        self.limits.max_places
    }
    pub fn max_new(&self) -> NonZeroUsize {
        self.limits.max_new
    }
    pub fn concurrency(&self) -> NonZeroUsize {
        self.limits.concurrency
    }
    pub fn capacity(&self) -> NonZeroUsize {
        self.limits.capacity
    }
    pub fn budget(&self) -> NonZeroUsize {
        self.limits.budget
    }
    pub fn forecast_budget(&self) -> NonZeroUsize {
        self.limits.forecast_budget
    }
    pub fn max_attempts(&self) -> NonZeroUsize {
        self.limits.max_attempts
    }
    pub fn retry_seconds(&self) -> NonZeroU64 {
        self.limits.retry_seconds
    }
    pub fn timeout_seconds(&self) -> NonZeroU64 {
        self.limits.timeout_seconds
    }
    pub fn wait_seconds(&self) -> NonZeroU64 {
        self.limits.wait_seconds
    }
}

impl Policy {
    pub fn check(self) -> Result<Policy<Checked>> {
        let limits = self.limits;
        if limits.max_new > limits.max_places
            || limits.max_places.get() > 256
            || limits.max_new.get() > 12
            || limits.concurrency > limits.capacity
            || limits.capacity.get() > 256
            || limits.concurrency.get() > 8
            || (limits.predict && limits.forecast_budget >= limits.budget)
            || limits.max_attempts.get() > 5
            || limits.timeout_seconds.get() > 1800
            || limits.wait_seconds.get() > 30
            || limits.retry_seconds.get() > 300
        {
            return Err(Error::InvalidConfiguration(
                "adv.images.policy: invalid queue, budget, catalog or time limits".into(),
            ));
        }
        Ok(Policy {
            limits,
            _state: Checked,
        })
    }
}

pub struct Painting<S = Unchecked> {
    model: String,
    effort: String,
    instructions: String,
    policy: Policy<Checked>,
    _state: S,
}
impl Painting {
    pub fn new(
        model: String,
        effort: String,
        instructions: String,
        policy: Policy<Checked>,
    ) -> Self {
        Self {
            model,
            effort,
            instructions,
            policy,
            _state: Unchecked,
        }
    }
    pub fn check(self) -> Result<Painting<Checked>> {
        if self.model.trim().is_empty()
            || self.effort.trim().is_empty()
            || self.instructions.trim().is_empty()
        {
            return Err(Error::InvalidConfiguration(
                "adv.images: empty model, effort or prompt".into(),
            ));
        }
        Ok(Painting {
            model: self.model,
            effort: self.effort,
            instructions: self.instructions,
            policy: self.policy,
            _state: Checked,
        })
    }
}
impl Painting<Checked> {
    pub fn policy(&self) -> &Policy<Checked> {
        &self.policy
    }
    pub fn model(&self) -> &str {
        &self.model
    }
    pub fn effort(&self) -> &str {
        &self.effort
    }
    pub fn prompt(&self, job: &Job) -> String {
        let v = &job.place.visual;
        format!(
            "{}\n\n{}",
            self.instructions,
            serde_json::json!({"space":v.space,"condition":v.condition})
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Visual {
    id: String,
    title: String,
    space: String,
    condition: String,
}

impl Visual {
    fn check(&self) -> std::result::Result<(), &'static str> {
        if !self.id.starts_with("local-")
            || !(7..=64).contains(&self.id.len())
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("地点标识无效");
        }
        for (text, max) in [(&self.title, 48), (&self.space, 240), (&self.condition, 60)] {
            if text.is_empty()
                || text.trim() != text
                || text.chars().count() > max
                || text
                    .chars()
                    .any(|c| c.is_control() || "：:「」“”\"<>[]{}*/\\@".contains(c))
            {
                return Err("地点说明须为简短的空景描述");
            }
        }
        Ok(())
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Expanded {
    changes: Vec<Change>,
    additions: Vec<Visual>,
    predictions: Vec<String>,
}

pub(crate) fn expanded_schema() -> serde_json::Result<serde_json::Value> {
    serde_json::to_value(schemars::schema_for!(Expanded))
}
impl Expanded {
    pub(super) fn into_extension(
        self,
        policy: &Policy<Checked>,
        count: usize,
    ) -> Result<(Vec<Change>, Extension)> {
        let policy = &policy.limits;
        if self.additions.len()
            > policy
                .max_new
                .get()
                .min(policy.max_places.get().saturating_sub(count))
            || self.predictions.len() > policy.max_new.get()
            || (!policy.predict && !self.predictions.is_empty())
        {
            return Err(Error::InvalidModelOutput("超出地点或预测预算".into()));
        }
        let additions = self
            .additions
            .into_iter()
            .map(|visual| Place {
                visual,
                asset: Uuid::now_v7(),
            })
            .collect();
        Ok((
            self.changes,
            Extension {
                additions,
                predictions: self.predictions,
                jobs: BTreeMap::new(),
            },
        ))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Place {
    visual: Visual,
    asset: Uuid,
}

#[derive(Clone, Debug)]
pub struct Job {
    place: Place,
    predicted: bool,
    url: String,
}
impl Job {
    pub fn image_url(id: Uuid) -> String {
        format!("/api/adv/{id}")
    }
    pub fn id(&self) -> Uuid {
        self.place.asset
    }
    pub fn predicted(&self) -> bool {
        self.predicted
    }
    pub(crate) fn permits_player(&self, player: &str) -> bool {
        let visual = &self.place.visual;
        player.is_empty() || !(visual.space.contains(player) || visual.condition.contains(player))
    }
    pub fn title(&self) -> &str {
        &self.place.visual.title
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Extension {
    additions: Vec<Place>,
    predictions: Vec<String>,
    #[serde(skip)]
    jobs: BTreeMap<String, Job>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExpandedTrack {
    pub(super) route: Data,
    pub(super) locations: Extension,
}

impl Extension {
    pub(super) fn resolve(
        &mut self,
        registry: &Registry,
        start: &str,
        changes: &[Change],
    ) -> std::result::Result<(), &'static str> {
        let mut fresh = BTreeMap::new();
        let mut assets = BTreeSet::new();
        for place in &self.additions {
            place.visual.check()?;
            let id = &place.visual.id;
            if place.asset.get_version_num() != 7
                || place.asset.get_variant() != uuid::Variant::RFC4122
                || registry.assets.contains(&place.asset)
                || !assets.insert(place.asset)
                || registry.places.contains_key(id)
                || fresh.insert(id.as_str(), place).is_some()
            {
                return Err("地点或图片标识重复");
            }
        }
        let mut targets = BTreeMap::new();
        let mut current = start;
        for change in changes {
            if change.page > 1 && current.starts_with("local-") {
                targets.insert(current, false);
            }
            current = &change.background;
        }
        if current.starts_with("local-") {
            targets.insert(current, false);
        }
        for id in &self.predictions {
            if targets.insert(id.as_str(), true).is_some() {
                return Err("预测重复或已实际到达");
            }
        }
        if !fresh.keys().all(|id| targets.contains_key(id)) {
            return Err("新增地点未引用");
        }
        for (id, predicted) in targets {
            let place = registry
                .places
                .get(id)
                .or_else(|| fresh.get(id).copied())
                .ok_or("未登记的地点")?;
            self.jobs.insert(
                id.into(),
                Job {
                    place: place.clone(),
                    predicted,
                    url: Job::image_url(place.asset),
                },
            );
        }
        Ok(())
    }
    pub(super) fn jobs(&self) -> impl Iterator<Item = &Job> {
        self.jobs.values()
    }
    pub(super) fn has(&self, id: &str) -> bool {
        self.jobs.contains_key(id)
    }
    pub(super) fn url(&self, id: &str) -> Option<&str> {
        self.jobs.get(id).map(|j| j.url.as_str())
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Registry {
    places: BTreeMap<String, Place>,
    assets: BTreeSet<Uuid>,
}
impl Registry {
    pub(super) fn len(&self) -> usize {
        self.places.len()
    }
    pub(super) fn catalog(&self) -> impl Serialize + '_ {
        self.places.values().map(|p| &p.visual).collect::<Vec<_>>()
    }
    pub(super) fn add(&mut self, extension: &Extension) {
        for place in &extension.additions {
            self.assets.insert(place.asset);
            self.places.insert(place.visual.id.clone(), place.clone());
        }
    }
}
