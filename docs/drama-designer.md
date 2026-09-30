# Drama Designer v1

默认 `prompts.toml` v8 使用本地人物—侧面抽样替代 v7 的前景行动候选。6sol 维护后台活动、资格和已发生剧情的生命周期；Gemini Writer 创造事件；Corrector 检查事实与人设，不负责恢复抽签结果。

## 启动和兼容

沿用现有模型配置：Director/Corrector 为 gpt-6-sol、codex app-server；Writer 为 gemini-3.8-flash。无需新模型客户端。

需要 `:new`。新 session 的活动初始快照包含空 `drama` 状态；缺此字段的旧快照不自动回填。旧配置 v5–v7 仍可运行原路径。v8 中设置 `[drama_designer] enabled=false` 只关闭前景组合，保留后台活动，不恢复旧焦点。关闭后实际提交的活动快照不再携带有效 drama 状态，重新启用需要新 session。

`:debug drama` 查看当前组合、已提交轮数、证据、压力和最后一次抽样信息。`:debug attempt` 中的 `drama_draw` 为零模型成本的本地阶段；`activity_*` 继续记录后台状态模型调用。

## 配置和抽样

`prompts/drama-facets.json` 包含 28 个角色专属方向和 3 个共享方向。每项有 id、适用人物、description、共享指南 source 和 boundary。目录不是整段剧情，也不随机改变关系事实、称呼或基础声音。共享方向仍由具体人物执行；时雨的物种边界始终有效。

默认参数：

```toml
[drama_designer]
enabled = true
catalog_file = "prompts/drama-facets.json"
turn_pressure = 1.0
minute_cap = 30.0
minutes_per_pressure = 5.0
probability_divisor = 10.0
max_probability = 0.8
history_window = 8
cast_weights = [1, 2, 1]
```

无组合时压力增加 `turn_pressure + min(已结算分钟, minute_cap) / minutes_per_pressure`，触发概率为 `min(max_probability, pressure / probability_divisor)`。已结算分钟包括上次快照到已提交正文之间尚未结算的时间，以及本轮明确跳时，不使用 API 等待时间。只在最终可见场景抽一次，不逐 tick 生成戏剧。

人数按 1/2/3 人、权重 1/2/1 抽取，不足则截到可用人数；选角无放回。人物和各自侧面按各自历史独立降权：`max(1, floor(1000 / (1 + count)))`。人物计最近八次组合分配，侧面计该人物最近八次抽取。侧面的随机流只依赖人物与本次种子，不依赖其他人物抽到什么。

模型为每名非玩家角色报告可参与性、感知依据和明确排除项，不给“最有戏”的短名单。目录中未排除的适用侧面都进入本地池。离屏者不为组合瞬移；普通问话、触摸不自动排除人物。未出现普通触发素材并非排除理由，Writer 可创造相容刺激；强条件仍受 boundary 限制。

无候选保留压力；启动清零；有效组合期间不累计。明确阻止新介入或本轮刚结束组合，不立即重抽。固定上下文、输入、配置、父 turn 和根 session 下，重试复用同一准备结果及确定性抽样。

## 生命周期

`pending → active / waiting → completed / interrupted`，没有轮数或时长自动上限。未开始的组合也可因实际拒绝或转场 interrupted。不能把仍可实施但 Writer 漏写的 pending 组合当 completed；实际结束时可以记录未兑现侧面，不强迫补演。

review 恰好覆盖每个侧面，标记 realized、已提交轮号和观察依据。已兑现不能因后来没重复就改成未兑现。turn 必须属于当前分支、在组合创建之后且不是未来。程序验证引用范围和结构，模型负责具体语义是否真的支持该判断。

组合结束只撤销创作要求，角色已成立的动作、意图和承诺继续有效。空输入不是玩家沉默、接受或拒绝。waiting 可以持续，不由超时强行结算。过长的 pending/waiting 可在调试中观察，但不会自动纠正成一段新戏。

## 与活动及 Writer 的接口

DramaState 嵌入 ActivityState 的可选 `drama` 字段，复用现有活动快照表和同一提交事务，不增加独立提交窗口。fork 继承祖先边界；旧 JSON 缺字段读成 None，只在新版启用时拒绝继续。

6sol 的最终 WriterView 增加 `drama={review,eligibility,block_new_reason}`。新版输出 schema 删除 `foreground_candidates` 和 `opportunities`，默认解析支持旧配置。中间跳时不结算 drama；最终 view 才核对与抽样，普通轮不因此新增调用。

Writer 仅收到当前组合及终稿证据，不接收资格池、权重、抽样日志或旧前景行动。现有可见活动仍提供目标、阶段、完成条件和玩家依赖，但不传递后台 continuation 或动机作为第二套前景任务。未选人物不被禁止响应，已实际到场仍须进入可感知事实。

Writer 新启动的主要活动可在 update/reconcile/arrive 通过 `observed_activities=[{activity_id,turn,quote}]` 登记。必须引用当前分支的已提交原文，对应新活动 draw_id=null，并释放旧主要活动的占用；没有证据的新计划仍须走后台抽签。短暂回应不需要换活动。

新 Writer 指令强调跨轮可辨认作用，但不要求每人每轮表现或每个侧面必须作用于自己的动作。未知不等于必须犯错，完整人设优先。审校明确组合不是事实、玩家承诺或必须补足的响应义务。

## 验证

本次完整结果、限制与 32 轮终稿见 [真实链路验收](drama-designer-acceptance.md)。

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo test --test drama_live live_drama_acceptance -- --ignored --nocapture
```

最后一条会调用真实 Gemini 和 6sol，使用环境中的 GEMINI_API_KEY 与 Codex 登录，不将凭据写入文件。实验在独立临时数据库运行，包含早餐、持续指定互动、拒绝/离场、两小时跳时，各两条四轮样本。可用 `NEKOS_DRAMA_EVAL_CASE=breakfast|direct|reject|jump` 选择一类。

真实验收用固定种子预置三人组合、禁用后续抽样，隔离组合执行与中断效果；概率调度由自动化测试覆盖。这不是默认概率下的自然分布评估，也不以测试通过证明戏剧质量。
