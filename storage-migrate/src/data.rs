//! Offline persistent-format inspection and explicit historical projections.
use crate::planning;
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

#[derive(Debug, Default)]
pub struct DataInspection {
    pub legacy_records: usize,
    pub legacy_locations: Vec<String>,
    pub reset_required: Vec<String>,
    pub issues: Vec<String>,
    pub opaque_documents: Vec<String>,
}
#[derive(Debug)]
struct DocumentChange {
    table: &'static str,
    owner: String,
    kind: String,
    version: u32,
    payload: Option<String>,
}
#[derive(Default)]
struct Plan {
    inspection: DataInspection,
    documents: Vec<DocumentChange>,
    usage: Vec<(&'static str, String, Option<u64>, String)>,
    clear_caches: bool,
    materialized_documents: usize,
}

fn migrate_planning_payload(
    version: u32,
    payload: &str,
    ctx: planning::MigrationContext<'_>,
) -> Result<(u32, String, bool, planning::BackfillActorMap)> {
    let value: Value = serde_json::from_str(payload)?;
    ensure!(!value.is_null(), "JSON null is not a tombstone");
    let (migrated, reset) = planning::migrate(value, version, ctx)?;
    let actors = planning::extract_current_actors(&migrated)?;
    Ok((
        planning::CURRENT_VERSION,
        serde_json::to_string(&migrated)?,
        reset,
        actors,
    ))
}

fn document_payload<'a>(
    kind: &str,
    version: u32,
    payload: &str,
    turn: Option<usize>,
    turn_time: &'a dyn Fn(usize) -> Option<&'a str>,
    fallback_time: Option<&'a str>,
    renames: &crate::ExpressionRenames,
) -> Result<(u32, String, bool)> {
    let mut value: Value = serde_json::from_str(payload)?;
    if !kind.starts_with("nekos.") {
        return Ok((version, payload.to_owned(), false));
    }
    ensure!(!value.is_null(), "JSON null is not a tombstone");
    let reset = false;
    let current = match kind {
        "nekos.planning" => {
            let (current, converted, was_reset, _) = migrate_planning_payload(
                version,
                payload,
                planning::MigrationContext {
                    turn,
                    turn_time,
                    fallback_time,
                    parent_actors: None,
                    parent_time: None,
                    reset: true,
                },
            )?;
            return Ok((current, converted, was_reset));
        }
        "nekos.narrative" => {
            ensure!(
                matches!(version, 1 | 2),
                "unsupported narrative version {version}"
            );
            let object = value
                .as_object_mut()
                .context("narrative must be an object")?;
            ensure!(
                object
                    .keys()
                    .all(|k| matches!(k.as_str(), "elapsed_minutes" | "narrative")
                        || (version == 1 && k == "options")),
                "unknown narrative field"
            );
            ensure!(
                object.get("narrative").is_some_and(Value::is_string),
                "invalid narrative"
            );
            if let Some(options) = object.remove("options") {
                ensure!(options.is_array(), "invalid narrative options");
            }
            let elapsed = object.entry("elapsed_minutes").or_insert(json!(0));
            ensure!(
                elapsed.as_u64().is_some_and(|v| u32::try_from(v).is_ok()),
                "invalid elapsed_minutes"
            );
            2
        }
        "nekos.response.writer" => {
            ensure!(version == 1, "unsupported writer receipt version {version}");
            let object = value.as_object().context("invalid writer receipt")?;
            ensure!(
                object
                    .keys()
                    .all(|k| matches!(k.as_str(), "model" | "message")),
                "unknown writer receipt field"
            );
            ensure!(
                object.get("model").is_some_and(Value::is_string)
                    && object
                        .get("message")
                        .is_some_and(|m| m["role"].is_string() && m["parts"].is_array()),
                "invalid writer receipt fields"
            );
            1
        }
        "nekos.adv.backgrounds" => {
            ensure!(turn.is_some(), "ADV backgrounds require a committed turn");
            ensure!(
                matches!(version, 1 | 2),
                "unsupported ADV background version {version}"
            );
            if version == 1 {
                migrate_backgrounds_v1_to_v2(&mut value)?;
            }
            inspect_backgrounds(&value, false)?;
            2
        }
        "nekos.adv.direction" => {
            ensure!(
                turn.is_some() && matches!(version, 1..=6),
                "unsupported ADV direction location/version"
            );
            if version == 1 {
                migrate_direction_v1_to_v2(&mut value)?;
            }
            if version <= 2 {
                migrate_direction_v2_to_v3(&mut value)?;
            }
            if version <= 3 {
                migrate_direction_v3_to_v4(&mut value)?;
            }
            if version <= 4 {
                migrate_direction_v4_to_v5(&mut value)?;
            }
            if version <= 5 {
                migrate_direction_v5_to_v6(&mut value)?;
            }
            inspect_direction(&value)?;
            if !renames.is_empty() {
                rename_direction_expressions(&mut value, renames)?;
                inspect_direction(&value)?;
            }
            6
        }
        "nekos.adv.scenery" => {
            ensure!(
                turn.is_some() && matches!(version, 1..=3),
                "unsupported ADV scenery location/version"
            );
            if version == 1 {
                migrate_scenery_v1_to_v2(&mut value)?;
            }
            if version <= 2 {
                migrate_scenery_v2_to_v3(&mut value)?;
            }
            inspect_scenery(&value)?;
            3
        }
        "nekos.options" => {
            ensure!(version == 1, "unsupported options version {version}");
            validate_options(&value)?;
            1
        }
        "nekos.expression-tasks" => {
            ensure!(
                version == 1,
                "unsupported expression cache version {version}"
            );
            ensure!(
                value["source"].is_string() && value["labels"].is_array(),
                "invalid expression cache"
            );
            1
        }
        kind if kind.starts_with("nekos.") => bail!("unknown NEKOS document kind {kind}"),
        _ => return Ok((version, payload.to_owned(), false)),
    };
    Ok((current, serde_json::to_string(&value)?, reset))
}

fn update_direction_slots(
    value: &mut Value,
    mut update: impl FnMut(&mut serde_json::Map<String, Value>) -> Result<()>,
) -> Result<()> {
    if value["status"] == "unavailable" {
        return Ok(());
    }
    for frame in value
        .get_mut("frames")
        .and_then(Value::as_array_mut)
        .context("invalid direction frames")?
    {
        for actor in frame
            .get_mut("actors")
            .and_then(Value::as_array_mut)
            .context("invalid direction cast")?
        {
            update(actor.as_object_mut().context("invalid direction slot")?)?;
        }
    }
    Ok(())
}

// A null expression retains the original idle. Never infer a face from old dialogue.
fn migrate_direction_v1_to_v2(value: &mut Value) -> Result<()> {
    update_direction_slots(value, |slot| {
        ensure!(
            !slot.contains_key("expression"),
            "unexpected legacy expression"
        );
        slot.insert("expression".into(), Value::Null);
        Ok(())
    })
}

// A directed face always has an explicit sequence, even when it only holds.
fn migrate_direction_v2_to_v3(value: &mut Value) -> Result<()> {
    update_direction_slots(value, |slot| {
        let expression = slot
            .get_mut("expression")
            .context("invalid direction slot")?;
        if !expression.is_null() {
            let after = expression
                .get_mut("after")
                .context("invalid initial expression")?;
            *after = match after {
                Value::Null => Value::Array(vec![]),
                Value::Object(_) => Value::Array(vec![after.take()]),
                _ => bail!("invalid legacy triggered expression"),
            };
        }
        Ok(())
    })
}

fn migrate_direction_v3_to_v4(value: &mut Value) -> Result<()> {
    if value["status"] == "unavailable" {
        return Ok(());
    }
    for f in value
        .get_mut("frames")
        .and_then(Value::as_array_mut)
        .context("invalid direction frames")?
    {
        let frame = f.as_object_mut().context("invalid direction frame")?;
        ensure!(
            !frame.contains_key("action"),
            "unexpected action in legacy frame"
        );
        let cue = frame.get_mut("cue").context("missing direction cue")?;
        let action = if matches!(cue.as_str(), Some("lift" | "look")) {
            std::mem::replace(cue, Value::String("hold".into()))
        } else {
            Value::Null
        };
        frame.insert("action".into(), action);
    }
    Ok(())
}

fn migrate_direction_v4_to_v5(value: &mut Value) -> Result<()> {
    update_direction_slots(value, |slot| {
        let expression = slot
            .get_mut("expression")
            .context("invalid direction slot")?;
        if !expression.is_null() {
            let expr = expression
                .as_object_mut()
                .context("invalid initial expression")?;
            ensure!(
                !expr.contains_key("initial_eye"),
                "unexpected initial_eye in legacy expression"
            );
            expr.insert("initial_eye".into(), Value::Null);
            for reaction in expr
                .get_mut("after")
                .and_then(Value::as_array_mut)
                .context("invalid triggered expression list")?
            {
                let item = reaction
                    .as_object_mut()
                    .context("invalid triggered expression")?;
                ensure!(
                    !item.contains_key("eye"),
                    "unexpected eye in legacy triggered expression"
                );
                item.insert("eye".into(), Value::Null);
            }
        }
        Ok(())
    })
}

