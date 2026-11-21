import { useCallback, useEffect, useRef, useState } from "react";
import { api, errText } from "../lib/api";
import { CANDIDATE_LABELS } from "../lib/types";
import type {
  AppInfo,
  ElementSnapshot,
  PermissionStatus,
  PickResult,
} from "../lib/types";
import Icon from "../components/Icon";
import Sheet from "../components/Sheet";
import { t } from "../lib/i18n";
import { Alert } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

/** 卡片本体：靠描边分层，不带投影。 */
const CARD_CLS = "gap-0 rounded-xl border-[var(--line)] py-0 shadow-none";
/** 卡片标题栏：一行标题 + 右侧说明，44px 高（工作台密度）。 */
const HEAD_CLS =
  "flex flex-row items-center gap-2.5 border-b border-[var(--line)] px-4 py-3 min-h-[44px]";
/** 卡片标题：13px。 */
const TITLE_CLS = "text-[13px] font-semibold tracking-[-0.1px]";
/** 表头：浅底 + 小字，一眼认出"这是标签不是数据"。 */
const TH_CLS = "bg-[var(--panel-2)] uppercase tracking-[0.06em]";

interface Props {
  perm: PermissionStatus | null;
  onRefreshPerm: () => void;
  /** 关掉这一层面板 */
  onClose: () => void;
}

