# 快速开始：5 分钟跑通第一场故事

NEKOS 是一个在命令行里游玩的**多角色互动故事程序**。你只需要像聊天或写小说一样输入角色的台词和动作，NEKOS 会自动记住发生了什么、让其他角色按照各自的性格与当下心情自主行动，并在输出前自动检查时间线和人设是否穿帮。

你**不需要**事先了解大语言模型（LLM）原理或开发知识，按下面三步即可开始游玩。

---

## 第一步：获取 NEKOS

- **方式 1（推荐，Linux 预编译发布包）**：解压发布包后进入目录，下文命令均使用 `./run.sh` 启动。
- **方式 2（从源码运行，Linux / Windows）**：安装 Rust 工具链后，在仓库根目录使用 `cargo run -- --config runtime.toml` 启动（下文中 `./run.sh ...` 均可等价替换为 `cargo run -- --config runtime.toml ...`；注：Windows 下 HTTP API 后端可直接使用，CLI 后端的真实环境隔离尚待实测验收）。

---

## 第二步：准备一个 AI 账号（二选一）

NEKOS 本身不包含云端模型，需要连接你已有的 AI 服务（会产生对应账号额度或 API 费用）。根据你手头的资源任选一种方式：

### 路线 A：使用按量付费的 API Key（最省心，适合新手）

支持 **OpenAI / Gemini / DeepSeek / OpenRouter**。以只用一个 API Key（例如 OpenAI 或 DeepSeek）为例：

1. 打开根目录的 [runtime.toml](../../runtime.toml)：
   - 将默认启用的 `[llm_backends.antigravity]` 与 `[llm_backends.codex_app_server]` 改为仅保留一行 `enabled = false`（禁用后端时不能保留其他字段）；
   - 找到你要用的服务（如 `[llm_backends.openai]`、`[llm_backends.gemini]`、`[llm_backends.deepseek]` 或 `[llm_backends.openrouter]`），取消注释并设为 `enabled = true`；
   - 将文件下方各功能段落（`[draft]`、`[revision]`、`[audits.*]`、`[planning.*]` 等）里的 `backend`、`model` 与选项改为你启用的后端和模型（HTTP 后端支持的参数写法见[进阶配置与取舍](configuration.md#如何把多模型收束为单-api-key配置)）；
   - 打开 [review.toml](../../review.toml) 处理 `[[expression_tasks]]`：程序启动时会严格校验其 `writer_model` 与 `[draft].model` 一致（即使设为 `enabled = false` 也会校验）。如果你更换了写手模型，请同步移除 `review.toml` 中的 `[[expression_tasks]]` 及 `runtime.toml` 中对应的 `[expression_tasks.*]`，或将 `writer_model` 改为新模型名并按需设为 `enabled = false`。
2. 在终端里**显式导出 API Key**（NEKOS 为了安全**不会自动读取 `.env` 文件**，变量名参考 [.env.example](../../.env.example)）：

```sh
# Linux（bash / zsh）
export OPENAI_API_KEY="你的密钥"
```

```powershell
# Windows PowerShell
$env:OPENAI_API_KEY="你的密钥"
```

### 路线 B：使用已订阅的命令行工具（仓库默认配置）

如果你已经安装了受支持的 AI 命令行工具（仓库默认 [runtime.toml](../../runtime.toml) 使用 `antigravity`（`agy`）与 `codex_app_server`（`codex`），另支持 `claude_code`（`claude`））：

1. 检查 [runtime.toml](../../runtime.toml) 中对应后端的 `execution_path`：
   - 仓库默认配置包含 `/home/dev/.local/bin`；如果你的用户名不是 `dev` 或工具安装在其他目录（可用 `which agy` / `which codex` 查看），请把 `execution_path` 改成实际目录。
2. 在 NEKOS 的独立隔离环境中完成一次登录（不会覆盖你个人平时的命令行配置）：

```sh
./run.sh backend inspect antigravity
./run.sh backend auth antigravity login
./run.sh backend auth codex-app-server login
```

> 认证状态变更后如果 NEKOS 正在运行，请重启一次使其生效。

---

## 第三步：启动并开始第一场故事

1. 启动程序：

```sh
# 发布包
./run.sh

# 或从源码运行
cargo run -- --config runtime.toml
```

2. 查看内置场景并开一个新存档：

```text
:scene list
:session new la-soleil-friday
```

3. 直接输入你的动作和台词，按回车推进故事（无需任何命令前缀）：

```text
嘉祥：*推开二楼起居室的门，伸了个懒腰* 早安，大家都起来了吗？
```

4. 等待片刻，你会看到这一轮生成的新剧情（在交互终端里，程序会逐行打印“识别 / 选角 / 写作 / 审校”等当前进度）。

5. 不知道下一句怎么接？随时让程序给你几个灵感选项，或者让角色们自己继续演：

```text
:options
:choose 1        # 直接采用第 1 条建议
:choose -e 2     # 把第 2 条建议填进输入框，改几个字再发
:continue        # 不说话，让故事自然继续一轮
```

6. 想结束游玩时输入 `:quit`（所有已完成的回合都会自动保存在本地数据库中；下次启动会自动选中最新创建的存档，有多个存档时可随时用 `:session list` 和 `:session load` 切换）。

---

## 接下来可以看什么

- 想掌握分支回档、导出小说、快捷键与更多玩法 → [日常游玩手册](playing.md)
- 想了解怎样搭配不同模型省钱提速、调节剧情节奏与喜剧频率 → [进阶配置与取舍](configuration.md)
- 想写自己的新场景或修改角色设定 → [自定义场景与设定](custom-scenes.md)
- 遇到报错、认证问题或旧存档升级提示 → [存档维护与常见问题排查](maintenance.md)