fn migrate_direction_v5_to_v6(value: &mut Value) -> Result<()> {
    if value["status"] == "unavailable" {
        return Ok(());
    }
    for frame in value
        .get_mut("frames")
        .and_then(Value::as_array_mut)
        .context("invalid direction frames")?
    {
        let obj = frame.as_object_mut().context("invalid direction frame")?;
        ensure!(
            !obj.contains_key("staging"),
            "unexpected staging in legacy frame"
        );
        obj.insert("staging".into(), Value::Null);
    }
    Ok(())
}

fn rename_direction_expressions(
    value: &mut Value,
    renames: &crate::ExpressionRenames,
) -> Result<()> {
    let remap = |slot: &mut Value| {
        if let Some(id) = slot.as_str()
            && let Some(target) = renames.get(id)
        {
            *slot = Value::String(target.to_owned());
        }
    };
    update_direction_slots(value, |slot| {
        let expression = slot
            .get_mut("expression")
            .context("invalid direction slot")?;
        if !expression.is_null() {
            remap(&mut expression["initial"]);
            for reaction in expression["after"]
                .as_array_mut()
                .context("invalid triggered expression list")?
            {
                remap(&mut reaction["target"]);
            }
        }
        Ok(())
    })
}

const DIRECTION_PLAYER: &str = "玩家";
const DIRECTION_OBJECT: &str = "物件";

fn is_actor_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase())
}

// Match the Web reader's trim semantics, including BOM.
fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

