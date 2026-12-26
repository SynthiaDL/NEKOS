# 快速开始：5 分钟开启第一段日常

NEKOS 是一个在命令行运行的**多角色日常群像互动程序**，默认内置《NEKOPARA》La Soleil 的猫娘日常设定与场景。你只需要像聊天或写小说一样输入台词与动作，就能和一群各有脾气与小念头的角色一起过轻松热闹的日常——也可以随时退到一边看她们自己演。

你**不需要**事先了解大语言模型（LLM）原理或开发知识，按下面三步即可开始游玩。

---

## 第一步：获取 NEKOS

下载对应平台的引擎包和同一版的 NEKOPARA 作品 ZIP。先解压引擎，再把作品 ZIP 解压到启动脚本所在目录。完成后，启动脚本旁应有 [runtime.toml](../../runtime.toml)、[作品入口](../../content/nekopara/pack.toml)所在的 `content/` 和 `prompts/`。如果已有配置，请先解压到临时目录，按[切换作品](custom-scenes.md#切换作品)合并设置。

- **Windows x64 预编译包**：选择自己可写、位于 Git 仓库之外的安装目录，在含有 `run.cmd` 的目录打开 PowerShell。下文的 `./run.sh` 在 Windows 上写作 `.\run.cmd`。包内的配置、登录状态和存档会随目录保留。
- **Linux x64 预编译包**：进入安装目录，使用 `./run.sh` 启动。
- **从源码运行（Linux / Windows）**：安装 Rust 工具链后，在仓库根目录使用 `cargo run -- --config runtime.toml` 启动（下文中 `./run.sh ...` 均可等价替换为 `cargo run -- --config runtime.toml ...`；注：Windows 下 CLI 后端的真实环境隔离尚待实测验收）。

如果 Windows 启动时提示缺少 `VCRUNTIME140.dll`，请安装 [Microsoft Visual C++ x64 运行库](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist)。

---

## 第二步：准备本地 AI 命令行工具

NEKOS 本身不包含云端模型，需要通过受管隔离环境调用你本机已安装的本地 AI 命令行工具（会产生对应账号额度消耗）。

**首次游玩前请核对出图设置。** 随附配置默认开启[独立出图和提前预测](web.md#自动换景与新背景)。即使在终端或文字模式游玩，主机也可能把场景描述和参考背景图发送给 Codex 并消耗出图额度。只想使用随附背景时，请在启动前按 [runtime.toml](../../runtime.toml) 的注释关闭独立出图。

> **建议直接沿用默认配置**：NEKOS 的提示词、各剧情模块与模型分工是围绕默认配置（[runtime.toml](../../runtime.toml) 中默认的 `antigravity` + `codex_app_server` 双后端与模型搭配）整体磨合出来的，**开箱默认即为当前最佳体验**。只要条件允许，直接按默认配置准备工具即可，无需改动模型分配；更换模型或收束为单后端虽受支持，但角色口吻、日常幽默感与连贯稳定性都可能明显变化。

1. 安装 Antigravity CLI 和 Codex CLI，在启动 NEKOS 的终端运行 `agy --version` 和 `codex --version`，确认两者在该终端的 `PATH` 中。
2. **在 NEKOS 的独立隔离环境中完成一次登录**（不会覆盖你个人平时的命令行配置）：

```sh
./run.sh backend inspect antigravity
./run.sh backend auth antigravity login
./run.sh backend auth codex-app-server login
```

Windows PowerShell 可直接运行：

```powershell
.\run.cmd backend inspect antigravity
.\run.cmd backend auth antigravity login
.\run.cmd backend auth codex-app-server login
```

> - 认证状态变更后如果 NEKOS 正在运行，请重启一次使其生效。
> - **如果你只安装了其中一个 CLI，或希望改用 `claude_code`（`claude`）**：NEKOS 也支持切换后端或收束为单一 CLI 后端（`claude_code` 登录命令为 `./run.sh backend auth claude-code login`），具体配置方法与体验取舍见[进阶配置与取舍](configuration.md#如何把多后端收束为单一-cli-后端配置)。

---

## 第三步：启动并开启第一段日常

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
:continue        # 不说话，看角色们自己继续演一轮
```

6. 想结束游玩时输入 `:quit`（所有已完成的回合都会自动保存在本地数据库中；下次启动会自动选中最新创建的存档，有多个存档时可随时用 `:session list` 和 `:session load` 切换）。

---

## 接下来可以看什么

- 想掌握分支回档、导出 Markdown、快捷键与更多玩法 → [日常游玩手册](playing.md)
- 若因环境/额度需要切换或收束后端，或想微调日常节奏与速度/成本取舍 → [进阶配置与取舍](configuration.md)
- 想写自己的新场景或修改角色设定 → [自定义场景与设定](custom-scenes.md)
- 遇到报错、认证问题或旧存档升级提示 → [存档维护与常见问题排查](maintenance.md)
