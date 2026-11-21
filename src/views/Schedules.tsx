import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../lib/api";
import { CRON_PRESETS } from "../lib/types";
import type {
  EmailTriggerStatus,
  EmailAccountView,
  FlowSummary,
  HotkeyBindingInfo,
  HotkeyParse,
  HotkeyServiceInfo,
  LoginItemStatus,
  ScheduleInfo,
  TriggerKind,
  WebhookTriggerStatus,
} from "../lib/types";
import Icon from "../components/Icon";
import Sheet from "../components/Sheet";
import { t, useI18n } from "../lib/i18n";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";

/** 卡片外壳：无内边距、无投影，只有描边分层（工作台密度）。 */
const CARD_CLS = "gap-0 rounded-xl border-[var(--line)] py-0 shadow-none";
/** 卡片标题栏：一行标题 + 右侧动作，44px 高。 */
const HEAD_CLS =
  "flex flex-row items-center gap-2.5 border-b border-[var(--line)] px-4 py-3 min-h-[44px]";
/** 卡片标题：13px，与 .card-title 一致。 */
const TITLE_CLS = "text-[13px] font-semibold tracking-[-0.1px]";
/** 表头：小字 + 大写 + 加宽字距，一眼认出"这是标签不是数据"。 */
const TH_CLS = "bg-[var(--panel-2)] uppercase tracking-[0.06em]";

interface Props {
  onOpenFlow: (id: string) => void;
  /** 关掉这一层面板 */
  onClose: () => void;
}

const KIND_LABELS: Record<TriggerKind, string> = {
  manual: "手动",
  schedule: "定时",
  file_watch: "文件变化",
  hotkey: "热键",
  webhook: "Webhook",
  email: "邮件",
  login: "登录时",
};

/** Radix Select 不接受空字符串作为选项值，用哨兵代表「未选择邮箱」。
    读出来时立刻换回空串，落盘的值语义和原来完全一致。 */
const NONE_VALUE = "__none__";

/** 触发器类型的中文名 → 当前语言（KIND_LABELS 的值就是字典键） */

const keyOf = (r: ScheduleInfo) => `${r.flow_id}#${r.index}`;

/** 后端给了中英两套计划文案，这里按界面语言挑一份 */
function planText(r: ScheduleInfo, lang: string): string {
  return lang === "en" && r.summary_en ? r.summary_en : r.summary;
}

function reasonText(r: ScheduleInfo, lang: string): string | null {
  return lang === "en" && r.reason_en ? r.reason_en : r.reason;
}

function kindLabel(kind: string): string {
  return t(KIND_LABELS[kind as TriggerKind] ?? kind);
}