pub(crate) fn is_expression_id(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

// Pack membership and phrase uniqueness in the actual text are checked by the runtime.
fn inspect_expression(value: &Value) -> Result<()> {
    let id = |v: &Value| v.as_str().is_some_and(is_expression_id);
    let eye = |v: &Value| v.is_null() || id(v);
    let Some(object) = value.as_object() else {
        bail!("invalid initial expression");
    };
    ensure!(
        object.len() == 3
            && object.contains_key("after")
            && object.get("initial").is_some_and(id)
            && object.get("initial_eye").is_some_and(eye),
        "invalid initial expression"
    );
    let after = object["after"]
        .as_array()
        .context("invalid triggered expression list")?;
    ensure!(after.len() <= 2, "too many triggered expressions");
    let mut previous = (&object["initial"], &object["initial_eye"]);
    let mut previous_phrase = None;
    for (index, reaction) in after.iter().enumerate() {
        ensure!(
            reaction.as_object().is_some_and(|o| {
                o.len() == 3
                    && o.get("target").is_some_and(id)
                    && o.get("eye").is_some_and(eye)
                    && o.get("phrase").and_then(Value::as_str).is_some_and(|s| {
                        !s.is_empty()
                            && s.trim_matches(is_js_space) == s
                            && previous_phrase != Some(s)
                    })
            }) && (&reaction["target"], &reaction["eye"]) != previous,
            "invalid triggered expression at item {}",
            index + 1
        );
        previous = (&reaction["target"], &reaction["eye"]);
        previous_phrase = reaction["phrase"].as_str();
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DirectionOp {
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

impl DirectionOp {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "enter" => Self::Enter,
            "enter_toward" => Self::EnterToward,
            "exit" => Self::Exit,
            "turn" => Self::Turn,
            "turn_back" => Self::TurnBack,
            "toward" => Self::Toward,
            "back" => Self::Back,
            "swap" => Self::Swap,
            "join" => Self::Join,
            "join_before" => Self::JoinBefore,
            "lean" => Self::Lean,
            "lean_hold" => Self::LeanHold,
            "straighten" => Self::Straighten,
            "bow" => Self::Bow,
            _ => return None,
        })
    }

    fn is_travel(self) -> bool {
        matches!(
            self,
            Self::Enter
                | Self::EnterToward
                | Self::Exit
                | Self::Toward
                | Self::Back
                | Self::Join
                | Self::JoinBefore
                | Self::Swap
        )
    }

    fn is_gesture(self) -> bool {
        matches!(
            self,
            Self::Lean | Self::LeanHold | Self::Bow | Self::Straighten
        )
    }

    fn conflicts_same_actor(self, other: Self) -> bool {
        self == other
            || (self.is_gesture() && other.is_gesture())
            || matches!(
                (self, other),
                (Self::Toward | Self::EnterToward, Self::Back)
                    | (Self::Back | Self::EnterToward, Self::Toward)
                    | (Self::Enter | Self::Toward | Self::Back, Self::EnterToward)
                    | (Self::EnterToward, Self::Enter)
            )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DirectionSide {
    Auto,
    Left,
    Right,
    Top,
    Bottom,
}

impl DirectionSide {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => Self::Auto,
            "left" => Self::Left,
            "right" => Self::Right,
            "top" => Self::Top,
            "bottom" => Self::Bottom,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DirectionLeaning {
    id: String,
    dir: i8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DirectionState {
    player_near: Option<String>,
    near_player: Vec<String>,
    facing: Option<String>,
    pan: i8,
    leaning: Vec<DirectionLeaning>,
}

impl DirectionState {
    fn empty() -> Self {
        Self {
            player_near: None,
            near_player: Vec::new(),
            facing: None,
            pan: 0,
            leaning: Vec::new(),
        }
    }

    fn clear_actor(&mut self, id: &str) {
        self.near_player.retain(|a| a != id);
        self.leaning.retain(|a| a.id != id);
        if self.player_near.as_deref() == Some(id) {
            self.player_near = None;
        }
        if self.facing.as_deref() == Some(id) {
            self.facing = None;
            self.pan = 0;
        }
    }

    fn is_leaning(&self, id: &str) -> bool {
        self.leaning.iter().any(|l| l.id == id)
    }
}

struct DirectionMove {
    op: DirectionOp,
    who: String,
    to: Option<String>,
    side: DirectionSide,
    evidence: String,
}

fn parse_actor_list(value: &Value, label: &str) -> Result<Vec<String>> {
    let items = value
        .as_array()
        .with_context(|| format!("invalid direction {label}"))?;
    ensure!(items.len() <= 101, "invalid direction {label}");
    let mut seen = BTreeSet::new();
    let mut list = Vec::with_capacity(items.len());
    for item in items {
        let id = item
            .as_str()
            .filter(|s| is_actor_id(s))
            .with_context(|| format!("invalid direction {label}"))?;
        ensure!(seen.insert(id), "invalid direction {label}");
        list.push(id.to_owned());
    }
    Ok(list)
}

fn parse_optional_actor(value: &Value, label: &str) -> Result<Option<String>> {
    if value.is_null() {
        return Ok(None);
    }
    let id = value
        .as_str()
        .filter(|s| is_actor_id(s))
        .with_context(|| format!("invalid direction {label}"))?;
    Ok(Some(id.to_owned()))
}

fn parse_direction_leaning(value: &Value) -> Result<Vec<DirectionLeaning>> {
    let items = value.as_array().context("invalid direction leaning")?;
    ensure!(items.len() <= 101, "invalid direction leaning");
    let mut seen = BTreeSet::new();
    let mut list = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_object().context("invalid direction leaning")?;
        ensure!(obj.len() == 2, "invalid direction leaning");
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| is_actor_id(s))
            .context("invalid direction leaning")?;
        ensure!(seen.insert(id), "invalid direction leaning");
        let dir = match obj.get("dir").and_then(Value::as_i64) {
            Some(-1) => -1i8,
            Some(1) => 1i8,
            _ => bail!("invalid direction leaning"),
        };
        list.push(DirectionLeaning {
            id: id.to_owned(),
            dir,
        });
    }
    Ok(list)
}

fn parse_direction_state(value: &Value) -> Result<DirectionState> {
    let obj = value
        .as_object()
        .context("invalid direction staging state")?;
    ensure!(obj.len() == 5, "invalid direction staging state");
    let player_near = parse_optional_actor(
        obj.get("playerNear")
            .context("invalid direction staging state")?,
        "playerNear",
    )?;
    let near_player = parse_actor_list(
        obj.get("nearPlayer")
            .context("invalid direction staging state")?,
        "nearPlayer",
    )?;
    let facing = parse_optional_actor(
        obj.get("facing")
            .context("invalid direction staging state")?,
        "facing",
    )?;
    let pan = match obj.get("pan").and_then(Value::as_i64) {
        Some(-8) => -8i8,
        Some(0) => 0i8,
        Some(8) => 8i8,
        _ => bail!("invalid direction pan"),
    };
    ensure!(
        (pan == 0) == facing.is_none(),
        "invalid direction pan/facing"
    );
    let leaning =
        parse_direction_leaning(obj.get("leaning").context("invalid direction leaning")?)?;
    Ok(DirectionState {
        player_near,
        near_player,
        facing,
        pan,
        leaning,
    })
}

fn parse_direction_move(value: &Value, expected_page: usize) -> Result<DirectionMove> {
    let obj = value.as_object().context("invalid direction move")?;
    ensure!(obj.len() == 6, "invalid direction move");
    let p = obj
        .get("p")
        .and_then(Value::as_u64)
        .context("invalid direction move page")?;
    ensure!(
        u64::try_from(expected_page).ok() == Some(p),
        "invalid direction move page"
    );
    let op = obj
        .get("op")
        .and_then(Value::as_str)
        .and_then(DirectionOp::parse)
        .context("invalid direction move op")?;
    let who = obj
        .get("who")
        .and_then(Value::as_str)
        .filter(|s| *s == DIRECTION_PLAYER || is_actor_id(s))
        .context("invalid direction move who")?;
    let to = match obj.get("to").context("invalid direction move to")? {
        Value::Null => None,
        Value::String(s) if s == DIRECTION_PLAYER || s == DIRECTION_OBJECT || is_actor_id(s) => {
            Some(s.clone())
        }
        _ => bail!("invalid direction move to"),
    };
    let side = obj
        .get("side")
        .and_then(Value::as_str)
        .and_then(DirectionSide::parse)
        .context("invalid direction move side")?;
    let side_allowed = match op {
        DirectionOp::Enter | DirectionOp::EnterToward | DirectionOp::Exit => true,
        DirectionOp::Turn | DirectionOp::TurnBack => {
            matches!(
                side,
                DirectionSide::Auto | DirectionSide::Left | DirectionSide::Right
            )
        }
        _ => side == DirectionSide::Auto,
    };
    ensure!(side_allowed, "invalid direction move side");
    let evidence = obj
        .get("evidence")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.trim_matches(is_js_space) == *s)
        .context("invalid direction move evidence")?;
    Ok(DirectionMove {
        op,
        who: who.to_owned(),
        to,
        side,
        evidence: evidence.to_owned(),
    })
}

fn advance_direction_staging(
    before: &[String],
    cast: &[(&str, u8)],
    moves: &[DirectionMove],
    start: &DirectionState,
) -> Result<DirectionState> {
    let mut s = start.clone();
    let actor_x = |id: &str| cast.iter().find(|(a, _)| *a == id).map(|(_, x)| *x);
    for (i, m) in moves.iter().enumerate() {
        let w = m.who.as_str();
        let t = m.to.as_deref();
        let evidence = m.evidence.as_str();
        let player = w == DIRECTION_PLAYER;
        let seen = before.iter().any(|id| id == w);
        let visible = actor_x(w).is_some();
        let other = t.is_some_and(|a| a != w && actor_x(a).is_some());
        let prior = seen && t.is_some_and(|a| a != w && before.iter().any(|b| a == b));

        for earlier in &moves[..i] {
            let conflict = matches!(
                (earlier.op, m.op),
                (DirectionOp::Turn, DirectionOp::TurnBack)
                    | (DirectionOp::TurnBack, DirectionOp::Turn)
            ) || (earlier.who == m.who
                && (earlier.op.conflicts_same_actor(m.op)
                    || (earlier.op.is_travel()
                        && m.op.is_travel()
                        && (earlier.evidence.contains(evidence)
                            || evidence.contains(earlier.evidence.as_str())))))
                || (m.op == DirectionOp::Swap
                    && earlier.op == DirectionOp::Swap
                    && (earlier.to.as_deref() == Some(w)
                        || earlier.to == m.to
                        || Some(earlier.who.as_str()) == t));
            ensure!(!conflict, "conflicting direction moves");
        }

        match m.op {
            DirectionOp::Enter if !seen && visible && t.is_none() => {}
            DirectionOp::EnterToward
                if !seen
                    && visible
                    && t == Some(DIRECTION_PLAYER)
                    && !s.near_player.iter().any(|a| a == w) =>
            {
                s.near_player.push(w.to_owned());
            }
            DirectionOp::Exit if seen && !visible && t.is_none() => s.clear_actor(w),
            DirectionOp::Turn if player && other && s.facing != m.to => {
                s.pan = match m.side {
                    DirectionSide::Left => 8,
                    DirectionSide::Right => -8,
                    _ if t.and_then(actor_x).is_some_and(|x| x < 50) => 8,
                    _ => -8,
                };
                s.facing.clone_from(&m.to);
            }
            DirectionOp::TurnBack if player && t.is_some() && s.facing == m.to => {
                s.facing = None;
                s.pan = 0;
            }
            DirectionOp::Toward if player && other && s.player_near.is_none() => {
                s.player_near.clone_from(&m.to);
            }
            DirectionOp::Toward
                if visible
                    && t == Some(DIRECTION_PLAYER)
                    && !s.near_player.iter().any(|a| a == w) =>
            {
                s.near_player.push(w.to_owned());
            }
            DirectionOp::Back if player && t.is_some() && s.player_near == m.to => {
                s.player_near = None;
            }
            DirectionOp::Back
                if visible
                    && t == Some(DIRECTION_PLAYER)
                    && s.near_player.iter().any(|a| a == w) =>
            {
                s.near_player.retain(|a| a != w);
            }
            DirectionOp::Swap if prior && visible && other => {}
            DirectionOp::Join if visible && other => {}
            DirectionOp::JoinBefore if prior && !(visible && other) => {}
            DirectionOp::Lean | DirectionOp::Bow | DirectionOp::LeanHold
                if visible
                    && !s.is_leaning(w)
                    && (other || matches!(t, None | Some(DIRECTION_PLAYER | DIRECTION_OBJECT))) =>
            {
                if m.op == DirectionOp::LeanHold {
                    let x = actor_x(w).expect("visible actor");
                    let aim = t.and_then(actor_x).unwrap_or(50);
                    let dir = if x > aim { -1 } else { 1 };
                    s.leaning.push(DirectionLeaning {
                        id: w.to_owned(),
                        dir,
                    });
                }
            }
            DirectionOp::Straighten if visible && t.is_none() && s.is_leaning(w) => {
                s.leaning.retain(|a| a.id != w);
            }
            _ => bail!("invalid direction move transition"),
        }
    }
    if cast.is_empty() {
        s = DirectionState::empty();
    }
    Ok(s)
}

fn inspect_direction_staging(
    staging: &Value,
    cue: Option<&str>,
    cast: &[(&str, u8)],
    frame_index: usize,
    prev_cast: Option<&[String]>,
    prev_state: Option<&DirectionState>,
) -> Result<DirectionState> {
    let obj = staging.as_object().context("invalid direction staging")?;
    ensure!(obj.len() == 5, "invalid direction staging");
    let before = parse_actor_list(
        obj.get("before").context("invalid direction staging")?,
        "before",
    )?;
    let start = parse_direction_state(obj.get("start").context("invalid direction staging")?)?;
    let state = parse_direction_state(obj.get("state").context("invalid direction staging")?)?;
    let lens = obj
        .get("lens")
        .and_then(Value::as_u64)
        .context("invalid direction staging lens")?;
    ensure!(
        lens <= 101 && (lens == 0) == cast.is_empty(),
        "invalid direction staging lens"
    );
    let raw_moves = obj
        .get("moves")
        .and_then(Value::as_array)
        .context("invalid direction moves")?;
    let mut moves = Vec::with_capacity(raw_moves.len());
    for raw_move in raw_moves {
        moves.push(parse_direction_move(raw_move, frame_index + 1)?);
    }
    if frame_index > 0 {
        ensure!(
            prev_cast == Some(before.as_slice()),
            "broken direction staging before continuity"
        );
        ensure!(
            prev_state == Some(&start),
            "broken direction staging start continuity"
        );
    }
    let has_enter = moves
        .iter()
        .any(|m| matches!(m.op, DirectionOp::Enter | DirectionOp::EnterToward));
    let has_exit = moves.iter().any(|m| m.op == DirectionOp::Exit);
    let expected_cue = match (has_enter, has_exit) {
        (true, false) => "enter",
        (false, true) => "exit",
        (true, true) => "exchange",
        (false, false)
            if before.len() == cast.len()
                && before.iter().all(|id| cast.iter().any(|(a, _)| a == id)) =>
        {
            "hold"
        }
        (false, false) => "cut",
    };
    ensure!(cue == Some(expected_cue), "invalid direction cue");
    let expected_state = advance_direction_staging(&before, cast, &moves, &start)?;
    ensure!(
        expected_state == state,
        "invalid direction staging state transition"
    );
    Ok(state)
}

fn inspect_direction(value: &Value) -> Result<()> {
    let object = value.as_object().context("invalid ADV direction")?;
    if value["status"] == "unavailable" {
        ensure!(object.len() == 1, "invalid unavailable direction");
        return Ok(());
    }
    ensure!(
        object.len() == 4
            && value["status"] == "directed"
            && value["viewpoint"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()),
        "invalid direction record"
    );
    let frames = value["frames"]
        .as_array()
        .context("invalid direction frames")?;
    ensure!(
        value["input_pages"]
            .as_u64()
            .is_some_and(|i| i < frames.len() as u64),
        "invalid direction page count"
    );
    let mut legacy_idle = None;
    let mut has_staging = None;
    let mut prev_cast: Option<Vec<String>> = None;
    let mut prev_state: Option<DirectionState> = None;
    for (frame_index, f) in frames.iter().enumerate() {
        let cast = f["actors"].as_array().context("invalid direction cast")?;
        let staging = f.get("staging").context("missing direction staging")?;
        let staged = !staging.is_null();
        ensure!(
            *has_staging.get_or_insert(staged) == staged,
            "mixed null and non-null direction staging"
        );
        ensure!(
            f.as_object().is_some_and(|o| o.len() == 5)
                && matches!(
                    (f["camera"].as_str(), cast.len()),
                    (Some("empty"), 0)
                        | (Some("normal"), 1..=2)
                        | (Some("group"), 3..=101)
                        | (Some("near"), 1)
                ),
            "invalid direction camera"
        );
        let action = f.get("action").context("missing direction action")?;
        ensure!(
            action.is_null() || matches!(action.as_str(), Some("look" | "lift")),
            "invalid direction action"
        );
        let mut lit = 0;
        let mut last = None;
        let mut seen = BTreeSet::new();
        let mut cast_slots = Vec::with_capacity(cast.len());
        for a in cast {
            let x = a["x"].as_u64().context("invalid direction position")?;
            let id = a["id"].as_str().context("invalid direction actor")?;
            ensure!(
                a.as_object().is_some_and(|o| o.len() == 4)
                    && is_actor_id(id)
                    && seen.insert(id)
                    && x <= 100
                    && last.is_none_or(|p| p < x),
                "invalid direction slot"
            );
            lit += usize::from(a["focus"].as_bool().context("invalid direction focus")?);
            let expression = a
                .get("expression")
                .context("missing direction expression")?;
            ensure!(
                *legacy_idle.get_or_insert(expression.is_null()) == expression.is_null(),
                "mixed idle and directed expressions"
            );
            if !expression.is_null() {
                inspect_expression(expression)?;
            }
            cast_slots.push((id, u8::try_from(x).expect("bounded position")));
            last = Some(x);
        }
        ensure!(
            lit == 1 || lit == cast.len() && action.is_null(),
            "invalid direction focus count"
        );
        if staging.is_null() {
            ensure!(
                matches!(f["cue"].as_str(), Some("cut" | "hold" | "enter" | "exit")),
                "invalid direction cue"
            );
        } else {
            let state = inspect_direction_staging(
                staging,
                f["cue"].as_str(),
                &cast_slots,
                frame_index,
                prev_cast.as_deref(),
                prev_state.as_ref(),
            )?;
            prev_cast = Some(cast_slots.iter().map(|(id, _)| (*id).to_owned()).collect());
            prev_state = Some(state);
        }
    }
    Ok(())
}

// Each legacy image was generated independently, even when its title or id
// resembles a bundled location. Never infer a reference from those labels.
fn migrate_scenery_v1_to_v2(value: &mut Value) -> Result<()> {
    for place in value
        .pointer_mut("/locations/additions")
        .and_then(Value::as_array_mut)
        .context("invalid legacy ADV additions")?
    {
        let visual = place
            .get_mut("visual")
            .and_then(Value::as_object_mut)
            .context("invalid legacy ADV visual")?;
        ensure!(
            !visual.contains_key("mode") && !visual.contains_key("reference"),
            "unexpected legacy ADV reference fields"
        );
        visual.insert("mode".into(), json!("new_place"));
        visual.insert("reference".into(), Value::Null);
    }
    Ok(())
}

// Older records only describe the images. Preserve their sequence without
// inferring elapsed time, light switches or travel from dialogue.
fn migrate_backgrounds_v1_to_v2(route: &mut Value) -> Result<()> {
    if route["status"] == "unavailable" {
        return Ok(());
    }
    for change in route
        .get_mut("changes")
        .and_then(Value::as_array_mut)
        .context("invalid legacy ADV changes")?
    {
        let fields = change
            .as_object_mut()
            .context("invalid legacy ADV change")?;
        ensure!(
            !fields.contains_key("narrative"),
            "unexpected legacy ADV narrative"
        );
        fields.insert("narrative".into(), json!("continuous"));
    }
    Ok(())
}

fn migrate_scenery_v2_to_v3(value: &mut Value) -> Result<()> {
    let route = value
        .get_mut("route")
        .context("missing ADV scenery route")?;
    migrate_backgrounds_v1_to_v2(route)
}

fn inspect_scenery(value: &Value) -> Result<()> {
    let route = &value["route"];
    ensure!(
        value.as_object().is_some_and(|v| v.len() == 2) && route["status"] == "selected",
        "invalid ADV scenery"
    );
    inspect_backgrounds(route, true)?;
    let extension = &value["locations"];
    ensure!(
        extension.as_object().is_some_and(|v| v.len() == 2),
        "invalid ADV location registry"
    );
    let predictions = extension["predictions"]
        .as_array()
        .context("invalid predictions")?;
    let mut ids = BTreeSet::new();
    let mut assets = BTreeSet::new();
    let mut references = BTreeSet::new();
    for prediction in predictions {
        ensure!(
            prediction.as_str().is_some_and(local_id),
            "invalid predicted location"
        );
    }
    for place in extension["additions"]
        .as_array()
        .context("invalid additions")?
    {
        let asset = place["asset"].as_str().context("missing image identity")?;
        let asset = uuid::Uuid::parse_str(asset).context("invalid ADV image UUID")?;
        let visual = &place["visual"];
        let id = visual["id"].as_str().context("missing location")?;
        ensure!(
            place.as_object().is_some_and(|v| v.len() == 2)
                && visual.as_object().is_some_and(|v| v.len() == 6)
                && ["title", "condition"]
                    .iter()
                    .all(|k| visual[k].as_str().is_some_and(|s| !s.trim().is_empty()))
                && local_id(id)
                && ids.insert(id)
                && asset.get_version_num() == 7
                && asset.get_variant() == uuid::Variant::RFC4122
                && assets.insert(asset),
            "invalid ADV location"
        );
        let space = visual.get("space").context("missing ADV space")?;
        let reference = visual.get("reference").context("missing ADV reference")?;
        let has_space = space.as_str().is_some_and(|s| !s.trim().is_empty());
        match visual["mode"].as_str() {
            Some("new_place") => ensure!(has_space && reference.is_null(), "invalid ADV new place"),
            Some(mode @ ("new_angle" | "variation")) => {
                let base = reference.as_str().context("invalid ADV reference")?;
                ensure!(catalog_id(base) || local_id(base), "invalid ADV reference");
                ensure!(
                    if mode == "new_angle" {
                        has_space
                    } else {
                        space.is_null()
                    },
                    "invalid ADV space for {mode}"
                );
                references.insert(base);
            }
            _ => bail!("invalid ADV image mode"),
        }
    }
    ensure!(references.is_disjoint(&ids), "same-turn ADV reference");
    Ok(())
}

fn local_id(id: &str) -> bool {
    id.starts_with("local-")
        && (7..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn catalog_id(id: &str) -> bool {
    id != "unlisted"
        && !id.starts_with("local-")
        && id.len() <= 128
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase() || c == b'-')
}

fn inspect_backgrounds(value: &Value, expanded: bool) -> Result<()> {
    // Offline migrations have no active content pack. Check the wire identity here.
    // Timeline checks membership, scene binding and page continuity on load.
    let fields = value.as_object().context("invalid ADV record")?;
    if value["status"] == "unavailable" {
        ensure!(fields.len() == 1, "unexpected unavailable ADV fields");
        return Ok(());
    }
    ensure!(
        value["status"] == "selected" && fields.len() == 5,
        "invalid ADV selection"
    );
    let pages = value["pages"].as_u64().context("missing ADV page count")?;
    ensure!(
        value["input_pages"].as_u64().is_some_and(|n| n < pages),
        "invalid ADV input page count"
    );
    let target = |id: &str| id == "unlisted" || catalog_id(id) || (expanded && local_id(id));
    let mut current = value["start"].as_str().context("missing ADV start")?;
    ensure!(target(current), "invalid ADV start");
    let mut previous = 0;
    for change in value["changes"].as_array().context("invalid ADV changes")? {
        ensure!(
            change.as_object().is_some_and(|obj| obj.len() == 3),
            "invalid ADV change"
        );
        let page = change["page"].as_u64().context("missing ADV page")?;
        ensure!(previous < page && page <= pages, "invalid ADV page order");
        let id = change["background"]
            .as_str()
            .context("missing ADV background")?;
        ensure!(target(id), "invalid ADV background");
        let narrative = change["narrative"].as_str();
        ensure!(
            matches!(
                narrative,
                Some("continuous" | "light" | "door" | "travel" | "skip")
            ),
            "invalid ADV narrative"
        );
        ensure!(
            (id != current || narrative == Some("skip"))
                && (narrative == Some("continuous") || (current != "unlisted" && id != "unlisted")),
            "invalid ADV background change"
        );
        current = id;
        previous = page;
    }
    Ok(())
}

fn validate_options(value: &Value) -> Result<()> {
    let object = value.as_object().context("options must be an object")?;
    ensure!(
        object.keys().all(
            |k| ["player_character", "player_hint", "attempt_id", "options"].contains(&k.as_str())
        ),
        "unknown options field"
    );
    for key in ["player_character", "attempt_id"] {
        ensure!(
            object
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty()),
            "invalid options {key}"
        );
    }
    ensure!(
        object
            .get("player_hint")
            .is_none_or(|v| v.is_null() || v.is_string()),
        "invalid player_hint"
    );
    let options = value["options"]
        .as_array()
        .context("invalid options list")?;
    for option in options {
        ensure!(
            option
                .as_object()
                .is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "input" | "note")))
                && option["input"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
                && (option["note"].is_null() || option["note"].is_string()),
            "invalid suggested option"
        );
    }
    Ok(())
}
fn usage(payload: &str, list: bool) -> Result<String> {
    const USAGE_KEYS: [&str; 7] = [
        "input_tokens",
        "cached_input_tokens",
        "cache_write_input_tokens",
        "output_tokens",
        "visible_output_tokens",
        "reasoning_tokens",
        "total_tokens",
    ];
    let mut value: Value = serde_json::from_str(payload)?;
    let entries = if list {
        value
            .as_array_mut()
            .context("turn usage must be an array")?
            .iter_mut()
            .collect::<Vec<_>>()
    } else {
        vec![&mut value]
    };
    for entry in entries {
        let object = entry.as_object_mut().context("usage must be an object")?;
        for key in [
            "cache_write_input_tokens",
            "visible_output_tokens",
            "reasoning_tokens",
        ] {
            object.entry(key).or_insert(json!(0));
        }
        ensure!(
            object.keys().all(|k| USAGE_KEYS.contains(&k.as_str())),
            "unknown usage field"
        );
        for key in USAGE_KEYS {
            ensure!(
                object.get(key).and_then(Value::as_u64).is_some(),
                "invalid usage {key}"
            );
        }
    }
    Ok(serde_json::to_string(&value)?)
}

