//! 录制器的纯逻辑层：会话装配、文本推断、流程生成。
//!
//! 这里**不碰任何系统 API**，所有输入都是已经采集好的数据，因此可以完整单测。
//! 采集（CGEventTap）在 `macrpa-platform::recorder`，AX 解析在 app 层。
//!
//! ## 为什么文本不是"按键拼出来的"
//!
//! 中文输入法下，HID 层看到的是拼音字母（敲 `nihao` 得到 `nihao` 而不是 `你好`），
//! 靠键码还原文本必然错。所以策略是：
//!
//! 1. **首选**：输入会话结束时读焦点元素的前后 `AXValue`，取差集 —— 拿到的是
//!    输入法真正提交的文本，中文、自动纠错、粘贴全都对。
//! 2. **兜底**：AX 读不到值（自绘控件、部分 Electron 应用）时，才用按键字符拼接。
//!
//! 见 [`resolve_typed_text`]。

use crate::flow::{AppRef, Edge, Flow, MouseButton, Node, NodeKind, Target};

/// 连续相同按键的合并窗口
pub const KEY_MERGE_MS: u64 = 600;

/// 一次录制产出的步骤。
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedStep {
    pub node: NodeKind,
    pub label: String,
    /// 相对录制开始的毫秒数
    pub at_ms: u64,
}

/// 滚动像素 → 行。
///
/// 这是个**近似值**：鼠标滚轮一格和触控板一次轻扫的像素量差一个数量级，
/// macOS 也没给"行高"的标准。取 50 px/行，小滚动至少记 1 行。
/// 录完不满意可以在属性面板里直接改 `delta`。
pub const SCROLL_PIXELS_PER_LINE: f64 = 50.0;

pub fn scroll_pixels_to_lines(px: f64) -> f64 {
    let lines = px / SCROLL_PIXELS_PER_LINE;
    if lines.abs() < 1.0 {
        if lines == 0.0 {
            0.0
        } else if lines > 0.0 {
            1.0
        } else {
            -1.0
        }
    } else {
        lines.round()
    }
}

/// 回车 / 制表 / Esc 会结束一次输入会话。
///
/// 方向键、退格不结束 —— 它们发生在输入框内部，最终的 `AXValue` 差集会把它们算进去。
pub fn is_commit_key(keycode: u16) -> bool {
    // 36 = Return, 48 = Tab, 53 = Escape, 76 = 小键盘 Enter
    matches!(keycode, 36 | 48 | 53 | 76)
}

/// 带 Command 或 Control 的是快捷键（⌘C / ⌃A），不是文本输入。
pub fn is_shortcut(flags: u64) -> bool {
    const CMD: u64 = 0x0010_0000;
    const CTRL: u64 = 0x0004_0000;
    flags & (CMD | CTRL) != 0
}

/// 按键字符缓冲区 —— AX 拿不到值时的兜底。
#[derive(Debug, Default, Clone)]
pub struct TextBuffer {
    text: String,
}

impl TextBuffer {
    pub fn push(&mut self, s: &str) {
        for c in s.chars() {
            // DEL / 退格 由 backspace() 处理，不当作可见字符塞进去
            if c == '\u{7f}' || c == '\u{8}' {
                self.backspace();
            } else if !c.is_control() {
                self.text.push(c);
            }
        }
    }

    pub fn backspace(&mut self) {
        self.text.pop();
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }
}

/// 根据输入前后的元素值推断"用户到底输入了什么"。
///
/// 返回 `(文本, 是否需要先清空)`；返回 `None` 表示这次会话没有产生可记录的输入。
///
/// 三种情况：
/// - 原本为空 → 记录全部内容，执行时先清空（幂等，重复跑结果一致）
/// - 原内容是新内容的**前缀** → 只记录追加部分，不清空
/// - 其它（光标在中间插字、输入法替换、被自动格式化）→ 记录最终值并清空重填，
///   这样重放后的**终态**和录制时一致
pub fn resolve_typed_text(
    before: &str,
    after: Option<&str>,
    fallback: &str,
) -> Option<(String, bool)> {
    if let Some(after) = after {
        // AX 读到了值，它就是权威：净变化为空说明用户打了又删干净，不该记录
        if after == before {
            return None;
        }
        if before.is_empty() {
            return (!after.is_empty()).then(|| (after.to_string(), true));
        }
        if let Some(rest) = after.strip_prefix(before) {
            if !rest.is_empty() {
                return Some((rest.to_string(), false));
            }
            return None;
        }
        return (!after.is_empty()).then(|| (after.to_string(), true));
    }

    // 兜底：AX 没有 AXValue
    (!fallback.is_empty()).then(|| (fallback.to_string(), before.is_empty()))
}

