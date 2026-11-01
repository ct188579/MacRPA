//! 运行报告导出：JUnit XML（给 CI）+ 自包含 HTML（给人看）。
//!
//! 为什么放在 core：报告是 `RunReport` 的纯投影，不需要任何平台能力；
//! 放这里，命令行、界面、定时任务三条路径共用同一份格式，
//! 就不会出现"命令行导出的和界面看到的不一样"。

use crate::engine::{RunReport, RunStatus, StepStatus};

/// JUnit XML：每个节点一个 `testcase`，失败/跳过各写一条子元素。
///
/// 用 JUnit 而不是自造格式，是为了让 Jenkins / GitLab CI / GitHub Actions
/// 直接消费——自动化测试的闭环最后一环就是把结果喂给 CI。
pub fn to_junit(report: &RunReport) -> String {
    let failures = report
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Failed)
        .count();
    let skipped = report
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Skipped)
        .count();
    let tests = report.steps.len();
    let secs = report.duration_ms as f64 / 1000.0;

    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(&format!(
        "<testsuite name=\"{}\" tests=\"{tests}\" failures=\"{failures}\" skipped=\"{skipped}\" time=\"{secs:.3}\" timestamp=\"{}\">\n",
        esc(&report.flow_name),
        esc(report.steps.first().map(|s| s.at.as_str()).unwrap_or(""))
    ));
    if let Some(err) = report.error.as_deref() {
        out.push_str(&format!(
            "  <properties><property name=\"error\" value=\"{}\"/></properties>\n",
            esc(err)
        ));
    }
    for s in &report.steps {
        out.push_str(&format!(
            "  <testcase classname=\"{}\" name=\"{}\" time=\"{:.3}\">\n",
            esc(&s.node_type),
            esc(&format!("{} · {}", s.label, s.node_id)),
            s.duration_ms as f64 / 1000.0
        ));
        match s.status {
            StepStatus::Failed => out.push_str(&format!(
                "    <failure message=\"{}\">{}</failure>\n",
                esc(&s.message),
                esc(&s.message)
            )),
            StepStatus::Skipped => {
                out.push_str(&format!("    <skipped message=\"{}\"/>\n", esc(&s.message)))
            }
            StepStatus::Paused => out.push_str(&format!(
                "    <system-out>{}</system-out>\n",
                esc(&format!("[暂停] {}", s.message))
            )),
            StepStatus::Ok => {
                out.push_str(&format!(
                    "    <system-out>{}</system-out>\n",
                    esc(&s.message)
                ))
            }
        }
        out.push_str("  </testcase>\n");
    }
    out.push_str("</testsuite>\n");
    out
}

