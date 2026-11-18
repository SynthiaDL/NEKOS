# 按需建议选项（Options）

[Options](../../src/components/options) 是独立的按需辅助组件，与 `Writing` 正文管线完全解耦。

## 输入与认知边界

`Orchestrator::run_options` / `run_options_cancellable` 在当前 `Boundary`（含第 0 轮）记录 `AttemptKind::Options` 尝试，读取已提交上下文及（若启用 Planning）只读认知投影 `OptionsWorldView`，以 `ContextKind::Snapshot`（lane `"options"`）独立采样。`OptionsWorldView` 仅包含当前 `foreground` 与近期已发生/暂停事件，严格排除离屏位置、未落实 `directions`、`opening`、`selected_comedy_beat`、`running_gag`、`selected_environment`、`hooks` 与 `payoff`。

## 结果校验与尝试完成

`Options` 在 `protocol_repair_attempts` 预算内执行局部协议纠错，校验 `SuggestedOption { input, note }` 的数量、非空、单行、互异性与主控发言边界（禁止代写 NPC 台词），并将所有生成与纠错阶段记录到 `AttemptTrace`。

成功完成后保存 `nekos.options`，并以 `AttemptCompletion::ReadOnlyCompleted` 完成物理会话清理（保持 `Snapshot` 会话为 `Clean` 且保留 `parent_turn_id`，支持同轮连续重刷复用热会话）；失败或 `Ctrl+C` 取消则以 `AttemptCompletion::Aborted` 置为 `Stale` 并落盘状态。

生成后的边界读取、选项保存或尝试完成标记若任一步失败，均进入同一失败收尾：等待物理会话清理并将尝试标记为 `Failed`，返回原始错误。由于选项保存与完成标记为两次独立写入，后者失败时已保存的建议不会回滚；若失败状态本身无法写入，则记录该存储错误而不覆盖原始失败原因。

## 配置、操作与持久化

模型与后端绑定由 [runtime.toml](../../runtime.toml) 的独立 Options 配置声明，指令、数量、窗口和协议纠错策略由 [options.toml](../../options.toml) 声明（装配规则见[配置与装配](../architecture/configuration.md)）。

用户通过 `:options` 生成或重刷、`:choose` 选用（命令与取消行为见[CLI](../usage/cli.md#会话命令)）。结果按固定边界及主控角色保存，分叉继承与同轮覆盖规则见[持久化](../architecture/persistence.md#版本与迁移)。组件拆分及只读尝试的设计依据见[决策记录](../decisions/options-redesign-proposal.md)。
