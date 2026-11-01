//! MacRPA 内置办公插件：Excel / Word / PDF 三个 MCP 服务。
//!
//! **为什么是插件而不是节点**：文件格式的读写要跟第三方库死磕（xlsx 的公式、
//! docx 的 run 切分、PDF 的字体编码），而这类库的 API 换得比流程节点快得多。
//! 做成节点意味着每换一次库就要动 `NodeKind`、引擎、前端目录、模板、测试六处；
//! 做成 MCP 插件则只动这一个 crate，节点那一层完全不知道下面是什么实现。
//!
//! **为什么跟主程序同一个二进制**：MCP 客户端（`macrpa_core::mcp`）是"起一个
//! 子进程、按行收发 JSON"。如果另做一个 `macrpa-office` 可执行文件，就要进
//! Tauri 的 `externalBin`（sidecar）打包流程，开发时还得先单独编一次，
//! `tauri dev` 会直接找不到文件。改成"主程序带 `--mcp <flavor>` 参数时退化成
//! 服务端"之后，安装路径、签名、升级全都跟着主程序走，没有第二个可执行文件。
//!
//! 代价是三个服务各占一份主程序的内存（常驻约 20–40 MB）。会话池有 10 分钟
//! 空闲回收，正常使用不会三个都常驻。

mod excel;
mod mcp;
mod pdf;
mod util;
mod word;

pub use mcp::{Outcome, ToolSpec};

/// 三个服务。命令行上就是 `--mcp excel` / `--mcp word` / `--mcp pdf`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Excel,
    Word,
    Pdf,
}

impl Flavor {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "excel" | "xlsx" | "csv" => Some(Flavor::Excel),
            "word" | "docx" | "doc" => Some(Flavor::Word),
            "pdf" => Some(Flavor::Pdf),
            _ => None,
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Flavor::Excel => "excel",
            Flavor::Word => "word",
            Flavor::Pdf => "pdf",
        }
    }

    /// 插件市场里的服务名。带 `macrpa-` 前缀是为了跟第三方服务区分开。
    pub fn server_name(&self) -> &'static str {
        match self {
            Flavor::Excel => "macrpa-excel",
            Flavor::Word => "macrpa-word",
            Flavor::Pdf => "macrpa-pdf",
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Flavor::Excel => "Excel 表格",
            Flavor::Word => "Word 文档",
            Flavor::Pdf => "PDF 文档",
        }
    }

    fn server(&self) -> mcp::Server {
        let (instructions, tools) = match self {
            Flavor::Excel => (
                "读写 .xlsx / .xls / .csv。读走 calamine（快），新建走 rust_xlsxwriter，\
                 追加和改单元格走 umya-spreadsheet（保留原格式）。",
                excel::tools(),
            ),
            Flavor::Word => (
                "读写 .docx：解析成 Markdown、按 Markdown 生成、按 run 替换文字。\
                 跨格式断开的短语替换不了，这是 OOXML 的结构限制。",
                word::tools(),
            ),
            Flavor::Pdf => (
                "读结构（lopdf）、提取文字（pdf-extract）、生成（printpdf，嵌入系统中文 TTF）。\
                 扫描件没有文字层，提取会返回空。",
                pdf::tools(),
            ),
        };
        mcp::Server {
            name: self.server_name(),
            title: self.title(),
            instructions,
            tools,
        }
    }
}

/// 跑起来。返回进程退出码（0 正常）。
pub fn serve(flavor: Flavor) -> i32 {
    mcp::serve(flavor.server())
}

/// 给命令行帮助用：支持哪些 flavor。
pub fn flavor_list() -> &'static str {
    "excel | word | pdf"
}