/// 自包含 HTML：可直接发给别人，不依赖任何外部资源。
pub fn to_html(report: &RunReport) -> String {
    let failed = report
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Failed)
        .count();
    let ok = report
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Ok)
        .count();
    let (label, color) = match report.status {
        RunStatus::Completed => ("成功", "#1a7f37"),
        RunStatus::Failed => ("失败", "#c0392b"),
        RunStatus::Cancelled => ("已中止", "#8a6d3b"),
        RunStatus::Paused => ("已暂停", "#3b6ea5"),
    };

    let mut rows = String::new();
    for (i, s) in report.steps.iter().enumerate() {
        let (st, c) = match s.status {
            StepStatus::Ok => ("通过", "#1a7f37"),
            StepStatus::Failed => ("失败", "#c0392b"),
            StepStatus::Skipped => ("跳过", "#8a8a8a"),
            StepStatus::Paused => ("暂停", "#3b6ea5"),
        };
        rows.push_str(&format!(
            "<tr><td class=\"n\">{}</td><td><code>{}</code></td><td>{}</td>\
             <td><span class=\"tag\" style=\"color:{c};border-color:{c}\">{st}</span></td>\
             <td class=\"msg\">{}</td><td class=\"n\">{:.0} ms</td></tr>\n",
            i + 1,
            esc(&s.node_type),
            esc(&s.label),
            esc(&s.message),
            s.duration_ms as f64
        ));
    }
    if rows.is_empty() {
        rows.push_str("<tr><td colspan=\"6\" class=\"empty\">没有步骤</td></tr>\n");
    }

    let err_block = match report.error.as_deref() {
        Some(e) => format!("<div class=\"err\"><b>失败原因</b><pre>{}</pre></div>", esc(e)),
        None => String::new(),
    };

    format!(
        r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{name} · 运行报告</title>
<style>
  :root {{ color-scheme: light; }}
  * {{ box-sizing: border-box; }}
  body {{ margin: 0; padding: 32px; font: 14px/1.6 -apple-system,"PingFang SC","Helvetica Neue",sans-serif;
         background: #f6f7f9; color: #1f2328; }}
  .wrap {{ max-width: 1080px; margin: 0 auto; }}
  h1 {{ font-size: 20px; margin: 0 0 4px; }}
  .sub {{ color: #6b7280; font-size: 12px; margin-bottom: 20px; }}
  .cards {{ display: flex; gap: 12px; margin-bottom: 20px; flex-wrap: wrap; }}
  .card {{ background: #fff; border: 1px solid #e5e7eb; border-radius: 10px; padding: 12px 18px; min-width: 120px; }}
  .card .k {{ font-size: 11px; color: #6b7280; }}
  .card .v {{ font-size: 20px; font-weight: 600; margin-top: 2px; }}
  table {{ width: 100%; border-collapse: collapse; background: #fff; border: 1px solid #e5e7eb;
           border-radius: 10px; overflow: hidden; }}
  th {{ text-align: left; font-size: 11px; color: #6b7280; font-weight: 600;
        background: #f9fafb; padding: 8px 12px; border-bottom: 1px solid #e5e7eb; }}
  td {{ padding: 8px 12px; border-bottom: 1px solid #f1f2f4; vertical-align: top; }}
  tr:last-child td {{ border-bottom: none; }}
  td.n {{ color: #9ca3af; font-variant-numeric: tabular-nums; white-space: nowrap; }}
  code {{ font: 12px ui-monospace,SFMono-Regular,Menlo,monospace; color: #6b7280; }}
  .msg {{ font-size: 13px; word-break: break-word; }}
  .tag {{ font-size: 11px; padding: 1px 7px; border: 1px solid; border-radius: 999px; white-space: nowrap; }}
  .err {{ background: #fff; border: 1px solid #fecaca; border-left: 3px solid #c0392b;
          border-radius: 8px; padding: 12px 16px; margin-bottom: 16px; }}
  .err pre {{ margin: 6px 0 0; white-space: pre-wrap; font: 12px ui-monospace,Menlo,monospace; color: #b91c1c; }}
  .empty {{ color: #9ca3af; text-align: center; padding: 24px; }}
  .foot {{ margin-top: 18px; color: #9ca3af; font-size: 11px; }}
</style></head><body><div class="wrap">
<h1>{name}</h1>
<div class="sub">{flow_id} · {dur} ms · 生成于 {at}</div>
<div class="cards">
  <div class="card"><div class="k">状态</div><div class="v" style="color:{color}">{label}</div></div>
  <div class="card"><div class="k">步骤</div><div class="v">{tests}</div></div>
  <div class="card"><div class="k">通过</div><div class="v" style="color:#1a7f37">{ok}</div></div>
  <div class="card"><div class="k">失败</div><div class="v" style="color:#c0392b">{failed}</div></div>
</div>
{err}
<table><thead><tr><th>#</th><th>类型</th><th>节点</th><th>结果</th><th>说明</th><th>耗时</th></tr></thead>
<tbody>
{rows}</tbody></table>
<div class="foot">MacRPA 运行报告 · 每个节点的实际结果与耗时</div>
</div></body></html>
"#,
        name = esc(&report.flow_name),
        flow_id = esc(&report.flow_id),
        dur = report.duration_ms,
        at = esc(report.steps.last().map(|s| s.at.as_str()).unwrap_or("")),
        color = color,
        label = label,
        tests = report.steps.len(),
        ok = ok,
        failed = failed,
        err = err_block,
        rows = rows,
    )
}

/// 写文件（自动建目录）。
pub fn write(report: &RunReport, path: &str, format: &str) -> crate::error::CoreResult<()> {
    let text = match format.trim().to_ascii_lowercase().as_str() {
        "junit" | "xml" => to_junit(report),
        "html" | "htm" => to_html(report),
        other => {
            return Err(crate::error::CoreError::Other(format!(
                "不认识的报告格式「{other}」：只支持 html / junit"
            )))
        }
    };
    if let Some(dir) = std::path::Path::new(path).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, text)
        .map_err(|e| crate::error::CoreError::Other(format!("写报告失败：{e}")))?;
    Ok(())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::LogEntry;

    fn sample() -> RunReport {
        RunReport {
            flow_id: "f1".into(),
            flow_name: "登录 <测试> & 检查".into(),
            status: RunStatus::Failed,
            steps: vec![
                LogEntry {
                    at: "2026-10-26 10:00:00".into(),
                    node_id: "n1".into(),
                    label: "打开".into(),
                    node_type: "browser_open".into(),
                    status: StepStatus::Ok,
                    message: "已打开".into(),
                    duration_ms: 120,
                    tier: None,
                },
                LogEntry {
                    at: "2026-10-26 10:00:01".into(),
                    node_id: "n2".into(),
                    label: "断言".into(),
                    node_type: "browser_assert".into(),
                    status: StepStatus::Failed,
                    message: "断言失败：期望 <登录> 实际「访客」".into(),
                    duration_ms: 30,
                    tier: None,
                },
            ],
            duration_ms: 150,
            error: Some("断言失败".into()),
            variables: Default::default(),
        }
    }

    #[test]
    fn junit_counts_failures_and_escapes_xml() {
        let xml = to_junit(&sample());
        assert!(xml.starts_with("<?xml"));
        assert!(xml.contains("tests=\"2\""));
        assert!(xml.contains("failures=\"1\""));
        // 名称里的尖括号与 & 必须转义，否则 CI 解析器直接报错
        assert!(xml.contains("登录 &lt;测试&gt; &amp; 检查"));
        assert!(xml.contains("<failure"));
        assert!(!xml.contains("<登录>"));
    }

    #[test]
    fn html_is_self_contained_and_escapes_messages() {
        let html = to_html(&sample());
        assert!(html.starts_with("<!doctype html>"));
        assert!(!html.contains("<script src"), "必须是自包含的");
        assert!(html.contains("失败"));
        assert!(html.contains("&lt;登录&gt;"));
        assert!(!html.contains("期望 <登录>"));
    }

    #[test]
    fn unknown_format_is_rejected_with_hint() {
        let err = write(&sample(), "/tmp/x.txt", "pdf").unwrap_err().to_string();
        assert!(err.contains("html"), "{err}");
    }
}
