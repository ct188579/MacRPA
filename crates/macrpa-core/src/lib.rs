//! MacRPA 领域核心层。
//!
//! 本 crate 只包含**纯逻辑**：几何、流程模型、选择器、值类型、执行引擎。
//! 所有与 macOS 系统交互的能力，都通过 [`ports`] 中定义的 trait（端口）注入，
//! 具体实现放在 `macrpa-ax` / `macrpa-platform`（适配器）。
//!
//! 这样做的目的：引擎可以脱离真实系统做单元测试（见 `ports::MockAxEngine` 用法），
//! 并且 AX 底层库（axuielement / accessibility / 自建 FFI）可以随时替换。

pub mod agent;
pub mod agent_ui;
pub mod ai;
pub mod android;
pub mod ai_heal;
pub mod assistant;
pub mod baidu;
pub mod bark;
pub mod browser;
pub mod custom_node;
pub mod database;
pub mod debug;
pub mod diagnose;
pub mod docs_kb;
pub mod email;
pub mod engine;
pub mod error;
pub mod expr;
pub mod filediff;
pub mod flow;
pub mod freeapi;
pub mod geom;
pub mod heal;
pub mod hotkey;
pub mod http;
pub mod image_match;
pub mod imgbytes;
pub mod keys;
pub mod m3u8;
pub mod mcp;
pub mod notion;
pub mod paths;
pub mod ports;
pub mod progress;
pub mod record;
pub mod recorder;
pub mod report;
pub mod selector;
pub mod share;
pub mod ssh;
pub mod sysinfo;
pub mod templates;
pub mod value;
pub mod vector_store;
pub mod webdriver;
pub mod webhook;
pub mod ws;

pub use ai::{AiConfig, AiReply, ChatRequest};
pub use assistant::{AssistAction, ChatTurn, StreamKind};
pub use database::{parse_query_output, run_exec, run_query, DbConn, DbKind};
pub use diagnose::diagnose;
// 邮件账号与收信结果：引擎与设置层共用同一套结构，避免两边各定义一个"账号"
pub use email::{Account as EmailAccount, Mail};
pub use error::{CoreError, CoreResult};
pub use flow::{Edge, Flow, Node, NodeId, NodeKind, Target};
pub use geom::{Point, Rect, Size};
pub use heal::{heal, HealHit, HealRule};
pub use hotkey::{Hotkey, Hotkeys, Registry};
pub use mcp::{CatalogEntry, ServerConfig as McpServer, Transport};
pub use ports::{
    AppInfo, AxAction, AxEngine, ElementHandle, ElementSnapshot, InstalledApp, PermissionStatus,
};
pub use record::{Recorder, RecordedStep};
pub use selector::{CandidateKind, Selector, SelectorCandidate};
pub use value::{DataTable, Value};
