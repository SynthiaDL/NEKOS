//! Decode terminal input once, without runtime or presentation dependencies.
use clap::{Parser, Subcommand, error::ErrorKind};
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Quit,
    Continue,
    Retry,
    AdvRetry(Option<String>),
    Options(Option<String>),
    Choose {
        index: usize,
        edit: bool,
    },
    SessionList,
    SessionNew(Option<SessionSceneSource>),
    SessionLoad(String),
    SceneList,
    Export {
        force: bool,
        path: PathBuf,
    },
    PlayerShow,
    PlayerSet(String),
    Fork {
        turn: Option<String>,
        before: Option<String>,
    },
    DebugState,
    DebugContext,
    DebugConfig,
    DebugLanes,
    DebugAdv {
        json: bool,
    },
    DebugOptions {
        json: bool,
    },
    DebugPlanning(Option<PlanningAction>),
    DebugDrama(Option<DramaAction>),
    DebugHistory {
        all: bool,
        limit: Option<usize>,
        turn: Option<String>,
    },
    DebugAttempts {
        all: bool,
        limit: Option<usize>,
        kind: Option<String>,
        status: Option<String>,
    },
    DebugAttempt {
        selector: Option<String>,
        turn: Option<String>,
        kind: Option<String>,
        stage: Option<String>,
        input: bool,
    },
    Turn(String),
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub(super) enum SessionSceneSource {
    Id(String),
    File(PathBuf),
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub(super) enum PlanningAction {
    Background,
    Relationships,
    Json,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub(super) enum DramaAction {
    Draw,
    History,
    Json,
    Show(String),
}

// This wire shape owns the CLI grammar; Command owns execution semantics.
#[derive(Parser)]
#[command(name = ":", no_binary_name = true, color = clap::ColorChoice::Never)]
struct CommandLine {
    #[command(subcommand)]
    command: InputCommand,
}

#[derive(Subcommand)]
enum InputCommand {
    /// 退出运行时
    Quit,
    /// 继续推进剧情（不输入玩家台词）
    Continue,
    /// 重试上一次失败或被取消的回合或建议选项请求
    Retry,
    /// 重试指定回合已到达且缺图的 ADV 背景（可能再次计费，省略回合时取最新一轮）
    AdvRetry { turn: Option<String> },
    /// 按需生成当前会话边界的建议选项
    Options {
        /// 可选方向提示（支持不加引号多词输入）
        #[arg(trailing_var_arg = true)]
        hint: Vec<String>,
    },
    /// 选择当前建议的选项
    Choose {
        /// 预填至下一轮输入行供编辑后再发送（仅限交互式终端）
        #[arg(short, long)]
        edit: bool,
        /// 选项编号（从 1 开始）
        option: usize,
    },
    /// 会话管理
    #[command(subcommand)]
    Session(SessionCommand),
    /// 场景管理
    #[command(subcommand)]
    Scene(SceneCommand),
    /// 导出当前会话历史为 Markdown 文件
    Export {
        /// 强制覆盖已存在的目标文件
        #[arg(short, long)]
        force: bool,
        /// 目标文件路径
        path: PathBuf,
    },
    /// 查看或设置主控角色
    Player {
        /// 角色名称（省略则查看当前角色）
        character: Option<String>,
    },
    /// 分叉当前会话
    Fork(ForkArgs),
    /// 运行时与调试自省
    #[command(subcommand)]
    Debug(DebugCommand),
}

#[derive(Parser)]
struct ForkArgs {
    /// 目标回合（保留至该回合为止，0 表示空分支）
    #[arg(conflicts_with = "before")]
    turn: Option<String>,
    /// 在指定回合之前分叉（排除该回合）
    #[arg(long)]
    before: Option<String>,
}

#[derive(Subcommand)]
enum SessionCommand {
    /// 列出所有会话
    List,
    /// 创建新会话，可指定场景 ID 或场景文件路径
    New {
        /// 场景 ID（从当前作品场景目录实时读取）
        #[arg(conflicts_with = "file")]
        scene: Option<String>,
        /// 直接从指定路径加载场景文件
        #[arg(short, long)]
        file: Option<PathBuf>,
    },
    /// 加载指定会话
    Load {
        /// 会话短 ID 或全量 ID
        session: String,
    },
}

#[derive(Subcommand)]
enum SceneCommand {
    /// 列出可用场景文件
    List,
}

#[derive(Subcommand)]
enum DebugCommand {
    /// 查看当前会话状态摘要
    State,
    /// 查看当前会话场景前情全文
    Context,
    /// 查看脱敏生效配置与模型绑定
    Config,
    /// 查看当前会话物理后端会话状态
    Lanes,
    /// 查看当前提交的 ADV 背景、立绘分镜与表情
    Adv {
        #[command(subcommand)]
        action: Option<DebugJsonCommand>,
    },
    /// 查看当前边界的建议选项
    Options {
        #[command(subcommand)]
        action: Option<DebugJsonCommand>,
    },
    /// 查看规划状态摘要或子视图
    Planning {
        #[command(subcommand)]
        action: Option<DebugPlanningCommand>,
    },
    /// 查看戏剧演进状态
    Drama {
        #[command(subcommand)]
        action: Option<DebugDramaCommand>,
    },
    /// 查看回合历史
    History {
        /// 查看全部回合
        #[arg(long)]
        all: bool,
        /// 限制查看条数
        #[arg(long)]
        limit: Option<usize>,
        /// 查看指定回合
        #[arg(long)]
        turn: Option<String>,
    },
    /// 查看生成尝试记录
    Attempts {
        /// 查看全部尝试
        #[arg(long)]
        all: bool,
        /// 限制查看条数
        #[arg(long)]
        limit: Option<usize>,
        /// 按类型过滤 (turn, options, prewarm)
        #[arg(long)]
        kind: Option<String>,
        /// 按状态过滤 (running, completed, duplicate, failed, cancelled)
        #[arg(long)]
        status: Option<String>,
    },
    /// 查看单次生成尝试详情
    Attempt {
        /// 尝试 ID（默认最近一条正文尝试）
        selector: Option<String>,
        /// 按回合反查生成该轮的尝试
        #[arg(long)]
        turn: Option<String>,
        /// 按类型过滤 (turn, options, prewarm)
        #[arg(long)]
        kind: Option<String>,
        /// 按阶段名称过滤
        #[arg(long)]
        stage: Option<String>,
        /// 展开显示阶段动态输入
        #[arg(long)]
        input: bool,
    },
}

#[derive(Subcommand)]
enum DebugJsonCommand {
    /// 原始存储 JSON
    Json,
}

#[derive(Subcommand)]
enum DebugPlanningCommand {
    /// 背景事实与状态
    Background,
    /// 关系状态与进展
    Relationships,
    /// 完整规划状态 JSON
    Json,
}

#[derive(Subcommand)]
enum DebugDramaCommand {
    /// 最新抽选与表现
    Draw,
    /// 历史演进记录
    History,
    /// 完整 Drama 状态 JSON
    Json,
    /// 查看指定方向或事件详情
    Show { id: String },
}

// REPL commands have no shell comments. shlex treats a word-initial '#'
// as a comment even in a turn selector. Shield it with a non-UTF-8 byte so
// quotes and escapes still follow shlex rules without losing literal text.
fn split_command(command: &str) -> Option<Vec<String>> {
    const HASH: u8 = 0xff;
    if !command.contains('#') {
        return shlex::split(command);
    }
    let mut bytes = command.as_bytes().to_vec();
    for byte in &mut bytes {
        if *byte == b'#' {
            *byte = HASH;
        }
    }
    shlex::bytes::split(&bytes)?
        .into_iter()
        .map(|mut word| {
            for byte in &mut word {
                if *byte == HASH {
                    *byte = b'#';
                }
            }
            String::from_utf8(word).ok()
        })
        .collect()
}

impl Command {
    pub(super) fn generates(&self) -> bool {
        match self {
            Self::Turn(_)
            | Self::Continue
            | Self::Retry
            | Self::Options(_)
            | Self::Choose { edit: false, .. } => true,
            Self::Quit
            | Self::AdvRetry(_)
            | Self::Choose { edit: true, .. }
            | Self::SessionList
            | Self::SessionNew(_)
            | Self::SessionLoad(_)
            | Self::SceneList
            | Self::Export { .. }
            | Self::PlayerShow
            | Self::PlayerSet(_)
            | Self::Fork { .. }
            | Self::DebugState
            | Self::DebugContext
            | Self::DebugConfig
            | Self::DebugLanes
            | Self::DebugAdv { .. }
            | Self::DebugOptions { .. }
            | Self::DebugPlanning(_)
            | Self::DebugDrama(_)
            | Self::DebugHistory { .. }
            | Self::DebugAttempts { .. }
            | Self::DebugAttempt { .. } => false,
        }
    }

    pub(super) fn parse(input: &str) -> Result<Self, clap::Error> {
        if let Some(literal) = input.strip_prefix("::") {
            return Ok(Self::Turn(format!(":{literal}")));
        }
        let Some(command) = input.strip_prefix(':') else {
            return Ok(Self::Turn(input.to_owned()));
        };
        let arguments = split_command(command)
            .ok_or_else(|| clap::Error::raw(ErrorKind::InvalidValue, "引号未闭合或行尾转义无效"))?;
        let parsed = CommandLine::try_parse_from(arguments)?;
        Ok(match parsed.command {
            InputCommand::Quit => Self::Quit,
            InputCommand::Continue => Self::Continue,
            InputCommand::Retry => Self::Retry,
            InputCommand::AdvRetry { turn } => Self::AdvRetry(turn),
            InputCommand::Options { hint } => {
                let joined = hint.join(" ");
                let trimmed = joined.trim();
                Self::Options((!trimmed.is_empty()).then(|| trimmed.to_owned()))
            }
            InputCommand::Choose { edit, option } => Self::Choose {
                index: option,
                edit,
            },
            InputCommand::Session(SessionCommand::List) => Self::SessionList,
            InputCommand::Session(SessionCommand::New { scene, file }) => {
                let source = match (scene, file) {
                    (Some(id), None) => Some(SessionSceneSource::Id(id)),
                    (None, Some(path)) => Some(SessionSceneSource::File(path)),
                    (None, None) => None,
                    (Some(_), Some(_)) => unreachable!("clap enforces scene/file conflict"),
                };
                Self::SessionNew(source)
            }
            InputCommand::Session(SessionCommand::Load { session }) => Self::SessionLoad(session),
            InputCommand::Scene(SceneCommand::List) => Self::SceneList,
            InputCommand::Export { force, path } => Self::Export { force, path },
            InputCommand::Player {
                character: Some(name),
            } => Self::PlayerSet(name),
            InputCommand::Player { character: None } => Self::PlayerShow,
            InputCommand::Fork(ForkArgs { turn, before }) => Self::Fork { turn, before },
            InputCommand::Debug(debug) => match debug {
                DebugCommand::State => Self::DebugState,
                DebugCommand::Context => Self::DebugContext,
                DebugCommand::Config => Self::DebugConfig,
                DebugCommand::Lanes => Self::DebugLanes,
                DebugCommand::Adv { action } => Self::DebugAdv {
                    json: matches!(action, Some(DebugJsonCommand::Json)),
                },
                DebugCommand::Options { action } => Self::DebugOptions {
                    json: matches!(action, Some(DebugJsonCommand::Json)),
                },
                DebugCommand::Planning { action } => Self::DebugPlanning(action.map(|a| match a {
                    DebugPlanningCommand::Background => PlanningAction::Background,
                    DebugPlanningCommand::Relationships => PlanningAction::Relationships,
                    DebugPlanningCommand::Json => PlanningAction::Json,
                })),
                DebugCommand::Drama { action } => Self::DebugDrama(action.map(|a| match a {
                    DebugDramaCommand::Draw => DramaAction::Draw,
                    DebugDramaCommand::History => DramaAction::History,
                    DebugDramaCommand::Json => DramaAction::Json,
                    DebugDramaCommand::Show { id } => DramaAction::Show(id),
                })),
                DebugCommand::History { all, limit, turn } => {
                    Self::DebugHistory { all, limit, turn }
                }
                DebugCommand::Attempts {
                    all,
                    limit,
                    kind,
                    status,
                } => Self::DebugAttempts {
                    all,
                    limit,
                    kind,
                    status,
                },
                DebugCommand::Attempt {
                    selector,
                    turn,
                    kind,
                    stage,
                    input,
                } => Self::DebugAttempt {
                    selector,
                    turn,
                    kind,
                    stage,
                    input,
                },
            },
        })
    }
}
