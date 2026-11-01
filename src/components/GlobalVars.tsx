/**
 * 全局环境变量管理。
 *
 * 解决的问题：同一条 API Key、同一个下载目录、同一个「当前月份」，
 * 经常被十几条流程引用。以前只能在每条流程里各放一个「设置变量」，
 * 改一次要挨个流程改。
 *
 * 语义要说清楚（界面里也写了）：这些是**初始值**，流程里的
 * 「设置变量」可以覆盖同名变量；它们存在本机，不写进流程文件，
 * 所以分享 / 导出流程不会把 token 带出去。
 */

import { useCallback, useEffect, useRef, useState } from "react";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Alert } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { t } from "../lib/i18n";
import Icon from "./Icon";
import { api, errText } from "../lib/api";

interface Row {
  /** 仅用于 React key 与聚焦，不参与保存 */
  uid: number;
  name: string;
  value: string;
}

let nextUid = 1;
const row = (name = "", value = ""): Row => ({ uid: nextUid++, name, value });

export default function GlobalVarsDialog({ onClose }: { onClose: () => void }) {
  const [rows, setRows] = useState<Row[]>([]);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  /** 有未保存修改时，第一次 Esc 只提醒，第二次才关 */
  const [escArmed, setEscArmed] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let alive = true;
    api
      .globalVars()
      .then((g) => {
        if (!alive) return;
        const list = Object.entries(g.vars ?? {})
          .sort(([a], [b]) => a.localeCompare(b))
          .map(([k, v]) => row(k, v));
        setRows(list);
      })
      .catch((e) => alive && setErr(errText(e)))
      .finally(() => alive && setLoading(false));
    return () => {
      alive = false;
    };
  }, []);

  const save = useCallback(async () => {
    if (saving) return;
    setSaving(true);
    setErr(null);
    try {
      const input: Record<string, string> = {};
      for (const r of rows) {
        const name = r.name.trim();
        if (!name) continue; // 空行忽略：新增一行还没填名字是常态
        input[name] = r.value;
      }
      const saved = await api.saveGlobalVars(input);
      setRows(
        Object.entries(saved.vars ?? {})
          .sort(([a], [b]) => a.localeCompare(b))
          .map(([k, v]) => row(k, v))
      );
      setDirty(false);
      setEscArmed(false);
      setNotice("已保存，所有流程下次运行都会带上这些变量");
      window.setTimeout(() => setNotice(null), 4000);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setSaving(false);
    }
  }, [rows, saving]);

  // Esc 关闭 / ⌘S 保存。⌘S 在这里也接住：用户刚在流程里按过，
  // 打开这个弹窗后手还会自动按一次。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        void save();
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        if (dirty && !escArmed) {
          setEscArmed(true);
          setNotice("有未保存的修改，再按一次 Esc 放弃");
          return;
        }
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dirty, escArmed, save, onClose]);

  const patch = (uid: number, p: Partial<Row>) => {
    setRows((rs) => rs.map((r) => (r.uid === uid ? { ...r, ...p } : r)));
    setDirty(true);
    setEscArmed(false);
  };

  const addRow = () => {
    const r = row();
    setRows((rs) => [...rs, r]);
    setDirty(true);
    // 等 React 渲染出输入框再聚焦
    window.setTimeout(() => {
      listRef.current
        ?.querySelector<HTMLInputElement>(`input[data-uid="${r.uid}"]`)
        ?.focus();
    }, 0);
  };

  const removeRow = (uid: number) => {
    setRows((rs) => rs.filter((r) => r.uid !== uid));
    setDirty(true);
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        aria-label={t("全局环境变量")}
        overlayClassName="bg-[var(--overlay)] backdrop-blur-[5px] backdrop-saturate-[0.9]"
        /* Esc 由下面那个 window 监听处理：没保存时第一次 Esc 只是提醒，
           第二次才真关。交给 Radix 默认行为的话，第一次就把窗关了。 */
        onEscapeKeyDown={(e) => e.preventDefault()}
        className={[
          "w-[620px] max-w-[calc(100vw-40px)] sm:max-w-[620px]",
          "max-h-[min(620px,80vh)] gap-0 overflow-hidden rounded-[16px]",
          "border border-[var(--line-2)] bg-[var(--panel)] p-0",
          "shadow-[var(--shadow-3)]",
        ].join(" ")}
      >
        <div className="lib-head">
          <Icon name="variable" size={15} />
          <span className="card-title">{t("全局环境变量")}</span>
          <span className="faint tiny">{t("{n} 个", { n: rows.filter((r) => r.name.trim()).length })}</span>
          {dirty && (
            <Badge variant="outline" className="ml-0.5 border-[var(--warn)]/30 bg-[var(--warn-soft)] text-[var(--warn)]">
              <span className="dot" />
              {t("未保存")}
            </Badge>
          )}
          <div className="spacer" />
          <Button size="icon-sm" variant="ghost" onClick={onClose} aria-label={t("关闭")}>
            <Icon name="x" size={13} strokeWidth={2} />
          </Button>
        </div>

        <div className="gv-note">
          {t("所有流程启动时都会带上这些变量，流程里写")} <span className="mono">$名字</span>{" "}
          {t("就能取到。流程内的「设置变量」可以覆盖同名变量。值只存在本机，")}
          <b>{t("不会写进流程文件")}</b>。
        </div>

        {err && (
          <Alert variant="destructive" className="mx-3.5 mb-2">
            <Icon name="alert" size={14} />
            <div className="text-[12px]">{err}</div>
          </Alert>
        )}
        {notice && (
          <Alert variant="success" className="mx-3.5 mb-2">
            <Icon name="check" size={14} strokeWidth={2.2} />
            <div className="text-[12px]">{notice}</div>
          </Alert>
        )}

        <div className="gv-list" ref={listRef}>
          {loading ? (
            <div className="empty" style={{ padding: "30px 16px" }}>
              {t("读取中…")}
            </div>
          ) : rows.length === 0 ? (
            <div className="empty" style={{ padding: "30px 16px" }}>
              {t("还没有全局变量。点下面「添加一行」，比如")} <span className="mono">API_KEY</span> ={" "}
              <span className="mono">sk-…</span>
            </div>
          ) : (
            rows.map((r) => (
              <div className="gv-row" key={r.uid}>
                <Input
                  className="gv-name mono"
                  data-uid={r.uid}
                  value={r.name}
                  placeholder={t("变量名")}
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(e) => patch(r.uid, { name: e.target.value })}
                />
                <span className="gv-eq">=</span>
                <Input
                  className="gv-value mono"
                  value={r.value}
                  placeholder={t("值（支持多行请用 \n）")}
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(e) => patch(r.uid, { value: e.target.value })}
                />
                <Button
                  size="icon-sm"
                  variant="ghost"
                  className="text-[var(--danger)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                  title={t("删除这一行（保存后生效）")}
                  aria-label={t("删除变量 {name}", { name: r.name || t("（未命名）") })}
                  onClick={() => removeRow(r.uid)}
                >
                  <Icon name="trash" size={12} />
                </Button>
              </div>
            ))
          )}
        </div>

        <div className="gv-foot">
          <Button size="sm" variant="outline" onClick={addRow}>
            <Icon name="plus" size={12} strokeWidth={2.4} />
            {t("添加一行")}
          </Button>
          <span className="faint tiny">{t("变量名：字母 / 数字 / 下划线，中文也可以")}</span>
          <div className="spacer" />
          <Button size="sm" onClick={save} disabled={saving || !dirty}>
            {saving ? t("保存中…") : t("保存")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
