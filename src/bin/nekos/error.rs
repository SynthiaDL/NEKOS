//! Typed failures owned by this boundary.

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("当前未选择会话；请使用 :session new 创建或 :session load <会话ID> 加载会话")]
    NoCurrentSession,
}
