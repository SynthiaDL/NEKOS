# 内置场景说明

NEKOS 启动时会自动扫描本目录中的 `.toml` 场景文件，你可以在交互界面中输入 `:scene list` 查看所有可用场景。

## 内置日常场景

| 场景 ID | 文件 | 简介 |
| --- | --- | --- |
| `la-soleil-friday` | [la-soleil-friday.toml](la-soleil-friday.toml) | La Soleil 的工作日早晨（周五 08:00，开店前的安静早晨） |
| `la-soleil-sunday` | [la-soleil-sunday.toml](la-soleil-sunday.toml) | La Soleil 的休息日清晨（周日 06:00，周末清晨开局） |

两个日常开局共用 `assets/la-soleil/` 下的美术设定和预生成背景，涵盖店内、楼上住处、临街店面和商业街。目录中的 `manifest.json` 按场景 ID 指定开场图。周五使用早晨的起居室，周日使用清晨的同一房间。素材随日常场景分发。Web ADV 阅读器显示对应的开场图，启用自动换景后还会按已提交的逐页记录切换背景。

绘制背景时，通用画风和背景绘制规范可跨地点复用。每个地点单独描述布局和固定陈设，每张图各自记录光照等环境状态。取用方法与验收说明见 `assets/la-soleil/review.md`。

### 快速开始

进入 NEKOS 后输入以下命令即可开启对应场景的新存档：

```text
:session new la-soleil-friday
```

然后直接输入你的台词或动作推进故事。场景 `context` 中的 `[方括号旁白]` 代表开局前已经成立的环境与前情状态，不是第一轮需要朗读出来的文本。

## 编写自定义场景

你可以复制任意内置 `.toml` 文件放到本目录下，修改 `id`、`title`、`initial_time` 与 `context` 即可被自动识别；完整编写规则见[自定义场景与设定](../docs/user/custom-scenes.md)。

> 注：源码仓库中本目录还包含 `eval-*.toml` 专项回归场景（不包含在用户发布包中），其用途与建议重播输入维护在开发文档 `docs/dev/authoring/evaluation.md` 中。
