//! Sparse director decisions are applied once. History stores complete frames, never file paths.
mod expression;
mod motion;
use super::{Catalog, CheckedTrack, Director, Error, Timeline, cast::Cast};
use crate::components::adv::turn_pages;
use crate::components::{
    context::{LogicalContext, TurnContext, authority_for_turn_ids},
    writing::CheckedTurnDraft,
};
pub use expression::{DirectionExpression, dialogue as line_dialogue};
use motion::{Movement, Staging};
use nekos_inference::types::{CallInput, CallOptions, SchemaValue, StructuredRequest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) const KIND: &str = "nekos.adv.direction";
pub(super) const VERSION: u32 = 6;
pub(crate) const STAGE: &str = "adv_direction";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, strum::VariantArray, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Lift,
}

// The current save format retains the original director's decision for diagnostics.
// Only active actions may be requested or projected into a new performance.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum RecordedAction {
    Look,
    #[serde(untagged)]
    Active(Action),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shot {
    p: usize,
    cast: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionDecision {
    p: usize,
    op: Action,
    who: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    actions: Vec<ActionDecision>,
    shots: Vec<Shot>,
    moves: Vec<Movement>,
    expressions: Vec<expression::Decision>,
}

fn schema(cast: &Cast) -> Value {
    use strum::VariantArray;
    let labels = cast.actors.iter().map(|a| &a.name).collect::<Vec<_>>();
    let shot = json!({
        "type": "object",
        "properties": {
            "p": {"type":"integer"},
            "cast": {"type":"array","items":{"type":"string","enum":labels}}
        },
        "required": ["p","cast"],
        "additionalProperties": false
    });
    // Keep cast membership and target identity semantic for expressions. A
    // wrong choice must not invalidate independently usable camera edits.
    let expression = json!({
        "type":"object",
        "properties":{
            "p":{"type":"integer"},
            "who":{"type":"string"},
            "target":{"type":"string"},
            "eye":{"type":["string","null"]},
            "phrase":{"type":["string","null"]}
        },
        "required":["p","who","target","eye","phrase"],
        "additionalProperties":false
    });
    json!({
        "type": "object",
        "properties": {
            "shots":{"type":"array","items":shot},
            "moves":motion::schema(&labels),
            "actions":{"type":"array","items":{
                "type":"object",
                "properties":{
                    "p":{"type":"integer"},
                    "op":{"type":"string","enum":Action::VARIANTS},
                    "who":{"type":"string","enum":labels}
                },
                "required":["p","op","who"],
                "additionalProperties":false
            }},
            "expressions":{"type":"array","items":expression}
        },
        "required": ["shots","moves","actions","expressions"],
        "additionalProperties": false
    })
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Camera {
    Empty,
    Normal,
    Group,
    Near,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Cue {
    Cut,
    Hold,
    Enter,
    Exit,
    Exchange,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectionSlot<'a>(&'a Slot);

impl<'a> DirectionSlot<'a> {
    pub fn id(&self) -> &'a str {
        &self.0.id
    }

    pub fn x(&self) -> u8 {
        self.0.x
    }

    pub fn focus(&self) -> bool {
        self.0.focus
    }

    pub fn expression(&self) -> Option<DirectionExpression<'a>> {
        self.0.expression.as_ref().map(DirectionExpression::new)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectionFrame<'a>(&'a Frame);

impl<'a> DirectionFrame<'a> {
    pub fn camera(&self) -> Camera {
        self.0.camera
    }

    pub fn cue(&self) -> Cue {
        self.0.cue
    }

    pub fn action(&self) -> Option<Action> {
        self.0.active_action()
    }

    pub fn staging(&self) -> Option<impl Serialize + '_> {
        self.0.staging.as_ref()
    }

    pub fn story_motion(&self) -> &'static str {
        if self.action().is_some()
            || self.0.staging.as_ref().is_some_and(|p| !p.moves.is_empty())
            || matches!(self.cue(), Cue::Enter | Cue::Exit)
        {
            "step"
        } else {
            "cut"
        }
    }

    pub fn actors(&self) -> impl ExactSizeIterator<Item = DirectionSlot<'a>> + use<'a> {
        self.0.actors.iter().map(DirectionSlot)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Slot {
    id: String,
    x: u8,
    // Stored reactions, including retired ones, require exactly one target.
    focus: bool,
    // Only explicitly migrated idle-only records have null expressions.
    #[serde(deserialize_with = "Option::deserialize")]
    expression: Option<expression::Expression>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
    actors: Vec<Slot>,
    camera: Camera,
    cue: Cue,
    #[serde(deserialize_with = "Option::deserialize")]
    action: Option<RecordedAction>,
    #[serde(deserialize_with = "Option::deserialize")]
    staging: Option<Box<Staging>>,
}

impl Frame {
    fn active_action(&self) -> Option<Action> {
        match self.action? {
            RecordedAction::Active(action) => Some(action),
            RecordedAction::Look => None,
        }
    }

    fn empty() -> Self {
        Self {
            actors: vec![],
            camera: Camera::Empty,
            cue: Cue::Cut,
            action: None,
            staging: None,
        }
    }
    fn contains(&self, id: &str) -> bool {
        self.actors.iter().any(|s| s.id == id)
    }
    fn check(&self, cast: &Cast, viewpoint: &str) -> Result<(), &'static str> {
        let n = self.actors.len();
        let targets = self.actors.iter().filter(|a| a.focus).count();
        if n > cast.layouts.len()
            || !matches!(
                (self.camera, n),
                (Camera::Empty, 0)
                    | (Camera::Normal, 1..=2)
                    | (Camera::Group, 3..)
                    | (Camera::Near, 1)
            )
            || (targets != 1 && targets != n)
            || (self.action.is_some() && targets != 1)
        {
            return Err("镜头人数或焦点不合法");
        }
        for (i, a) in self.actors.iter().enumerate() {
            if !cast.actors.iter().any(|m| m.id == a.id)
                || cast.actor(viewpoint).is_some_and(|m| m.id == a.id)
                || a.x > 100
                || self.actors[..i].iter().any(|s| s.id == a.id || s.x >= a.x)
            {
                return Err("未知、主控、重复的演员或无效站位");
            }
        }
        Ok(())
    }
    fn set_cast(&mut self, cast: &Cast, ids: &[&str]) {
        self.camera = match ids.len() {
            0 => Camera::Empty,
            1 | 2 => Camera::Normal,
            _ => Camera::Group,
        };
        self.actors = ids
            .iter()
            .zip(cast.positions(ids))
            .map(|(id, &x)| Slot {
                id: (*id).into(),
                x,
                focus: true,
                expression: None,
            })
            .collect();
    }
    fn compose(&mut self, cast: &Cast, shot: &Shot) -> Result<(), &'static str> {
        let ids = shot
            .cast
            .iter()
            .map(|name| {
                cast.actor(name)
                    .map(|a| a.id.as_str())
                    .ok_or("分镜包含未知演员")
            })
            .collect::<Result<Vec<_>, _>>()?;
        if ids.len() > cast.layouts.len()
            || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id))
        {
            return Err("同镜演员重复或超额");
        }
        self.set_cast(cast, &ids);
        self.cue = Cue::Cut;
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Record {
    Directed {
        viewpoint: String,
        input_pages: usize,
        frames: Vec<Frame>,
    },
    Unavailable {},
}
impl Record {
    pub(super) fn check(
        &self,
        cast: &Cast,
        input: usize,
        pages: &[String],
    ) -> Result<(), &'static str> {
        if let Self::Directed {
            viewpoint,
            input_pages,
            frames,
        } = self
        {
            if viewpoint.trim().is_empty()
                || input != *input_pages
                || pages.len() != frames.len()
                || pages.len() <= input
            {
                return Err("立绘视点或分页与回合不符");
            }
            let mut with_expressions = None;
            for (i, f) in frames.iter().enumerate() {
                f.check(cast, viewpoint)?;
                if (f.staging.is_none() && f.cue == Cue::Exchange)
                    || f.staging.is_some() != frames[0].staging.is_some()
                {
                    return Err("分镜走位记录不完整");
                }
                if let Some(plan) = &f.staging {
                    plan.check(
                        cast,
                        viewpoint,
                        f,
                        i.checked_sub(1).map(|j| &frames[j]),
                        &pages[i],
                        i + 1,
                    )?;
                }
                for slot in &f.actors {
                    let present = slot.expression.is_some();
                    if *with_expressions.get_or_insert(present) != present {
                        return Err("立绘表情记录不完整");
                    }
                    if let Some(e) = &slot.expression {
                        e.check(cast, &slot.id, &pages[i], i < input)?;
                    }
                }
            }
        }
        Ok(())
    }
    pub(super) fn summary(&self) -> String {
        match self {
            Self::Unavailable {} => "立绘分镜不可用，本轮只显示背景和文字".into(),
            Self::Directed { frames, .. } => {
                let visible = frames.iter().filter(|f| !f.actors.is_empty()).count();
                let close = frames.iter().filter(|f| f.camera == Camera::Near).count();
                let movements = frames
                    .iter()
                    .filter_map(|f| f.staging.as_ref())
                    .map(|s| s.moves.len())
                    .sum::<usize>();
                let actions = frames.iter().filter_map(Frame::active_action).count();
                let reactions = frames
                    .iter()
                    .flat_map(|f| &f.actors)
                    .filter_map(|a| a.expression.as_ref())
                    .map(|e| e.after.len())
                    .sum::<usize>();
                let mut eyes = 0usize;
                let mut prev_eyes = std::collections::BTreeMap::<&str, Option<&str>>::new();
                for frame in frames {
                    let mut next_eyes = std::collections::BTreeMap::new();
                    for actor in &frame.actors {
                        if let Some(expr) = &actor.expression {
                            let prev = prev_eyes.get(actor.id.as_str()).copied().flatten();
                            let (events, end_eye) = expr.count_eye_events(prev);
                            eyes += events;
                            next_eyes.insert(actor.id.as_str(), end_eye);
                        }
                    }
                    prev_eyes = next_eyes;
                }
                let mut text = format!(
                    "立绘入镜 {visible}/{} 页，近景 {close} 页，走位与身体动作 {movements} 次，微动作 {actions} 次，短语触发表情 {reactions} 次",
                    frames.len()
                );
                if eyes > 0 {
                    use std::fmt::Write as _;
                    let _ = write!(text, "，漫画眼 {eyes} 次");
                }
                text
            }
        }
    }
}

