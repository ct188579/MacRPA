//! 桌面能力真机冒烟（手动跑，不属于测试套件）：
//!
//! ```sh
//! cargo run -p macrpa-platform --example desktop_probe
//! ```
//!
//! 验证：剪贴板往返、音量读+原值写回、目录快照/对比。
//! 亮度、锁屏、深色模式会实际改变系统状态，默认不在探针里跑。

use macrpa_core::filediff::{diff_snapshots, snapshot_dir};
use macrpa_core::ports::SystemControl;
use macrpa_platform::MacSystemControl;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();

    // 1) 剪贴板往返
    let sys = MacSystemControl::new();
    let payload = format!("macrpa-probe-{stamp}");
    sys.clipboard_set(&payload).expect("写剪贴板失败");
    let got = sys.clipboard_get().expect("读剪贴板失败");
    assert_eq!(got, payload, "剪贴板内容不一致");
    sys.clipboard_clear().expect("清空剪贴板失败");
    assert_eq!(sys.clipboard_get().unwrap(), "", "清空后应读到空");
    println!("✓ 剪贴板 写→读→清空");

    // 2) 音量：读 → 原值写回 → 再读（不改用户音量）
    let v0 = sys.volume_get().expect("读音量失败");
    sys.volume_set(v0).expect("设音量失败");
    let v1 = sys.volume_get().expect("再读音量失败");
    assert!((v0 - v1).abs() < 1.0, "音量写回后不一致：{v0} → {v1}");
    println!("✓ 音量 读 {v0} → 写回 → 读 {v1}");

    // 3) 目录快照 / 对比
    let dir = std::env::temp_dir().join(format!("macrpa-probe-dir-{stamp}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "1").unwrap();
    let snap = snapshot_dir(&dir).unwrap();
    std::fs::write(dir.join("b.txt"), "2").unwrap();
    std::fs::write(dir.join("a.txt"), "11").unwrap();
    let new = snapshot_dir(&dir).unwrap();
    let diffs = diff_snapshots(&snap, &new);
    assert_eq!(diffs.len(), 2, "{diffs:?}");
    println!(
        "✓ 目录对比 {} 条差异（{}）",
        diffs.len(),
        diffs.iter().map(|d| d.kind.label()).collect::<Vec<_>>().join("/")
    );
    let _ = std::fs::remove_dir_all(&dir);

    println!("全部通过");
}
