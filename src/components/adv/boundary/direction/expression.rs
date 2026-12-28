//! Expression cues refer to visible text, never source byte offsets or animation time.
use super::{Cast, Direction, Frame, Slot};
use crate::components::adv::space;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Decision {
    p: serde_json::Number,
    who: String,
    target: String,
    #[serde(deserialize_with = "Option::deserialize")]
    eye: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    phrase: Option<String>,
}

// Schema validation reports the bad field but may omit its array position.
// Only inspect individual entries after the original shot list has passed.
pub(super) fn format_error(expressions: Option<&Value>, error: impl std::fmt::Display) -> String {
    if let Some(Value::Array(items)) = expressions {
        for (index, item) in items.iter().enumerate() {
            if item["p"].is_f64() || Decision::deserialize(item).is_err() {
                return format!(
                    "表情格式无效（第 {} 页，{}，第 {} 项），{error}",
                    item["p"],
                    item["who"],
                    index + 1
                );
            }
        }
    }
    format!("表情格式无效，{error}")
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Expression {
    initial: String,
    #[serde(deserialize_with = "Option::deserialize")]
    initial_eye: Option<String>,
    pub(super) after: Vec<Reaction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct DirectionExpression<'a>(&'a Expression);

impl<'a> DirectionExpression<'a> {
    pub(super) fn new(inner: &'a Expression) -> Self {
        Self(inner)
    }

    pub fn initial(&self) -> &'a str {
        &self.0.initial
    }

    pub fn initial_eye(&self) -> Option<&'a str> {
        self.0.initial_eye.as_deref()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Reaction {
    phrase: String,
    target: String,
    #[serde(deserialize_with = "Option::deserialize")]
    eye: Option<String>,
}

// Mirror inputLine and dialogue in the Web reader. Unlike ordinary model
// dialogue, player input admits ASCII colons, excludes URLs, and has no
// implicit speaker. Only an explicit signature survives a viewpoint switch.
pub fn dialogue(line: &str, input: bool) -> (Option<&str>, &str) {
    static PLAYER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\p{L}[\p{L}\p{M}\p{N}·・.'’ -]*$").unwrap());
    static BODY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([^：*\[\]\n]{1,64})：(\*[^*]+\*[^\n\r\u{2028}\u{2029}]+)$").unwrap()
    });
    if input {
        if let Some((name, speech)) = line.split_once(['：', ':']) {
            let name = name.trim_matches(space);
            let speech = speech.trim_start_matches(space);
            if !speech.is_empty()
                && !speech.starts_with("//")
                && !speech.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
                && name.chars().count() <= 64
                && PLAYER.is_match(name)
            {
                return (Some(name), speech);
            }
        }
    } else if let Some(parts) = BODY.captures(line) {
        let (_, [name, speech]) = parts.extract();
        let name = name.trim_matches(space);
        if !name.is_empty() {
            return (Some(name), speech);
        }
    }
    (None, line)
}

pub(super) fn speaker(line: &str, input: bool) -> Option<&str> {
    dialogue(line, input).0
}

// The player reveals the action in parentheses before spoken text. The
// action, signature and generated time headings are not speech anchors.
pub(super) fn anchor_text(line: &str, input: bool) -> Option<&str> {
    let (speaker, text) = dialogue(line, input);
    let bracketed = if input {
        text.trim_matches(space)
    } else {
        text
    };
    if (!input || speaker.is_none())
        && let Some(inner) = bracketed
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
        && (!input || !inner.contains(['[', ']']))
        && !inner.trim_matches(space).is_empty()
    {
        return Some(inner);
    }
    if !input {
        if text.starts_with("###") {
            return None;
        }
        if let Some((action, speech)) = text.strip_prefix('*').and_then(|s| s.split_once('*'))
            && !action.is_empty()
            && !action.contains('\n')
            && !speech.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
        {
            return Some(speech);
        }
    }
    Some(text)
}

// The same constraints apply to raw decisions (before folding no-ops) and to
// persisted reactions. Only compare offsets in the original text. The Web
// reader gets the same ordering in UTF-16 and reveals whole graphemes.
#[derive(Default)]
struct Anchors {
    count: usize,
    end: usize,
}

impl Anchors {
    fn push(&mut self, line: &str, input: bool, phrase: &str) -> Result<(), &'static str> {
        if self.count >= 2 {
            return Err("短语反应超过两项");
        }
        let invalid = "短语不存在或不唯一";
        if phrase.is_empty() || phrase.trim_matches(space) != phrase {
            return Err(invalid);
        }
        let text = anchor_text(line, input).ok_or(invalid)?;
        // match_indices would miss overlapping occurrences.
        let start = text.find(phrase).ok_or(invalid)?;
        if text.rfind(phrase) != Some(start) {
            return Err(invalid);
        }
        let end = start + phrase.len();
        if end <= self.end {
            return Err("短语结束位置重复或逆序");
        }
        self.end = end;
        self.count += 1;
        Ok(())
    }
}

impl Expression {
    pub(super) fn count_eye_events(&self, prev_eye: Option<&str>) -> (usize, Option<&str>) {
        let mut count = 0;
        let mut current = self.initial_eye.as_deref();
        if current.is_some() && current != prev_eye {
            count += 1;
        }
        for reaction in &self.after {
            let next = reaction.eye.as_deref();
            if next.is_some() && next != current {
                count += 1;
            }
            current = next;
        }
        (count, current)
    }

