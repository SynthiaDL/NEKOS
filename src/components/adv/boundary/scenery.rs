use super::{Catalog, Change, Checked, Data, Error, Result, Timeline, Unchecked, catalog::Camera};
pub(crate) use cache::{CacheSnapshot, ImageLease};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::{NonZeroU64, NonZeroUsize},
    sync::Arc,
};
use uuid::Uuid;
mod cache;
pub use cache::Cache;

pub(super) const EXPANDED: &str = "nekos.adv.scenery";
pub(super) const VERSION: u32 = 3;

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
        let v = &job.location.place.visual;
        let mut data = serde_json::json!({"mode":v.mode,"space":v.space,"condition":v.condition});
        if let Some(source) = job.location.angle_source() {
            if let Some(view) = source.view() {
                data["reference_view"] = view.into();
            }
            // Preserve the original spatial anchors across successive turns
            // without copying every intermediate camera into the prompt.
            if let Some(original) = source.ancestors().last().and_then(Source::view)
                && Some(original) != source.view()
            {
                data["original_view"] = original.into();
            }
        }
        format!("{}\n\n{data}", self.instructions)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Mode {
    NewPlace,
    NewAngle,
    Variation,
}

fn nullable_text(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    <Option<String> as schemars::JsonSchema>::json_schema(generator)
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Visual {
    id: String,
    title: String,
    mode: Mode,
    #[serde(deserialize_with = "Option::deserialize")]
    #[schemars(required, schema_with = "nullable_text")]
    reference: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    #[schemars(required, schema_with = "nullable_text")]
    space: Option<String>,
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
        let fields = [(&self.title, 48), (&self.condition, 60)];
        for (text, max) in fields
            .into_iter()
            .chain(self.space.iter().map(|s| (s, 240)))
        {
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

// A first-page change means the opening image is never shown.
fn arrivals<'a>(start: &'a str, changes: &'a [Change]) -> impl Iterator<Item = &'a str> {
    changes
        .first()
        .is_none_or(|change| change.page > 1)
        .then_some(start)
        .into_iter()
        .chain(changes.iter().map(|change| change.background.as_str()))
}

impl Expanded {
    // Only for a rejected model reply. Changes are authoritative: drop only
    // definitions exclusively named by `predictions`, keeping every arrival,
    // orphan, duplicate, or malformed entry so ordinary checks still reject
    // an ambiguous or broken route.
    pub(super) fn arrivals_only(
        mut reply: serde_json::Value,
        start: &str,
    ) -> Option<serde_json::Value> {
        let object = reply.as_object_mut()?;
        let raw_predictions = object.get("predictions")?;
        if let Some(items) = raw_predictions.as_array() {
            if items.is_empty() {
                return None;
            }
            let predicted: BTreeSet<String> = items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect();
            let changes = Vec::<Change>::deserialize(object.get("changes")?).ok()?;
            let shown = arrivals(start, &changes).collect::<BTreeSet<_>>();
            object
                .get_mut("additions")?
                .as_array_mut()?
                .retain(|place| {
                    !place
                        .get("id")
                        .and_then(|id| id.as_str())
                        .is_some_and(|id| predicted.contains(id) && !shown.contains(id))
                });
        }
        object.insert("predictions".into(), serde_json::json!([]));
        Some(reply)
    }

    pub(super) fn into_extension(
        self,
        policy: &Policy<Checked>,
        timeline: &Timeline,
    ) -> Result<(Vec<Change>, Extension)> {
        let policy = &policy.limits;
        if self.additions.len()
            > policy.max_new.get().min(
                policy
                    .max_places
                    .get()
                    .saturating_sub(timeline.registry.len()),
            )
            || self.predictions.len() > policy.max_new.get()
            || (!policy.predict && !self.predictions.is_empty())
        {
            return Err(Error::InvalidModelOutput("超出地点或预测预算".into()));
        }
        // Charge the raw list against the limit first. An exact catalog hit
        // already has an image, so it needs neither a job nor a branch grant.
        // Normalize only model replies, never records read back from storage.
        let mut predictions = self.predictions;
        predictions.retain(|id| timeline.assets.image(id).is_none());
        let additions = self
            .additions
            .into_iter()
            .map(|mut visual| {
                // A model may refer to the currently displayed variation.
                // Persist only the canonical image ID for the camera.
                if let Some(id) = &mut visual.reference {
                    *id = timeline
                        .registry
                        .camera(&timeline.assets, id)
                        .ok_or_else(|| Error::InvalidModelOutput("未登记的参考背景".into()))?
                        .base
                        .clone();
                }
                Ok(Place {
                    visual,
                    asset: Uuid::now_v7(),
                })
            })
            .collect::<Result<_>>()?;
        Ok((
            self.changes,
            Extension {
                additions,
                predictions,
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

#[derive(Clone)]
pub(crate) enum ImageReference {
    Builtin(Arc<[u8]>),
    Local(Uuid),
}

impl std::fmt::Debug for ImageReference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Builtin(bytes) => f.debug_tuple("Builtin").field(&bytes.len()).finish(),
            Self::Local(id) => f.debug_tuple("Local").field(id).finish(),
        }
    }
}

// This graph is built only from checked ancestors on the current branch.
// Sharing each node avoids copying source chains into every later job.
#[derive(Debug)]
struct Source {
    image: ImageReference,
    camera: Arc<Camera>,
    previous: Option<Arc<Location>>,
}

impl Source {
    fn view(&self) -> Option<&str> {
        // A local base's space is its checked empty-scene description.
        // Built-in space labels can name residents and are selection-only.
        match &self.image {
            ImageReference::Builtin(_) => self.camera.view.as_deref(),
            ImageReference::Local(_) => Some(&self.camera.space),
        }
    }

    fn ancestors(&self) -> impl Iterator<Item = &Source> {
        std::iter::successors(Some(self), |s| s.previous.as_ref()?.source.as_ref()).skip(1)
    }
}

#[derive(Debug)]
struct Location {
    place: Place,
    camera: Arc<Camera>,
    source: Option<Source>,
}

impl Location {
    fn angle_source(&self) -> Option<&Source> {
        match self.place.visual.mode {
            Mode::NewAngle => self.source.as_ref(),
            Mode::NewPlace | Mode::Variation => None,
        }
    }

    fn resolve(
        place: &Place,
        registry: &Registry,
        catalog: &Catalog,
    ) -> std::result::Result<Self, &'static str> {
        let v = &place.visual;
        v.check()?;
        let new_camera = |site: &str, space: &str| {
            Arc::new(Camera {
                site: site.into(),
                base: v.id.clone(),
                space: space.into(),
                view: None,
            })
        };
        let (camera, source) = match (v.mode, v.reference.as_deref(), v.space.as_deref()) {
            (Mode::NewPlace, None, Some(space)) => (new_camera(&v.id, space), None),
            (Mode::NewAngle, Some(id), Some(space)) => {
                let source = registry.source(catalog, id)?;
                (new_camera(&source.camera.site, space), Some(source))
            }
            (Mode::Variation, Some(id), None) => {
                let source = registry.source(catalog, id)?;
                (source.camera.clone(), Some(source))
            }
            _ => return Err("出图类型与参考背景或空间说明不匹配"),
        };
        Ok(Self {
            place: place.clone(),
            camera,
            source,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    location: Arc<Location>,
    predicted: bool,
    url: String,
}
impl Job {
    pub fn image_url(id: Uuid) -> String {
        format!("/api/adv/{id}")
    }
    pub fn id(&self) -> Uuid {
        self.location.place.asset
    }
    pub(crate) fn reference(&self) -> Option<&ImageReference> {
        self.location.source.as_ref().map(|s| &s.image)
    }
    pub(crate) fn reference_id(&self) -> Option<&str> {
        self.location.place.visual.reference.as_deref()
    }
    pub fn predicted(&self) -> bool {
        self.predicted
    }
    pub(crate) fn permits_player(&self, player: &str) -> bool {
        player.is_empty()
            || std::iter::successors(Some(self.location.as_ref()), |p| {
                p.source.as_ref()?.previous.as_deref()
            })
            .all(|p| {
                let visual = &p.place.visual;
                !visual
                    .space
                    .as_ref()
                    .is_some_and(|space| space.contains(player))
                    && !visual.condition.contains(player)
                    && !p
                        .angle_source()
                        .and_then(Source::view)
                        .is_some_and(|view| view.contains(player))
            })
    }
    pub fn title(&self) -> &str {
        &self.location.place.visual.title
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
        catalog: &Catalog,
        start: &str,
        changes: &[Change],
    ) -> std::result::Result<(), &'static str> {
        let mut fresh = BTreeMap::new();
        let mut assets = BTreeSet::new();
        for place in &self.additions {
            let location = Location::resolve(place, registry, catalog)?;
            let id = &place.visual.id;
            if place.asset.get_version_num() != 7
                || place.asset.get_variant() != uuid::Variant::RFC4122
                || registry.assets.contains(&place.asset)
                || !assets.insert(place.asset)
                || registry.places.contains_key(id)
                || fresh.insert(id.as_str(), Arc::new(location)).is_some()
            {
                return Err("地点或图片标识重复");
            }
        }
        let mut targets = arrivals(start, changes)
            .filter(|id| id.starts_with("local-"))
            .map(|id| (id, false))
            .collect::<BTreeMap<_, _>>();
        for id in &self.predictions {
            if targets.insert(id.as_str(), true).is_some() {
                return Err("预测重复或已实际到达");
            }
        }
        if !fresh.keys().all(|id| targets.contains_key(id)) {
            return Err("新增地点未引用");
        }
        for (id, predicted) in targets {
            let location =
                registry
                    .places
                    .get(id)
                    .or_else(|| fresh.get(id))
                    .ok_or(if predicted {
                        "预测引用了未登记的地点"
                    } else {
                        "画面引用了未登记的地点"
                    })?;
            self.jobs.insert(
                id.into(),
                Job {
                    location: location.clone(),
                    predicted,
                    url: Job::image_url(location.place.asset),
                },
            );
        }
        Ok(())
    }
    pub(super) fn jobs(&self) -> impl Iterator<Item = &Job> {
        self.jobs.values()
    }
    pub(super) fn camera(&self, id: &str) -> Option<&Camera> {
        self.jobs
            .get(id)
            .filter(|job| !job.predicted)
            .map(|job| job.location.camera.as_ref())
    }
    pub(super) fn url(&self, id: &str) -> Option<&str> {
        self.jobs.get(id).map(|j| j.url.as_str())
    }
    pub(super) fn summarize(&self, summary: &mut String) {
        use std::fmt::Write;
        for place in &self.additions {
            let v = &place.visual;
            let kind = match v.mode {
                Mode::NewPlace => "新地点",
                Mode::NewAngle => "新机位",
                Mode::Variation => "环境差分",
            };
            let usage = if self.jobs[&v.id].predicted() {
                "预测"
            } else {
                "新增"
            };
            let _ = write!(summary, "，{usage}{kind} {}", v.id);
            if let Some(id) = &v.reference {
                let _ = write!(summary, "（底图 {id}）");
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Registry {
    places: BTreeMap<String, Arc<Location>>,
    assets: BTreeSet<Uuid>,
}
impl Registry {
    pub(super) fn len(&self) -> usize {
        self.places.len()
    }
    pub(super) fn catalog(&self) -> impl Serialize + '_ {
        self.places
            .values()
            .map(|p| {
                let v = &p.place.visual;
                p.camera.entry(&v.id, &v.title, &v.condition, true)
            })
            .collect::<Vec<_>>()
    }
    pub(super) fn camera<'a>(&'a self, catalog: &'a Catalog, id: &str) -> Option<&'a Arc<Camera>> {
        self.places
            .get(id)
            .map(|p| &p.camera)
            .or_else(|| catalog.image(id).map(|i| &i.camera))
    }
    fn source(&self, catalog: &Catalog, id: &str) -> std::result::Result<Source, &'static str> {
        let camera = self.camera(catalog, id).ok_or("未登记的参考背景")?;
        if camera.base != id {
            return Err("参考背景不是该机位底图");
        }
        let previous = self.places.get(id);
        let image = if let Some(local) = previous {
            ImageReference::Local(local.place.asset)
        } else {
            let bytes = catalog
                .image(id)
                .and_then(|i| catalog.background(&i.url))
                .ok_or("内置底图丢失")?;
            ImageReference::Builtin(bytes)
        };
        Ok(Source {
            image,
            camera: camera.clone(),
            previous: previous.cloned(),
        })
    }
    pub(super) fn add(&mut self, extension: &Extension) {
        for place in &extension.additions {
            self.assets.insert(place.asset);
            let id = &place.visual.id;
            self.places
                .insert(id.clone(), extension.jobs[id].location.clone());
        }
    }
}