/// 录制会话：把离散事件装配成一条线性流程。
#[derive(Debug, Default)]
pub struct Recorder {
    steps: Vec<RecordedStep>,
    notes: Vec<String>,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_click(
        &mut self,
        at_ms: u64,
        target: Target,
        button: MouseButton,
        count: u8,
    ) -> &RecordedStep {
        let what = match (button, count) {
            (MouseButton::Right, _) => "右键点击",
            (_, 2..) => "双击",
            _ => "点击",
        };
        let label = format!("{what} {}", target.description);
        self.steps.push(RecordedStep {
            node: NodeKind::Click {
                target,
                // 录制走元素定位；坐标模式留给手动配置
                point: None,
                button,
                count: count.max(1),
            },
            label,
            at_ms,
        });
        self.steps.last().unwrap()
    }

    pub fn push_typing(
        &mut self,
        at_ms: u64,
        target: Target,
        text: String,
        clear_first: bool,
    ) -> &RecordedStep {
        let label = format!("输入「{}」", shorten(&text, 18));
        self.steps.push(RecordedStep {
            node: NodeKind::TypeText {
                target,
                text,
                clear_first,
            },
            label,
            at_ms,
        });
        self.steps.last().unwrap()
    }

    /// `lines` 沿用 CGEvent 的符号约定：**负数 = 向下**（与画布上「行数（负=向下）」一致）。
    pub fn push_scroll(&mut self, at_ms: u64, target: Target, lines: f64) -> &RecordedStep {
        let dir = if lines >= 0.0 { "上" } else { "下" };
        let label = format!("向{dir}滚动 {} 行 · {}", lines.abs(), target.description);
        self.steps.push(RecordedStep {
            node: NodeKind::Scroll {
                target,
                delta: lines,
            },
            label,
            at_ms,
        });
        self.steps.last().unwrap()
    }

    /// 记录一次按键。
    ///
    /// **连续相同的按键会合并成 `count`**：用户按住方向键滚列表时会敲 20 次 down，
    /// 一个节点比 20 个节点好用得多。合并窗口 600ms。
    pub fn push_key(&mut self, at_ms: u64, combo: String) -> &RecordedStep {
        if let Some(last) = self.steps.last_mut() {
            if last.at_ms + KEY_MERGE_MS >= at_ms {
                if let NodeKind::Key { combo: c, count } = &mut last.node {
                    if *c == combo {
                        *count = count.saturating_add(1);
                        last.label = key_label(combo, *count);
                        return self.steps.last().unwrap();
                    }
                }
            }
        }

        self.steps.push(RecordedStep {
            node: NodeKind::Key { combo: combo.clone(), count: 1 },
            label: key_label(combo, 1),
            at_ms,
        });
        self.steps.last().unwrap()
    }

    pub fn note(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if !self.notes.iter().any(|n| n == &msg) {
            self.notes.push(msg);
        }
    }

    pub fn steps(&self) -> &[RecordedStep] {
        &self.steps
    }

    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// 生成流程。节点按录制顺序串成一条链，坐标排成每行 4 个的网格
    /// （画布的「自动布局」会再整理一次）。
    pub fn into_flow(self, id: impl Into<String>, name: impl Into<String>) -> Option<Flow> {
        let steps: Vec<(NodeKind, String)> = self
            .steps
            .iter()
            .map(|s| (s.node.clone(), s.label.clone()))
            .collect();
        flow_from_steps(steps, id, name)
    }

    /// 取走步骤与提示（「录制结果编辑」用：先给用户看/改，再决定生成什么）。
    pub fn into_parts(self) -> (Vec<RecordedStep>, Vec<String>) {
        (self.steps, self.notes)
    }
}

/// 用「节点 + 标题」列表装配一条线性流程。
///
/// 抽成自由函数是因为有两条入口：录制完直接生成（[`Recorder::into_flow`]），
/// 以及用户在「录制结果」面板里改完步骤再生成。两条必须用**同一套**装配规则，
/// 否则"编辑过的"和"没编辑的"流程形状会不一样。
pub fn flow_from_steps(
    steps: Vec<(NodeKind, String)>,
    id: impl Into<String>,
    name: impl Into<String>,
) -> Option<Flow> {
    if steps.is_empty() {
        return None;
    }
    let mut flow = Flow::new(id, name);
    flow.description = format!("由录制器生成，共 {} 步。", steps.len());

    let mut prev: Option<String> = None;
    for (i, (kind, label)) in steps.into_iter().enumerate() {
        let nid = format!("step{}", i + 1);
        let mut node = Node::new(nid.clone(), label, kind);
        node.position = Some((
            80.0 + (i % 4) as f32 * 272.0,
            70.0 + (i / 4) as f32 * 120.0,
        ));
        flow.add_node(node);
        if let Some(p) = prev.take() {
            flow.connect(Edge::new(p, nid.clone()));
        }
        prev = Some(nid);
    }
    Some(flow)
}