fn same_payload(a: &str, b: &str) -> bool {
    serde_json::from_str::<Value>(a).ok() == serde_json::from_str::<Value>(b).ok()
}

struct TurnMetadata {
    session_id: String,
    parent: Option<String>,
    number: usize,
    time: String,
}

struct Subtree<'a> {
    start: usize,
    end: usize,
    time: &'a str,
}

struct BranchTimes<'a> {
    positions: BTreeMap<&'a str, usize>,
    by_number: BTreeMap<usize, Vec<Subtree<'a>>>,
}

impl<'a> BranchTimes<'a> {
    fn new(turns: &'a BTreeMap<String, TurnMetadata>) -> Self {
        enum Visit<'a> {
            Enter(&'a str),
            Leave(usize),
        }
        let mut children = BTreeMap::<&str, Vec<&str>>::new();
        let mut visits = Vec::new();
        for (id, turn) in turns {
            if let Some(parent) = &turn.parent {
                children.entry(parent).or_default().push(id);
            } else {
                visits.push(Visit::Enter(id));
            }
        }
        let mut positions = BTreeMap::new();
        let mut by_number = BTreeMap::<usize, Vec<Subtree>>::new();
        // A preorder interval covers exactly one subtree. The validated graph
        // has increasing sequence numbers, so intervals for a number never nest.
        while let Some(visit) = visits.pop() {
            match visit {
                Visit::Enter(id) => {
                    let turn = &turns[id];
                    let start = positions.len();
                    positions.insert(id, start);
                    by_number.entry(turn.number).or_default().push(Subtree {
                        start,
                        end: start,
                        time: &turn.time,
                    });
                    visits.push(Visit::Leave(turn.number));
                    if let Some(descendants) = children.get(id) {
                        visits.extend(descendants.iter().map(|child| Visit::Enter(child)));
                    }
                }
                Visit::Leave(number) => {
                    by_number
                        .get_mut(&number)
                        .expect("entered number")
                        .last_mut()
                        .expect("entered subtree")
                        .end = positions.len();
                }
            }
        }
        Self {
            positions,
            by_number,
        }
    }