impl CheckedTrack {
    pub fn frames(&self) -> Option<impl Serialize + '_> {
        match self.direction.as_ref()? {
            Record::Directed { frames, .. } => Some(frames),
            Record::Unavailable {} => None,
        }
    }

    pub fn direction_frames(
        &self,
    ) -> Option<impl ExactSizeIterator<Item = DirectionFrame<'_>> + '_> {
        match self.direction.as_ref()? {
            Record::Directed { frames, .. } => Some(frames.iter().map(DirectionFrame)),
            Record::Unavailable {} => None,
        }
    }
}

#[derive(Debug)]
pub struct Directed(Record);

impl Directed {
    pub fn apply(self, track: &mut CheckedTrack) {
        track.direction = Some(self.0);
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DirectionError {
    #[error(transparent)]
    Shot(crate::Error),
    #[error("{0}")]
    Expression(String),
}

impl DirectionError {
    fn shot(reason: impl Into<String>) -> Self {
        Self::Shot(Error::InvalidModelOutput(reason.into()).into())
    }
}

// Keep the relative order of the last group across an intervening close-up.
// This is layout memory only: it never adds anybody to a shot or to the model input.
#[derive(Clone, Debug, Default)]
pub(super) struct Blocking {
    order: Vec<String>,
    positions: Vec<u8>,
    inserts: Vec<(Vec<String>, Vec<u8>)>,
    viewpoint: Option<String>,
}

impl Blocking {
    pub(super) fn clear(&mut self) {
        self.order.clear();
        self.positions.clear();
        self.inserts.clear();
    }

    fn remember(&mut self, frame: &Frame) {
        if frame.actors.is_empty() {
            self.clear();
        } else if frame.camera != Camera::Near && (frame.actors.len() > 1 || self.order.is_empty())
        {
            // Keep disjoint groups through an insert, at most one mark per actor.
            self.inserts
                .retain(|(ids, _)| !ids.iter().any(|id| frame.contains(id)));
            if self.order.len() > 1 && self.order.iter().all(|id| !frame.contains(id)) {
                self.inserts.push((
                    std::mem::take(&mut self.order),
                    std::mem::take(&mut self.positions),
                ));
            }
            self.order = frame.actors.iter().map(|a| a.id.clone()).collect();
            self.positions = frame.actors.iter().map(|a| a.x).collect();
        }
    }

    fn arrange(&self, cast: &Cast, frame: &mut Frame) {
        if self.order.len() < 2 || frame.actors.len() < 2 {
            return;
        }
        let (order, positions) = self
            .inserts
            .iter()
            .find(|(ids, _)| {
                ids.len() == frame.actors.len() && ids.iter().all(|id| frame.contains(id))
            })
            .map_or((&self.order, &self.positions), |(ids, x)| (ids, x));
        let mut previous = order.iter().filter(|id| frame.contains(id));
        let ids: Vec<_> = frame
            .actors
            .iter()
            .map(|a| {
                if order.contains(&a.id) {
                    previous.next().expect("same intersection").as_str()
                } else {
                    a.id.as_str()
                }
            })
            .collect();
        let restore = ids.iter().copied().eq(order.iter().map(String::as_str));
        let mut reordered = Frame::empty();
        reordered.set_cast(cast, &ids);
        if restore {
            for (slot, x) in reordered.actors.iter_mut().zip(positions) {
                slot.x = *x;
            }
        }
        frame.actors = reordered.actors;
    }
}

impl Timeline {
    pub(super) fn remember_direction(&mut self, track: &CheckedTrack) {
        let Some(Record::Directed {
            frames, viewpoint, ..
        }) = &track.direction
        else {
            self.blocking.clear();
            return;
        };
        if self.blocking.viewpoint.as_ref() != Some(viewpoint) {
            self.blocking.clear();
            self.blocking.viewpoint = Some(viewpoint.clone());
        }
        for frame in frames {
            self.blocking.remember(frame);
        }
    }
}

pub struct Direction {
    assets: std::sync::Arc<Catalog>,
    previous: Frame,
    blocking: Blocking,
    pages: Vec<String>,
    input_pages: usize,
    viewpoint: String,
}

impl Direction {
    pub fn prepare<C>(
        timeline: &Timeline,
        turn: &TurnContext<'_>,
        draft: &CheckedTurnDraft,
        director: &Director<C>,
    ) -> (Self, StructuredRequest) {
        let instructions = director.instructions();
        let (input_pages, pages) = turn_pages(turn.input, &draft.narrative);
        let viewpoint = turn.context.session.player_character.clone();
        let parent = turn.context.transcript.last().map(|r| &r.turn.id);
        let prior = parent
            .and_then(|id| timeline.get(id))
            .and_then(|track| track.direction.as_ref());
        let previous = match prior {
            Some(Record::Directed {
                viewpoint: old,
                frames,
                ..
            }) if old == &viewpoint => frames.last().cloned().unwrap_or_else(Frame::empty),
            _ => Frame::empty(),
        };
        let blocking = if previous.actors.is_empty() {
            Blocking::default()
        } else {
            timeline.blocking.clone()
        };
        let task = Self {
            assets: timeline.assets.clone(),
            previous,
            blocking,
            pages,
            input_pages,
            viewpoint,
        };
        let history = crate::components::context::recent_slice(
            &turn.context.transcript,
            director.history_turns.get(),
        );
        let authority = authority_for_turn_ids(
            turn.context,
            turn.attempt_id,
            turn.request_id,
            STAGE,
            history.iter().map(|entry| entry.turn.id.clone()).collect(),
        );
        let input = CallInput::Text(task.payload(history).to_string());
        let req = StructuredRequest {
            name: STAGE.into(),
            instructions: instructions.into(),
            logical_context: Some(LogicalContext::snapshot(input.clone(), Some(authority))),
            input,
            schema: schema(&timeline.assets.cast),
            options: CallOptions::default(),
        };
        (task, req)
    }
    fn payload(&self, history: &[crate::components::context::TranscriptTurn]) -> Value {
        let cast = &self.assets.cast;
        let roster = cast
            .actors
            .iter()
            .filter(|m| cast.actor(&self.viewpoint).is_none_or(|p| p.id != m.id))
            .map(|a| &a.name)
            .collect::<Vec<_>>();
        let mut previous_expressions = std::collections::BTreeMap::new();
        let previous = self
            .previous
            .actors
            .iter()
            .filter_map(|s| {
                let actor = cast.actors.iter().find(|m| m.id == s.id)?;
                let (target, eye) = s.end_expression(cast);
                previous_expressions.insert(&actor.name, json!({"target": target, "eye": eye}));
                Some(&actor.name)
            })
            .collect::<Vec<_>>();
        let overrides = cast
            .actors
            .iter()
            .filter(|m| cast.actor(&self.viewpoint).is_none_or(|p| p.id != m.id))
            .filter_map(|actor| {
                cast.expressions
                    .overrides
                    .get(&actor.id)
                    .map(|entries| (actor.name.as_str(), entries))
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut eye_actors = std::collections::BTreeMap::new();
        let mut eye_used = std::collections::BTreeSet::new();
        let mut eye_overrides = std::collections::BTreeMap::new();
        for actor in cast
            .actors
            .iter()
            .filter(|m| cast.actor(&self.viewpoint).is_none_or(|p| p.id != m.id))
        {
            if let Some(list) = cast.expressions.eyes.actors.get(&actor.id) {
                eye_actors.insert(actor.name.as_str(), list);
                for eye_id in list {
                    eye_used.insert(eye_id.as_str());
                }
            }
            if let Some(entries) = cast.expressions.eyes.overrides.get(&actor.id) {
                eye_overrides.insert(actor.name.as_str(), entries);
            }
        }
        let eye_labels = cast
            .expressions
            .eyes
            .labels
            .iter()
            .filter(|(id, _)| eye_used.contains(id.as_str()))
            .map(|(id, label)| (id.as_str(), label.as_str()))
            .collect::<std::collections::BTreeMap<_, _>>();
        json!({
            "history": history.iter().map(|entry| {
                let (input_pages,pages) = turn_pages(&entry.turn.user_input, &entry.narrative);
                json!({"input_pages": input_pages, "pages": pages})
            }).collect::<Vec<_>>(),
            "viewpoint": self.viewpoint,
            "actors": roster,
            "previous": previous,
            "state":motion::projection(&self.previous,cast),
            "previous_expressions": previous_expressions,
            "expressions": {
                "neutral": cast.expressions.neutral,
                "labels": cast.expressions.labels,
                "overrides": overrides,
                "eyes": {
                    "labels": eye_labels,
                    "actors": eye_actors,
                    "overrides": eye_overrides,
                },
            },
            "speakers": self.pages.iter().enumerate().map(|(i, line)| expression::speaker(line, i < self.input_pages)).collect::<Vec<_>>(),
            "camera": self.previous.camera,
            "input_pages": self.input_pages,
            "pages": self.pages.iter().enumerate().map(|(i,line)|(i+1,line)).collect::<Vec<_>>()
        })
    }
    pub(crate) fn accept(
        &self,
        mut value: Value,
        schema: &Value,
    ) -> Result<Directed, DirectionError> {
        let decode = |value| {
            SchemaValue::new(value)
                .check(schema, STAGE)?
                .decode::<Answer>()
        };
        let answer = match decode(value.clone()) {
            Ok(answer) => answer,
            Err(error) => {
                // Only lock the original edits for expression repair if they pass
                // both structural and semantic validation. Never publish this probe.
                if let Some(object) = value.as_object_mut() {
                    let expressions = object.insert("expressions".into(), json!([]));
                    if let Ok(probe) = decode(value) {
                        self.compile_shots(&probe.shots, &probe.moves, &probe.actions)?;
                        return Err(DirectionError::Expression(expression::format_error(
                            expressions.as_ref(),
                            error,
                        )));
                    }
                }
                return Err(DirectionError::Shot(error.into()));
            }
        };
        let mut frames = self.compile_shots(&answer.shots, &answer.moves, &answer.actions)?;
        self.apply_expressions(&answer.expressions, &mut frames)
            .map_err(DirectionError::Expression)?;
        let record = Record::Directed {
            viewpoint: self.viewpoint.clone(),
            input_pages: self.input_pages,
            frames,
        };
        record
            .check(&self.assets.cast, self.input_pages, &self.pages)
            .map_err(DirectionError::shot)?;
        Ok(Directed(record))
    }
    fn compile_shots(
        &self,
        shots: &[Shot],
        moves: &[Movement],
        actions: &[ActionDecision],
    ) -> Result<Vec<Frame>, DirectionError> {
        let total = self.pages.len();
        let mut last = 0;
        for edit in shots {
            if edit.p <= last || edit.p > total {
                return Err(DirectionError::shot(format!(
                    "分镜页码 {} 越界、重复或乱序",
                    edit.p
                )));
            }
            last = edit.p;
        }
        let mut shots = shots.iter().peekable();
        if moves.iter().any(|m| m.p == 0 || m.p > total)
            || moves.windows(2).any(|pair| pair[0].p > pair[1].p)
        {
            return Err(DirectionError::shot("走位页码越界或乱序"));
        }
        let mut moves = moves.iter().peekable();
        let mut frame = self.previous.clone();
        // Only the second pass may inherit an expression. Never copy a
        // phrase from the previous turn into every provisional frame.
        for slot in &mut frame.actors {
            slot.expression = None;
        }
        let mut blocking = self.blocking.clone();
        let cast = &self.assets.cast;
        let mut last_action = 0;
        for action in actions {
            if action.p <= last_action || action.p > total {
                return Err(DirectionError::shot(format!(
                    "动作页码 {} 越界、重复或乱序",
                    action.p
                )));
            }
            last_action = action.p;
        }
        let mut actions = actions.iter().peekable();
        let mut frames = Vec::with_capacity(total);
        for p in 1..=total {
            let previous = frame.clone();
            frame.action = None;
            frame.cue = Cue::Hold;
            for slot in &mut frame.actors {
                slot.focus = true;
            }
            if let Some(edit) = shots.next_if(|e| e.p == p) {
                frame
                    .compose(cast, edit)
                    .and_then(|()| frame.check(cast, &self.viewpoint))
                    .map_err(|reason| {
                        DirectionError::shot(format!(
                            "第 {p} 页分镜{reason}（{}）",
                            edit.cast.join("、")
                        ))
                    })?;
                blocking.arrange(cast, &mut frame);
            }
            let mut page_moves = Vec::new();
            while let Some(m) = moves.next_if(|m| m.p == p) {
                page_moves.push(m.clone());
            }
            motion::plan(
                &previous,
                &mut frame,
                cast,
                &self.viewpoint,
                page_moves,
                &self.pages[p - 1],
                p,
            )
            .map_err(|reason| DirectionError::shot(format!("第 {p} 页走位无效：{reason}")))?;
            blocking.remember(&frame);
            // Resolve the action against the final cast, after any cut or reblocking.
            if let Some(action) = actions.next_if(|a| a.p == p) {
                let actor = cast
                    .actor(&action.who)
                    .filter(|a| frame.contains(&a.id))
                    .ok_or_else(|| {
                        DirectionError::shot(format!(
                            "第 {p} 页动作必须指向一位镜内演员（{}）",
                            action.who
                        ))
                    })?;
                frame.action = Some(RecordedAction::Active(action.op));
                for slot in &mut frame.actors {
                    slot.focus = slot.id == actor.id;
                }
            }
            frames.push(frame.clone());
        }
        motion::lock_lens(&mut frames, &self.previous);
        Ok(frames)
    }
}

#[cfg(test)]
mod tests;
