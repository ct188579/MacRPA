//! 错误类型。

use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("缺少辅助功能权限（Accessibility）")]
    PermissionDenied,

    #[error("元素未找到：{0}")]
    ElementNotFound(String),

    #[error("元素匹配存在歧义：{0}（候选 {1} 个）")]
    AmbiguousElement(String, usize),

    #[error("AX 调用失败：{0}（code {1}）")]
    AxFailure(String, i32),

    #[error("动作不受支持：{0}")]
    Unsupported(String),

    #[error("流程定义非法：{0}")]
    InvalidFlow(String),

    #[error("执行超时：{0} ms")]
    Timeout(u64),

    /// 用户主动中止（或宿主进程要求停）。
    ///
    /// 单独一个变体而不是 `Other("已中止")`：引擎要靠它区分"真失败"和
    /// "按用户要求停下"——后者不该走 `on_error` 策略，否则"中止"会被
    /// `Continue` 吞掉，流程继续往下跑。
    #[error("已中止：{0}")]
    Cancelled(String),

    #[error("节点执行失败 [{node}]：{message}")]
    NodeFailed { node: String, message: String },

    #[error("IO 错误：{0}")]
    Io(#[from] std::io::Error),

    #[error("序列化错误：{0}")]
    Serde(#[from] serde_json::Error),

    #[error("{0}")]
    Other(String),
}

pub type CoreResult<T> = Result<T, CoreError>;
