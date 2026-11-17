//! Common business-validation failures shared by components and their loading adapters.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("TOML error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("invalid configuration: {0}")]
    InvalidConfiguration(String),
    #[error(
        "会话缺少当前 Planning 状态；请先运行 nekos-storage-migrate check/apply（原数据保持不变）"
    )]
    IncompatiblePlanningState,
    #[error("持久 Planning 数据格式无效：{0}；请先运行 nekos-storage-migrate check/apply")]
    InvalidStoredPlanningState(serde_json::Error),
    #[error("invalid model output: {0}")]
    InvalidModelOutput(String),
    #[error("invalid scene: {0}")]
    InvalidScene(String),
    #[error("invalid in-world time: {0}")]
    InvalidWorldTime(String),
    #[error("session has no player character configured")]
    MissingPlayerCharacter,
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
