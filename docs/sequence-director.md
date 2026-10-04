> 历史设计记录：对应运行协议已移除。当前实现见 [runtime-architecture.md](runtime-architecture.md)。

# Sequence Director

> 历史 v6 实现说明。当前默认配置已切换为 v7 持续行动 Planner，参见 [持续行动 Planner](activity-planner.md)。旧 sequence 快照不转换为持续行动；新建 session 后使用新机制。

默认 `prompts.toml` 为 v6，启用每轮一次的 Director：先核对已提交终稿，再按玩家最新输入提出或调整一段小故事，最后给 Writer 本轮简报。Director 不写对白，也不把未来计划当成历史。

## 启动

在已有 Writer／审校配置外设置：

```sh
export NEKOS_DIRECTOR_BACKEND=codex-app-server
export NEKOS_DIRECTOR_MODEL=gpt-5.6-sol
export NEKOS_DIRECTOR_REASONING_EFFORT=medium
cargo run
```

后端可选 `openai`、`gemini`、`codex-app-server`，独立于 Writer 和审校选择。分别复用 `OPENAI_API_KEY`／OpenAI API base、`GEMINI_API_KEY`／Gemini 网络配置、`NEKOS_CODEX_BIN`。Gemini 使用 `NEKOS_DIRECTOR_THINKING_ENABLED=true|false`；OpenAI 与 Codex 使用 reasoning effort。不要把一个后端的模型名用于另一个后端。

启动后 `:new` 创建带空 sequence 状态的新 session。无兼容状态的旧 session 不能加载继续或作为 sequence 分叉边界，提示新建并保留原数据，不回填历史。v5 配置仍可用于关闭 Director 的旧流程；v6 可用 `[director] enabled=false` 关闭。关闭期间产生的 turn 没有 sequence 快照，不能随后直接开启 Director 续用该分支。

用 `:debug sequence` 查看活跃计划、近期故事、setup、经历和拒绝记录；用 `:debug attempt` 查看 Director 输出、usage 和耗时。状态明确显示 `observed_through_turn_id`：最新正文要到下一次调用才被核对，不因本轮计划想完成某事就提前记作完成。

## 规划与改案

默认一段约 4–8 turn，一个活跃 sequence；长度是软目标。先用 `experience_design` 说明具体角色魅力、互动趣味的产生方式、预期余味，再用 `beat_plan` 设计跨轮因果链，而非并列机会清单。不默认把故事写成陪伴分配、礼貌教育或人人轮流表态。

一至六个 beat，通常当前一拍加后续两三拍，近处具体、远处粗略。各拍记录入口、角色策略、预计变化、后续因果、完成信号、改案边界和玩家依赖。`depends_on` 指向前序节点；恰好一个 active，与 `current_beat_id` 一致，其依赖必须 completed。completed 的 `actual_result` 必须引用已提交正文，其余为 null。一个 beat 可跨 turn；当前输入可立即使未演出路径失效，但不能伪造完成。收束后 close；改案可以删除失效的未来节点。

Writer 只收到体验设计、当前 beat 与本轮简报，后者增加 `plant_now` / `payoff_now` / `defer`，表达铺垫、回收和不要提前兑现的意图，不传完整未来剧本、不规定措辞。安全和玩家自主权仍是边界，不是默认剧情主题。

状态格式升级为 v2；旧 v1 sequence session 会明确提示不兼容，需要 `:new`。数据库原数据保留，不自动迁移或改写历史。

玩家拒绝、改变方法或转移话题时，Director 判断还成立的愿望与后果，再调整或放弃。空输入仅请求继续，不代表玩家同意或配合。Writer 执行本轮意图，可按人设和连续性调整具体方法；审校不把未照原计划写当作错误。

共同人物指南 `prompts/nekopara-shared-sequence-guide.md` 使用 taxonomy 的六类人物内容。Appraisal priors 是解释倾向；相容的新解释需要场景依据，先作为局部假设。已演出经历可以记忆，但不会自动成为新的永久人格。

## 数据与边界

`sequence_initial_states` 只在新建 session 时初始化；`sequence_snapshots` 按 turn 保存版本化 JSON，与正文同事务提交。旧快照同时构成完整 sequence 归档，活跃输入保留最近六段结束记录。失败、并发冲突、重复请求不额外推进状态；fork 读取边界快照，不继承原分支未来。

Director 输入包括最近 12 turn、活跃段落正文、尚未核对的 turn 以及保留记忆引用的原文。Setup 和经历按 ID 更新，省略不代表删除；旧源文可越过窗口保留。没有默默截断或自动清空长期记忆，长 session 仍可能到达模型输入上限并失败；首版没有语义压缩器。

`observed_update` 只引用已提交 turn；当前输入仍立即影响计划，但其事实观察下一轮才入记忆。完成、放弃与中断分开记录。当前拒绝导致放弃时，结束记录引用已演出的旧段落并解释放弃原因，不虚构成功落点。

Director 简报只加入当前 Writer 请求与返修，不写入后续事实历史或缓存。Codex 使用独立无工具线程，每次调用后归档且不复用；状态以数据库为准。Schema／引用／状态转移由代码校验；事件是否真实、解释是否合理仍是模型语义判断，引用 ID 校验不等于证明自然语言内容正确。

## 验证

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

模拟测试覆盖三后端协议、事务提交、延迟核对、分支、失败与引用边界。真实多轮 A/B 评估默认忽略，需显式运行并产生模型费用：

```sh
NEKOS_SEQUENCE_EVAL_CASE=refusal cargo test --test live_api live_sequence_ab_eval -- --ignored --nocapture
```

可选 `free_play`、`refusal`、`change_method`、`novel_appraisal`。每个 case 使用相同输入分别运行关闭／开启 Director 的新 session，输出正文、阶段调用成本与状态。检查具体角色魅力是否可见、趣味是否来自人物互动、后续是否使用前拍结果、铺垫是否过早回收，以及玩家选择、人设与重复程度。因果深度不等于冲突升级或教育角色。通过模拟测试不能证明故事质量。评估中的最后一 turn 仍待核对，不额外生成剧情来强制对账。
