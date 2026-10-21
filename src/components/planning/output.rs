use crate::domain::drama::{AppearanceBatch, InterventionAssessment};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
// Structured world-planning results and their model-facing projections.
/// Structured planning data, kept separate from prompt formatting throughout review.
#[derive(Debug, Clone)]
pub struct WorldInputs {
    background: crate::domain::background::BackgroundUpdate,
    timing: Option<TimingContract>,
}
#[derive(Debug, Clone)]
struct TimingContract {
    previous_time: String,
    narrative_start: String,
}
impl WorldInputs {
    pub fn from_background(background: crate::domain::background::BackgroundUpdate) -> Self {
        Self {
            background,
            timing: None,
        }
    }
    #[must_use]
    pub fn with_timing(mut self, previous_time: &str, narrative_start: &str) -> Self {
        self.timing = Some(TimingContract {
            previous_time: previous_time.to_owned(),
            narrative_start: narrative_start.to_owned(),
        });
        self
    }
    fn timing_input(&self) -> String {
        self.timing.as_ref().map_or_else(String::new, |t| format!("\n\n## 本轮计时契约\n上一提交时间：{}。Planner 已结算至：{}。正文计时起点（narrative_start_time）：{}。此前的跳时及活动已结算，不重复计入 elapsed_minutes。连续性审校仅返回正文新增过程的分钟数，修订也使用同一起点。", t.previous_time, t.narrative_start, t.narrative_start))
    }
    pub(crate) fn writer_input(
        &self,
        snapshot: Option<&crate::domain::world::WorldState>,
        turn: usize,
    ) -> crate::Result<String> {
        #[derive(serde::Serialize)]
        struct WriterView<'a> {
            current_time: &'a str,
            foreground: &'a [String],
            visible_changes: &'a [crate::domain::background::Perceptible],
            drama_directions: Option<crate::domain::drama::brief::WriterBrief<'a>>,
            boundary: &'static str,
        }
        let value = WriterView {
            current_time: &self.background.target_time,
            foreground: &self.background.foreground,
            visible_changes: &self.background.visible,
            drama_directions: snapshot
                .and_then(|s| s.drama.as_ref())
                .map(|s| s.writer_projection(turn)),
            boundary: "未选人物仍可参与。后台变化已发生，仅可感知部分能进入正文；不重新表演离屏经过。先承接玩家，不代替玩家决定。没有背景更新不表示人物冻结。创作方向结束不取消事实与承诺。",
        };
        Ok(format!(
            "\n\n## 后台已发生的可感知变化与独立 Drama 方向\n{}{}",
            serde_json::to_string(&value)?,
            self.timing_input()
        ))
    }
    pub(crate) fn authority_input(&self, state: &impl serde::Serialize) -> crate::Result<String> {
        Ok(world_authority_input(state)? + &self.timing_input())
    }
}

pub(crate) struct PlannedWorld {
    pub(crate) snapshot: crate::domain::world::WorldState,
    pub(crate) inputs: WorldInputs,
}

pub(crate) fn world_authority_input(state: &impl serde::Serialize) -> crate::Result<String> {
    Ok(format!(
        "\n\n## 世界状态（background 是已结算事实；drama 中方向、opening、proposed 伏笔及未来回收方向不是事实或玩家承诺；仅 actual events/终稿证据已成立。离屏事实不得因此让玩家或角色全知）\n{}",
        serde_json::to_string(state)?
    ))
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
/// Merge of independent planning results, accepted atomically.
pub struct WorldPlanningUpdate {
    pub background: crate::domain::background::BackgroundUpdate,
    pub drama: Option<InterventionAssessment>,
    pub appearances: Vec<AppearanceBatch>,
}