    fn at(&self, head: &str, number: usize) -> Option<&'a str> {
        let position = *self.positions.get(head)?;
        let ranges = self.by_number.get(&number)?;
        let i = ranges.partition_point(|range| range.start <= position);
        let ancestor = ranges.get(i.checked_sub(1)?)?;
        (position < ancestor.end).then_some(ancestor.time)
    }
}

fn plan(db: &Connection, invalidate: bool, renames: &crate::ExpressionRenames) -> Result<Plan> {
    let mut plan = Plan {
        clear_caches: invalidate,
        ..Plan::default()
    };
    // Strictly increasing parent sequence both rejects broken links and proves acyclicity.
    let invalid_graph: bool = db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM turns t LEFT JOIN turns p ON p.id=t.parent_turn_id
            WHERE t.turn_sequence<=0 OR (t.parent_turn_id IS NOT NULL
              AND (p.id IS NULL OR p.turn_sequence>=t.turn_sequence))
        )",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        !invalid_graph,
        "invalid turn graph: missing parent or non-increasing/cyclic sequence"
    );
    let mut turns_map = BTreeMap::new();
    {
        let mut q = db
            .prepare("SELECT id, session_id, parent_turn_id, turn_sequence, end_time FROM turns")?;
        for row in q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, usize>(3)?,
                r.get::<_, String>(4)?,
            ))
        })? {
            let (id, session_id, parent, seq, end_time) = row?;
            turns_map.insert(
                id,
                TurnMetadata {
                    session_id,
                    parent,
                    number: seq,
                    time: end_time,
                },
            );
        }
    }
    let branch_times = std::cell::LazyCell::new(|| BranchTimes::new(&turns_map));
    let turn_time = |head: &str, number| branch_times.at(head, number);
    let mut session_times: BTreeMap<String, String> = BTreeMap::new();
    {
        let mut q = db.prepare("SELECT id, initial_time FROM sessions")?;
        for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (id, initial_time) = row?;
            session_times.insert(id, initial_time);
        }
    }
    let mut has_boundary_dependent_planning = false;
    let mut initial_actors_by_session: BTreeMap<String, Rc<planning::BackfillActorMap>> =
        BTreeMap::new();
    // 1. Inspect and plan all initial_documents (and capture migrated initial offscreen actors per session).
    {
        let mut query = db.prepare(
            "SELECT session_id,kind,version,payload_json FROM initial_documents ORDER BY session_id,kind",
        )?;
        let documents = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, u32>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (owner, kind, version, payload) in documents {
            let location = format!("initial_documents/{owner}/{kind}");
            if !kind.starts_with("nekos.") {
                plan.inspection.opaque_documents.push(location.clone());
            }
            let fallback_time = session_times.get(&owner).map(String::as_str);
            let Some(payload) = payload else {
                let current = match kind.as_str() {
                    "nekos.planning" if planning::SUPPORTED.contains(&version) => {
                        planning::CURRENT_VERSION
                    }
                    "nekos.narrative" if (1..=2).contains(&version) => 2,
                    "nekos.response.writer" | "nekos.options" | "nekos.expression-tasks"
                        if version == 1 =>
                    {
                        1
                    }
                    k if !k.starts_with("nekos.") => version,
                    _ => {
                        plan.inspection.issues.push(format!(
                            "{location}: unsupported tombstone version {version}"
                        ));
                        continue;
                    }
                };
                if version != current {
                    plan.documents.push(DocumentChange {
                        table: "initial_documents",
                        owner,
                        kind,
                        version: current,
                        payload: None,
                    });
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location.clone());
                }
                continue;
            };
            if kind == "nekos.planning" {
                has_boundary_dependent_planning |= (16..=18).contains(&version);
                let no_turn_time = |_| None;
                match migrate_planning_payload(
                    version,
                    &payload,
                    planning::MigrationContext {
                        turn: None,
                        turn_time: &no_turn_time,
                        fallback_time,
                        parent_actors: None,
                        parent_time: None,
                        reset: true,
                    },
                )
                .with_context(|| location.clone())
                {
                    Ok((current, converted, reset, actors)) => {
                        initial_actors_by_session.insert(owner.clone(), Rc::new(actors));
                        if reset {
                            plan.inspection.reset_required.push(location.clone());
                        }
                        if version != current || !same_payload(&payload, &converted) {
                            plan.inspection.legacy_records += 1;
                            plan.inspection.legacy_locations.push(location.clone());
                            plan.clear_caches = true;
                            plan.documents.push(DocumentChange {
                                table: "initial_documents",
                                owner,
                                kind,
                                version: current,
                                payload: Some(converted),
                            });
                        }
                    }
                    Err(error) => plan.inspection.issues.push(format!("{error:#}")),
                }
                continue;
            }
            match document_payload(
                &kind,
                version,
                &payload,
                None,
                &|_| None,
                fallback_time,
                &crate::ExpressionRenames::none(),
            )
            .with_context(|| location.clone())
            {
                Ok((current, converted, reset)) => {
                    if reset {
                        plan.inspection.reset_required.push(location.clone());
                    }
                    if version != current || !same_payload(&payload, &converted) {
                        plan.inspection.legacy_records += 1;
                        plan.inspection.legacy_locations.push(location.clone());
                        plan.clear_caches = true;
                        plan.documents.push(DocumentChange {
                            table: "initial_documents",
                            owner,
                            kind,
                            version: current,
                            payload: Some(converted),
                        });
                    }
                }
                Err(error) => plan.inspection.issues.push(format!("{error:#}")),
            }
        }
    }
    // 2. Non-planning commit_documents are independent of turn ancestry.
    {
        let mut query = db.prepare(
            "SELECT turn_id,kind,version,payload_json FROM commit_documents WHERE kind!='nekos.planning' ORDER BY turn_id,kind",
        )?;
        let documents = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, u32>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (owner, kind, version, payload) in documents {
            let location = format!("commit_documents/{owner}/{kind}");
            if !kind.starts_with("nekos.") {
                plan.inspection.opaque_documents.push(location.clone());
            }
            let committed = turns_map
                .get(&owner)
                .context("commit document references a missing turn")?;
            let turn = Some(committed.number);
            let fallback_time = Some(committed.time.as_str());
            let Some(payload) = payload else {
                let current = match kind.as_str() {
                    "nekos.narrative" if (1..=2).contains(&version) => 2,
                    "nekos.adv.direction" if matches!(version, 1..=6) => 6,
                    "nekos.adv.scenery" if matches!(version, 1..=3) => 3,
                    "nekos.adv.backgrounds" if matches!(version, 1 | 2) => 2,
                    "nekos.response.writer" | "nekos.options" | "nekos.expression-tasks"
                        if version == 1 =>
                    {
                        1
                    }
                    k if !k.starts_with("nekos.") => version,
                    _ => {
                        plan.inspection.issues.push(format!(
                            "{location}: unsupported tombstone version {version}"
                        ));
                        continue;
                    }
                };
                if version != current {
                    plan.documents.push(DocumentChange {
                        table: "commit_documents",
                        owner,
                        kind,
                        version: current,
                        payload: None,
                    });
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location.clone());
                }
                continue;
            };
            match document_payload(
                &kind,
                version,
                &payload,
                turn,
                &|number| turn_time(&owner, number),
                fallback_time,
                renames,
            )
            .with_context(|| location.clone())
            {
                Ok((current, converted, reset)) => {
                    if reset {
                        plan.inspection.reset_required.push(location.clone());
                    }
                    if version != current || !same_payload(&payload, &converted) {
                        plan.inspection.legacy_records += 1;
                        plan.inspection.legacy_locations.push(location.clone());
                        if version != current || kind != "nekos.adv.direction" {
                            plan.clear_caches = true;
                        }
                        plan.documents.push(DocumentChange {
                            table: "commit_documents",
                            owner,
                            kind,
                            version: current,
                            payload: Some(converted),
                        });
                    }
                }
                Err(error) => plan.inspection.issues.push(format!("{error:#}")),
            }
        }
    }
    // 3. Walk the turn DAG once in O(N) preorder to migrate `nekos.planning` commits and
    //    backfill v36 offscreen timing/stint trajectories across all sessions and branches.
    let mut effective_actors_by_turn: BTreeMap<String, Rc<planning::BackfillActorMap>> =
        BTreeMap::new();
    {
        let mut query = db.prepare(
            "SELECT turn_id,version,payload_json FROM commit_documents WHERE kind='nekos.planning' ORDER BY turn_id",
        )?;
        let mut planning_commits: BTreeMap<String, (u32, Option<String>)> = BTreeMap::new();
        for row in query.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })? {
            let (turn_id, version, payload) = row?;
            if !turns_map.contains_key(&turn_id) {
                bail!("commit document references a missing turn");
            }
            if payload.is_some() && (16..=18).contains(&version) {
                has_boundary_dependent_planning = true;
            }
            planning_commits.insert(turn_id, (version, payload));
        }

        let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut roots: Vec<&str> = Vec::new();
        for (id, turn) in &turns_map {
            if let Some(parent) = &turn.parent {
                children
                    .entry(parent.as_str())
                    .or_default()
                    .push(id.as_str());
            } else {
                roots.push(id.as_str());
            }
        }
        let empty_actors = Rc::new(planning::BackfillActorMap::new());
        let mut stack: Vec<(&str, Rc<planning::BackfillActorMap>, Option<&str>)> =
            Vec::with_capacity(roots.len());
        for &root_id in roots.iter().rev() {
            let root = &turns_map[root_id];
            let initial_actors = initial_actors_by_session
                .get(&root.session_id)
                .cloned()
                .unwrap_or_else(|| Rc::clone(&empty_actors));
            let initial_time = session_times.get(&root.session_id).map(String::as_str);
            stack.push((root_id, initial_actors, initial_time));
        }
        while let Some((turn_id, parent_actors, parent_time)) = stack.pop() {
            let turn = &turns_map[turn_id];
            let effective_actors =
                if let Some((version, payload_opt)) = planning_commits.get(turn_id) {
                    let location = format!("commit_documents/{turn_id}/nekos.planning");
                    if let Some(payload) = payload_opt {
                        let lookup_time = |number| turn_time(turn_id, number);
                        match migrate_planning_payload(
                            *version,
                            payload,
                            planning::MigrationContext {
                                turn: Some(turn.number),
                                turn_time: &lookup_time,
                                fallback_time: Some(turn.time.as_str()),
                                parent_actors: Some(&parent_actors),
                                parent_time,
                                reset: true,
                            },
                        )
                        .with_context(|| location.clone())
                        {
                            Ok((current, converted, reset, actors)) => {
                                if reset {
                                    plan.inspection.reset_required.push(location.clone());
                                }
                                if *version != current || !same_payload(payload, &converted) {
                                    plan.inspection.legacy_records += 1;
                                    plan.inspection.legacy_locations.push(location.clone());
                                    plan.clear_caches = true;
                                    plan.documents.push(DocumentChange {
                                        table: "commit_documents",
                                        owner: turn_id.to_owned(),
                                        kind: "nekos.planning".into(),
                                        version: current,
                                        payload: Some(converted),
                                    });
                                }
                                Rc::new(actors)
                            }
                            Err(error) => {
                                plan.inspection.issues.push(format!("{error:#}"));
                                Rc::clone(&parent_actors)
                            }
                        }
                    } else {
                        if planning::SUPPORTED.contains(version) {
                            if *version != planning::CURRENT_VERSION {
                                plan.documents.push(DocumentChange {
                                    table: "commit_documents",
                                    owner: turn_id.to_owned(),
                                    kind: "nekos.planning".into(),
                                    version: planning::CURRENT_VERSION,
                                    payload: None,
                                });
                                plan.inspection.legacy_records += 1;
                                plan.inspection.legacy_locations.push(location);
                            }
                        } else {
                            plan.inspection.issues.push(format!(
                                "{location}: unsupported tombstone version {version}"
                            ));
                        }
                        Rc::clone(&empty_actors)
                    }
                } else {
                    Rc::clone(&parent_actors)
                };
            if has_boundary_dependent_planning {
                effective_actors_by_turn.insert(turn_id.to_owned(), Rc::clone(&effective_actors));
            }
            if let Some(kids) = children.get(turn_id) {
                for &child_id in kids.iter().rev() {
                    stack.push((
                        child_id,
                        Rc::clone(&effective_actors),
                        Some(turn.time.as_str()),
                    ));
                }
            }
        }
    }
    // Explicit documents were already converted at their own boundary. Materialize
    // only sparse descendants that inherit a boundary-dependent legacy source.
    if has_boundary_dependent_planning {
        materialize_inherited_planning(
            db,
            &turns_map,
            &session_times,
            &initial_actors_by_session,
            &effective_actors_by_turn,
            &turn_time,
            &mut plan,
        )?;
    }
    for table in ["turns", "generation_stages"] {
        let columns = if table == "turns" {
            "id,NULL"
        } else {
            "attempt_id,stage_index"
        };
        let mut rows = db.prepare(&format!("SELECT {columns},usage_json FROM {table}"))?;
        for row in rows.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<u64>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, index, payload) = row?;
            let location = format!("{table}/{id}/{index:?}/usage_json");
            match usage(&payload, table == "turns") {
                Ok(converted) if !same_payload(&payload, &converted) => {
                    plan.usage.push((table, id, index, converted));
                    plan.clear_caches = true;
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location.clone());
                }
                Ok(_) => {}
                Err(error) => plan
                    .inspection
                    .issues
                    .push(format!("{table}/{id}/{index:?}/usage_json: {error:#}")),
            }
        }
    }
    if crate::migrations::table_has_column(db, "generation_stages", "cache_strategy")? {
        let version: i32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let mut rows = db.prepare(
            "SELECT attempt_id, stage_index, cache_strategy
             FROM generation_stages
             WHERE cache_strategy IS NOT NULL
             ORDER BY attempt_id, stage_index",
        )?;
        for row in rows.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u64>(1)?,
                r.get::<_, rusqlite::types::Value>(2)?,
            ))
        })? {
            let (attempt_id, stage_index, strategy) = row?;
            let location = format!("generation_stages/{attempt_id}/{stage_index}/cache_strategy");
            match strategy {
                rusqlite::types::Value::Text(ref raw)
                    if matches!(
                        raw.as_str(),
                        "explicit_cross_session" | "single_session_only"
                    ) => {}
                rusqlite::types::Value::Text(ref raw)
                    if raw == "implicit_cross_session" && version < 15 =>
                {
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location);
                }
                other => {
                    plan.inspection
                        .issues
                        .push(format!("{location}: unsupported cache_strategy {other:?}"));
                }
            }
        }
    }
    let mut rows =
        db.prepare("SELECT namespace,cache_key,kind,version,payload_json FROM derived_documents")?;
    for row in rows.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, u32>(3)?,
            r.get::<_, String>(4)?,
        ))
    })? {
        let (namespace, key, kind, version, payload) = row?;
        let location = format!("derived_documents/{namespace}/{key}/{kind}");
        if kind == "nekos.balance" && namespace.starts_with("nekos.balance/") && version == 1 {
            plan.clear_caches = true;
            plan.inspection.legacy_records += 1;
            plan.inspection.legacy_locations.push(location.clone());
            continue;
        }
        if !kind.starts_with("nekos.") {
            plan.inspection.opaque_documents.push(location.clone());
        }
        match document_payload(
            &kind,
            version,
            &payload,
            None,
            &|_| None,
            None,
            &crate::ExpressionRenames::none(),
        ) {
            Ok((current, converted, _))
                if current != version || !same_payload(&payload, &converted) =>
            {
                plan.inspection.issues.push(format!(
                    "{location}: historical gameplay document in unsupported derived location"
                ));
            }
            Ok(_) => {}
            Err(error) => plan
                .inspection
                .issues
                .push(format!("{location}: {error:#}")),
        }
    }
    let mut conversations =
        db.prepare("SELECT scope_key,record_json FROM backend_conversations")?;
    for row in
        conversations.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
    {
        let (key, payload) = row?;
        let location = format!("backend_conversations/{key}");
        match serde_json::from_str::<Value>(&payload) {
            Ok(record) if record.is_object() => match validate_conversation(&record) {
                Ok(true) => {
                    plan.clear_caches = true;
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location);
                }
                Ok(false) => {}
                Err(error) => plan
                    .inspection
                    .issues
                    .push(format!("{location}: {error:#}")),
            },
            _ => plan
                .inspection
                .issues
                .push(format!("{location}: invalid record")),
        }
    }
    let mut caches = db.prepare("SELECT scope_key,record_json FROM backend_prefix_caches")?;
    for row in caches.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (key, payload) = row?;
        let location = format!("backend_prefix_caches/{key}");
        match serde_json::from_str::<Value>(&payload) {
            Ok(record) if record.is_object() => match validate_prefix_cache(&record) {
                Ok(true) => {
                    plan.clear_caches = true;
                    plan.inspection.legacy_records += 1;
                    plan.inspection.legacy_locations.push(location);
                }
                Ok(false) => {}
                Err(error) => plan
                    .inspection
                    .issues
                    .push(format!("{location}: {error:#}")),
            },
            _ => plan
                .inspection
                .issues
                .push(format!("{location}: invalid cache record")),
        }
    }
    plan.inspection.reset_required = plan
        .inspection
        .reset_required
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(plan)
}

