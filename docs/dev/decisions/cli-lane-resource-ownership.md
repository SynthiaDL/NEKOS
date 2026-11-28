# 存档租约、物理会话与 CLI 资源所有权

已获批准。存档租约和快照归属见[运行时架构](../architecture/runtime.md)，物理会话、CLI 子进程与共享连接的执行契约见[模型后端](../architecture/backends.md)。本决策延伸了[预热会话所有权决策](prewarm-session-ownership.md)。

## 理由与替代方案

按容量保留 worker 可以减少切回旧存档时的启动成本，却让无关 lane 的活动决定另一个热进程的存留。固定目录还引入旧删除任务和新文件准备之间的竞争。按 lane 和进程寿命释放资源，让每次关闭都有明确的责任方。直接删锁而保留按 ID 重入、共享缓存回填或旁路关闭，会留下覆盖新选项或关闭新句柄的交错。为每条 Codex lane 启动独立进程会损失现有共享连接和多路在途 RPC 的能力。

Linux 实测 Claude Code 2.1.303 和 Antigravity 1.5.18：使用同一 profile，在目录 A 建立会话并退出进程，移走 A 后在 B 按原 ID 恢复，均能取得原有历史。Claude 使用真实 CLI 和本机模拟模型端点核对历史消息；Antigravity 使用真实模型回读随机标记。该证据适用于按 ID 恢复，目录内的 agent 和 prompt 文件仍需重建。

## 平台验收边界

跨目录恢复的真实 CLI 验证覆盖 Linux。Windows 的真实 CLI 进程树回收和目录隔离仍依[后端隔离决策](backend-isolation-proposal.md)单独验收。
