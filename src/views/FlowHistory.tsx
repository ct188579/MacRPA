import { useCallback, useEffect, useState } from "react";
import { api, errText } from "../lib/api";
import type { Flow, SnapshotMeta } from "../lib/types";
import Icon from "../components/Icon";
import { askConfirm } from "../components/Confirm";
import { t } from "../lib/i18n";
import { Alert } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";

interface Props {
  flow: Flow;
  onClose: () => void;
  /** 恢复成功后把新内容交给上层（要重绘画布） */
  onRestored: (flow: Flow) => void;
}

/**
 * 版本历史抽屉。
 *
 * 为什么是抽屉而不是独立页面：用户点开历史时，脑子里还挂着"我刚才改了什么"，
 * 让他离开画布去另一个页面看列表，回来就得重新找回上下文。
 * 抽屉盖在画布上，关掉就回到刚才的位置。
 */
export default function FlowHistory({ flow, onClose, onRestored }: Props) {
  const [items, setItems] = useState<SnapshotMeta[]>([]);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [restoring, setRestoring] = useState<string | null>(null);
  // 恢复完不关抽屉：用户可能还想再试另一份，但要立刻看到"成了"
  const [done, setDone] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setItems(await api.listSnapshots(flow.id));
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  }, [flow.id]);

  useEffect(() => {
    load();
  }, [load]);

  const snapshotNow = async () => {
    setBusy(true);
    try {
      await api.createSnapshot(flow.id, "手动存档");
      await load();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const restore = async (s: SnapshotMeta) => {
    // 确认框里带上摘要和时间：用户不该在"恢复哪一份"这件事上靠猜。
    // 用应用内确认框：WKWebView 里的 window.confirm 永远返回 false（没实现面板）
    const ok = await askConfirm(
      t("恢复到 {at} 这一份？\n\n变化：{summary}\n节点：{n} 个\n\n当前内容会先自动存一份，恢复错了还能再退回来。", {
        at: s.at,
        summary: s.summary,
        n: s.node_count,
      }),
      { ok: "恢复", danger: false }
    );
    if (!ok) return;

    setRestoring(s.id);
    setErr(null);
    setDone(null);
    try {
      const restored = await api.restoreSnapshot(flow.id, s.id);
      onRestored(restored);
      setDone(`已恢复到 ${s.at}。当前状态已另存一份，可再退回来。`);
      await load();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setRestoring(null);
    }
  };

  return (
    /* 抽屉外壳保留旧结构：它不是"侧边抽屉"而是盖在画布右上角的一张浮层，
       换成 shadcn Sheet 会变成整高侧栏，位置和占位都会变。 */
    <div className="hist-drawer" role="dialog" aria-label={t("版本历史")}>
      <div className="hist-head">
        <Icon name="clock" size={14} />
        <span className="text-[13px] font-semibold tracking-[-0.1px]">{t("版本历史")}</span>
        <span className="faint tiny">{t("{n} 份", { n: items.length })}</span>
        <div className="spacer" />
        <Button size="sm" variant="outline" onClick={snapshotNow} disabled={busy}>
          {busy ? t("存档中") : t("存一份")}
        </Button>
        <Button
          size="icon-sm"
          variant="ghost"
          onClick={onClose}
          title={t("关闭")}
          aria-label={t("关闭")}
        >
          <Icon name="x" size={12} />
        </Button>
      </div>

      {err && (
        <Alert variant="destructive" className="mx-3 mt-2">
          <Icon name="alert" size={13} />
          <div className="font-mono text-[12px]">{err}</div>
        </Alert>
      )}

      {done && (
        <Alert variant="success" className="mx-3 mt-2">
          <Icon name="check" size={13} />
          <div className="text-[13px]">{done}</div>
        </Alert>
      )}

      <div className="hist-body">
        {items.length === 0 ? (
          <div className="hist-empty">
            {t("还没有历史记录。")}
            <br />
            <span className="faint tiny">{t("每次保存会自动存一份，最多保留 50 份。")}</span>
          </div>
        ) : (
          items.map((s) => (
            <div key={s.id} className="hist-item">
              <div className="hist-when">
                <span className="hist-rel" title={s.at}>
                  {relTime(s.at)}
                </span>
                <span className="hist-abs mono faint">{s.at.slice(11)}</span>
              </div>
              <div className="hist-what">
                <div className="hist-summary">{s.summary}</div>
                <div className="faint tiny">
                  {t("{n} 节点", { n: s.node_count })} · {t("{n} 连线", { n: s.edge_count })} · {kb(s.bytes)}
                  {s.reason && (
                    <Badge variant="secondary" className="hist-reason ml-1.5 align-middle">
                      {s.reason}
                    </Badge>
                  )}
                </div>
              </div>
              <Button
                size="sm"
                variant="ghost"
                className="hist-restore"
                onClick={() => restore(s)}
                disabled={restoring !== null}
              >
                {restoring === s.id ? t("恢复中") : t("恢复")}
              </Button>
            </div>
          ))
        )}
      </div>

      <div className="hist-foot">
        {t("快照是完整副本，不是差异补丁 —— 恢复即整份覆盖，不会有合并冲突。")}
      </div>
    </div>
  );
}

/**
 * 相对时间优先：用户要回答的是"这是不是我刚刚弄坏之前那份"，
 * "3 分钟前"直接回答，"2026-10-22 14:27:16"需要他先算一遍。
 * 精确时间留在旁边，需要核对时不用去别处找。
 */
function relTime(at: string): string {
  const d = new Date(at.replace(" ", "T"));
  if (Number.isNaN(d.getTime())) return at;
  const sec = Math.round((Date.now() - d.getTime()) / 1000);
  if (sec < 45) return t("刚刚");
  if (sec < 3600) return t("{n} 分钟前", { n: Math.round(sec / 60) });
  if (sec < 86400) return t("{n} 小时前", { n: Math.round(sec / 3600) });
  if (sec < 86400 * 30) return t("{n} 天前", { n: Math.round(sec / 86400) });
  return at.slice(0, 10);
}

function kb(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  return `${(bytes / 1024).toFixed(1)} KB`;
}
