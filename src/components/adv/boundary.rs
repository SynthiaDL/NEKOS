mod scenery;
use super::{OPENINGS, Selection, image, paragraphs};
use crate::components::{
    context::StoryContext,
    error::{Error, Result},
    persistence,
};
use nekos_contracts::{persistence::Document, state::Unchecked};
use nekos_inference::types::SchemaValue;
pub(crate) use scenery::ImageLease;
pub(super) use scenery::expanded_schema;
pub use scenery::{Cache, Job, Painting, Policy};
use scenery::{EXPANDED, ExpandedTrack, Extension, Registry};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const KIND: &str = "nekos.adv.backgrounds";
const VERSION: u32 = 1;
const UNLISTED: &str = "unlisted";

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    Neutral,
    Abort,
}

#[derive(Clone)]
pub struct Settings<State = Unchecked> {
    instructions: String,
    failure: Failure,
    painting: Option<std::sync::Arc<Painting<Checked>>>,
    _state: State,
}

#[derive(Clone, Debug)]
pub struct Checked;

#[derive(Clone)]
pub struct Binding<C> {
    settings: Settings<Checked>,
    pub client: C,
    image_client:
        Option<std::sync::Arc<nekos_inference::backends::codex_app_server::images::ImageClient>>,
}

impl Settings {
    pub fn new(instructions: String, failure: Failure) -> Self {
        Self {
            instructions,
            failure,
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
        if self.instructions.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "adv.instructions_file must not be blank".into(),
            ));
        }
        Ok(Binding {
            settings: Settings {
                instructions: self.instructions,
                failure: self.failure,
                painting: self.painting,
                _state: Checked,
            },
            client,
            image_client: None,
        })
    }
}

impl<C> Binding<C> {
    pub fn painting(&self) -> Option<&std::sync::Arc<Painting<Checked>>> {
        self.settings.painting.as_ref()
    }
    pub fn prepare_images(
        mut self,
        env: &nekos_inference::backends::environment::CheckedCliEnvironment,
        bin: &str,
        policy: nekos_inference::ContextLimitPolicy,
    ) -> crate::config::Result<Self> {
        let paint = self.painting().ok_or_else(|| {
            crate::config::Error::InvalidConfiguration("image generation is disabled".into())
        })?;
        self.image_client = Some(std::sync::Arc::new(
            nekos_inference::backends::codex_app_server::images::ImageClient::prepare(
                env,
                bin,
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
    pub fn failure(&self) -> Failure {
        self.settings.failure
    }
    pub(super) fn instructions(&self) -> &str {
        &self.settings.instructions
    }
    pub(crate) fn try_map<D, E>(
        self,
        f: impl FnOnce(C) -> std::result::Result<D, E>,
    ) -> std::result::Result<Binding<D>, E> {
        Ok(Binding {
            settings: self.settings,
            client: f(self.client)?,
            image_client: self.image_client,
        })
    }
}

fn opening(scene: Option<&str>) -> Option<&'static str> {
    let scene = scene?;
    OPENINGS
        .iter()
        .find(|(key, _)| *key == scene)
        .map(|(_, id)| *id)
}

pub fn opening_background(scene: Option<&str>) -> Option<&'static str> {
    Some(image(opening(scene)?)?.url)
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Change {
    page: usize,
    background: String,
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
    _state: State,
}
pub type CheckedTrack = Track<Checked>;

impl Track {
    fn check(
        mut self,
        expected: &str,
        registry: &Registry,
        input_count: usize,
        total: usize,
    ) -> std::result::Result<CheckedTrack, &'static str> {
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
                ext.resolve(registry, start, changes)?;
            }
            let mut last = 0;
            let mut current = start.as_str();
            for change in changes {
                if change.page <= last || change.page > total {
                    return Err("换景页码越界、重复或乱序");
                }
                if change.background == current
                    || (change.background != UNLISTED
                        && image(&change.background).is_none()
                        && !self
                            .extension
                            .as_ref()
                            .is_some_and(|e| e.has(&change.background)))
                {
                    return Err("未知或重复的目标背景");
                }
                last = change.page;
                current = &change.background;
            }
        }
        Ok(Track {
            data: self.data,
            extension: self.extension,
            _state: Checked,
        })
    }
}

