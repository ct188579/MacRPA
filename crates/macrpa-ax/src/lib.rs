//! macOS Accessibility 适配层。
//!
//! 职责：
//! - 对 `ApplicationServices` 做安全封装（读 UI 树、执行动作、合成事件）
//! - 实现 `macrpa_core::ports::AxEngine`
//! - 提供**三级降级**的点击与文本输入
//!
//! 设计说明：底层是裸 FFI（见 [`ffi`]），不使用 `axuielement` / `apple-vision`
//! 这类极早期 crate。上层只依赖 `AxEngine` trait，未来换实现不影响引擎。

pub mod ffi;
pub mod native;
pub mod tap;

pub use native::NativeAxEngine;
pub use tap::{EventTap, RawEvent};

/// 创建默认引擎。
pub fn engine() -> NativeAxEngine {
    NativeAxEngine::new()
}