fn shorten(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    // 换行会把节点标题撑坏
    out.replace(['\n', '\r', '\t'], " ")
}

fn key_label(combo: String, count: u8) -> String {
    if count > 1 {
        format!("按键 {combo} ×{count}")
    } else {
        format!("按键 {combo}")
    }
}

/// 给录到的元素起个人能看懂的名字。
///
/// 优先级：标题 > 描述 > 标识符 > 角色。用户回头在画布上一眼能认出是哪个控件。
pub fn describe_element(
    role: &str,
    title: Option<&str>,
    description: Option<&str>,
    identifier: Option<&str>,
    value: Option<&str>,
) -> String {
    fn pick(s: Option<&str>) -> Option<&str> {
        s.map(str::trim).filter(|s| !s.is_empty())
    }

    if let Some(t) = pick(title) {
        return format!("「{}」", shorten(t, 20));
    }
    if let Some(d) = pick(description) {
        return format!("「{}」", shorten(d, 20));
    }
    if let Some(i) = pick(identifier) {
        return format!("「{}」", shorten(i, 20));
    }
    if let Some(v) = pick(value) {
        return format!("{}「{}」", role_cn(role), shorten(v, 14));
    }
    role_cn(role).to_string()
}

fn role_cn(role: &str) -> &str {
    match role {
        "AXButton" => "按钮",
        "AXTextField" => "输入框",
        "AXTextArea" => "文本框",
        "AXLink" => "链接",
        "AXMenuItem" => "菜单项",
        "AXCheckBox" => "复选框",
        "AXRadioButton" => "单选框",
        "AXPopUpButton" => "下拉框",
        "AXComboBox" => "组合框",
        "AXRow" => "列表行",
        "AXCell" => "单元格",
        "AXTab" => "标签页",
        "AXWindow" => "窗口",
        "AXStaticText" => "文本",
        other => other.strip_prefix("AX").unwrap_or(other),
    }
}