export default function Inspector({ perm, onRefreshPerm, onClose, inline }: Props & { inline?: boolean }) {
  const [apps, setApps] = useState<AppInfo[]>([]);
  const [pid, setPid] = useState<number | null>(null);
  const [tree, setTree] = useState<ElementSnapshot | null>(null);
  const [selected, setSelected] = useState<ElementSnapshot | null>(null);
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const [pick, setPick] = useState<PickResult | null>(null);
  const [countdown, setCountdown] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const timerRef = useRef<number | null>(null);

  const loadApps = useCallback(async () => {
    try {
      const list = await api.listApps();
      setApps(list);
      if (list.length && pid === null) {
        const front = list.find((a) => a.is_frontmost) ?? list[0];
        setPid(front.pid);
      }
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  }, [pid]);

  useEffect(() => {
    loadApps();
  }, [loadApps]);

  useEffect(() => {
    return () => {
      if (timerRef.current) window.clearTimeout(timerRef.current);
    };
  }, []);

  const loadTree = async () => {
    if (pid === null) return;
    setBusy(true);
    try {
      const t = await api.snapshotApp(pid, 14);
      setTree(t);
      setSelected(t);
      // 默认展开前两层
      const init = new Set<number>();
      t.children.forEach((c) => init.add(c.handle));
      setExpanded(init);
      setErr(null);
    } catch (e) {
      setErr(errText(e));
      setTree(null);
    } finally {
      setBusy(false);
    }
  };

  const startPick = () => {
    if (timerRef.current) window.clearTimeout(timerRef.current);
    setCountdown(3);
    const tick = (n: number) => {
      if (n <= 0) {
        setCountdown(null);
        finishPick();
        return;
      }
      setCountdown(n);
      timerRef.current = window.setTimeout(() => tick(n - 1), 1000);
    };
    tick(3);
  };

  const finishPick = async () => {
    try {
      const p = await api.cursorPosition();
      const r = await api.pick(p.x, p.y);
      setPick(r);
      setSelected(r.element);
      setErr(null);
    } catch (e) {
      setErr(errText(e));
      setPick(null);
    }
  };

  const toggle = (h: number) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(h)) next.delete(h);
      else next.add(h);
      return next;
    });
  };

  /* 没授权时也要套 Sheet。
     这里曾经直接 return 一段 topbar + content 的片段，结果这层面板是"塞进
     文档流"而不是"盖在画布上"——点拾取器会把下面的画布压扁，面板自己跑到
     画布下方，看起来像布局崩了。授权与否只该影响内容，不该影响这层壳。

     宽度也跟着内容走：没授权时里面只有一段说明 + 两个按钮，
     用 960 宽会撑出一大片空白，看着像页面没加载完。 */
  if (!perm?.accessibility) {
    return (
      <Sheet label={t("拾取器")} width={560} onClose={onClose} rail={false} inline={inline}>
        <div className="topbar">
          <h1>{t("拾取器")}</h1>
        </div>
        <div className="content">
          <Card className={CARD_CLS}>
            <CardContent className="p-0">
              {/* 空态保留旧的三段结构（图标 / 标题 / 说明），外面套一层 shadcn 卡片 */}
              <div className="empty">
                <span className="empty-icon" style={{ width: 40, height: 40, borderRadius: 12 }}>
                  <Icon name="crosshair" size={18} />
                </span>
                <div className="empty-title">{t("需要辅助功能权限")}</div>
                <div className="empty-hint" style={{ marginTop: 8 }}>
                  {t("元素拾取依赖 Accessibility API 读取其他应用的 UI 树。")}
                </div>
                <div className="mt-4">
                  <Button size="sm" variant="outline" onClick={onRefreshPerm}>
                    {t("重新检测")}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    className="ml-2"
                    onClick={() => api.openPrivacyPane("accessibility")}
                  >
                    {t("打开系统设置")}
                  </Button>
                </div>
              </div>
            </CardContent>
          </Card>
        </div>
      </Sheet>
    );
  }

  return (
    <Sheet label={t("拾取器")} width={960} onClose={onClose} rail={false} inline={inline}>
      <div className="topbar">
        <h1>{t("拾取器")}</h1>
        <div className="spacer" />
        {/* 原生 select → Radix Select：pid 为 null 时不选任何项（Radix 不接受空串） */}
        <Select
          value={pid === null ? undefined : String(pid)}
          onValueChange={(v) => setPid(Number(v))}
        >
          <SelectTrigger className="min-w-[180px]">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {apps.map((a) => (
              <SelectItem key={a.pid} value={String(a.pid)}>
                {a.name} ({a.pid})
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Button size="sm" variant="outline" onClick={loadApps}>
          {t("刷新应用")}
        </Button>
        <Button
          size="sm"
          variant="outline"
          onClick={loadTree}
          disabled={pid === null || busy}
        >
          {busy ? t("读取中…") : t("读取 UI 树")}
        </Button>
        <Button size="sm" onClick={startPick} disabled={countdown !== null}>
          {countdown !== null ? t("{n} 秒后拾取…", { n: countdown }) : t("拾取光标位置")}
        </Button>
      </div>

      <div style={{ flex: 1, display: "flex", minHeight: 0 }}>
        {/* 左：树 */}
        <div
          style={{
            width: 380,
            flex: "0 0 380px",
            borderRight: "1px solid var(--line)",
            background: "var(--panel)",
            overflow: "auto",
            padding: "8px 6px",
          }}
        >
          {err && (
            <Alert variant="destructive" className="m-2">
              <Icon name="alert" size={14} />
              <div className="text-[12px]">{err}</div>
            </Alert>
          )}
          {!tree ? (
            /* 树是自绘的控件（没有对应的 shadcn 组件），空态沿用旧的三段结构 */
            <div className="empty">
              {t("选择一个应用，点「读取 UI 树」")}
              <br />
              {t("或把鼠标移到目标控件上，点「拾取光标位置」")}
            </div>
          ) : (
            <div className="tree">
              <TreeRow
                node={tree}
                depth={0}
                expanded={expanded}
                selectedHandle={selected?.handle ?? null}
                onToggle={toggle}
                onSelect={setSelected}
              />
            </div>
          )}
        </div>

        {/* 右：详情 */}
        <div className="content" style={{ flex: 1, padding: 16 }}>
          {selected ? (
            <div className="col" style={{ gap: 12 }}>
              <ElementCard node={selected} />

              {pick && (
                <Card className={CARD_CLS}>
                  <CardHeader className={HEAD_CLS}>
                    <CardTitle className={TITLE_CLS}>{t("候选选择器")}</CardTitle>
                    <div className="flex-1" />
                    <span className="text-[12px] text-[var(--ink-2)]">
                      {t("共 {n} 个，按稳定性排序", { n: pick.candidates.length })}
                    </span>
                  </CardHeader>
                  <CardContent className="p-0">
                    <Table className="text-[12px]">
                      <TableHeader>
                        <TableRow>
                          <TableHead className={`w-[26px] ${TH_CLS}`}>#</TableHead>
                          <TableHead className={`w-[86px] ${TH_CLS}`}>{t("类型")}</TableHead>
                          <TableHead className={`w-[74px] ${TH_CLS}`}>{t("稳定性")}</TableHead>
                          <TableHead className={`w-[80px] ${TH_CLS}`}>{t("命中数")}</TableHead>
                          <TableHead className={TH_CLS}>{t("描述")}</TableHead>
                        </TableRow>
                      </TableHeader>
                      <TableBody>
                        {pick.candidates.map((c, i) => {
                          const hits = pick.hits[i] ?? 0;
                          return (
                            <TableRow key={i}>
                              <TableCell className="text-[var(--ink-3)]">{i + 1}</TableCell>
                              <TableCell>
                                <Badge variant="secondary">
                                  {CANDIDATE_LABELS[c.kind] ?? c.kind}
                                </Badge>
                              </TableCell>
                              <TableCell className="font-mono">
                                {stability(c.kind).toFixed(2)}
                              </TableCell>
                              <TableCell>
                                <Badge
                                  className={
                                    hits === 1
                                      ? "bg-[var(--ok-soft)] text-[var(--ok)]"
                                      : hits === 0
                                        ? "bg-[var(--panel-3)] text-[var(--ink-2)]"
                                        : "bg-[var(--warn-soft)] text-[var(--warn)]"
                                  }
                                >
                                  {hits}
                                </Badge>
                              </TableCell>
                              <TableCell className="whitespace-normal font-mono text-[12px]">
                                {describeCandidate(c)}
                              </TableCell>
                            </TableRow>
                          );
                        })}
                      </TableBody>
                    </Table>
                    <div className="px-3 py-2.5 text-[11px] text-[var(--ink-3)]">
                      {t("命中数为 1 表示唯一命中（理想）。大于 1 说明存在歧义，运行时会被拒绝执行而不是乱点。")}
                    </div>
                  </CardContent>
                </Card>
              )}

              <Card className={CARD_CLS}>
                <CardHeader className={HEAD_CLS}>
                  <CardTitle className={TITLE_CLS}>{t("路径")}</CardTitle>
                </CardHeader>
                <CardContent className="p-4">
                  {selected.path.length === 0 ? (
                    <span className="text-[12px] text-[var(--ink-2)]">{t("无")}</span>
                  ) : (
                    <div className="font-mono text-[12px] leading-[1.9]">
                      {selected.path.map((p, i) => (
                        <span key={i}>
                          {i > 0 && <span className="text-[var(--ink-3)]"> › </span>}
                          <span style={{ color: "var(--brand-ink)" }}>{p.role}</span>
                          <span className="text-[var(--ink-3)]">[{p.index}]</span>
                        </span>
                      ))}
                    </div>
                  )}
                </CardContent>
              </Card>
            </div>
          ) : (
            <div className="empty">{t("点击左侧任一节点查看详情")}</div>
          )}
        </div>
      </div>
    </Sheet>
  );
}

function ElementCard({ node }: { node: ElementSnapshot }) {
  const rect = node.position && node.size ? { ...node.position, ...node.size } : null;
  return (
    <Card className={CARD_CLS}>
      <CardHeader className={HEAD_CLS}>
        <CardTitle className={TITLE_CLS}>{node.role}</CardTitle>
        {node.subrole && <Badge variant="secondary">{node.subrole}</Badge>}
        <div className="flex-1" />
        {node.enabled ? (
          <Badge className="bg-[var(--ok-soft)] text-[var(--ok)]">
            <span className="size-1.5 rounded-full bg-current" />
            {t("可用")}
          </Badge>
        ) : (
          <Badge variant="secondary">{t("禁用")}</Badge>
        )}
      </CardHeader>
      <CardContent className="p-4">
        <dl className="kv">
          <dt>{t("标题")}</dt>
          <dd>{node.title || <span className="text-[var(--ink-3)]">—</span>}</dd>
          <dt>{t("描述")}</dt>
          <dd>{node.description || <span className="text-[var(--ink-3)]">—</span>}</dd>
          <dt>{t("标识符")}</dt>
          <dd className="font-mono">
            {node.identifier || <span className="text-[var(--ink-3)]">—</span>}
          </dd>
          <dt>{t("当前值")}</dt>
          <dd>{node.value || <span className="text-[var(--ink-3)]">—</span>}</dd>
          <dt>{t("位置尺寸")}</dt>
          <dd className="font-mono">
            {rect
              ? `(${rect.x.toFixed(0)}, ${rect.y.toFixed(0)})  ${rect.width.toFixed(
                  0
                )} × ${rect.height.toFixed(0)}`
              : "—"}
          </dd>
          <dt>{t("可用动作")}</dt>
          <dd>
            {node.actions.length === 0 ? (
              <span className="text-[var(--ink-3)]">{t("无（自绘 UI，需要视觉兜底）")}</span>
            ) : (
              <span className="row" style={{ flexWrap: "wrap", gap: 4 }}>
                {node.actions.map((a) => (
                  <Badge
                    key={a}
                    className={
                      a === "AXPress"
                        ? "bg-[var(--ok-soft)] text-[var(--ok)]"
                        : "bg-[var(--panel-3)] text-[var(--ink-2)]"
                    }
                  >
                    {a}
                  </Badge>
                ))}
              </span>
            )}
          </dd>
          <dt>{t("子节点")}</dt>
          <dd className="font-mono">{node.children.length}</dd>
        </dl>
      </CardContent>
    </Card>
  );
}

function TreeRow({
  node,
  depth,
  expanded,
  selectedHandle,
  onToggle,
  onSelect,
}: {
  node: ElementSnapshot;
  depth: number;
  expanded: Set<number>;
  selectedHandle: number | null;
  onToggle: (h: number) => void;
  onSelect: (n: ElementSnapshot) => void;
}) {
  const hasChildren = node.children.length > 0;
  const isOpen = expanded.has(node.handle);
  const label = node.title || node.description || node.value || "";
  const pressable = node.actions.includes("AXPress");

  return (
    <>
      <div
        className={`tree-row ${selectedHandle === node.handle ? "selected" : ""}`}
        style={{ paddingLeft: depth * 13 }}
        onClick={() => onSelect(node)}
      >
        <span
          className="tree-caret"
          onClick={(e) => {
            e.stopPropagation();
            if (hasChildren) onToggle(node.handle);
          }}
        >
          {hasChildren ? (isOpen ? "▾" : "▸") : ""}
        </span>
        <span className="tree-role">{node.role.replace(/^AX/, "")}</span>
        {label && <span className="tree-title">"{truncate(label, 34)}"</span>}
        {node.identifier && <span className="tree-id">#{node.identifier}</span>}
        {pressable && <span className="tree-actions">press</span>}
        {hasChildren && <span className="faint">({node.children.length})</span>}
      </div>
      {isOpen &&
        node.children.map((c) => (
          <TreeRow
            key={c.handle}
            node={c}
            depth={depth + 1}
            expanded={expanded}
            selectedHandle={selectedHandle}
            onToggle={onToggle}
            onSelect={onSelect}
          />
        ))}
    </>
  );
}

function stability(kind: string): number {
  switch (kind) {
    case "identifier":
      return 0.95;
    case "role_and_title":
      return 0.8;
    case "structural_path":
      return 0.45;
    case "geometry":
      return 0.4;
    default:
      return 0.5;
  }
}

function describeCandidate(c: PickResult["candidates"][number]): string {
  const parts: string[] = [];
  if (c.identifier) parts.push(`#${c.identifier}`);
  if (c.role) parts.push(c.role);
  if (c.title) parts.push(`"${c.title}"`);
  if (c.path?.length) parts.push(t("path({n} 段)", { n: c.path.length }));
  if (c.geometry)
    parts.push(`geo(${c.geometry.x.toFixed(2)}, ${c.geometry.y.toFixed(2)})`);
  return parts.join("  ") || "—";
}

function truncate(s: string, n: number) {
  return s.length <= n ? s : s.slice(0, n - 1) + "…";
}
