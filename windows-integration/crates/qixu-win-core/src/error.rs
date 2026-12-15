use thiserror::Error;

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("无效的路径参数: {0}")]
    InvalidPath(String),

    #[error("快捷方式解析失败: {0}")]
    ShortcutResolution(String),

    #[error("单实例进程通信失败: {0}")]
    Ipc(String),

    #[error("Windows 注册表操作失败: {0}")]
    Registry(String),

    #[error("恢复账本异常: {0}")]
    Ledger(String),

    #[error("检测到外部修改冲突，已拒绝覆盖: {0}")]
    OwnershipConflict(String),

    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON 序列化或反序列化失败: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("当前操作仅支持 Windows 平台")]
    UnsupportedPlatform,

    #[error("启动目标程序失败: {0}")]
    LaunchFailed(String),
}