export default function Schedules({ onOpenFlow , onClose, inline }: Props & { inline?: boolean }) {
  const { lang } = useI18n();
  const [rows, setRows] = useState<ScheduleInfo[]>([]);
  const [flows, setFlows] = useState<FlowSummary[]>([]);
  const [err, setErr] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [sel, setSel] = useState<string | null>(null);
  const [accounts, setAccounts] = useState<EmailAccountView[]>([]);

  const [plist, setPlist] = useState<string | null>(null);
  const [plistErr, setPlistErr] = useState<string | null>(null);

  const [adding, setAdding] = useState(false);
  const [draftFlow, setDraftFlow] = useState("");
  const [cron, setCron] = useState("0 9 * * *");
  const [hint, setHint] = useState<{ ok: boolean; text: string } | null>(null);

  // ---- 热键服务 ----
  const [hk, setHk] = useState<HotkeyServiceInfo | null>(null);
  const [hkBusy, setHkBusy] = useState(false);
  const [hkFlow, setHkFlow] = useState("");
  const [hkCombo, setHkCombo] = useState("cmd+shift+r");
  const [hkHint, setHkHint] = useState<HotkeyParse | null>(null);

  // ---- 登录项 ----
  const [login, setLogin] = useState<LoginItemStatus | null>(null);
  const [loginBusy, setLoginBusy] = useState(false);

  // ---- 邮件触发守护 ----
  const [et, setEt] = useState<EmailTriggerStatus | null>(null);
  const [etFlow, setEtFlow] = useState("");
  const [etAccount, setEtAccount] = useState("");
  const [etQuery, setEtQuery] = useState("");

  // ---- Webhook 触发服务 ----
  const [wh, setWh] = useState<WebhookTriggerStatus | null>(null);
  const [whBusy, setWhBusy] = useState(false);
  const [whFlow, setWhFlow] = useState("");

  const load = useCallback(async () => {
    try {
      const [s, f, h] = await Promise.all([
        api.listSchedules(),
        api.listFlows(),
        api.hotkeyStatus(),
      ]);
      setRows(s);
      setFlows(f);
      setHk(h);
      // 登录项读失败不该拦住整个页面：拿不到就是"未知"，开关照样能点
      api.loginItemStatus().then(setLogin).catch(() => setLogin(null));
      setErr(null);
      setDraftFlow((prev) => prev || f[0]?.id || "");
      setHkFlow((prev) => prev || f[0]?.id || "");
      setSel((prev) => {
        if (prev && s.some((r) => keyOf(r) === prev)) return prev;
        // 默认选中第一个能装的，右边详情面板不至于空着
        const first = s.find((r) => r.schedulable) ?? s[0];
        return first ? keyOf(first) : null;
      });
    } catch (e) {
      setErr(errText(e));
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  // 监听中轮询：热键是被动触发的，界面不刷新就永远看不到"刚才跑了一次"
  useEffect(() => {
    if (!hk?.running) return;
    const timer = window.setInterval(async () => {
      try {
        setHk(await api.hotkeyStatus());
        api.webhookTriggerStatus().then(setWh).catch(() => setWh(null));
        api.emailTriggerStatus().then(setEt).catch(() => setEt(null));
        api.emailAccounts().then((v) => setAccounts(v.accounts)).catch(() => setAccounts([]));
      } catch {
        /* 轮询失败不打扰用户，下一次会自己好 */
      }
    }, 2000);
    return () => window.clearInterval(timer);
  }, [hk?.running]);

  // 组合键实时校验（防抖，避免每敲一个字符都过一次后端）
  useEffect(() => {
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const r = await api.describeHotkey(hkCombo);
        if (!cancelled) setHkHint(r);
      } catch (e) {
        if (!cancelled)
          setHkHint({ ok: false, combo: hkCombo, display: "", error: errText(e) });
      }
    }, 220);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [hkCombo]);

  // 选中行变化时拉取 plist 预览
  useEffect(() => {
    const row = rows.find((r) => keyOf(r) === sel);
    if (!row || !row.schedulable) {
      setPlist(null);
      setPlistErr(null);
      return;
    }
    let cancelled = false;
    setPlistErr(null);
    api
      .previewSchedule(row.flow_id, row.index)
      .then((text) => {
        if (!cancelled) setPlist(text);
      })
      .catch((e) => {
        if (!cancelled) {
          setPlist(null);
          setPlistErr(errText(e));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [sel, rows]);

  // cron 输入实时翻译成人话（防抖，避免每敲一个字符都过一次后端）
  useEffect(() => {
    if (!adding) return;
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const text = await api.describeCron(cron);
        if (!cancelled) setHint({ ok: true, text });
      } catch (e) {
        if (!cancelled) setHint({ ok: false, text: errText(e) });
      }
    }, 220);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [cron, adding]);

  const flash = (msg: string) => {
    setToast(msg);
    window.setTimeout(() => setToast((cur) => (cur === msg ? null : cur)), 3200);
  };

  const selRow = useMemo(() => rows.find((r) => keyOf(r) === sel) ?? null, [rows, sel]);

  /** `flow_id#index` → 热键注册状态，表格里按行对齐 */
  const hkByKey = useMemo(() => {
    const m = new Map<string, HotkeyServiceInfo["bindings"][number]>();
    for (const b of hk?.bindings ?? []) m.set(b.id, b);
    return m;
  }, [hk]);

  const stats = useMemo(
    () => ({
      total: rows.length,
      schedulable: rows.filter((r) => r.schedulable).length,
      installed: rows.filter((r) => r.installed).length,
    }),
    [rows]
  );

  const install = async (row: ScheduleInfo) => {
    const k = keyOf(row);
    setBusy(`install:${k}`);
    try {
      await api.installSchedule(row.flow_id, row.index);
      await load();
      setErr(null);
      flash(t("已安装 launchd 任务：{label}", { label: row.label }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const uninstall = async (row: ScheduleInfo) => {
    const k = keyOf(row);
    setBusy(`uninstall:${k}`);
    try {
      await api.uninstallSchedule(row.flow_id, row.index);
      await load();
      setErr(null);
      flash(t("已卸载，plist 已从 LaunchAgents 删除"));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const runNow = async (row: ScheduleInfo) => {
    const k = keyOf(row);
    setBusy(`run:${k}`);
    try {
      const summary = await api.runScheduleNow(row.flow_id);
      setErr(null);
      flash(`${row.flow_name}：${summary}`);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const addTrigger = async () => {
    if (!draftFlow) return;
    setBusy("add");
    try {
      const flow = await api.getFlow(draftFlow);
      await api.saveFlow({
        ...flow,
        triggers: [...(flow.triggers ?? []), { type: "schedule", cron: cron.trim() }],
      });
      setAdding(false);
      await load();
      setErr(null);
      flash(t("已为「{name}」新增定时触发器", { name: flow.name }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  // ---- 热键服务 ----

  const toggleHotkeys = async () => {
    setHkBusy(true);
    try {
      const next = await api.setHotkeysEnabled(!(hk?.running ?? false));
      setHk(next);
      setErr(null);
      flash(
        next.running
          ? t("热键服务已启动，{n} 个组合键生效", { n: next.active })
          : t("热键服务已停止，不再监听按键")
      );
    } catch (e) {
      setErr(errText(e));
      // 启动失败时也要把最新状态（含 last_error）拉回来，界面才说得出原因
      try {
        setHk(await api.hotkeyStatus());
      } catch {
        /* ignore */
      }
    } finally {
      setHkBusy(false);
    }
  };

  /**
   * 登录项开关。
   *
   * 和热键开关刻意分开：热键是"现在开始监听"，登录项是"下次登录还会打开应用"。
   * 合成一个会让人以为"开了热键就永久生效"，而重启后其实什么都没了。
   */
  const toggleLoginItem = async () => {
    setLoginBusy(true);
    try {
      const next = await api.setLoginItem(!(login?.enabled ?? false));
      setLogin(next);
      setErr(next.error);
      flash(
        next.enabled
          ? t("已加入登录项：下次登录会自动打开 MacRPA")
          : t("已移出登录项：下次登录不会自动打开")
      );
    } catch (e) {
      setErr(errText(e));
      try {
        setLogin(await api.loginItemStatus());
      } catch {
        /* ignore */
      }
    } finally {
      setLoginBusy(false);
    }
  };

  const addHotkey = async () => {
    if (!hkFlow || !hkHint?.ok) return;
    setHkBusy(true);
    try {
      const flow = await api.getFlow(hkFlow);
      const combo = hkHint.combo;
      if ((flow.triggers ?? []).some((tr) => tr.type === "hotkey" && tr.combo === combo)) {
        setErr(t("「{name}」已经有 {key} 这个热键了", { name: flow.name, key: hkHint.display }));
        return;
      }
      await api.saveFlow({
        ...flow,
        triggers: [...(flow.triggers ?? []), { type: "hotkey", combo }],
      });
      // 注册表是从流程文件读出来的，改完要让服务重建一次才生效
      if (hk?.running) await api.reloadHotkeys();
      await load();
      setErr(null);
      flash(t("已为「{name}」添加热键 {key}", { name: flow.name, key: hkHint.display }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setHkBusy(false);
    }
  };

  /** 删除一条热键绑定：从流程 triggers 里摘掉对应项，再让服务重建注册表。 */
  const removeHotkeyBinding = async (b: HotkeyBindingInfo) => {
    setHkBusy(true);
    try {
      const flow = await api.getFlow(b.flow_id);
      const triggers = flow.triggers ?? [];
      // index 是注册时的快照，流程可能已被编辑过：先按 index+combo 校验，
      // 对不上再按 combo 找（addHotkey 挡了同流程重复组合键，最多一条）
      let idx = triggers.findIndex(
        (tr, i) => i === b.index && tr.type === "hotkey" && tr.combo === b.combo
      );
      if (idx < 0)
        idx = triggers.findIndex((tr) => tr.type === "hotkey" && tr.combo === b.combo);
      if (idx < 0) {
        setErr(t("流程已修改，找不到 {key} 这个热键触发器，请刷新后再试", { key: b.display }));
        return;
      }
      await api.saveFlow({ ...flow, triggers: triggers.filter((_, i) => i !== idx) });
      // 注册表是从流程文件读出来的，删完重建一次，组合键才真正从监听里摘掉
      if (hk?.running) await api.reloadHotkeys();
      await load();
      setErr(null);
      flash(t("已删除「{name}」的热键 {key}", { name: b.flow_name, key: b.display }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setHkBusy(false);
    }
  };

  // ---- 邮件触发守护 ----

  const addEmailTrigger = async () => {
    if (!etFlow || !etAccount) return;
    setWhBusy(true);
    try {
      const flow = await api.getFlow(etFlow);
      await api.saveFlow({
        ...flow,
        triggers: [
          ...(flow.triggers ?? []),
          { type: "email", account: etAccount, query: etQuery.trim() },
        ],
      });
      await api.emailTriggerRestart();
      await load();
      setErr(null);
      flash(t("已为「{name}」添加邮件触发（每 2 分钟查一次未读）", { name: flow.name }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setWhBusy(false);
    }
  };

  // ---- Webhook 触发服务 ----

  const addWebhook = async () => {
    if (!whFlow) return;
    setWhBusy(true);
    try {
      const flow = await api.getFlow(whFlow);
      await api.saveFlow({
        ...flow,
        triggers: [
          ...(flow.triggers ?? []),
          { type: "webhook", token: crypto.randomUUID() },
        ],
      });
      await api.webhookTriggerRestart();
      await load();
      setErr(null);
      flash(t("已为「{name}」添加 Webhook 触发", { name: flow.name }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setWhBusy(false);
    }
  };

  const toggleWebhookLan = async () => {
    setWhBusy(true);
    try {
      setWh(await api.webhookTriggerSetLan(!(wh?.lan ?? false)));
      setErr(null);
      flash(
        (wh?.lan ?? false)
          ? t("已收回：Webhook 只接受本机请求")
          : t("已开放局域网：同一 Wi-Fi 下的设备（比如手机快捷指令）可以触发")
      );
    } catch (e) {
      setErr(errText(e));
    } finally {
      setWhBusy(false);
    }
  };

  const copyUrl = async (token: string) => {
    const host = wh?.lan ? "<本机局域网IP>" : "127.0.0.1";
    const url = `http://${host}:${wh?.port ?? 8787}/run/${token}`;
    try {
      await navigator.clipboard.writeText(url);
      flash(t("已复制触发地址"));
    } catch {
      setErr(url);
    }
  };

  /**
   * 删除触发器。删掉第 i 个会让后面所有触发器的 index 前移，
   * 而 label 是按 index 生成的 —— 已安装的靠后任务会变成孤儿 plist。
   * 所以这里先拦住：同流程里还有已安装的靠后任务时，要求先卸载。
   */
  const removeTrigger = async (row: ScheduleInfo) => {
    const k = keyOf(row);
    const blocking = rows.filter(
      (r) => r.flow_id === row.flow_id && r.index > row.index && r.installed
    );
    if (blocking.length) {
      setErr(
        t("「{name}」后面还有 {n} 个已安装的触发器，删除会让它们的 index 前移、plist 变孤儿。请先卸载：{list}", {
          name: row.flow_name,
          n: blocking.length,
          list: blocking.map((r) => r.label).join(t("、")),
        })
      );
      return;
    }

    setBusy(`remove:${k}`);
    try {
      // 只要磁盘上还留着 plist 就一并清掉：没加载的任务（卸载残留 / 上次崩溃）
      // 只删触发器会留下一份永远不会被清理的 plist 文件
      if (row.installed || row.plist_exists) {
        await api.uninstallSchedule(row.flow_id, row.index);
      }
      const flow = await api.getFlow(row.flow_id);
      await api.saveFlow({
        ...flow,
        triggers: flow.triggers.filter((_, i) => i !== row.index),
      });
      // 热键注册表是从流程读的，删掉一条也要重建，否则组合键还挂在内存里
      if (row.kind === "hotkey" && hk?.running) await api.reloadHotkeys();
      if (sel === k) setSel(null);
      await load();
      setErr(null);
      flash(t("触发器已删除"));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Sheet label={t("定时任务")} width={1060} onClose={onClose} rail={false} inline={inline}>
      <div className="topbar">
        <h1>{t("定时任务")}</h1>
        <span className="topbar-sub">{t("launchd 定时 · 热键由应用常驻监听")}</span>
        <div className="spacer" />
        <Button size="sm" variant="outline" onClick={load}>
          <Icon name="refresh" size={12} />
          {t("刷新")}
        </Button>
        <Button
          size="sm"
          variant={adding ? "outline" : "default"}
          onClick={() => setAdding((v) => !v)}
        >
          {adding ? (
            t("取消")
          ) : (
            <>
              <Icon name="plus" size={12} strokeWidth={2.4} />
              {t("新建定时触发器")}
            </>
          )}
        </Button>
      </div>

      <div className="content">
        <div className="col" style={{ gap: 14 }}>
          {err && (
            <Alert variant="destructive">
              <Icon name="alert" size={14} />
              <AlertDescription className="font-mono text-[12px] leading-[1.7]">
                {err}
              </AlertDescription>
            </Alert>
          )}
          {toast && (
            <Alert className="border-brand-line bg-brand-soft text-brand-ink">
              <AlertDescription className="flex items-center gap-2.5 text-brand-ink">
                <span>✓</span>
                <span className="small">{toast}</span>
              </AlertDescription>
            </Alert>
          )}

          <div className="grid grid-3">
            <Stat label={t("触发器总数")} value={String(stats.total)} hint={t("所有流程的触发器")} />
            <Stat
              label={t("可交给 launchd")}
              value={String(stats.schedulable)}
              hint={t("定时 / 文件变化 / 登录时")}
            />
            <Stat
              label={t("已安装")}
              value={String(stats.installed)}
              hint={t("~/Library/LaunchAgents 中生效")}
              tone={stats.installed > 0 ? "ok" : undefined}
            />
          </div>

          {/* ---- 邮件触发守护 ---- */}
          <Card className={CARD_CLS}>
            <CardHeader className={HEAD_CLS}>
              <CardTitle className={TITLE_CLS}>
                {t("邮件触发")}
              </CardTitle>
              <Badge
                variant="secondary"
                className={
                  et?.running
                    ? "ml-2.5 h-5 gap-1.5 bg-[var(--ok-soft)] px-2 text-[var(--ok)]"
                    : "ml-2.5 h-5 gap-1.5 bg-[var(--warn-soft)] px-2 text-[var(--warn)]"
                }
              >
                <span className="dot" />
                {et?.running
                  ? t("每 {s} 秒查一次", { s: et.poll_secs })
                  : t("未启动")}
              </Badge>
              <div className="spacer" />
              <span className="faint tiny">{t("应用运行期间轮询邮箱；重启电脑后要开登录项")}</span>
            </CardHeader>
            <CardContent className="p-4">
              <div className="muted small" style={{ lineHeight: 1.8, marginBottom: 10 }}>
                {t(
                  "有新邮件命中条件就自动跑流程（发件人、主题、正文都在 $email_* 变量里）。取信只读不改已读状态；已处理过的信记在本机，不会重复触发。"
                )}
              </div>
              <div className="row" style={{ gap: 10, alignItems: "flex-end" }}>
                <div className="field" style={{ flex: "0 0 180px", margin: 0 }}>
                  <Label className="field-label text-[11.5px]">{t("流程")}</Label>
                  <Select value={etFlow} onValueChange={setEtFlow}>
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {flows.map((f) => (
                        <SelectItem key={f.id} value={f.id}>
                          {f.name}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
                <div className="field" style={{ flex: "0 0 200px", margin: 0 }}>
                  <Label className="field-label text-[11.5px]">{t("用哪个邮箱")}</Label>
                  <Select
                    value={etAccount === "" ? NONE_VALUE : etAccount}
                    onValueChange={(v) => setEtAccount(v === NONE_VALUE ? "" : v)}
                  >
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value={NONE_VALUE}>{t("选择已配置的邮箱")}</SelectItem>
                      {accounts.map((a) => (
                        <SelectItem key={a.id} value={a.id}>
                          {a.name?.trim() ? a.name : a.email}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
                <div className="field" style={{ flex: 1, margin: 0 }}>
                  <Label className="field-label text-[11.5px]">{t("查询条件")}</Label>
                  <Input
                    value={etQuery}
                    placeholder={t("留空 = 未读；subject:报告 / from:boss@x.com / 关键词")}
                    onChange={(e) => setEtQuery(e.target.value)}
                  />
                </div>
                <Button size="sm" variant="outline" onClick={addEmailTrigger} disabled={whBusy || !etFlow || !etAccount}>
                  {t("添加")}
                </Button>
              </div>

              {(et?.triggers ?? []).map((it) => (
                <div
                  key={it.flow_id + it.account + it.query}
                  className="row"
                  style={{ padding: "8px 0", borderTop: "1px solid var(--line)", gap: 8 }}
                >
                  <span className="small" style={{ fontWeight: 500 }}>
                    {it.flow_name}
                  </span>
                  <span className="faint tiny">
                    {it.query.trim() || t("未读")} · {it.account}
                  </span>
                  <div className="spacer" />
                  <span className="faint tiny">{t("删除用下面列表里的 ✕（安装列不涉及）")}</span>
                </div>
              ))}
            </CardContent>
          </Card>

          {/* ---- Webhook 触发服务 ---- */}
          <Card className={CARD_CLS}>
            <CardHeader className={HEAD_CLS}>
              <CardTitle className={TITLE_CLS}>
                {t("Webhook 触发")}
              </CardTitle>
              <Badge
                variant="secondary"
                className={
                  wh?.running
                    ? "ml-2.5 h-5 gap-1.5 bg-[var(--ok-soft)] px-2 text-[var(--ok)]"
                    : "ml-2.5 h-5 gap-1.5 bg-[var(--warn-soft)] px-2 text-[var(--warn)]"
                }
              >
                <span className="dot" />
                {wh?.running ? t("服务运行中") : t("未启动")}
              </Badge>
              {wh?.running && (
                <span className="faint tiny" style={{ marginLeft: 8 }}>
                  :{wh.port} ·{" "}
                  {wh.lan ? t("局域网可访问") : t("仅本机 127.0.0.1")}
                </span>
              )}
              <div className="spacer" />
              <span className="faint tiny">{t("应用运行期间常驻；重启电脑后要开登录项")}</span>
            </CardHeader>
            <CardContent className="p-4">
              <div className="muted small" style={{ lineHeight: 1.8, marginBottom: 10 }}>
                {t(
                  "给流程开一个 HTTP 端点：请求打过来就跑流程，手机快捷指令、别的系统、自动化脚本都能调。token 就是授权，泄露等于别人能在这台机器跑这条流程。"
                )}
              </div>

              {wh?.error && (
                <div className="mono small" style={{ color: "var(--danger)", marginBottom: 8 }}>
                  {wh.error}
                </div>
              )}

              <div className="row" style={{ gap: 10, alignItems: "flex-end", marginBottom: 10 }}>
                <div className="field" style={{ flex: "0 0 220px", margin: 0 }}>
                  <Label className="field-label text-[11.5px]">{t("给哪条流程开")}</Label>
                  <Select value={whFlow} onValueChange={setWhFlow}>
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {flows.map((f) => (
                        <SelectItem key={f.id} value={f.id}>
                          {f.name}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
                <Button size="sm" variant="outline" onClick={addWebhook} disabled={whBusy || !whFlow}>
                  {t("生成触发地址")}
                </Button>
                <div className="spacer" />
                <Button size="sm" variant="outline" onClick={toggleWebhookLan} disabled={whBusy}>
                  {wh?.lan ? t("收回局域网访问") : t("允许局域网访问")}
                </Button>
              </div>

              {(wh?.endpoints ?? []).map((e) => (
                <div
                  key={e.token}
                  className="row"
                  style={{ padding: "8px 0", borderTop: "1px solid var(--line)", gap: 8 }}
                >
                  <span className="small" style={{ flex: "0 0 auto", fontWeight: 500 }}>
                    {e.flow_name}
                  </span>
                  <span className="mono tiny faint" style={{ flex: 1, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    http://{wh?.lan ? "<本机局域网IP>" : "127.0.0.1"}:{wh?.port}/run/{e.token}
                  </span>
                  <Button
                    size="icon-sm"
                    variant="outline"
                    title={t("复制触发地址")}
                    onClick={() => void copyUrl(e.token)}
                  >
                    <Icon name="copy" size={12} />
                  </Button>
                </div>
              ))}
              {(wh?.endpoints ?? []).length === 0 && (
                <div className="muted small">{t("还没有流程声明 Webhook 触发。选一条流程点「生成触发地址」。")}</div>
              )}
              {wh?.example && (
                <div className="mono tiny faint" style={{ marginTop: 8, wordBreak: "break-all" }}>
                  {wh.example}
                </div>
              )}
            </CardContent>
          </Card>

          {adding && (
            <Card className={CARD_CLS}>
              <CardHeader className={HEAD_CLS}>
                <CardTitle className={TITLE_CLS}>
                  {t("新建定时触发器")}
                </CardTitle>
                <div className="spacer" />
                <span className="faint tiny">{t("安装后由 launchd 到点唤起，应用无需常驻")}</span>
              </CardHeader>
              <CardContent className="p-4">
                <div className="row" style={{ gap: 10, alignItems: "flex-end" }}>
                  <div className="field" style={{ flex: "0 0 220px", margin: 0 }}>
                    <Label className="field-label text-[11.5px]">{t("流程")}</Label>
                    <Select value={draftFlow} onValueChange={setDraftFlow}>
                      <SelectTrigger className="w-full">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {flows.map((f) => (
                          <SelectItem key={f.id} value={f.id}>
                            {f.name}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>
                  <div className="field" style={{ flex: "0 0 180px", margin: 0 }}>
                    <Label className="field-label text-[11.5px]">{t("cron 表达式")}</Label>
                    <Input
                      className="mono"
                      value={cron}
                      spellCheck={false}
                      onChange={(e) => setCron(e.target.value)}
                      placeholder="0 9 * * *"
                    />
                  </div>
                  <div className="field" style={{ flex: 1, margin: 0 }}>
                    <Label className="field-label text-[11.5px]">{t("解释")}</Label>
                    <div
                      className="small"
                      style={{
                        color: hint && !hint.ok ? "var(--danger)" : "var(--text)",
                        paddingBottom: 7,
                      }}
                    >
                      {hint ? hint.text : "…"}
                    </div>
                  </div>
                  <Button
                    size="sm"
                    style={{ marginBottom: 2 }}
                    disabled={!draftFlow || !hint?.ok || busy === "add"}
                    onClick={addTrigger}
                  >
                    {busy === "add" ? t("保存中…") : t("添加")}
                  </Button>
                </div>

                <div className="row" style={{ gap: 6, flexWrap: "wrap", marginTop: 12 }}>
                  <span className="faint tiny" style={{ marginRight: 2 }}>
                    {t("常用：")}
                  </span>
                  {CRON_PRESETS.map((p) => (
                    <Button
                      key={p.cron}
                      size="sm"
                      variant="ghost"
                      className="mono"
                      onClick={() => setCron(p.cron)}
                    >
                      {t(p.label)}
                    </Button>
                  ))}
                </div>
              </CardContent>
            </Card>
          )}

          <Card className={CARD_CLS}>
            <CardHeader className={HEAD_CLS}>
              <CardTitle className={TITLE_CLS}>
                {t("热键服务")}
              </CardTitle>
              <Badge
                variant="secondary"
                className={
                  hk?.running
                    ? "h-5 gap-1.5 bg-[var(--ok-soft)] px-2 text-[var(--ok)]"
                    : "h-5 gap-1.5 px-2"
                }
              >
                <span className="dot" />
                {hk?.running ? t("监听中") : t("未启动")}
              </Badge>
              <div className="spacer" />
              <span className="faint tiny">{t("应用常驻时监听全局按键，命中就跑对应流程")}</span>
              <Button
                size="sm"
                variant={hk?.running ? "outline" : "default"}
                disabled={hkBusy}
                onClick={toggleHotkeys}
              >
                {hkBusy ? t("处理中…") : hk?.running ? t("停止监听") : t("开始监听")}
              </Button>
            </CardHeader>
            <CardContent className="p-4">
              {hk && !hk.accessibility && (
                <Alert variant="warning" className="mb-3">
                  <Icon name="alert" size={14} />
                  <AlertDescription className="text-[12px] leading-[1.7] text-[var(--warn)]">
                    {t("没有辅助功能权限，全局按键监听建不起来。")}
                    <div className="faint tiny" style={{ marginTop: 4 }}>
                      {t("去「设置 → 权限」授予后重启应用；macOS 会把授权记在二进制路径上，换了编译产物就得重新授权。")}
                    </div>
                  </AlertDescription>
                </Alert>
              )}
              {hk?.last_error && (
                <Alert variant="destructive" className="mb-3">
                  <Icon name="alert" size={14} />
                  <AlertDescription className="font-mono text-[12px] leading-[1.7]">
                    {hk.last_error}
                  </AlertDescription>
                </Alert>
              )}

              <div className="row" style={{ gap: 26, marginBottom: 14 }}>
                <Metric label={t("生效组合键")} value={String(hk?.active ?? 0)} />
                <Metric label={t("触发次数")} value={String(hk?.fired ?? 0)} />
                <Metric label={t("并发忽略")} value={String(hk?.skipped ?? 0)} />
                <Metric label={t("下次启动自动常驻")} value={hk?.autostart ? t("是") : t("否")} />
              </div>

              {/* 登录项：热键服务的"下半句"。应用不启动，热键就没人监听 */}
              <div
                className="row"
                style={{
                  gap: 10,
                  alignItems: "center",
                  marginBottom: 14,
                  padding: "8px 10px",
                  borderRadius: 8,
                  background: "var(--panel-2)",
                }}
              >
                <Icon name="power" size={14} />
                <span className="small">{t("登录时自动打开 MacRPA")}</span>
                <Badge
                  variant="secondary"
                  className={
                    login?.enabled
                      ? "h-5 gap-1.5 bg-[var(--ok-soft)] px-2 text-[var(--ok)]"
                      : "h-5 gap-1.5 px-2"
                  }
                >
                  <span className="dot" />
                  {login?.enabled ? t("已加入登录项") : t("未加入")}
                </Badge>
                <span className="faint tiny">
                  {t("否则重启后热键没人监听；在「系统设置 → 登录项与扩展」里也能关")}
                </span>
                <div className="spacer" />
                <Button
                  size="sm"
                  variant="outline"
                  disabled={loginBusy}
                  onClick={toggleLoginItem}
                >
                  {loginBusy ? t("处理中…") : login?.enabled ? t("移出登录项") : t("加入登录项")}
                </Button>
              </div>
              {login?.dev && login.enabled && (
                <Alert variant="warning" className="mb-3">
                  <Icon name="alert" size={14} />
                  <AlertDescription className="text-[12px] leading-[1.7] text-[var(--warn)]">
                    {t("当前是开发构建，登录时直接跑二进制：")}
                    <span className="mono tiny"> {login.target}</span>
                    <div className="faint tiny" style={{ marginTop: 4 }}>
                      {t("辅助功能权限会归因到这个路径，删掉")} <span className="mono">target/</span>{" "}
                      {t("后失效。打包成 .app 后会自动改成")} <span className="mono">open -a</span>{" "}
                      {t("启动，权限跟随 App 包。")}
                    </div>
                  </AlertDescription>
                </Alert>
              )}

              {hk && hk.bindings.length > 0 ? (
                <div className="col" style={{ gap: 6 }}>
                  {hk.bindings.map((b) => (
                    <div
                      key={b.id}
                      className="row"
                      style={{ gap: 10, alignItems: "center", padding: "6px 0" }}
                    >
                      <span
                        style={{
                          minWidth: 92,
                          fontWeight: 600,
                          letterSpacing: 0.5,
                        }}
                      >
                        {b.display || b.combo}
                      </span>
                      <span className="small">{b.flow_name}</span>
                      <div className="spacer" />
                      {b.state === "active" ? (
                        <Badge
                          variant="secondary"
                          className={
                            hk.running
                              ? "h-5 gap-1.5 bg-[var(--ok-soft)] px-2 text-[var(--ok)]"
                              : "h-5 gap-1.5 px-2"
                          }
                        >
                          <span className="dot" />
                          {hk.running ? t("生效") : t("待启动")}
                        </Badge>
                      ) : (
                        <Badge
                          variant="secondary"
                          className="h-5 gap-1.5 bg-[var(--warn-soft)] px-2 text-[11px] text-[var(--warn)]"
                          title={b.detail ?? ""}
                        >
                          <span className="dot" />
                          {b.state === "conflict" ? t("冲突") : t("不可用")}
                        </Badge>
                      )}
                      {/* 删除用静默的危险色，和触发器表格里的删除按钮同一套 */}
                      <Button
                        size="sm"
                        variant="ghost"
                        className="h-7 w-7 p-0 text-[var(--ink-3)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                        disabled={hkBusy}
                        onClick={() => removeHotkeyBinding(b)}
                        title={t("从流程里删掉这个热键触发器")}
                      >
                        <Icon name="trash" size={12} />
                      </Button>
                    </div>
                  ))}
                  {hk.bindings.some((b) => b.detail) && (
                    <div className="faint tiny" style={{ lineHeight: 1.7 }}>
                      {hk.bindings
                        .filter((b) => b.detail)
                        .map((b) => `${b.flow_name} · ${b.display}${t("：")}${b.detail}`)
                        .join(t("；"))}
                    </div>
                  )}
                </div>
              ) : (
                <div className="empty" style={{ padding: "10px 0" }}>
                  {t("还没有热键触发器。在下面选一个流程、填一个组合键即可添加。")}
                </div>
              )}

              {hk && hk.recent.length > 0 && (
                <div style={{ marginTop: 14 }}>
                  <div className="faint tiny" style={{ marginBottom: 6 }}>
                    {t("最近触发")}
                  </div>
                  <div className="col" style={{ gap: 4 }}>
                    {hk.recent.slice(0, 6).map((f, i) => (
                      <div key={`${f.at}-${i}`} className="row small" style={{ gap: 8 }}>
                        <span className="mono faint tiny">{f.at}</span>
                        <span style={{ minWidth: 150 }}>{f.flow_name}</span>
                        <span
                          style={{ color: f.ok ? "var(--ok)" : "var(--danger)" }}
                        >
                          {f.summary}
                        </span>
                        {f.skipped > 0 && (
                          <span className="faint tiny">{t("（忽略排队 {n} 次）", { n: f.skipped })}</span>
                        )}
                      </div>
                    ))}
                  </div>
                </div>
              )}

              <div
                className="row"
                style={{ gap: 10, alignItems: "flex-end", marginTop: 16 }}
              >
                <div className="field" style={{ flex: "0 0 200px", margin: 0 }}>
                  <Label className="field-label text-[11.5px]">{t("流程")}</Label>
                  <Select value={hkFlow} onValueChange={setHkFlow}>
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {flows.map((f) => (
                        <SelectItem key={f.id} value={f.id}>
                          {f.name}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
                <div className="field" style={{ flex: "0 0 190px", margin: 0 }}>
                  <Label className="field-label text-[11.5px]">{t("组合键")}</Label>
                  <Input
                    className="mono"
                    value={hkCombo}
                    spellCheck={false}
                    onChange={(e) => setHkCombo(e.target.value)}
                    placeholder="cmd+shift+r"
                  />
                </div>
                <div className="field" style={{ flex: 1, margin: 0 }}>
                  <Label className="field-label text-[11.5px]">{t("解释")}</Label>
                  <div
                    className="small"
                    style={{
                      color: hkHint && !hkHint.ok ? "var(--danger)" : "var(--text)",
                      paddingBottom: 7,
                    }}
                  >
                    {hkHint
                      ? hkHint.ok
                        ? t("按下 {key} 触发", { key: hkHint.display })
                        : hkHint.error
                      : "…"}
                  </div>
                </div>
                <Button
                  size="sm"
                  variant="outline"
                  style={{ marginBottom: 2 }}
                  disabled={!hkFlow || !hkHint?.ok || hkBusy}
                  onClick={addHotkey}
                >
                  {t("添加热键")}
                </Button>
              </div>
              <div className="faint tiny" style={{ marginTop: 8, lineHeight: 1.7 }}>
                {t("必须带 ⌘ / ⌃ / ⌥：单个键会在每次打字时触发。写法随意 ——")}
                <code> cmd+shift+r</code>、<code>⌘⇧R</code> {t("落盘后都是同一个。")}
                {" "}
                {t("同一个组合键被两个流程占用时，两个都不注册（宁可不动，不可点错）。")}
              </div>
            </CardContent>
          </Card>

          <Card className={CARD_CLS}>
            <CardHeader className={HEAD_CLS}>
              <CardTitle className={TITLE_CLS}>
                {t("触发器")}
              </CardTitle>
              <div className="spacer" />
              <span className="faint tiny">
                {t("分 时 日 月 周 —— 后端支持")} <code>*</code>、<code>1-5</code>、<code>*/15</code>、
                <code>1,15</code>
              </span>
            </CardHeader>
            {rows.length === 0 ? (
              <CardContent className="p-4">
                <div className="empty">
                  {t("还没有任何触发器。点右上角「新建定时触发器」给某个流程加一条。")}
                </div>
              </CardContent>
            ) : (
              <Table className="text-[12px]">
                <TableHeader>
                  <TableRow>
                    <TableHead className={TH_CLS}>{t("流程")}</TableHead>
                    <TableHead className={TH_CLS} style={{ width: 86 }}>{t("类型")}</TableHead>
                    <TableHead className={TH_CLS}>{t("计划")}</TableHead>
                    <TableHead className={TH_CLS} style={{ width: 150 }}>{t("状态")}</TableHead>
                    <TableHead className={TH_CLS} style={{ width: 240 }}>{t("操作")}</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {rows.map((row) => {
                    const k = keyOf(row);
                    const hkb = hkByKey.get(k);
                    return (
                      <TableRow
                        key={k}
                        onClick={() => setSel(k)}
                        className="cursor-pointer"
                        style={{
                          background: sel === k ? "var(--accent-soft)" : undefined,
                        }}
                      >
                        <TableCell>
                          <div style={{ fontWeight: 500 }}>{row.flow_name}</div>
                          <div className="mono faint tiny">{row.flow_id}</div>
                        </TableCell>
                        <TableCell>
                          <Badge variant="secondary">{kindLabel(row.kind)}</Badge>
                        </TableCell>
                        <TableCell className="small whitespace-normal">
                          {planText(row, lang)}
                        </TableCell>
                        <TableCell>
                          {row.kind === "hotkey" ? (
                            hkb && hkb.state !== "active" ? (
                              <Badge
                                variant="secondary"
                                className="h-5 gap-1.5 bg-[var(--warn-soft)] px-2 text-[11px] text-[var(--warn)]"
                                title={hkb.detail ?? ""}
                              >
                                <span className="dot" />
                                {hkb.state === "conflict" ? t("组合键冲突") : t("组合键无效")}
                              </Badge>
                            ) : hk?.running ? (
                              <Badge
                                variant="secondary"
                                className="h-5 gap-1.5 bg-[var(--ok-soft)] px-2 text-[11px] text-[var(--ok)]"
                              >
                                <span className="dot" />
                                {t("生效中")}
                              </Badge>
                            ) : (
                              <Badge
                                variant="secondary"
                                className="h-5 gap-1.5 px-2 text-[11px]"
                                title={t("热键由应用常驻监听，打开上面的开关后生效")}
                              >
                                <span className="dot" />
                                {t("待启动服务")}
                              </Badge>
                            )
                          ) : !row.schedulable ? (
                            <Badge
                              variant="secondary"
                              className="h-5 gap-1.5 bg-[var(--warn-soft)] px-2 text-[11px] text-[var(--warn)]"
                              title={reasonText(row, lang) ?? ""}
                            >
                              <span className="dot" />
                              {t("不可安装")}
                            </Badge>
                          ) : row.installed ? (
                            <Badge
                              variant="secondary"
                              className="h-5 gap-1.5 bg-[var(--ok-soft)] px-2 text-[11px] text-[var(--ok)]"
                            >
                              <span className="dot" />
                              {t("已安装")}
                            </Badge>
                          ) : row.plist_exists ? (
                            <Badge
                              variant="secondary"
                              className="h-5 gap-1.5 bg-[var(--warn-soft)] px-2 text-[11px] text-[var(--warn)]"
                            >
                              <span className="dot" />
                              {t("plist 残留")}
                            </Badge>
                          ) : (
                            <Badge variant="secondary" className="h-5 gap-1.5 px-2 text-[11px]">
                              <span className="dot" />
                              {t("未安装")}
                            </Badge>
                          )}
                        </TableCell>
                        <TableCell onClick={(e) => e.stopPropagation()}>
                          <div className="row" style={{ gap: 6 }}>
                            {row.schedulable && !row.installed && (
                              <Button
                                size="sm"
                                variant="outline"
                                disabled={busy === `install:${k}`}
                                onClick={() => install(row)}
                              >
                                {busy === `install:${k}` ? t("安装中…") : t("安装")}
                              </Button>
                            )}
                            {row.schedulable && (row.installed || row.plist_exists) && (
                              <Button
                                size="sm"
                                variant="outline"
                                disabled={busy === `uninstall:${k}`}
                                onClick={() => uninstall(row)}
                              >
                                {busy === `uninstall:${k}` ? t("卸载中…") : t("卸载")}
                              </Button>
                            )}
                            <Button
                              size="sm"
                              variant="ghost"
                              disabled={busy === `run:${k}`}
                              onClick={() => runNow(row)}
                              title={t("按定时任务的执行路径立刻跑一次")}
                            >
                              {busy === `run:${k}` ? t("运行中…") : t("立即运行")}
                            </Button>
                            {/* 删除用静默的危险色：平时灰，悬停才红。
                                表格里每行都挂一个显眼的"删除"，整张表会像在报错。 */}
                            <Button
                              size="sm"
                              variant="ghost"
                              className="text-[var(--ink-3)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                              disabled={busy === `remove:${k}`}
                              onClick={() => removeTrigger(row)}
                              title={t("从流程里删掉这个触发器")}
                            >
                              {t("删除")}
                            </Button>
                          </div>
                        </TableCell>
                      </TableRow>
                    );
                  })}
                </TableBody>
              </Table>
            )}
          </Card>

          {selRow && (
            <Card className={CARD_CLS}>
              <CardHeader className={HEAD_CLS}>
                <CardTitle className={TITLE_CLS}>
                  {selRow.flow_name}
                </CardTitle>
                <Badge variant="secondary">{kindLabel(selRow.kind)}</Badge>
                <div className="spacer" />
                {/* 详情区也放一个删除：选中行之后视线都在下半屏，
                    再回表格最右侧找"删除"很容易以为没有这个入口 */}
                <Button
                  size="sm"
                  variant="ghost"
                  className="text-[var(--ink-3)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                  disabled={busy === `remove:${keyOf(selRow)}`}
                  onClick={() => removeTrigger(selRow)}
                  title={t("从流程里删掉这个触发器")}
                >
                  {t("删除触发器")}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => onOpenFlow(selRow.flow_id)}>
                  {t("打开流程 →")}
                </Button>
              </CardHeader>
              <CardContent className="p-4">
                {selRow.kind === "hotkey" ? (
                  <dl className="kv">
                    <dt>{t("组合键")}</dt>
                    <dd style={{ fontWeight: 600, letterSpacing: 0.5 }}>
                      {hkByKey.get(keyOf(selRow))?.display ?? planText(selRow, lang)}
                    </dd>
                    <dt>{t("注册状态")}</dt>
                    <dd>
                      {(() => {
                        const b = hkByKey.get(keyOf(selRow));
                        if (!b) return t("未读取到状态");
                        if (b.state === "active") {
                          return hk?.running ? t("已注册，正在监听") : t("组合键有效，但热键服务没开");
                        }
                        return b.detail ?? (b.state === "conflict" ? t("组合键冲突") : t("组合键无效"));
                      })()}
                    </dd>
                    <dt>{t("执行方式")}</dt>
                    <dd>
                      {t("应用内直接跑（不走 launchd），所以")}
                      {hk?.running ? t("当前按一下就会触发") : t("需要先打开上面的「开始监听」")}
                    </dd>
                  </dl>
                ) : selRow.schedulable ? (
                  <dl className="kv">
                    <dt>{t("计划")}</dt>
                    <dd>{planText(selRow, lang)}</dd>
                    <dt>{t("launchd 标签")}</dt>
                    <dd className="mono">{selRow.label}</dd>
                    <dt>{t("plist 路径")}</dt>
                    <dd className="mono">{selRow.plist_path}</dd>
                    <dt>{t("状态")}</dt>
                    <dd>
                      {selRow.installed ? t("已加载（launchctl 可见）") : t("未加载")}
                      {selRow.plist_exists && !selRow.installed
                        ? t(" · 但 plist 文件还在，建议重新安装或卸载")
                        : ""}
                    </dd>
                  </dl>
                ) : (
                  <Alert variant="warning">
                    <Icon name="alert" size={14} />
                    <AlertDescription className="text-[12px] leading-[1.7] text-[var(--warn)]">
                      {reasonText(selRow, lang) ?? t("该触发器无法交给 launchd")}
                      <div className="faint tiny" style={{ marginTop: 4 }}>
                        {t("手动触发没有\"时刻\"，只能自己点；热键由应用常驻监听，在「热键服务」里开关。")}
                      </div>
                    </AlertDescription>
                  </Alert>
                )}
              </CardContent>
              {plistErr && (
                <CardContent className="px-4 pt-0">
                  <Alert variant="destructive">
                    <Icon name="alert" size={14} />
                    <AlertDescription className="font-mono text-[12px]">{plistErr}</AlertDescription>
                  </Alert>
                </CardContent>
              )}
              {plist && (
                <CardContent className="px-4 pb-4 pt-0">
                  <div className="faint tiny" style={{ marginBottom: 6, lineHeight: 1.65 }}>
                    {t("launchd 配置：系统靠这份 plist 在指定时间唤醒流程，由应用自动生成，一般不需要修改。")}
                  </div>
                  <pre className="code-block">{plist}</pre>
                </CardContent>
              )}
            </Card>
          )}

          <Card className={CARD_CLS}>
            <CardHeader className={HEAD_CLS}>
              <CardTitle className={TITLE_CLS}>
                {t("两个必须知道的坑")}
              </CardTitle>
            </CardHeader>
            <CardContent className="p-4">
              <div className="col" style={{ gap: 10 }}>
                <div className="small" style={{ lineHeight: 1.75 }}>
                  <strong>{t("1. 权限归因到二进制路径。")}</strong>
                  <span className="muted">
                    {t("macOS 的辅助功能授权记在二进制路径上。换安装位置或换版本目录后，系统认为是新应用，权限清零 —— 定时任务会在后台静默失败（AX 调用全部返回错误）。打包分发时要固定安装路径、原地替换二进制，升级后重新确认权限。")}
                  </span>
                </div>
                <div className="small" style={{ lineHeight: 1.75 }}>
                  <strong>{t("2. 必须是 LaunchAgent，不能是 LaunchDaemon。")}</strong>
                  <span className="muted">
                    {t("Daemon 跑在系统域，没有图形会话，UI 自动化必然失败。这里生成的 plist 都带")}
                    <code> LimitLoadToSessionType = Aqua</code>{t("，装在")} <code>~/Library/LaunchAgents</code>{t("，")}
                    {t("保证和当前登录用户共享同一个窗口服务器。")}
                  </span>
                </div>
                <div className="small" style={{ lineHeight: 1.75 }}>
                  <strong>{t("3. 无头执行。")}</strong>
                  <span className="muted">
                    {t("任务用")} <code>--run-flow &lt;id&gt;</code> {t("启动同一个二进制，不创建窗口；输出写到数据目录下的")}{" "}
                    <code>logs/&lt;flow&gt;.out.log</code> {t("与")} <code>.err.log</code>{t("，失败时先看这两个文件。")}
                  </span>
                </div>
              </div>
            </CardContent>
          </Card>
        </div>
      </div>
    </Sheet>
  );
}

function Stat({
  label,
  value,
  hint,
  tone,
}: {
  label: string;
  value: string;
  hint: string;
  tone?: "ok";
}) {
  return (
    <Card className={CARD_CLS}>
      <CardContent className="p-4">
        <div className="muted tiny" style={{ textTransform: "uppercase", letterSpacing: 0.4 }}>
          {label}
        </div>
        <div
          style={{
            fontSize: 20,
            fontWeight: 600,
            marginTop: 6,
            color: tone === "ok" ? "var(--ok)" : "var(--text)",
          }}
        >
          {value}
        </div>
        <div className="faint tiny" style={{ marginTop: 4 }}>
          {hint}
        </div>
      </CardContent>
    </Card>
  );
}

/** 热键服务卡片里的一行小指标（比 Stat 卡轻，横向排开不抢版面） */
function Metric({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <div className="muted tiny">{label}</div>
      <div style={{ fontSize: 16, fontWeight: 600, marginTop: 2 }}>{value}</div>
    </div>
  );
}
