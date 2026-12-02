//! Typed failures owned by this boundary.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("警告：会话 {0} 已被占用，请选择其他会话或稍后重新加载")]
    SessionBusy(String),
    #[error("存档租约与请求的数据库或会话不匹配（{0}）")]
    SessionOwnershipMismatch(String),
    #[error("文件操作失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("database error: {0}")]
    Database(#[from] tokio_rusqlite::Error),
    #[error("SQLite error: {0}")]
    Sqlite(#[from] tokio_rusqlite::rusqlite::Error),
    #[error("持久数据 JSON 格式无效：{0}；请运行 nekos-storage-migrate check/apply 检查数据格式")]
    Json(#[from] serde_json::Error),
    #[error("invalid stored document: {0}")]
    InvalidStoredDocument(String),
    #[error("invalid preparation replay: {0}")]
    PreparationConflict(String),
    #[error("incompatible database schema: {0}")]
    IncompatibleDatabaseSchema(String),
    #[error("session advanced while the turn was being generated; retry from the latest turn")]
    ConcurrentTurnConflict,
    #[error("session not found: {0}")]
    SessionNotFound(String),
    #[error("turn not found in the current world: {0}")]
    TurnNotFound(String),
    #[error("invalid scene snapshot: {0}")]
    InvalidSceneSnapshot(String),
    #[error("player character must not be empty")]
    InvalidPlayerCharacter,
    #[error("invalid persistence document: {0}")]
    Document(#[from] nekos_contracts::persistence::DocumentError),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