fn materialize_inherited_planning<'a>(
    db: &Connection,
    turns_map: &BTreeMap<String, TurnMetadata>,
    session_times: &BTreeMap<String, String>,
    initial_actors_by_session: &BTreeMap<String, Rc<planning::BackfillActorMap>>,
    effective_actors_by_turn: &BTreeMap<String, Rc<planning::BackfillActorMap>>,
    turn_time: &dyn Fn(&str, usize) -> Option<&'a str>,
    plan: &mut Plan,
) -> Result<()> {
    // Propagate the nearest physical commit (including tombstones) once per edge.
    // Without such a commit, each turn falls back to its own session's initial state.
    let mut stmt = db.prepare(
        "WITH RECURSIVE ancestry(id, source) AS (
            SELECT t.id, d.turn_id FROM turns t
            LEFT JOIN commit_documents d ON d.turn_id=t.id AND d.kind='nekos.planning'
            WHERE t.parent_turn_id IS NULL
            UNION ALL
            SELECT t.id, COALESCE(d.turn_id, a.source) FROM ancestry a
            JOIN turns t ON t.parent_turn_id=a.id
            LEFT JOIN commit_documents d ON d.turn_id=t.id AND d.kind='nekos.planning'
        )
        SELECT t.id,t.turn_sequence,COALESCE(c.version,i.version),COALESCE(c.payload_json,i.payload_json)
        FROM ancestry a JOIN turns t ON t.id=a.id
        LEFT JOIN commit_documents c ON c.turn_id=a.source AND c.kind='nekos.planning'
        LEFT JOIN initial_documents i ON a.source IS NULL AND i.session_id=t.session_id AND i.kind='nekos.planning'
        WHERE a.source IS NOT t.id AND COALESCE(c.version,i.version) BETWEEN 16 AND 18
          AND COALESCE(c.payload_json,i.payload_json) IS NOT NULL ORDER BY t.id"
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let number = row.get(1)?;
        let version = row.get(2)?;
        let payload: String = row.get(3)?;
        let location = format!("commit_documents/{id}/nekos.planning");
        let meta = turns_map.get(&id);
        let fallback = meta.map(|t| t.time.as_str());
        let parent_actors = meta.and_then(|t| {
            t.parent
                .as_deref()
                .and_then(|pid| effective_actors_by_turn.get(pid))
                .or_else(|| initial_actors_by_session.get(&t.session_id))
        });
        let parent_time = meta.and_then(|t| {
            t.parent
                .as_deref()
                .and_then(|pid| turns_map.get(pid).map(|p| p.time.as_str()))
                .or_else(|| session_times.get(&t.session_id).map(String::as_str))
        });
        let lookup_time = |number| turn_time(&id, number);
        match migrate_planning_payload(
            version,
            &payload,
            planning::MigrationContext {
                turn: Some(number),
                turn_time: &lookup_time,
                fallback_time: fallback,
                parent_actors: parent_actors.map(Rc::as_ref),
                parent_time,
                reset: true,
            },
        ) {
            Ok((current, converted, reset, _)) => {
                if reset {
                    plan.inspection.reset_required.push(location.clone());
                }
                plan.materialized_documents += 1;
                plan.documents.push(DocumentChange {
                    table: "commit_documents",
                    owner: id,
                    kind: "nekos.planning".into(),
                    version: current,
                    payload: Some(converted),
                });
                plan.inspection.legacy_records += 1;
                plan.inspection.legacy_locations.push(location);
                plan.clear_caches = true;
            }
            Err(error) => plan
                .inspection
                .issues
                .push(format!("{location}: {error:#}")),
        }
    }
    Ok(())
}

