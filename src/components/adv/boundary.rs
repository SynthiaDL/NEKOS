mod cast;
mod catalog;
pub use catalog::Catalog;
use std::sync::Arc;
mod direction;
mod protocol;
mod scenery;
#[cfg(test)]
mod tests;
use super::{Selection, turn_pages};
use crate::components::{
    context::StoryContext,
    error::{Error, Result},
    persistence,
};
pub use cast::{IdleFrame, IdlePortrait, IdleTimelines, Installation, Portraits};
pub use direction::{
    Action, Camera, Cue, Directed, Direction, DirectionExpression, DirectionFrame, DirectionSlot,
    line_dialogue,
};
use nekos_contracts::{persistence::Document, state::Unchecked};
use nekos_inference::types::SchemaValue;
pub use protocol::{Decision, Protocol, Rejection, Scope};
pub(super) use scenery::expanded_schema;
pub use scenery::{Cache, Job, Painting, Policy};
pub(crate) use scenery::{CacheSnapshot, ImageLease, ImageReference};
use scenery::{EXPANDED, ExpandedTrack, Extension, Registry};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, num::NonZeroUsize};

const KIND: &str = "nekos.adv.backgrounds";
const VERSION: u32 = 2;
const UNLISTED: &str = "unlisted";

/// Bounded ADV protocol correction budget and instruction prompt.
///
/// ```compile_fail
/// use nekos::components::adv::{Repair, Settings};
/// use std::num::NonZeroUsize;
/// fn unchecked_rejected() {
///     let repair = Repair::new(NonZeroUsize::MIN, "fix".into());
///     let _ = Settings::new("select".into(), repair);
/// }
/// ```
#[derive(Clone)]
pub struct Repair<State = Unchecked> {
    attempts: NonZeroUsize,
    instruction: String,
    _state: State,
}

impl Repair {
    pub fn new(attempts: NonZeroUsize, instruction: String) -> Self {
        Self {
            attempts,
            instruction,
            _state: Unchecked,
        }
    }
    pub(crate) fn check_budget(attempts: NonZeroUsize) -> Result<()> {
        if attempts.get() > 3 {
            return Err(Error::InvalidConfiguration(
                "protocol_repair_attempts must be in 1..=3".into(),
            ));
        }
        Ok(())
    }
    pub fn check(self) -> Result<Repair<Checked>> {
        Self::check_budget(self.attempts)?;
        if self.instruction.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "protocol_correction_file must not be blank".into(),
            ));
        }
        Ok(Repair {
            attempts: self.attempts,
            instruction: self.instruction,
            _state: Checked,
        })
    }
}

impl Repair<Checked> {
    pub fn attempts(&self) -> usize {
        self.attempts.get()
    }
    pub fn instruction(&self) -> &str {
        &self.instruction
    }
}

#[derive(Clone)]
pub struct Settings<State = Unchecked> {
    instructions: String,
    repair: Repair<Checked>,
    painting: Option<std::sync::Arc<Painting<Checked>>>,
    _state: State,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Checked;

#[derive(Clone)]
pub struct Binding<C> {
    settings: Settings<Checked>,
    pub client: C,
    pub(crate) director: Option<Director<C>>,
    image_client:
        Option<std::sync::Arc<nekos_inference::backends::codex_app_server::images::ImageClient>>,
}

#[derive(Clone)]
pub struct Director<C> {
    pub(crate) history_turns: NonZeroUsize,
    pub(crate) client: C,
    pub(crate) portraits: std::sync::Arc<Portraits>,
    pub(crate) instructions: String,
    pub(crate) repair: Repair<Checked>,
}

impl Director<()> {
    pub(crate) fn check_history_turns(turns: NonZeroUsize) -> Result<()> {
        if turns.get() > 16 {
            return Err(Error::InvalidConfiguration(
                "history_turns must be in 1..=16".into(),
            ));
        }
        Ok(())
    }
}

impl<C> Director<C> {
    pub fn client(&self) -> &C {
        &self.client
    }

