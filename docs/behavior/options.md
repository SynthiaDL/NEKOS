# 按需建议选项（Options）

[Options](../../src/components/options) 是独立的按需辅助组件，从 `Writing` 正文管线完全解耦。

## 输入与认知边界

`Orchestrator::run_options` / `run_options_cancellable` 在当前 `Boundary`（包含第 0 轮）记录 `AttemptKind::Options` 尝试，读取已提交上下文与（若启用 Planning）只读认知投影 `OptionsWorldView`（仅含当前 `foreground` 与近期已发生/暂停事件，严格排除离屏位置、未落实 `directions`、`opening`、`selected_comedy_beat`、`running_gag`、`selected_environment`、`hooks` 与 `payoff`），以 `ContextKind::Snapshot`（lane `"options"`）独立采样。

## 结果校验与尝试完成

`Options` 在 `protocol_repair_attempts` 预算内执行局部协议纠错，校验 `SuggestedOption { input, note }` 的数量、非空、单行、互异性与主控发言边界（禁止代写 NPC 台词），并将所有生成与纠错阶段记录到 `AttemptTrace`。

成功完成后保存 `nekos.options` 并以 `AttemptCompletion::ReadOnlyCompleted` 完成物理会话清理（保持 `Snapshot` 会话为 `Clean` 且保留 `parent_turn_id`，支持同轮连续重刷复用热会话）；失败或 `Ctrl+C` 取消则以 `AttemptCompletion::Aborted` 置 `Stale` 并落盘状态。

生成后的边界读取、选项保存、尝试完成标记失败，也必须进入同一失败收尾：等待物理会话清理，并将尝试标记为 `Failed`，返回原始错误。选项保存与完成标记仍为两次写入；后者失败时，已保存的建议不会回滚。若失败状态本身无法写入，记录该存储错误，不覆盖原始失败原因。

## 配置、操作与持久化

模型与后端绑定由 [runtime.toml](../../runtime.toml) 的独立 Options 配置声明，指令、数量、窗口和协议纠错策略由 [options.toml](../../options.toml) 声明。完整装配规则见[配置](../architecture/configuration.md)。

用户通过 `:options` 生成或重刷，`:choose` 选用；命令与取消行为见[CLI](../usage/cli.md#会话命令)。结果按固定边界及主控角色保存，分叉继承与同轮覆盖规则见[持久化](../architecture/persistence.md#版本与迁移)。组件拆分及只读尝试的采用理由见[决策记录](../decisions/options-redesign-proposal.md)。
