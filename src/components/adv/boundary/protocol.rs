//! Corrections are scoped to one snapshot. The request keeps its original
//! authority, instructions and schema, including during expression repair.
use super::{
    Checked, CheckedTrack, Direction, Error, Repair, Selection,
    direction::{Directed, DirectionError},
};
use nekos_inference::types::StructuredRequest;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Selection,
    Direction,
    Expressions,
}

struct LockedShots {
    shots: Value,
    moves: Value,
    actions: Value,
}

impl LockedShots {
    fn restore(&self, output: &mut Value) {
        if let Some(object) = output.as_object_mut() {
            object.insert("shots".into(), self.shots.clone());
            object.insert("moves".into(), self.moves.clone());
            object.insert("actions".into(), self.actions.clone());
        }
    }
}

enum Task<'a> {
    Selection(Selection<'a>),
    Direction {
        director: Box<Direction>,
        locked: Option<LockedShots>,
    },
}

pub enum Decision {
    Background(CheckedTrack, Option<String>),
    Foreground(Directed),
}

#[derive(Debug)]
pub struct Rejection {
    pub scope: Scope,
    pub error: crate::Error,
}

pub struct Protocol<'a> {
    task: Task<'a>,
    request: StructuredRequest,
    policy: &'a Repair<Checked>,
    round: usize,
    shot_repairs: usize,
}

impl<'a> Protocol<'a> {
    pub fn selection(
        selection: Selection<'a>,
        request: StructuredRequest,
        policy: &'a Repair<Checked>,
    ) -> Self {
        Self {
            task: Task::Selection(selection),
            request,
            policy,
            round: 0,
            shot_repairs: 0,
        }
    }

    pub fn direction(
        director: Direction,
        request: StructuredRequest,
        policy: &'a Repair<Checked>,
    ) -> Self {
        Self {
            task: Task::Direction {
                director: Box::new(director),
                locked: None,
            },
            request,
            policy,
            round: 0,
            shot_repairs: 0,
        }
    }

    pub fn is_selection(&self) -> bool {
        matches!(self.task, Task::Selection(_))
    }

    pub fn scope(&self) -> Scope {
        match &self.task {
            Task::Selection(_) => Scope::Selection,
            Task::Direction { locked: None, .. } => Scope::Direction,
            Task::Direction {
                locked: Some(_), ..
            } => Scope::Expressions,
        }
    }

    pub fn round(&self) -> usize {
        self.round
    }
    pub fn budget(&self) -> usize {
        self.policy.attempts()
    }
    pub fn request(&self) -> &StructuredRequest {
        &self.request
    }

    pub fn canonical_output(&self, mut accepted_raw: Value) -> Value {
        if let Task::Direction {
            locked: Some(shots),
            ..
        } = &self.task
        {
            shots.restore(&mut accepted_raw);
        }
        accepted_raw
    }

    pub fn accept(&mut self, raw: &Value) -> std::result::Result<Decision, Rejection> {
        let schema = &self.request.schema;
        match &mut self.task {
            Task::Selection(selection) => match selection.accept(raw.clone(), schema) {
                Ok((track, issue)) => Ok(Decision::Background(track, issue)),
                Err(error) => Err(Rejection {
                    scope: Scope::Selection,
                    error,
                }),
            },
            Task::Direction { director, locked } => {
                let mut candidate = raw.clone();
                if let Some(shots) = locked.as_ref() {
                    if !["shots", "moves", "actions"].iter().all(|key| {
                        candidate
                            .get(*key)
                            .and_then(Value::as_array)
                            .is_some_and(Vec::is_empty)
                    }) {
                        return Err(Rejection {
                            scope: Scope::Expressions,
                            error: Error::InvalidModelOutput(
                                "表情纠错必须保留已验收的镜头和动作，shots、moves 与 actions 应为空数组"
                                    .into(),
                            )
                            .into(),
                        });
                    }
                    shots.restore(&mut candidate);
                }
                match director.accept(candidate, schema) {
                    Ok(result) => Ok(Decision::Foreground(result)),
                    Err(DirectionError::Shot(error)) => Err(Rejection {
                        scope: if locked.is_some() {
                            Scope::Expressions
                        } else {
                            Scope::Direction
                        },
                        error,
                    }),
                    Err(DirectionError::Expression(reason)) => {
                        // Only the director can establish that these shots compile.
                        // A second failed repair cannot replace them with its empty list.
                        locked.get_or_insert_with(|| LockedShots {
                            moves: raw["moves"].clone(),
                            shots: raw["shots"].clone(),
                            actions: raw["actions"].clone(),
                        });
                        Err(Rejection {
                            scope: Scope::Expressions,
                            error: Error::InvalidModelOutput(reason).into(),
                        })
                    }
                }
            }
        }
    }

    pub fn correct(&mut self, rejected: Value, error: crate::Error) -> crate::Result<()> {
        if self.round >= self.budget() {
            let message = match &self.task {
                Task::Selection(_) => format!("ADV 判景纠错 {} 次后仍未通过", self.round),
                Task::Direction { locked: None, .. } => {
                    format!("立绘分镜纠错 {} 次后仍未通过", self.round)
                }
                Task::Direction {
                    locked: Some(_), ..
                } if self.shot_repairs > 0 => {
                    format!("立绘分镜与表情合计纠错 {} 次后仍未通过", self.round)
                }
                Task::Direction {
                    locked: Some(_), ..
                } => format!("人物表情纠错 {} 次后仍未通过", self.round),
            };
            return Err(error.context(message));
        }
        let scope = self.scope();
        let mut correction = json!({
            "scope": scope,
            "error": format!("{error:#}"),
            "instruction": self.policy.instruction(),
        });
        correction["rejected_output"] = rejected;
        if let Task::Direction {
            locked: Some(shots),
            ..
        } = &self.task
        {
            correction["locked_shots"] = shots.shots.clone();
            correction["locked_moves"] = shots.moves.clone();
            correction["locked_actions"] = shots.actions.clone();
        }
        // Replace, never recursively append, the preceding feedback.
        let mut input: Value = serde_json::from_str(&self.request.input.text())?;
        input["protocol_correction"] = correction;
        self.request.input = input.to_string().into();
        if let Some(context) = &mut self.request.logical_context {
            context.input = self.request.input.clone();
        }
        if matches!(scope, Scope::Direction) {
            self.shot_repairs += 1;
        }
        self.round += 1;
        Ok(())
    }
}
