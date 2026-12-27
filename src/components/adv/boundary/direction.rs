//! Sparse director decisions are applied once. History stores complete frames, never file paths.
mod expression;
use super::{Catalog, CheckedTrack, Data, Error, Timeline, cast::Cast};
use crate::components::adv::turn_pages;
use crate::components::{
    context::{LogicalContext, TurnContext, authority_for_turn_ids},
    writing::CheckedTurnDraft,
};
use nekos_inference::types::{CallInput, CallOptions, SchemaValue, StructuredRequest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) const KIND: &str = "nekos.adv.direction";
pub(super) const VERSION: u32 = 2;
pub(crate) const STAGE: &str = "adv_direction";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, strum::VariantArray, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Op {
    Cut,
    Near,
    In,
    Out,
    Look,
    Lift,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    p: usize,
    op: Op,
    who: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    edits: Vec<Edit>,
    expressions: Vec<expression::Decision>,
}

fn schema(cast: &Cast) -> Value {
    use strum::VariantArray;
    let labels = cast.actors.iter().map(|a| &a.name).collect::<Vec<_>>();
    let edit = json!({
        "type": "object",
        "properties": {
            "p": {"type":"integer"},
            "op": {"type":"string","enum":Op::VARIANTS},
            "who": {"type":"array","items":{"type":"string","enum":labels}}
        },
        "required": ["p","op","who"],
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
            "phrase":{"type":["string","null"]}
        },
        "required":["p","who","target","phrase"],
        "additionalProperties":false
    });
    json!({
        "type": "object",
        "properties": {
            "edits":{"type":"array","items":edit},
            "expressions":{"type":"array","items":expression}
        },
        "required": ["edits","expressions"],
        "additionalProperties": false
    })
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Camera {
    Empty,
    Normal,
    Group,
    Near,
}

