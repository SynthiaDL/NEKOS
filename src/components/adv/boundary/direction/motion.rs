//! Resolve semantic moves once, on the same boundary as cast and expressions.
use super::{Cast, Cue, Frame, Value, json};
use crate::components::adv::space;
use serde::{Deserialize, Serialize};
use strum::VariantArray;

const PLAYER: &str = "玩家";
const OBJECT: &str = "物件";
const PAN_OFFSET: i8 = 8;
const NEG_PAN_OFFSET: i8 = -PAN_OFFSET;
const CENTER_X: u8 = 50;
const MAX_X: u8 = 100;
const MIN_PAIR_GAP: u8 = 27;
const TURN_ENTRY_EDGE: u8 = 5;
const TURN_ENTRY_STEP: u8 = 34;
const STAY_PENALTY: u32 = 10_000;
const STAY_MOVE_WEIGHT: u32 = 8;

type Check<T = ()> = Result<T, &'static str>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, VariantArray)]
#[serde(rename_all = "snake_case")]
enum Op {
    Enter,
    EnterToward,
    Exit,
    Turn,
    TurnBack,
    Toward,
    Back,
    Swap,
    Join,
    JoinBefore,
    Lean,
    LeanHold,
    Straighten,
    Bow,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, VariantArray)]
#[serde(rename_all = "lowercase")]
enum Side {
    Auto,
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Movement {
    pub(super) p: usize,
    op: Op,
    who: String,
    #[serde(deserialize_with = "Option::deserialize")]
    to: Option<String>,
    side: Side,
    evidence: String,
}

pub(super) fn schema(names: &[&String]) -> Value {
    let mut who: Vec<_> = names.iter().map(|name| json!(name)).collect();
    who.push(json!(PLAYER));
    let mut targets = who.clone();
    targets.extend([json!(OBJECT), Value::Null]);
    json!({
        "type": "array",
        "items": {
            "type": "object",
            "additionalProperties": false,
            "required": ["p", "op", "who", "to", "side", "evidence"],
            "properties": {
                "p": {"type": "integer"},
                "op": {"type": "string", "enum": Op::VARIANTS},
                "who": {"type": "string", "enum": who},
                "to": {"type": ["string", "null"], "enum": targets},
                "side": {"type": "string", "enum": Side::VARIANTS},
                "evidence": {"type": "string"}
            }
        }
    })
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Lean {
    id: String,
    dir: i8,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct State {
    #[serde(deserialize_with = "Option::deserialize")]
    player_near: Option<String>,
    near_player: Vec<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    facing: Option<String>,
    pan: i8,
    leaning: Vec<Lean>,
}

impl State {
    fn empty() -> Self {
        Self {
            player_near: None,
            near_player: vec![],
            facing: None,
            pan: 0,
            leaning: vec![],
        }
    }

    fn from(frame: &Frame) -> Self {
        frame
            .staging
            .as_ref()
            .map_or_else(Self::empty, |staging| staging.state.clone())
    }

    fn clear_actor(&mut self, id: &str) {
        self.near_player.retain(|actor| actor != id);
        self.leaning.retain(|lean| lean.id != id);
        if self.player_near.as_deref() == Some(id) {
            self.player_near = None;
        }
        if self.facing.as_deref() == Some(id) {
            self.facing = None;
            self.pan = 0;
        }
    }

    fn is_leaning(&self, id: &str) -> bool {
        self.leaning.iter().any(|lean| lean.id == id)
    }
}

pub(super) fn projection(frame: &Frame, cast: &Cast) -> Value {
    let state = State::from(frame);
    let name = |id: &String| {
        cast.actors
            .iter()
            .find(|actor| actor.id == *id)
            .map(|actor| &actor.name)
    };
    json!({
        "playerNear": state.player_near.as_ref().and_then(name),
        "nearPlayer": state.near_player.iter().filter_map(name).collect::<Vec<_>>(),
        "facing": state.facing.as_ref().and_then(name),
        "leaning": state.leaning.iter().filter_map(|lean| name(&lean.id)).collect::<Vec<_>>()
    })
}

// Retain the input context for an independently checkable first frame at a history boundary.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Staging {
    before: Vec<String>,
    start: State,
    state: State,
    pub(super) moves: Vec<Movement>,
    lens: usize,
}

fn known(cast: &Cast, viewpoint: &str, id: &str) -> bool {
    cast.actors.iter().any(|actor| actor.id == id)
        && cast.actor(viewpoint).is_none_or(|actor| actor.id != id)
}

fn unique_actors(list: &[String], cast: &Cast, viewpoint: &str) -> bool {
    list.len() <= cast.layouts.len()
        && list
            .iter()
            .enumerate()
            .all(|(i, id)| known(cast, viewpoint, id) && !list[..i].contains(id))
}

fn valid_leaning(list: &[Lean], cast: &Cast, viewpoint: &str) -> bool {
    list.len() <= cast.layouts.len()
        && list.iter().enumerate().all(|(i, lean)| {
            known(cast, viewpoint, &lean.id)
                && matches!(lean.dir, -1 | 1)
                && !list[..i].iter().any(|prev| prev.id == lean.id)
        })
}

impl Staging {
    pub(super) fn check(
        &self,
        cast: &Cast,
        viewpoint: &str,
        frame: &Frame,
        prev: Option<&Frame>,
        line: &str,
        p: usize,
    ) -> Check {
        if !unique_actors(&self.before, cast, viewpoint)
            || self.lens > cast.layouts.len()
            || (self.lens == 0) != frame.actors.is_empty()
        {
            return Err("分镜取景基准不合法");
        }
        if let Some(old) = prev
            && (self.before != ids(old) || self.start != State::from(old))
        {
            return Err("相邻走位状态不衔接");
        }
        let start = &self.start;
        if !unique_actors(&start.near_player, cast, viewpoint)
            || !valid_leaning(&start.leaning, cast, viewpoint)
            || start
                .player_near
                .iter()
                .chain(&start.facing)
                .any(|actor| !known(cast, viewpoint, actor))
            || !matches!(start.pan, NEG_PAN_OFFSET | 0 | PAN_OFFSET)
            || (start.pan == 0) != start.facing.is_none()
        {
            return Err("分镜起始距离或视线无效");
        }
        if self
            .moves
            .iter()
            .any(|movement| movement.who != PLAYER && !known(cast, viewpoint, &movement.who))
        {
            return Err("走位演员不合法");
        }
        let end = advance(&self.before, frame, &self.moves, start, line, p)?;
        if end != self.state {
            return Err("分镜走位末态不一致");
        }
        let expected = cue(&self.moves, &self.before, frame);
        if frame.cue != expected {
            return Err("走位和切镜不一致");
        }
        Ok(())
    }
}

fn ids(frame: &Frame) -> Vec<String> {
    frame.actors.iter().map(|slot| slot.id.clone()).collect()
}

fn is_entry(op: Op) -> bool {
    matches!(op, Op::Enter | Op::EnterToward)
}

fn is_travel(op: Op) -> bool {
    matches!(
        op,
        Op::Enter
            | Op::EnterToward
            | Op::Exit
            | Op::Toward
            | Op::Back
            | Op::Join
            | Op::JoinBefore
            | Op::Swap
    )
}

fn is_posture(op: Op) -> bool {
    matches!(op, Op::Lean | Op::LeanHold | Op::Bow | Op::Straighten)
}

fn side_allowed(op: Op, side: Side) -> bool {
    match op {
        Op::Enter | Op::EnterToward | Op::Exit => true,
        Op::Turn | Op::TurnBack => matches!(side, Side::Auto | Side::Left | Side::Right),
        _ => side == Side::Auto,
    }
}

fn has_unique_evidence(movement: &Movement, line: &str, page: usize) -> bool {
    let evidence = &movement.evidence;
    movement.p == page
        && !evidence.is_empty()
        && evidence.trim_matches(space) == evidence
        && line
            .find(evidence)
            .is_some_and(|start| line.rfind(evidence) == Some(start))
}

fn same_actor_op_conflict(a: Op, b: Op) -> bool {
    a == b
        || matches!((a, b), (Op::Toward, Op::Back) | (Op::Back, Op::Toward))
        || (a == Op::EnterToward && matches!(b, Op::Enter | Op::Toward | Op::Back))
        || (b == Op::EnterToward && matches!(a, Op::Enter | Op::Toward | Op::Back))
        || (is_posture(a) && is_posture(b))
}

fn conflicts(earlier: &Movement, current: &Movement) -> bool {
    if matches!(
        (earlier.op, current.op),
        (Op::Turn, Op::TurnBack) | (Op::TurnBack, Op::Turn)
    ) {
        return true;
    }
    if earlier.who == current.who {
        if same_actor_op_conflict(earlier.op, current.op) {
            return true;
        }
        if is_travel(earlier.op)
            && is_travel(current.op)
            && (earlier.evidence.contains(&current.evidence)
                || current.evidence.contains(&earlier.evidence))
        {
            return true;
        }
    }
    if current.op == Op::Swap && earlier.op == Op::Swap {
        let actor = &current.who;
        let target = current.to.as_deref();
        if earlier.to.as_ref() == Some(actor)
            || earlier.to == current.to
            || Some(earlier.who.as_str()) == target
        {
            return true;
        }
    }
    false
}

fn lean_dir(frame: &Frame, who: &str, target: Option<&str>) -> i8 {
    let actor_x = frame
        .actors
        .iter()
        .find(|slot| slot.id == who)
        .map_or(CENTER_X, |slot| slot.x);
    let aim = frame
        .actors
        .iter()
        .find(|slot| Some(slot.id.as_str()) == target)
        .map_or(CENTER_X, |slot| slot.x);
    if actor_x > aim { -1 } else { 1 }
}

fn cue(moves: &[Movement], before: &[String], frame: &Frame) -> Cue {
    let enter = moves.iter().any(|movement| is_entry(movement.op));
    let exit = moves.iter().any(|movement| movement.op == Op::Exit);
    match (enter, exit) {
        (true, false) => Cue::Enter,
        (false, true) => Cue::Exit,
        (true, true) => Cue::Exchange,
        _ if before.len() == frame.actors.len() && before.iter().all(|id| frame.contains(id)) => {
            Cue::Hold
        }
        _ => Cue::Cut,
    }
}

fn advance(
    before: &[String],
    frame: &Frame,
    moves: &[Movement],
    start: &State,
    line: &str,
    p: usize,
) -> Check<State> {
    let mut state = start.clone();
    for (i, movement) in moves.iter().enumerate() {
        let (actor, target) = (&movement.who, movement.to.as_deref());
        if !has_unique_evidence(movement, line, p) {
            return Err("动作证据必须在当页原文唯一出现");
        }
        if moves[..i]
            .iter()
            .any(|earlier| conflicts(earlier, movement))
        {
            return Err("同一动作或路径重复，检查主动者和独立证据");
        }
        if !side_allowed(movement.op, movement.side) {
            return Err("该动作不能指定进退方向");
        }

        let player = actor == PLAYER;
        let seen = before.contains(actor);
        let visible = frame.contains(actor);
        let other = target.is_some_and(|id| id != actor && frame.contains(id));
        let prior = seen && target.is_some_and(|id| id != actor && before.iter().any(|b| id == b));

        match movement.op {
            Op::Enter if !seen && visible && target.is_none() => {}
            Op::EnterToward
                if !player
                    && !seen
                    && visible
                    && target == Some(PLAYER)
                    && !state.near_player.contains(actor) =>
            {
                state.near_player.push(actor.clone());
            }
            Op::Exit if seen && !visible && target.is_none() => state.clear_actor(actor),
            Op::Turn if player && other && state.facing != movement.to => {
                state.pan = match movement.side {
                    Side::Left => PAN_OFFSET,
                    Side::Right => NEG_PAN_OFFSET,
                    _ if frame
                        .actors
                        .iter()
                        .any(|slot| Some(slot.id.as_str()) == target && slot.x < CENTER_X) =>
                    {
                        PAN_OFFSET
                    }
                    _ => NEG_PAN_OFFSET,
                };
                state.facing.clone_from(&movement.to);
            }
            Op::TurnBack if player && target.is_some() && state.facing == movement.to => {
                state.facing = None;
                state.pan = 0;
            }
            Op::Toward if player && other && state.player_near.is_none() => {
                state.player_near.clone_from(&movement.to);
            }
            Op::Toward
                if visible && target == Some(PLAYER) && !state.near_player.contains(actor) =>
            {
                state.near_player.push(actor.clone());
            }
            Op::Back if player && target.is_some() && state.player_near == movement.to => {
                state.player_near = None;
            }
            Op::Back if visible && target == Some(PLAYER) && state.near_player.contains(actor) => {
                state.near_player.retain(|id| id != actor);
            }
            Op::Swap if prior && visible && other => {}
            Op::Join if visible && other => {}
            Op::JoinBefore if prior && !(visible && other) => {}
            Op::Lean | Op::Bow | Op::LeanHold
                if visible
                    && !state.is_leaning(actor)
                    && (other || matches!(target, None | Some(PLAYER | OBJECT))) =>
            {
                if movement.op == Op::LeanHold {
                    state.leaning.push(Lean {
                        id: actor.clone(),
                        dir: lean_dir(frame, actor, target),
                    });
                }
            }
            Op::Straighten if visible && target.is_none() && state.is_leaning(actor) => {
                state.leaning.retain(|lean| lean.id != *actor);
            }
            Op::Exit => return Err("离场人物不在镜内或仍然留场"),
            Op::Enter => return Err("进场人物已经入镜或不在末镜"),
            Op::Back => return Err("退回必须对应同一个人的已有前移"),
            _ => return Err("走位主体、对象、前后镜或持续状态不符合动作要求"),
        }
    }
    if frame.actors.is_empty() {
        state = State::empty();
    }
    Ok(state)
}

fn identity(cast: &Cast, name: &str) -> Check<String> {
    if matches!(name, PLAYER | OBJECT) {
        return Ok(name.to_owned());
    }
    cast.actor(name)
        .map(|actor| actor.id.clone())
        .ok_or("走位包含未知演员")
}

pub(super) fn plan(
    previous: &Frame,
    frame: &mut Frame,
    cast: &Cast,
    viewpoint: &str,
    mut moves: Vec<Movement>,
    line: &str,
    page: usize,
) -> Check {
    let before = ids(previous);
    let start = State::from(previous);
    for movement in &mut moves {
        movement.who = identity(cast, &movement.who)?;
        movement.to = movement
            .to
            .as_deref()
            .map(|name| identity(cast, name))
            .transpose()?;
        if movement.op == Op::Back && movement.to.is_none() {
            movement.to = if movement.who == PLAYER {
                start.player_near.clone()
            } else if start.near_player.contains(&movement.who) {
                Some(PLAYER.into())
            } else {
                None
            };
        }
    }
    frame.cue = cue(&moves, &before, frame);
    let physical = matches!(frame.cue, Cue::Enter | Cue::Exit | Cue::Exchange);
    let direct = frame
        .actors
        .iter()
        .filter(|slot| !previous.contains(&slot.id))
        .all(|slot| {
            moves
                .iter()
                .any(|movement| is_entry(movement.op) && movement.who == slot.id)
        })
        && previous
            .actors
            .iter()
            .filter(|slot| !frame.contains(&slot.id))
            .all(|slot| {
                moves
                    .iter()
                    .any(|movement| movement.op == Op::Exit && movement.who == slot.id)
            });
    if direct {
        for slot in &mut frame.actors {
            if let Some(old) = previous.actors.iter().find(|prior| prior.id == slot.id) {
                slot.x = old.x;
            }
        }
        if physical {
            place(previous, frame, &moves, cast);
        }
    }
    apply_reblocking(previous, frame, &moves)?;
    let state = advance(&before, frame, &moves, &start, line, page)?;
    let count = frame.actors.len();
    let lens = if direct && count > 0 && !before.is_empty() {
        let prev_lens = previous
            .staging
            .as_ref()
            .map_or(before.len(), |staging| staging.lens);
        if count >= 3
            && count > prev_lens
            && prev_lens > 0
            && cast.layouts[count - 1].lens != cast.layouts[prev_lens - 1].lens
        {
            count
        } else {
            prev_lens
        }
    } else {
        count
    };
    frame.staging = Some(Box::new(Staging {
        before,
        start,
        state,
        moves,
        lens,
    }));
    frame.check(cast, viewpoint)?;
    Ok(())
}

fn apply_reblocking(previous: &Frame, frame: &mut Frame, moves: &[Movement]) -> Check {
    for movement in moves {
        if !matches!(movement.op, Op::Swap | Op::Join) {
            continue;
        }
        let i = frame
            .actors
            .iter()
            .position(|slot| slot.id == movement.who)
            .ok_or("走位者不可见")?;
        let j = frame
            .actors
            .iter()
            .position(|slot| Some(&slot.id) == movement.to.as_ref())
            .ok_or("走位目标不可见")?;
        let (x, y) = (frame.actors[i].x, frame.actors[j].x);
        if movement.op == Op::Swap {
            frame.actors[i].x = y;
            frame.actors[j].x = x;
        } else {
            let gap = match frame.actors.len() {
                2 => 21,
                3 => 17,
                _ => 12,
            };
            if x.abs_diff(y) > gap {
                let target = if x < y { y - gap } else { y + gap };
                if let Some(free) = (1u8..MAX_X)
                    .filter(|candidate| {
                        candidate.abs_diff(y) >= gap
                            && candidate.abs_diff(y) < x.abs_diff(y)
                            && frame
                                .actors
                                .iter()
                                .enumerate()
                                .all(|(k, slot)| k == i || slot.x.abs_diff(*candidate) >= gap)
                    })
                    .min_by_key(|candidate| candidate.abs_diff(target))
                {
                    frame.actors[i].x = free;
                }
            }
        }
        frame.actors.sort_by_key(|slot| slot.x);
        if movement.op == Op::Join
            && frame.actors.len() == 2
            && frame.actors.iter().all(|slot| !previous.contains(&slot.id))
        {
            let half = (frame.actors[0].x.abs_diff(frame.actors[1].x) / 2).max(1);
            frame.actors[0].x = CENTER_X - half;
            frame.actors[1].x = CENTER_X + half;
        }
    }
    Ok(())
}

// Find the least disruptive continuous placement. A vacant landing costs
// nothing. Penalize moving another person before optimizing travel distance.
fn place(previous: &Frame, frame: &mut Frame, moves: &[Movement], cast: &Cast) {
    let n = frame.actors.len();
    if n < 2 || previous.actors.is_empty() {
        return;
    }
    // Two undirected arrivals around a solo subject use opposite vacancies.
    // Preserve the relative order of both arrivals and the existing mark.
    if n == 3
        && previous.actors.len() == 1
        && moves
            .iter()
            .filter(|movement| is_entry(movement.op) && movement.side == Side::Auto)
            .count()
            == 2
        && !moves.iter().any(|movement| movement.op == Op::Turn)
        && let Some(i) = frame
            .actors
            .iter()
            .position(|slot| slot.id == previous.actors[0].id)
    {
        let anchor = frame.actors.remove(i);
        frame.actors.insert(1, anchor);
    }
    let group = ids(frame);
    let refs: Vec<_> = group.iter().map(String::as_str).collect();
    let preferred = cast.positions(&refs);
    let turn = moves.iter().any(|movement| movement.op == Op::Turn);
    if n == 2 && previous.actors.len() == 1 && frame.contains(&previous.actors[0].id) {
        let single = &previous.actors[0];
        if let Some(entry) = moves.iter().find(|movement| is_entry(movement.op)) {
            let left = match entry.side {
                Side::Left => true,
                Side::Right => false,
                _ => frame.actors[0].id == entry.who,
            };
            frame
                .actors
                .sort_by_key(|slot| (slot.id == entry.who) != left);
            let refs: Vec<_> = frame.actors.iter().map(|slot| slot.id.as_str()).collect();
            let pair = cast.positions(&refs);
            let keep_single = if turn {
                if left {
                    single.x >= TURN_ENTRY_EDGE + MIN_PAIR_GAP
                } else {
                    single.x <= (MAX_X - TURN_ENTRY_EDGE) - MIN_PAIR_GAP
                }
            } else if left {
                single.x >= pair[0].saturating_add(MIN_PAIR_GAP)
            } else {
                single.x.saturating_add(MIN_PAIR_GAP) <= pair[1]
            };
            for (i, slot) in frame.actors.iter_mut().enumerate() {
                slot.x = if !keep_single {
                    pair[i]
                } else if slot.id == single.id {
                    single.x
                } else if turn {
                    if left {
                        single
                            .x
                            .saturating_sub(TURN_ENTRY_STEP)
                            .max(TURN_ENTRY_EDGE)
                    } else {
                        single
                            .x
                            .saturating_add(TURN_ENTRY_STEP)
                            .min(MAX_X - TURN_ENTRY_EDGE)
                    }
                } else {
                    pair[i]
                };
            }
            frame.actors.sort_by_key(|slot| slot.x);
            return;
        }
    }
    if !moves.iter().any(|movement| is_entry(movement.op)) {
        return;
    }
    let gap = match n {
        2 => usize::from(MIN_PAIR_GAP),
        3 => 23,
        4 => 19,
        5 => 16,
        6 => 14,
        7 => 12,
        _ => 10,
    };
    let margin = if n <= 4 { 12 } else { 6 };
    let max_x = usize::from(MAX_X);
    let mut costs = vec![0u32; max_x + 1];
    let mut rows = vec![];
    for (i, slot) in frame.actors.iter().enumerate() {
        let old = previous.actors.iter().find(|prior| prior.id == slot.id);
        let mut next = vec![u32::MAX; max_x + 1];
        let mut parent = vec![0usize; max_x + 1];
        let mut best = 0;
        for x in margin..=max_x - margin {
            if i > 0 {
                if x < margin + gap {
                    continue;
                }
                if costs[x - gap] < costs[best] {
                    best = x - gap;
                }
                if costs[best] == u32::MAX {
                    continue;
                }
            }
            let delta = x.abs_diff(usize::from(old.map_or(preferred[i], |prior| prior.x)));
            let dist = u32::try_from(delta).expect("bounded position");
            next[x] = costs[best]
                + if old.is_some() && dist > 0 {
                    STAY_PENALTY + STAY_MOVE_WEIGHT * dist * dist
                } else {
                    dist * dist
                };
            parent[x] = best;
        }
        costs = next;
        rows.push(parent);
    }
    let mut at = costs
        .iter()
        .enumerate()
        .min_by_key(|(_, cost)| *cost)
        .expect("candidate")
        .0;
    if costs[at] == u32::MAX {
        for (slot, x) in frame.actors.iter_mut().zip(preferred) {
            slot.x = *x;
        }
        return;
    }
    for (slot, row) in frame.actors.iter_mut().zip(rows).rev() {
        slot.x = u8::try_from(at).expect("bounded position");
        at = row[at];
    }
}

// A continuous run beginning in this draft (or already forced to widen) can
// reserve framing for its peak. Never rewrite an already committed frame or a
// leading frame that smoothly inherited the previous turn's lens.
pub(super) fn lock_lens(frames: &mut [Frame], previous: &Frame) {
    let committed_lens = previous
        .staging
        .as_ref()
        .map_or(previous.actors.len(), |staging| staging.lens);
    let lens_of = |frame: &Frame| frame.staging.as_ref().map_or(0, |staging| staging.lens);
    let mut i = 0;
    while i < frames.len() {
        let widened = if i == 0 {
            committed_lens > 0 && lens_of(&frames[0]) != committed_lens
        } else {
            lens_of(&frames[i]) != lens_of(&frames[i - 1])
        };
        let fresh = frames[i].cue == Cue::Cut
            || frames[i]
                .staging
                .as_ref()
                .is_some_and(|staging| staging.before.is_empty())
            || widened;
        let mut end = i + 1;
        while end < frames.len()
            && frames[end].cue != Cue::Cut
            && !frames[end - 1].actors.is_empty()
            && !frames[end].actors.is_empty()
            && (fresh || lens_of(&frames[end]) == lens_of(&frames[end - 1]))
        {
            end += 1;
        }
        if fresh && !frames[i].actors.is_empty() {
            let peak = frames[i..end]
                .iter()
                .map(|frame| frame.actors.len())
                .max()
                .unwrap_or(1);
            let basis = if peak <= 2 {
                frames[i].actors.len()
            } else {
                peak
            };
            for frame in &mut frames[i..end] {
                if let Some(plan) = frame.staging.as_mut() {
                    plan.lens = basis;
                }
            }
        }
        i = end;
    }
}