impl Selection<'_> {
    pub(crate) fn accept(
        self,
        value: serde_json::Value,
        schema: &serde_json::Value,
    ) -> crate::Result<CheckedTrack> {
        let checked = SchemaValue::new(value).check(schema, "adv_selection")?;
        let (changes, extension) = if let Some(paint) = self.painting {
            let expanded: scenery::Expanded = checked.decode()?;
            let (changes, extension) =
                expanded.into_extension(paint.policy(), self.timeline.registry.len())?;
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
            _state: Unchecked,
        }
        .check(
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
    pub(crate) fn unavailable() -> Self {
        Self {
            data: Data::Unavailable {},
            extension: None,
            _state: Checked,
        }
    }
    pub(crate) fn document(&self) -> persistence::Result<Document> {
        if let Some(extension) = &self.extension {
            return Ok(Document::encode(
                EXPANDED,
                VERSION,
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
    fn url(&self, id: &str) -> Option<&str> {
        image(id)
            .map(|i| i.url)
            .or_else(|| self.extension.as_ref()?.url(id))
    }
    pub fn summary(&self) -> String {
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
        }
        summary
    }
}

// Exact per-turn documents, never the latest record from a different branch.
// A gap (including an old save) clears continuity until a new positive sighting.
#[derive(Clone, Debug, Default)]
pub struct Timeline {
    tracks: BTreeMap<String, CheckedTrack>,
    registry: Registry,
    visible: std::collections::BTreeSet<uuid::Uuid>,
}

impl Timeline {
    pub fn get(&self, id: &str) -> Option<&CheckedTrack> {
        self.tracks.get(id)
    }
    pub fn permits(&self, id: uuid::Uuid) -> bool {
        self.visible.contains(&id)
    }
    pub(super) fn registry_len(&self) -> usize {
        self.registry.len()
    }
    pub(super) fn catalog(&self) -> impl Serialize + '_ {
        self.registry.catalog()
    }
    pub(super) fn start(&self, story: &StoryContext, expanded: bool) -> Option<&str> {
        let first = opening(story.session.scene_id.as_deref())?;
        let last = story.transcript.last().map_or(first, |row| {
            self.get(&row.turn.id).map_or(UNLISTED, CheckedTrack::end)
        });
        Some(if expanded || image(last).is_some() {
            last
        } else {
            UNLISTED
        })
    }
    pub(crate) fn insert(&mut self, id: String, track: CheckedTrack) {
        if let Some(extension) = &track.extension {
            self.registry.add(extension);
            self.visible
                .extend(extension.jobs().filter(|job| !job.predicted()).map(Job::id));
        }
        self.tracks.insert(id, track);
    }
    pub(crate) async fn load(
        storage: &nekos_storage::Storage,
        story: &StoryContext,
    ) -> persistence::Result<Self> {
        let mut timeline = Self::default();
        let ids = story
            .transcript
            .iter()
            .map(|t| t.turn.id.clone())
            .collect::<Vec<_>>();
        let mut docs = storage.documents_at_turns(&ids, KIND).await?;
        let mut expanded = storage.documents_at_turns(&ids, EXPANDED).await?;
        let first = opening(story.session.scene_id.as_deref());
        let mut expected = first.unwrap_or(UNLISTED).to_owned();
        for row in &story.transcript {
            let invalid = |reason: &str| {
                persistence::Error::InvalidStoredDocument(format!(
                    "{KIND} {}: {reason}",
                    row.turn.id
                ))
            };
            let (data, extension) = match (docs.remove(&row.turn.id), expanded.remove(&row.turn.id))
            {
                (None, None) => {
                    expected = UNLISTED.into();
                    continue;
                }
                (Some(_), Some(_)) => return Err(invalid("重复的换景记录")),
                (Some(doc), None) => {
                    if image(&expected).is_none() {
                        expected = UNLISTED.into();
                    }
                    (doc.decode(VERSION)?, None)
                }
                (None, Some(doc)) => {
                    let expanded: ExpandedTrack = doc.decode(VERSION)?;
                    if !matches!(expanded.route, Data::Selected { .. }) {
                        return Err(invalid("无效的地点记录"));
                    }
                    (expanded.route, Some(expanded.locations))
                }
            };
            if first.is_none() {
                return Err(invalid("场景未绑定背景目录"));
            }
            let input = paragraphs(&row.turn.user_input).len();
            let track = Track {
                data,
                extension,
                _state: Unchecked,
            }
            .check(
                &expected,
                &timeline.registry,
                input,
                input + paragraphs(&row.narrative).len(),
            )
            .map_err(invalid)?;
            expected = track.end().into();
            timeline.insert(row.turn.id.clone(), track);
        }
        Ok(timeline)
    }
}