pub fn inspect_with_options(
    db: &Connection,
    renames: &crate::ExpressionRenames,
) -> Result<DataInspection> {
    Ok(plan(db, false, renames)?.inspection)
}
pub fn migrate(
    db: &Connection,
    invalidate: bool,
    reset: bool,
    renames: &crate::ExpressionRenames,
) -> Result<crate::MigrationReport> {
    let plan = plan(db, invalidate, renames)?;
    ensure!(
        plan.inspection.issues.is_empty(),
        "unsupported or damaged persistent records:\n{}",
        plan.inspection.issues.join("\n")
    );
    ensure!(
        reset || plan.inspection.reset_required.is_empty(),
        "unverified activities require --reset-unverified-activities:\n{}",
        plan.inspection.reset_required.join("\n")
    );
    for change in plan.documents {
        let column = if change.table == "initial_documents" {
            "session_id"
        } else {
            "turn_id"
        };
        db.execute(&format!("INSERT INTO {} ({column},kind,version,payload_json) VALUES (?1,?2,?3,?4) ON CONFLICT({column},kind) DO UPDATE SET version=excluded.version,payload_json=excluded.payload_json",change.table),params![change.owner,change.kind,change.version,change.payload])?;
    }
    for (table, id, index, payload) in plan.usage {
        if let Some(index) = index {
            db.execute(
                "UPDATE generation_stages SET usage_json=?1 WHERE attempt_id=?2 AND stage_index=?3",
                params![payload, id, index],
            )?;
        } else {
            db.execute(
                &format!("UPDATE {table} SET usage_json=?1 WHERE id=?2"),
                params![payload, id],
            )?;
        }
    }
    let mut invalidated_caches = std::collections::BTreeMap::new();
    if plan.clear_caches {
        for (category, query) in [
            ("prepared_results", "SELECT count(*) FROM prepared_results"),
            (
                "backend_conversations",
                "SELECT count(*) FROM backend_conversations",
            ),
            (
                "backend_prefix_caches",
                "SELECT count(*) FROM backend_prefix_caches",
            ),
            (
                "expression_tasks",
                "SELECT count(*) FROM derived_documents WHERE kind='nekos.expression-tasks'",
            ),
            (
                "balance",
                "SELECT count(*) FROM derived_documents WHERE kind='nekos.balance'",
            ),
        ] {
            let count: u64 = db.query_row(query, [], |r| r.get(0))?;
            invalidated_caches.insert(category.to_owned(), count);
        }
        db.execute_batch("DELETE FROM prepared_results; DELETE FROM backend_conversations; DELETE FROM backend_prefix_caches; DELETE FROM derived_documents WHERE kind IN ('nekos.expression-tasks','nekos.balance');")?;
    }
    let verified = inspect_with_options(db, renames)?;
    ensure!(
        verified.issues.is_empty() && verified.legacy_records == 0,
        "post-migration format verification failed: {verified:?}"
    );
    Ok(crate::MigrationReport {
        changed_records: plan.inspection.legacy_records,
        reset_locations: plan.inspection.reset_required,
        backup: None,
        invalidated_caches,
        materialized_documents: plan.materialized_documents,
    })
}