fn resize_cue(cast: &Cast, before: usize, after: usize) -> Cue {
    match (before, after) {
        (0, _) => Cue::Enter,
        (_, 0) => Cue::Exit,
        (a, b) if cast.layouts[a - 1].lens != cast.layouts[b - 1].lens => Cue::Cut,
        (a, b) if a < b => Cue::Enter,
        _ => Cue::Exit,
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Cue {
    Cut,
    Hold,
    Enter,
    Exit,
    Look,
    Lift,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Slot {
    id: String,
    x: u8,
    // Retain the stored field for replay. Only Look and Lift use a single target.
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
}

impl Frame {
    fn empty() -> Self {
        Self {
            actors: vec![],
            camera: Camera::Empty,
            cue: Cue::Cut,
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
            || (matches!(self.cue, Cue::Look | Cue::Lift) && targets != 1)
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
    fn set_cast(&mut self, cast: &Cast, ids: &[&str], near: bool) {
        self.camera = match ids.len() {
            0 => Camera::Empty,
            1 if near => Camera::Near,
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
    fn apply(&mut self, cast: &Cast, edit: &Edit) -> Result<(), &'static str> {
        let ids = edit
            .who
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
        match edit.op {
            Op::Cut | Op::Near => {
                if edit.op == Op::Near && ids.len() != 1 {
                    return Err("近景必须有且仅有一人");
                }
                self.set_cast(cast, &ids, edit.op == Op::Near);
                self.cue = Cue::Cut;
            }
            Op::In => {
                if ids.is_empty()
                    || self.actors.len() + ids.len() > cast.layouts.len()
                    || ids.iter().any(|id| self.contains(id))
                {
                    return Err("进场人物为空、超额或已经入镜");
                }
                let old = std::mem::take(&mut self.actors);
                let mut group = old.iter().map(|a| a.id.as_str()).collect::<Vec<_>>();
                group.extend_from_slice(&ids);
                self.set_cast(cast, &group, false);
                self.cue = resize_cue(cast, old.len(), group.len());
            }
            Op::Out => {
                if ids.is_empty() || ids.iter().any(|id| !self.contains(id)) {
                    return Err("离场人物不在镜内");
                }
                let old = std::mem::take(&mut self.actors);
                let remaining: Vec<_> = old
                    .iter()
                    .filter(|a| !ids.contains(&a.id.as_str()))
                    .map(|s| s.id.as_str())
                    .collect();
                self.set_cast(cast, &remaining, false);
                self.cue = resize_cue(cast, old.len(), remaining.len());
            }
            Op::Look | Op::Lift => {
                if ids.len() != 1 || !self.contains(ids[0]) {
                    return Err("反应必须指向一位镜内演员");
                }
                self.cue = if edit.op == Op::Look {
                    Cue::Look
                } else {
                    Cue::Lift
                };
                for slot in &mut self.actors {
                    slot.focus = slot.id == ids[0];
                }
            }
        }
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
                for slot in &f.actors {
                    let present = slot.expression.is_some();
                    if *with_expressions.get_or_insert(present) != present {
                        return Err("立绘表情记录不完整");
                    }
                    if let Some(e) = &slot.expression {
                        e.check(cast, &pages[i], i < input)?;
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
                let reactions = frames
                    .iter()
                    .flat_map(|f| &f.actors)
                    .filter_map(|a| a.expression.as_ref())
                    .filter(|e| e.after.is_some())
                    .count();
                format!(
                    "立绘入镜 {visible}/{} 页，近景 {close} 页，短语触发表情 {reactions} 次",
                    frames.len()
                )
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SceneCut {
    Angle,
    Room,
}

impl CheckedTrack {
    pub fn frames(&self) -> Option<impl Serialize + '_> {
        match self.direction.as_ref()? {
            Record::Directed { frames, .. } => Some(frames),
            Record::Unavailable {} => None,
        }
    }
    pub(crate) fn without_direction(&mut self) {
        self.direction = Some(Record::Unavailable {});
    }
    // Compare the actual cameras, including returns to an existing angle.
    // A forecast or a lighting variant alone never changes the blocking.
    fn scene_cuts(&self) -> Vec<(usize, SceneCut)> {
        let Data::Selected { start, changes, .. } = &self.data else {
            return vec![];
        };
        let mut cuts = vec![];
        let camera = |id: &str| {
            self.state
                .image(id)
                .map(|image| image.camera.as_ref())
                .or_else(|| self.extension.as_ref()?.camera(id, start))
        };
        let mut current = camera(start);
        for change in changes {
            let next = camera(&change.background);
            match (current, next) {
                (Some(a), Some(b)) if a.site == b.site => {
                    if a.base != b.base {
                        cuts.push((change.page, SceneCut::Angle));
                    }
                }
                _ => cuts.push((change.page, SceneCut::Room)),
            }
            current = next;
        }
        cuts
    }
}

// Keep the relative order of the last group across an intervening close-up.
// This is layout memory only: it never adds anybody to a shot or to the model input.
#[derive(Clone, Debug, Default)]
pub(super) struct Blocking {
    order: Vec<String>,
    viewpoint: Option<String>,
}

impl Blocking {
    pub(super) fn clear(&mut self) {
        self.order.clear();
    }

    fn remember(&mut self, frame: &Frame) {
        // Holding a shot or reacting after an angle change keeps the visible
        // positions, but must not reinstate the old camera's ordering constraint.
        if frame.camera != Camera::Near && matches!(frame.cue, Cue::Cut | Cue::Enter | Cue::Exit) {
            self.order = frame.actors.iter().map(|a| a.id.clone()).collect();
        }
    }

    fn arrange(&self, cast: &Cast, frame: &mut Frame) {
        if self.order.len() < 2 || frame.actors.len() < 2 {
            return;
        }
        let mut previous = self.order.iter().filter(|id| frame.contains(id));
        let ids: Vec<_> = frame
            .actors
            .iter()
            .map(|a| {
                if self.order.contains(&a.id) {
                    previous.next().expect("same intersection").as_str()
                } else {
                    a.id.as_str()
                }
            })
            .collect();
        if !ids
            .iter()
            .copied()
            .eq(frame.actors.iter().map(|a| a.id.as_str()))
        {
            let mut reordered = Frame::empty();
            reordered.set_cast(cast, &ids, false);
            frame.actors = reordered.actors;
            frame.cue = Cue::Cut;
        }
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
        let mut cuts = track.scene_cuts().into_iter().peekable();
        for (index, frame) in frames.iter().enumerate() {
            if cuts.next_if(|(page, _)| *page == index + 1).is_some() {
                self.blocking.clear();
            }
            self.blocking.remember(frame);
        }
    }
}

pub(crate) struct Direction {
    assets: std::sync::Arc<Catalog>,
    previous: Frame,
    blocking: Blocking,
    pages: Vec<String>,
    input_pages: usize,
    viewpoint: String,
}

impl Direction {
    pub(crate) fn prepare(
        timeline: &Timeline,
        turn: &TurnContext<'_>,
        draft: &CheckedTurnDraft,
        instructions: &str,
    ) -> (Self, StructuredRequest) {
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
        let authority = authority_for_turn_ids(
            turn.context,
            turn.attempt_id,
            turn.request_id,
            STAGE,
            parent.cloned().into_iter().collect(),
        );
        let input = CallInput::Text(task.payload().to_string());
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
    fn payload(&self) -> Value {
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
                previous_expressions.insert(&actor.name, s.end_expression(cast));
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
        json!({
            "viewpoint": self.viewpoint,
            "actors": roster,
            "previous": previous,
            "previous_expressions": previous_expressions,
            "expressions": {
                "neutral": cast.expressions.neutral,
                "labels": cast.expressions.labels,
                "overrides": overrides,
            },
            "speakers": self.pages.iter().enumerate().map(|(i, line)| expression::speaker(line, i < self.input_pages)).collect::<Vec<_>>(),
            "camera": self.previous.camera,
            "input_pages": self.input_pages,
            "pages": self.pages.iter().enumerate().map(|(i,line)|(i+1,line)).collect::<Vec<_>>()
        })
    }
    pub(crate) fn accept(
        self,
        value: Value,
        schema: &Value,
        track: &mut CheckedTrack,
    ) -> crate::Result<Option<String>> {
        let answer: Answer = SchemaValue::new(value).check(schema, STAGE)?.decode()?;
        let (record, diagnostic) = self
            .compile(&answer, &track.scene_cuts())
            .map_err(|e| Error::InvalidModelOutput(e.into()))?;
        track.direction = Some(record);
        Ok(diagnostic)
    }
    fn compile(
        mut self,
        answer: &Answer,
        changes: &[(usize, SceneCut)],
    ) -> Result<(Record, Option<String>), &'static str> {
        let total = self.pages.len();
        let mut last = 0;
        for edit in &answer.edits {
            if edit.p <= last || edit.p > total {
                return Err("分镜页码越界、重复或乱序");
            }
            last = edit.p;
        }
        let mut edits = answer.edits.iter().peekable();
        let mut frame = self.previous.clone();
        // Only the second pass may inherit an expression. Never copy a
        // phrase from the previous turn into every provisional frame.
        for slot in &mut frame.actors {
            slot.expression = None;
        }
        let blocking = &mut self.blocking;
        let cast = &self.assets.cast;
        let mut known = std::collections::BTreeSet::new();
        for member in &cast.actors {
            if frame.contains(&member.id) {
                known.insert(member.id.as_str());
            }
        }
        let mut cuts = changes.iter().copied().peekable();
        let mut frames = Vec::with_capacity(total);
        for (i, line) in self.pages.iter().enumerate() {
            let p = i + 1;
            // A name is only an upper bound on visibility. It never triggers an entrance.
            for member in &cast.actors {
                if line.contains(&member.name)
                    || member.aliases.iter().any(|name| line.contains(name))
                {
                    known.insert(member.id.as_str());
                }
            }
            let cut = cuts.next_if(|(page, _)| *page == p).map(|(_, kind)| kind);
            if cut.is_some() {
                blocking.clear();
            }
            let reset = cut == Some(SceneCut::Room);
            frame.cue = Cue::Hold;
            for slot in &mut frame.actors {
                slot.focus = true;
            }
            let current = edits.next_if(|e| e.p == p);
            if let Some(edit) = current {
                if reset && edit.op == Op::In {
                    frame = Frame::empty();
                }
                frame.apply(cast, edit)?;
            }
            if reset {
                if !current.is_some_and(|e| matches!(e.op, Op::Cut | Op::Near | Op::In)) {
                    frame = Frame::empty();
                }
                frame.cue = Cue::Cut;
            } else if cut == Some(SceneCut::Angle) && matches!(frame.cue, Cue::Enter | Cue::Exit) {
                frame.cue = Cue::Cut;
            }
            if current.is_some() {
                blocking.arrange(cast, &mut frame);
                blocking.remember(&frame);
            }
            if frame.actors.iter().any(|a| !known.contains(a.id.as_str())) {
                return Err("分镜在角色首次可知之前提前入镜");
            }
            frames.push(frame.clone());
        }
        let diagnostic = self.apply_expressions(&answer.expressions, changes, &mut frames);
        let record = Record::Directed {
            viewpoint: self.viewpoint,
            input_pages: self.input_pages,
            frames,
        };
        record.check(cast, self.input_pages, &self.pages)?;
        Ok((record, diagnostic))
    }
}

#[cfg(test)]
mod tests;