    fn end(&self) -> (&str, Option<&str>) {
        self.after.last().map_or(
            (&self.initial, self.initial_eye.as_deref()),
            |after| (&after.target, after.eye.as_deref()),
        )
    }

    pub(super) fn check(
        &self,
        cast: &Cast,
        actor_id: &str,
        line: &str,
        input: bool,
    ) -> Result<(), &'static str> {
        let labels = &cast.expressions.labels;
        if !labels.contains_key(&self.initial) {
            return Err("未知的初始表情");
        }
        if self
            .initial_eye
            .as_deref()
            .is_some_and(|eye| !cast.expressions.actor_has_eye(actor_id, eye))
        {
            return Err("未知或该演员不可用的初始特殊眼型");
        }
        let mut anchors = Anchors::default();
        let mut current = (self.initial.as_str(), self.initial_eye.as_deref());
        for after in &self.after {
            if after
                .eye
                .as_deref()
                .is_some_and(|eye| !cast.expressions.actor_has_eye(actor_id, eye))
            {
                return Err("未知或该演员不可用的目标特殊眼型");
            }
            let next = (after.target.as_str(), after.eye.as_deref());
            if !labels.contains_key(&after.target) || next == current {
                return Err("未知或重复的目标表情");
            }
            anchors.push(line, input, &after.phrase)?;
            current = next;
        }
        Ok(())
    }
}

impl Slot {
    pub(super) fn end_expression<'a>(&'a self, cast: &'a Cast) -> (&'a str, Option<&'a str>) {
        match &self.expression {
            Some(e) => e.end(),
            None => (&cast.expressions.neutral, None),
        }
    }
}

#[derive(Default)]
struct Sequence<'a> {
    changes: Vec<&'a Decision>,
    anchors: Anchors,
}

type Decisions<'a> = BTreeMap<(usize, &'a str), Sequence<'a>>;

impl Direction {
    fn decisions<'a>(
        &'a self,
        decisions: &'a [Decision],
        frames: &[Frame],
    ) -> Result<Decisions<'a>, String> {
        let cast = &self.assets.cast;
        let mut indexed = Decisions::new();
        for (index, d) in decisions.iter().enumerate() {
            let item = index + 1;
            let error =
                |reason: &str| format!("第 {} 页表情{reason}（{}，第 {item} 项）", d.p, d.who);
            let i =
                d.p.as_u64()
                    .and_then(|p| usize::try_from(p).ok())
                    .and_then(|p| p.checked_sub(1))
                    .filter(|i| *i < frames.len())
                    .ok_or_else(|| error("页码越界"))?;
            let actor = cast.actor(&d.who).ok_or_else(|| error("演员不在名册"))?;
            if !frames[i].contains(&actor.id) {
                return Err(error("演员不在镜内"));
            }
            if !cast.expressions.labels.contains_key(&d.target) {
                return Err(error("目标未知"));
            }
            if d.eye
                .as_deref()
                .is_some_and(|eye| !cast.expressions.actor_has_eye(&actor.id, eye))
            {
                return Err(error("特殊眼型对该演员不可用"));
            }
            let sequence = indexed.entry((i, &actor.id)).or_default();
            if let Some(phrase) = &d.phrase {
                sequence
                    .anchors
                    .push(&self.pages[i], i < self.input_pages, phrase)
                    .map_err(error)?;
            } else if !sequence.changes.is_empty() {
                return Err(error("页首目标重复或排在短语后"));
            }
            sequence.changes.push(d);
        }
        Ok(indexed)
    }

    // Validate the batch against final blocking before applying any of it.
    // A malformed decision invalidates later decisions premised on it.
    pub(super) fn apply_expressions(
        &self,
        decisions: &[Decision],
        frames: &mut [Frame],
    ) -> Result<(), String> {
        let decisions = self.decisions(decisions, frames)?;
        let cast = &self.assets.cast;
        let mut previous = &self.previous;
        for (i, frame) in frames.iter_mut().enumerate() {
            for actor in &mut frame.actors {
                let (inherited_target, inherited_eye) = previous
                    .actors
                    .iter()
                    .find(|s| s.id == actor.id)
                    .map_or((cast.expressions.neutral.as_str(), None), |s| {
                        s.end_expression(cast)
                    });
                let mut expression = Expression {
                    initial: inherited_target.to_owned(),
                    initial_eye: inherited_eye.map(str::to_owned),
                    after: Vec::new(),
                };
                if let Some(sequence) = decisions.get(&(i, &actor.id)) {
                    for d in &sequence.changes {
                        if expression.end() == (d.target.as_str(), d.eye.as_deref()) {
                            continue;
                        }
                        if let Some(phrase) = &d.phrase {
                            expression.after.push(Reaction {
                                phrase: phrase.clone(),
                                target: d.target.clone(),
                                eye: d.eye.clone(),
                            });
                        } else {
                            expression.initial.clone_from(&d.target);
                            expression.initial_eye.clone_from(&d.eye);
                        }
                    }
                }
                actor.expression = Some(expression);
            }
            previous = frame;
        }
        Ok(())
    }
}