    pub fn repair(&self) -> &Repair<Checked> {
        &self.repair
    }

    pub fn portraits(&self) -> &std::sync::Arc<Portraits> {
        &self.portraits
    }

    pub(super) fn instructions(&self) -> &str {
        &self.instructions
    }
}

fn check_instructions(instructions: String, field: &str) -> Result<String> {
    if instructions.trim().is_empty() {
        return Err(Error::InvalidConfiguration(format!(
            "{field} must not be blank"
        )));
    }
    Ok(instructions)
}

impl Settings {
    pub fn new(instructions: String, repair: Repair<Checked>) -> Self {
        Self {
            instructions,
            repair,
            painting: None,
            _state: Unchecked,
        }
    }
    #[must_use]
    pub fn with_painting(mut self, painting: Painting<Checked>) -> Self {
        self.painting = Some(std::sync::Arc::new(painting));
        self
    }
    pub fn bind<C>(self, client: C) -> Result<Binding<C>> {
        let instructions = check_instructions(self.instructions, "adv.instructions_file")?;
        Ok(Binding {
            settings: Settings {
                instructions,
                repair: self.repair,
                painting: self.painting,
                _state: Checked,
            },
            client,
            director: None,
            image_client: None,
        })
    }
}

impl<C> Binding<C> {
    pub fn with_direction(
        mut self,
        history_turns: NonZeroUsize,
        client: C,
        instructions: String,
        repair: Repair<Checked>,
        portraits: std::sync::Arc<Portraits>,
    ) -> Result<Self> {
        Director::check_history_turns(history_turns)?;
        let instructions = check_instructions(instructions, "adv.direction.instructions_file")?;
        self.director = Some(Director {
            history_turns,
            client,
            portraits,
            instructions,
            repair,
        });
        Ok(self)
    }
    pub fn painting(&self) -> Option<&std::sync::Arc<Painting<Checked>>> {
        self.settings.painting.as_ref()
    }
    pub fn direction(&self) -> Option<&Director<C>> {
        self.director.as_ref()
    }
    pub fn with_instructions(mut self, instructions: String) -> Result<Self> {
        self.settings.instructions = check_instructions(instructions, "adv.instructions_file")?;
        Ok(self)
    }
    pub fn with_direction_instructions(mut self, instructions: String) -> Result<Self> {
        let instructions = check_instructions(instructions, "adv.direction.instructions_file")?;
        let director = self
            .director
            .as_mut()
            .ok_or_else(|| Error::InvalidConfiguration("adv.direction is disabled".into()))?;
        director.instructions = instructions;
        Ok(self)
    }
    #[must_use]
    pub fn without_direction(mut self) -> Self {
        self.director = None;
        self
    }
    pub fn prepare_images(
        mut self,
        binary: nekos_inference::backends::environment::PreparedEnvironment,
        policy: nekos_inference::ContextLimitPolicy,
    ) -> crate::config::Result<Self> {
        let paint = self.painting().ok_or_else(|| {
            crate::config::Error::InvalidConfiguration("image generation is disabled".into())
        })?;
        self.image_client = Some(std::sync::Arc::new(
            nekos_inference::backends::codex_app_server::images::ImageClient::prepare(
                binary,
                paint.model().into(),
                paint.effort().into(),
                policy,
            )?,
        ));
        Ok(self)
    }
    pub(crate) fn image_client(
        &self,
    ) -> Option<&nekos_inference::backends::codex_app_server::images::ImageClient> {
        self.image_client.as_deref()
    }
    pub fn repair(&self) -> &Repair<Checked> {
        &self.settings.repair
    }
    pub(super) fn instructions(&self) -> &str {
        &self.settings.instructions
    }
    pub(crate) fn try_map<D, E>(
        self,
        mut f: impl FnMut(&'static str, C) -> std::result::Result<D, E>,
    ) -> std::result::Result<Binding<D>, E> {
        Ok(Binding {
            settings: self.settings,
            client: f("adv.client", self.client)?,
            director: match self.director {
                None => None,
                Some(d) => Some(Director {
                    history_turns: d.history_turns,
                    client: f("adv.direction.client", d.client)?,
                    instructions: d.instructions,
                    repair: d.repair,
                    portraits: d.portraits,
                }),
            },
            image_client: self.image_client,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Change {
    page: usize,
    background: String,
    #[serde(deserialize_with = "Narrative::from_text")]
    narrative: Narrative,
}

// The model describes continuity. Only the host can resolve actual camera
// relationships, including local variants and first-page changes of room.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, schemars::JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Narrative {
    Continuous,
    Light,
    Door,
    Travel,
    Skip,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Transition {
    Gradual,
    Light,
    Cut,
    Door,
    Travel,
    Skip,
}

impl Narrative {
    // The stored record has the same string-only contract as the model
    // schema. Serde's enum decoder also accepts externally tagged objects.
    fn from_text<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        use serde::de::IntoDeserializer;
        Self::deserialize(String::deserialize(deserializer)?.into_deserializer())
    }

    fn resolve(
        self,
        same_image: bool,
        from: Option<&catalog::Camera>,
        to: Option<&catalog::Camera>,
    ) -> std::result::Result<Option<Transition>, &'static str> {
        if same_image && self != Self::Skip {
            return Err("仅明确跳时可重复设置当前背景");
        }
        let (Some(from), Some(to)) = (from, to) else {
            return if self == Self::Continuous {
                Ok(None)
            } else {
                Err("起图或目标为 unlisted 时只能用 continuous")
            };
        };
        Ok(Some(match self {
            Self::Skip => Transition::Skip,
            Self::Continuous if from.base == to.base => Transition::Gradual,
            Self::Continuous => Transition::Cut,
            Self::Light if from.base == to.base => Transition::Light,
            Self::Light => return Err("light 要求同机位的不同环境图"),
            Self::Door | Self::Travel if from.site == to.site => {
                return Err("door 和 travel 要求不同地点");
            }
            Self::Door => Transition::Door,
            Self::Travel => Transition::Travel,
        }))
    }
}

impl Transition {
    fn label(self) -> &'static str {
        match self {
            Self::Gradual => "渐变",
            Self::Light => "灯光骤变",
            Self::Cut => "直切",
            Self::Door => "过门短淡黑",
            Self::Travel => "换地点淡黑",
            Self::Skip => "跳时慢淡黑",
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Answer {
    changes: Vec<Change>,
}

pub(super) fn schema() -> serde_json::Result<serde_json::Value> {
    serde_json::to_value(schemars::schema_for!(Answer))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum Data {
    Selected {
        start: String,
        input_pages: usize,
        pages: usize,
        changes: Vec<Change>,
    },
    Unavailable {},
}

#[derive(Clone, Debug, Serialize)]
#[serde(transparent)]
pub struct Track<State = Unchecked> {
    data: Data,
    #[serde(skip)]
    extension: Option<Extension>,
    #[serde(skip)]
    direction: Option<direction::Record>,
    #[serde(skip)]
    state: State,
}
#[derive(Clone, Debug)]
pub struct Resolved {
    assets: Arc<Catalog>,
    transitions: Vec<Option<Transition>>,
}
pub type CheckedTrack = Track<Resolved>;

impl Track {
    fn check(
        mut self,
        assets: &Arc<Catalog>,
        expected: &str,
        registry: &Registry,
        input_count: usize,
        total: usize,
    ) -> std::result::Result<CheckedTrack, &'static str> {
        let mut transitions = Vec::new();
        if let Data::Selected {
            start,
            input_pages,
            pages,
            changes,
        } = &self.data
        {
            if start != expected
                || *input_pages != input_count
                || *pages != total
                || total <= input_count
            {
                return Err("起图或分页与本轮不符");
            }
            if let Some(ext) = &mut self.extension {
                ext.resolve(registry, assets, start, changes)?;
            }
            // A private start displaced on page one has no job this turn.
            // Consult the checked ancestor registry only for open-catalog tracks.
            let mut from = if self.extension.is_some() {
                registry.camera(assets, start).map(AsRef::as_ref)
            } else {
                assets.image(start).map(|image| image.camera.as_ref())
            };
            if start != UNLISTED && from.is_none() {
                return Err("未知起图");
            }
            transitions.resize(total, None);
            let mut last = 0;
            let mut current = start.as_str();
            for change in changes {
                if change.page <= last || change.page > total {
                    return Err("换景页码越界、重复或乱序");
                }
                let to = assets
                    .image(&change.background)
                    .map(|image| image.camera.as_ref())
                    .or_else(|| self.extension.as_ref()?.camera(&change.background));
                if change.background != UNLISTED && to.is_none() {
                    return Err("未知目标背景");
                }
                transitions[change.page - 1] =
                    change
                        .narrative
                        .resolve(change.background == current, from, to)?;
                last = change.page;
                current = &change.background;
                from = to;
            }
        }
        Ok(Track {
            data: self.data,
            extension: self.extension,
            direction: self.direction,
            state: Resolved {
                assets: assets.clone(),
                transitions,
            },
        })
    }
}

impl Selection<'_> {
    pub fn accept(
        &self,
        value: serde_json::Value,
        schema: &serde_json::Value,
    ) -> crate::Result<(CheckedTrack, Option<String>)> {
        // The optional batch can never authorize a location or an image on its
        // own after rejection. Reconstruct and validate the entire actual route,
        // including its quota, references and privacy, before committing it.
        match self.checked_track(value.clone(), schema) {
            Ok(track) => Ok((track, None)),
            Err(error) if self.painting.is_some() => {
                let Some(route) = scenery::Expanded::arrivals_only(value, self.start) else {
                    return Err(error);
                };
                let track = self.checked_track(route, schema)?;
                Ok((
                    track,
                    Some(format!("本轮未采用地点预测，已保留实际判景。{error:#}")),
                ))
            }
            Err(error) => Err(error),
        }
    }
    fn checked_track(
        &self,
        value: serde_json::Value,
        schema: &serde_json::Value,
    ) -> crate::Result<CheckedTrack> {
        let checked = SchemaValue::new(value).check(schema, "adv_selection")?;
        let (changes, extension) = if let Some(paint) = self.painting {
            let expanded: scenery::Expanded = checked.decode()?;
            let (changes, extension) = expanded.into_extension(paint.policy(), self.timeline)?;
            (changes, Some(extension))
        } else {
            let answer: Answer = checked.decode()?;
            (answer.changes, None)
        };
        let data = Data::Selected {
            start: self.start.into(),
            input_pages: self.input_pages,
            pages: self.page_count,
            changes,
        };
        let track = Track {
            data,
            extension,
            direction: None,
            state: Unchecked,
        }
        .check(
            &self.timeline.assets,
            self.start,
            &self.timeline.registry,
            self.input_pages,
            self.page_count,
        )
        .map_err(|reason| Error::InvalidModelOutput(reason.into()))?;
        if track.jobs().any(|job| !job.permits_player(self.viewpoint)) {
            return Err(Error::InvalidModelOutput("空景包含主控名".into()).into());
        }
        Ok(track)
    }
}

impl CheckedTrack {
    pub(crate) fn documents(&self) -> persistence::Result<Vec<Document>> {
        let mut docs = vec![self.background_document()?];
        if let Some(record) = &self.direction {
            docs.push(Document::encode(
                direction::KIND,
                direction::VERSION,
                record,
            )?);
        }
        Ok(docs)
    }
    fn background_document(&self) -> persistence::Result<Document> {
        if let Some(extension) = &self.extension {
            return Ok(Document::encode(
                EXPANDED,
                scenery::VERSION,
                &ExpandedTrack {
                    route: self.data.clone(),
                    locations: extension.clone(),
                },
            )?);
        }
        Ok(Document::encode(KIND, VERSION, self)?)
    }
    pub fn jobs(&self) -> impl Iterator<Item = &Job> {
        self.extension.iter().flat_map(Extension::jobs)
    }
    pub fn details(&self) -> serde_json::Value {
        let mut value = self.background_details();
        value["transitions"] = serde_json::json!(self.transitions());
        if let Some(record) = &self.direction {
            value["direction"] = serde_json::json!(record);
        }
        value
    }
    fn background_details(&self) -> serde_json::Value {
        if let Some(extension) = &self.extension {
            serde_json::json!({"route":self.data,"locations":extension})
        } else {
            serde_json::json!(self.data)
        }
    }
    fn end(&self) -> &str {
        match &self.data {
            Data::Selected { start, changes, .. } => {
                changes.last().map_or(start, |c| &c.background)
            }
            Data::Unavailable {} => UNLISTED,
        }
    }
    pub fn backgrounds(&self) -> Option<Vec<Option<&str>>> {
        let Data::Selected {
            start,
            pages,
            changes,
            ..
        } = &self.data
        else {
            return None;
        };
        let mut frames = Vec::with_capacity(*pages);
        let mut current = self.url(start);
        for change in changes {
            frames.resize(change.page - 1, current);
            current = self.url(&change.background);
        }
        frames.resize(*pages, current);
        Some(frames)
    }
    pub fn transitions(&self) -> Option<&[Option<Transition>]> {
        match self.data {
            Data::Selected { .. } => Some(&self.state.transitions),
            Data::Unavailable {} => None,
        }
    }
    fn url(&self, id: &str) -> Option<&str> {
        self.state
            .assets
            .image(id)
            .map(|i| i.url.as_str())
            .or_else(|| self.extension.as_ref()?.url(id))
    }
    pub fn summary(&self) -> String {
        let mut summary = self.background_summary();
        if let Some(record) = &self.direction {
            summary.push('。');
            summary.push_str(&record.summary());
        }
        summary
    }
    fn background_summary(&self) -> String {
        let Data::Selected {
            start,
            pages,
            changes,
            ..
        } = &self.data
        else {
            return "判景不可用，本轮使用中性底色".into();
        };
        let mut summary = format!("共 {pages} 页，起图 {start}，换景 {} 次", changes.len());
        for change in changes {
            use std::fmt::Write;
            let _ = write!(summary, "，第 {} 页 → {}", change.page, change.background);
            if let Some(transition) = self.state.transitions[change.page - 1] {
                let _ = write!(summary, "（{}）", transition.label());
            }
        }
        if let Some(extension) = &self.extension {
            extension.summarize(&mut summary);
        }
        summary
    }
}

// Exact per-turn documents, never the latest record from a different branch.
// A gap (including an old save) clears continuity until a new positive sighting.
#[derive(Clone, Debug)]
pub struct Timeline {
    pub(super) assets: Arc<Catalog>,
    tracks: BTreeMap<String, CheckedTrack>,
    blocking: direction::Blocking,
    registry: Registry,
    visible: std::collections::BTreeSet<uuid::Uuid>,
    predicted: std::collections::BTreeSet<uuid::Uuid>,
}

impl Timeline {
    pub fn new(assets: Arc<Catalog>) -> Self {
        Self {
            assets,
            tracks: BTreeMap::new(),
            blocking: direction::Blocking::default(),
            registry: Registry::default(),
            visible: std::collections::BTreeSet::new(),
            predicted: std::collections::BTreeSet::new(),
        }
    }
    pub fn opening_background(&self, scene: Option<&str>) -> Option<&str> {
        self.assets.opening_background(scene)
    }
    pub fn background_urls(&self) -> impl Iterator<Item = &str> {
        self.assets.urls()
    }
    pub fn get(&self, id: &str) -> Option<&CheckedTrack> {
        self.tracks.get(id)
    }
    pub fn arrived(&self, id: uuid::Uuid) -> bool {
        self.visible.contains(&id)
    }
    pub(crate) fn image_ids(&self, predictions: bool) -> impl Iterator<Item = uuid::Uuid> + '_ {
        self.visible
            .iter()
            .chain(self.predicted.iter().filter(move |_| predictions))
            .copied()
    }
    pub(super) fn registry_len(&self) -> usize {
        self.registry.len()
    }
    pub(super) fn catalog(&self) -> impl Serialize + '_ {
        self.registry.catalog()
    }
    pub(super) fn start(&self, story: &StoryContext, expanded: bool) -> Option<&str> {
        let first = self.assets.opening(story.session.scene_id.as_deref())?;
        let last = story.transcript.last().map_or(first, |row| {
            self.get(&row.turn.id).map_or(UNLISTED, CheckedTrack::end)
        });
        Some(if expanded || self.assets.image(last).is_some() {
            last
        } else {
            UNLISTED
        })
    }
    pub fn insert(&mut self, id: String, track: CheckedTrack) {
        self.remember_direction(&track);
        if let Some(extension) = &track.extension {
            self.registry.add(extension);
            // Only checked jobs from the committed ancestor chain contribute
            // permissions. A later forecast cannot undo an actual arrival.
            for job in extension.jobs() {
                let asset = job.id();
                if job.predicted() {
                    if !self.arrived(asset) {
                        self.predicted.insert(asset);
                    }
                } else {
                    self.predicted.remove(&asset);
                    self.visible.insert(asset);
                }
            }
        }
        self.tracks.insert(id, track);
    }
    pub(crate) async fn load(
        assets: &Arc<Catalog>,
        storage: &nekos_storage::Storage,
        story: &StoryContext,
    ) -> persistence::Result<Self> {
        let mut timeline = Self::new(assets.clone());
        let ids = story
            .transcript
            .iter()
            .map(|t| t.turn.id.clone())
            .collect::<Vec<_>>();
        let mut docs = storage.documents_at_turns(&ids, KIND).await?;
        let mut expanded = storage.documents_at_turns(&ids, EXPANDED).await?;
        let mut directions = storage.documents_at_turns(&ids, direction::KIND).await?;
        let first = assets.opening(story.session.scene_id.as_deref());
        let mut expected = first.unwrap_or(UNLISTED).to_owned();
        for row in &story.transcript {
            let invalid = |reason: &str| {
                persistence::Error::InvalidStoredDocument(format!(
                    "{KIND} {}: {reason}",
                    row.turn.id
                ))
            };
            let direction = directions
                .remove(&row.turn.id)
                .map(|doc| doc.decode::<direction::Record>(direction::VERSION))
                .transpose()?;
            let (data, extension) = match (docs.remove(&row.turn.id), expanded.remove(&row.turn.id))
            {
                (None, None) => {
                    timeline.blocking.clear();
                    if direction.is_some() {
                        return Err(invalid("立绘分镜缺少配套判景记录"));
                    }
                    expected = UNLISTED.into();
                    continue;
                }
                (Some(_), Some(_)) => return Err(invalid("重复的换景记录")),
                (Some(doc), None) => {
                    if assets.image(&expected).is_none() {
                        expected = UNLISTED.into();
                    }
                    (doc.decode(VERSION)?, None)
                }
                (None, Some(doc)) => {
                    let expanded: ExpandedTrack = doc.decode(scenery::VERSION)?;
                    if !matches!(expanded.route, Data::Selected { .. }) {
                        return Err(invalid("无效的地点记录"));
                    }
                    (expanded.route, Some(expanded.locations))
                }
            };
            if first.is_none() {
                return Err(invalid("场景未绑定背景目录"));
            }
            let (input, pages) = turn_pages(&row.turn.user_input, &row.narrative);
            if let Some(record) = &direction {
                record.check(&assets.cast, input, &pages).map_err(invalid)?;
            }
            let track = Track {
                data,
                extension,
                direction,
                state: Unchecked,
            }
            .check(assets, &expected, &timeline.registry, input, pages.len())
            .map_err(invalid)?;
            expected = track.end().into();
            timeline.insert(row.turn.id.clone(), track);
        }
        Ok(timeline)
    }
}