/// 构造 Target：选择器 + 应用限定。
pub fn make_target(
    description: String,
    app: Option<AppRef>,
    selector: crate::selector::Selector,
) -> Target {
    Target {
        description,
        app,
        selector,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selector::Selector;

    fn target(desc: &str) -> Target {
        make_target(desc.into(), None, Selector::default())
    }

    #[test]
    fn empty_field_records_whole_value_and_clears() {
        assert_eq!(
            resolve_typed_text("", Some("张三"), ""),
            Some(("张三".into(), true))
        );
    }

    #[test]
    fn appending_to_existing_text_records_only_suffix() {
        assert_eq!(
            resolve_typed_text("admin", Some("admin@corp.com"), ""),
            Some(("@corp.com".into(), false))
        );
    }

    #[test]
    fn replaced_text_records_final_value_and_clears() {
        // 光标在中间插字 / 被自动格式化：终态和录制时一致才重要
        assert_eq!(
            resolve_typed_text("13800138000", Some("138-0013-8000"), ""),
            Some(("138-0013-8000".into(), true))
        );
    }

    #[test]
    fn net_no_change_is_not_recorded() {
        // 打了又全删干净 —— AX 是权威，不该回落到按键缓冲
        assert_eq!(resolve_typed_text("abc", Some("abc"), "xyz"), None);
        assert_eq!(resolve_typed_text("", Some(""), "xyz"), None);
    }

    #[test]
    fn falls_back_to_keystrokes_without_ax_value() {
        assert_eq!(
            resolve_typed_text("", None, "hello"),
            Some(("hello".into(), true))
        );
        assert_eq!(
            resolve_typed_text("pre", None, "fix"),
            Some(("fix".into(), false))
        );
        assert_eq!(resolve_typed_text("", None, ""), None);
    }

    #[test]
    fn text_buffer_handles_backspace() {
        let mut b = TextBuffer::default();
        b.push("abc");
        b.backspace();
        assert_eq!(b.as_str(), "ab");
        // DEL 控制字符等价于退格
        b.push("\u{7f}");
        assert_eq!(b.as_str(), "a");
        b.push("\n");
        assert_eq!(b.as_str(), "a", "控制字符不应进入缓冲");
    }

    #[test]
    fn text_buffer_keeps_multibyte_chars_intact() {
        let mut b = TextBuffer::default();
        b.push("你好");
        b.backspace();
        assert_eq!(b.as_str(), "你", "退格必须按字符而不是按字节");
    }

    #[test]
    fn commit_and_shortcut_detection() {
        assert!(is_commit_key(36)); // Return
        assert!(is_commit_key(48)); // Tab
        assert!(!is_commit_key(0)); // A
        assert!(is_shortcut(0x0010_0000)); // Cmd
        assert!(is_shortcut(0x0004_0000)); // Ctrl
        assert!(!is_shortcut(0x0002_0000)); // Shift 不算快捷键
    }

    #[test]
    fn scroll_conversion_is_signed_and_never_zero_for_real_motion() {
        assert_eq!(scroll_pixels_to_lines(0.0), 0.0);
        assert_eq!(scroll_pixels_to_lines(3.0), 1.0);
        assert_eq!(scroll_pixels_to_lines(-3.0), -1.0);
        assert_eq!(scroll_pixels_to_lines(150.0), 3.0);
        assert_eq!(scroll_pixels_to_lines(-260.0), -5.0);
    }

    #[test]
    fn recorded_steps_chain_into_a_linear_flow() {
        let mut r = Recorder::new();
        r.push_click(0, target("「登录」"), MouseButton::Left, 1);
        r.push_typing(120, target("「用户名」"), "admin".into(), true);
        r.push_scroll(300, target("列表"), 3.0);

        let flow = r.into_flow("flow-1", "录制流程").unwrap();
        assert_eq!(flow.nodes.len(), 3);
        assert_eq!(flow.entry, "step1");
        assert_eq!(flow.edges.len(), 2, "线性链应当有 n-1 条边");
        assert_eq!(flow.edges[0].from, "step1");
        assert_eq!(flow.edges[0].to, "step2");
        assert!(flow.validate().is_ok());
        assert!(flow.nodes.iter().all(|n| n.position.is_some()));
    }

    #[test]
    fn empty_recording_yields_no_flow() {
        let r = Recorder::new();
        assert!(r.into_flow("x", "y").is_none());
    }

    #[test]
    fn notes_are_deduplicated() {
        let mut r = Recorder::new();
        r.note("回车未录制");
        r.note("回车未录制");
        r.note("权限不足");
        assert_eq!(r.notes().len(), 2);
    }

    #[test]
    fn consecutive_same_keys_merge_into_count() {
        let mut r = Recorder::new();
        r.push_key(0, "down".into());
        r.push_key(120, "down".into());
        r.push_key(300, "down".into());

        let steps = r.steps();
        assert_eq!(steps.len(), 1, "600ms 内连按同一个键应合并");
        match &steps[0].node {
            NodeKind::Key { combo, count } => {
                assert_eq!(combo, "down");
                assert_eq!(*count, 3);
            }
            other => panic!("期望 Key 节点，得到 {other:?}"),
        }
        assert_eq!(steps[0].label, "按键 down ×3");
    }

    #[test]
    fn key_merge_resets_on_different_key_or_gap() {
        let mut r = Recorder::new();
        r.push_key(0, "down".into());
        r.push_key(100, "up".into());
        r.push_key(200, "down".into());
        assert_eq!(r.steps().len(), 3, "不同键不合并");

        let mut r = Recorder::new();
        r.push_key(0, "down".into());
        r.push_key(2000, "down".into());
        assert_eq!(r.steps().len(), 2, "间隔超过合并窗口不合并");
    }

    #[test]
    fn key_after_typing_does_not_merge_into_typing() {
        let mut r = Recorder::new();
        r.push_typing(0, target("「用户名」"), "admin".into(), true);
        r.push_key(300, "return".into());
        assert_eq!(r.steps().len(), 2);
        assert!(matches!(r.steps()[1].node, NodeKind::Key { .. }));
    }

    #[test]
    fn labels_are_readable() {
        let mut r = Recorder::new();
        r.push_click(0, target("「登录」"), MouseButton::Left, 1);
        r.push_click(0, target("「文件」"), MouseButton::Left, 2);
        r.push_click(0, target("「列表」"), MouseButton::Right, 1);
        r.push_typing(0, target("「用户名」"), "a".repeat(40), true);

        let labels: Vec<_> = r.steps().iter().map(|s| s.label.clone()).collect();
        assert_eq!(labels[0], "点击 「登录」");
        assert_eq!(labels[1], "双击 「文件」");
        assert_eq!(labels[2], "右键点击 「列表」");
        assert!(labels[3].chars().count() < 30, "长文本要截断：{}", labels[3]);
    }

    #[test]
    fn element_description_prefers_title() {
        assert_eq!(
            describe_element("AXButton", Some("登录"), Some("desc"), None, None),
            "「登录」"
        );
        assert_eq!(
            describe_element("AXButton", None, None, Some("submit-btn"), None),
            "「submit-btn」"
        );
        assert_eq!(describe_element("AXButton", None, None, None, None), "按钮");
        assert_eq!(
            describe_element("AXTextField", None, None, None, Some("张三")),
            "输入框「张三」"
        );
    }
}
