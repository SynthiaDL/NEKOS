//! Expression cues refer to visible text, never source byte offsets or animation time.
use super::{Cast, Direction, Frame, SceneCut, Slot};
use crate::components::adv::space;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Decision {
    p: serde_json::Number,
    who: String,
    target: String,
    #[serde(deserialize_with = "Option::deserialize")]
    phrase: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Expression {
    initial: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub(super) after: Option<Reaction>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Reaction {
    phrase: String,
    target: String,
}

// Mirror inputLine and dialogue in the Web reader. Unlike ordinary model
// dialogue, player input admits ASCII colons, excludes URLs, and has no
// implicit speaker. Only an explicit signature survives a viewpoint switch.
fn dialogue(line: &str, input: bool) -> (Option<&str>, &str) {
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

fn unique_anchor(line: &str, input: bool, phrase: &str) -> bool {
    !phrase.is_empty()
        && phrase.trim_matches(space) == phrase
        && anchor_text(line, input).is_some_and(|text| {
            // match_indices would miss overlapping occurrences.
            text.find(phrase)
                .is_some_and(|first| Some(first) == text.rfind(phrase))
        })
}

impl Expression {
    pub(super) fn check(&self, cast: &Cast, line: &str, input: bool) -> Result<(), &'static str> {
        let labels = &cast.expressions.labels;
        if !labels.contains_key(&self.initial) {
            return Err("未知的初始表情");
        }
        if let Some(after) = &self.after {
            if !labels.contains_key(&after.target) || after.target == self.initial {
                return Err("未知或重复的目标表情");
            }
            if !unique_anchor(line, input, &after.phrase) {
                return Err("表情短语与本页正文不符或不唯一");
            }
        }
        Ok(())
    }
}

impl Slot {
    pub(super) fn end_expression<'a>(&'a self, cast: &'a Cast) -> &'a str {
        match &self.expression {
            Some(e) => e.after.as_ref().map_or(&e.initial, |after| &after.target),
            None => &cast.expressions.neutral,
        }
    }
}

type Decisions<'a> = BTreeMap<(usize, &'a str), &'a Decision>;

impl Direction {
    fn decisions<'a>(
        &'a self,
        decisions: &'a [Decision],
        frames: &[Frame],
        changes: &[(usize, SceneCut)],
    ) -> Result<Decisions<'a>, String> {
        let cast = &self.assets.cast;
        let mut indexed = Decisions::new();
        for d in decisions {
            let i =
                d.p.as_u64()
                    .and_then(|p| usize::try_from(p).ok())
                    .and_then(|p| p.checked_sub(1))
                    .filter(|i| *i < frames.len())
                    .ok_or_else(|| format!("表情页码 {} 越界", d.p))?;
            let error = |reason: &str| format!("第 {} 页表情{reason}", d.p);
            let actor = cast.actor(&d.who).ok_or_else(|| error("演员不在名册"))?;
            if !frames[i].contains(&actor.id) {
                let mut reason = format!("第 {} 页表情演员不在镜内（{}）", d.p, actor.name);
                if let Some((page, _)) = changes
                    .iter()
                    .rev()
                    .find(|&&(page, kind)| page <= i + 1 && kind == SceneCut::Room)
                {
                    use std::fmt::Write;
                    let _ = write!(reason, "，最近一次换地点在第 {page} 页");
                }
                return Err(reason);
            }
            if indexed.insert((i, &actor.id), d).is_some() {
                return Err(error("演员重复"));
            }
            if !cast.expressions.labels.contains_key(&d.target) {
                return Err(error("目标未知"));
            }
            if let Some(phrase) = &d.phrase
                && !unique_anchor(&self.pages[i], i < self.input_pages, phrase)
            {
                return Err(error("短语不存在或不唯一"));
            }
        }
        Ok(indexed)
    }

    // Validate the batch against final blocking before applying any of it.
    // A malformed decision invalidates later decisions premised on it. Keep
    // the camera and resolve the same continuation rules with no new cues.
    pub(super) fn apply_expressions(
        &self,
        decisions: &[Decision],
        changes: &[(usize, SceneCut)],
        frames: &mut [Frame],
    ) -> Option<String> {
        let (decisions, diagnostic) = match self.decisions(decisions, frames, changes) {
            Ok(indexed) => (indexed, None),
            Err(reason) => (Decisions::new(), Some(reason)),
        };
        let cast = &self.assets.cast;
        let mut previous = &self.previous;
        let mut rooms = changes
            .iter()
            .filter_map(|&(page, kind)| (kind == SceneCut::Room).then_some(page))
            .peekable();
        for (i, frame) in frames.iter_mut().enumerate() {
            let reset = rooms.next_if_eq(&(i + 1)).is_some();
            for actor in &mut frame.actors {
                let mut initial = previous
                    .actors
                    .iter()
                    .find(|s| !reset && s.id == actor.id)
                    .map_or(cast.expressions.neutral.as_str(), |s| {
                        s.end_expression(cast)
                    });
                let mut after = None;
                if let Some(d) = decisions.get(&(i, &actor.id))
                    && initial != d.target
                {
                    if let Some(phrase) = &d.phrase {
                        after = Some(Reaction {
                            phrase: phrase.clone(),
                            target: d.target.clone(),
                        });
                    } else {
                        initial = &d.target;
                    }
                }
                actor.expression = Some(Expression {
                    initial: initial.to_owned(),
                    after,
                });
            }
            previous = frame;
        }
        diagnostic
    }
}