fn validate_conversation(record: &Value) -> Result<bool> {
    let object = record.as_object().context("invalid conversation record")?;
    for key in [
        "key",
        "backend",
        "model",
        "invocation_id",
        "fingerprint",
        "backend_identity",
        "history_digest",
    ] {
        ensure!(
            object.get(key).is_some_and(Value::is_string),
            "invalid conversation {key}"
        );
    }
    ensure!(
        object
            .get("last_input_tokens")
            .is_some_and(|v| v.is_null() || v.is_u64()),
        "invalid conversation last_input_tokens"
    );
    for key in ["history_count", "calls"] {
        ensure!(
            object.get(key).and_then(Value::as_u64).is_some(),
            "invalid conversation {key}"
        );
    }
    ensure!(
        matches!(
            object.get("state").and_then(Value::as_str),
            Some("clean" | "pending" | "in_flight" | "stale")
        ),
        "invalid conversation state"
    );
    ensure!(
        object
            .get("handle")
            .is_none_or(|v| v.is_null() || v.is_string()),
        "invalid conversation handle"
    );
    let authority = object
        .get("authority")
        .and_then(Value::as_object)
        .context("invalid conversation authority")?;
    for key in ["session_id", "lane", "request_id"] {
        ensure!(
            authority.get(key).is_some_and(Value::is_string),
            "invalid authority {key}"
        );
    }
    ensure!(
        authority
            .get("context_revision")
            .and_then(Value::as_u64)
            .is_some(),
        "invalid context revision"
    );
    for key in ["parent_turn_id", "attempt_id"] {
        ensure!(
            authority
                .get(key)
                .is_none_or(|v| v.is_null() || v.is_string()),
            "invalid authority {key}"
        );
    }
    ensure!(
        authority
            .get("committed_turn_ids")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().all(Value::is_string)),
        "invalid authority committed turns"
    );
    let has_v11_fields = object.contains_key("anchor_entry_id")
        || object.contains_key("synced_entry_ids")
        || object.contains_key("compaction_generation")
        || object.contains_key("last_used_at");
    let has_legacy_fields = object.contains_key("seed_chars")
        || object.contains_key("cold_input_tokens")
        || object.contains_key("growth_tokens");
    if has_v11_fields && !has_legacy_fields {
        ensure!(
            object.get("owner_id").is_some_and(Value::is_string),
            "invalid owner_id"
        );
        ensure!(
            object
                .get("anchor_entry_id")
                .is_some_and(|v| v.is_null() || v.is_string()),
            "invalid conversation anchor_entry_id"
        );
        ensure!(
            object
                .get("synced_entry_ids")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().all(Value::is_string)),
            "invalid conversation synced_entry_ids"
        );
        ensure!(
            object
                .get("compaction_generation")
                .and_then(Value::as_u64)
                .is_some(),
            "invalid conversation compaction_generation"
        );
        ensure!(
            object
                .get("last_used_at")
                .is_some_and(|v| v.is_null() || v.is_i64()),
            "invalid conversation last_used_at"
        );
        if let Some(sealed) = object.get("sealed_prefix_count") {
            ensure!(
                sealed.is_null() || sealed.as_u64().is_some(),
                "invalid conversation sealed_prefix_count"
            );
            if object.get("backend").and_then(Value::as_str) != Some("antigravity") {
                ensure!(
                    sealed.is_null(),
                    "non-antigravity conversation must not carry sealed_prefix_count"
                );
            }
            return Ok(true);
        }
        return Ok(false);
    }
    if has_legacy_fields && !has_v11_fields {
        ensure!(
            object.get("owner_id").is_none_or(Value::is_string),
            "invalid owner_id"
        );
        for key in ["seed_chars", "cold_input_tokens", "growth_tokens"] {
            ensure!(
                object.get(key).and_then(Value::as_u64).is_some(),
                "invalid conversation {key}"
            );
        }
        return Ok(true);
    }
    bail!("invalid conversation schema version")
}

fn validate_prefix_cache(record: &Value) -> Result<bool> {
    let object = record.as_object().context("invalid cache record")?;
    if let Some(kind) = object.get("kind") {
        match kind.as_str() {
            Some("implicit_anchor") => {
                ensure!(
                    object.keys().all(|k| matches!(
                        k.as_str(),
                        "kind"
                            | "anchor_entry_id"
                            | "active_turns"
                            | "compaction_generation"
                            | "last_input_tokens"
                            | "last_used_at"
                    )),
                    "invalid cache record"
                );
                ensure!(
                    object
                        .get("anchor_entry_id")
                        .is_some_and(|v| v.is_null() || v.is_string())
                        && object.get("active_turns").and_then(Value::as_u64).is_some()
                        && object
                            .get("compaction_generation")
                            .and_then(Value::as_u64)
                            .is_some()
                        && object
                            .get("last_input_tokens")
                            .is_some_and(|v| v.is_null() || v.is_u64())
                        && object
                            .get("last_used_at")
                            .is_some_and(|v| v.is_null() || v.is_i64()),
                    "invalid cache record"
                );
                return Ok(false);
            }
            Some("explicit_remote") => {
                ensure!(
                    object.keys().all(|k| matches!(
                        k.as_str(),
                        "kind"
                            | "name"
                            | "expires_at"
                            | "cached_tokens"
                            | "anchor_entry_id"
                            | "synced_entry_ids"
                            | "message_count"
                            | "digest"
                            | "compaction_generation"
                            | "last_input_tokens"
                    )),
                    "invalid cache record"
                );
                ensure!(
                    object.get("name").is_some_and(Value::is_string)
                        && object.get("expires_at").is_some_and(Value::is_string)
                        && object
                            .get("cached_tokens")
                            .and_then(Value::as_u64)
                            .is_some()
                        && object
                            .get("anchor_entry_id")
                            .is_some_and(|v| v.is_null() || v.is_string())
                        && object
                            .get("synced_entry_ids")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.iter().all(Value::is_string))
                        && object
                            .get("message_count")
                            .and_then(Value::as_u64)
                            .is_some()
                        && object.get("digest").is_some_and(Value::is_string)
                        && object
                            .get("compaction_generation")
                            .and_then(Value::as_u64)
                            .is_some()
                        && object
                            .get("last_input_tokens")
                            .is_some_and(|v| v.is_null() || v.is_u64()),
                    "invalid cache record"
                );
                return Ok(false);
            }
            _ => bail!("invalid cache record"),
        }
    }
    ensure!(
        object.keys().all(|k| matches!(
            k.as_str(),
            "name" | "expires_at" | "cached_tokens" | "message_count" | "digest"
        )) && object.get("name").is_some_and(Value::is_string)
            && object.get("expires_at").is_some_and(Value::is_string)
            && object
                .get("cached_tokens")
                .and_then(Value::as_u64)
                .is_some()
            && object
                .get("message_count")
                .and_then(Value::as_u64)
                .is_some()
            && object.get("digest").is_some_and(Value::is_string),
        "invalid cache record"
    );
    Ok(true)
}

#[cfg(test)]
#[path = "data_tests.rs"]
mod tests;
