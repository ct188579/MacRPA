// 插件市场（MCP）。
//
// 这一页解决的是"能力从哪来"：以前想加一个外部系统，要么我们写适配器，
// 要么用户去写 Shell 脚本。MCP 之后，装一个服务就多一组工具 ——
// 页面要做的是让"找到 → 装上 → 验证能连"这三步在一屏里完成。
//
// 两个刻意的设计：
// 1. **装完立刻试连**。安装成功不等于能用（可能是 npx 没装、可能是 Token 错了），
//    所以安装后马上握手一次，失败原因直接显示在卡片上。
// 2. **密钥不回显**。后端返回的 transport 里密钥是 `••••••`，
//    界面只显示"这个服务需要哪些环境变量"。

import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../lib/api";
import { MCP_CATEGORIES } from "../lib/types";
import type { McpCatalogEntry, McpMarket, McpServer, McpTransport } from "../lib/types";
import Icon from "../components/Icon";
import Sheet from "../components/Sheet";
import { t } from "../lib/i18n";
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
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";

/** 卡片标题栏：一行标题 + 右侧动作，44px 高。 */
const HEAD_CLS =
  "flex flex-row items-center gap-2.5 border-b border-[var(--line)] px-4 py-3 min-h-[44px]";
/** 卡片标题：13px，与 .card-title 一致。 */
const TITLE_CLS = "text-[13px] font-semibold tracking-[-0.1px]";

/** 分类配色与节点画布的分类色系保持一致，避免"同一个东西两种颜色"。
    现在只用它给首字母方块调一层 7% 的底，文字一律墨色——
    色块面积小了 90%，分类信息还在。 */
const CAT_COLOR: Record<string, string> = {
  files: "#0ea5e9",
  dev: "#7c5cff",
  data: "#16a34a",
  search: "#f59e0b",
  browser: "#ec4899",
  office: "#0d9488",
  other: "#667085",
};

/** 分类 key → 中文名，只用来给方块挂 title（悬停能读到"文件 / 开发"） */
const CAT_LABEL: Record<string, string> = Object.fromEntries(
  MCP_CATEGORIES.map((c) => [c.key, c.label]),
);

const RUNTIME_LABEL: Record<string, string> = {
  node: "需要 Node.js",
  uv: "需要 uv",
};

function transportText(tr: McpTransport): string {
  if (tr.kind === "http") return `HTTP ${tr.url}`;
  return [tr.command, ...(tr.args ?? [])].join(" ");
}

function envKeys(tr: McpTransport): string[] {
  if (tr.kind === "stdio") {
    return Object.entries(tr.env ?? {})
      .filter(([, v]) => v)
      .map(([k]) => k);
  }
  return (tr.headers ?? []).filter((h) => h.includes("••••")).map((h) => h.split(":")[0].trim());
}

function monogram(name: string): string {
  const ascii = name.replace(/[^A-Za-z0-9]/g, "");
  if (ascii.length >= 2) return ascii.slice(0, 2).toUpperCase();
  return name.slice(0, 1);
}

export default function Marketplace({ onClose, inline }: { onClose: () => void; inline?: boolean }) {
  const [market, setMarket] = useState<McpMarket | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [q, setQ] = useState("");
  const [cat, setCat] = useState("all");
  /** 正在进行的异步操作，key 是条目/插件的 id，用来禁用按钮并显示进度 */
  const [busy, setBusy] = useState<string | null>(null);
  /** 展开输入表单的市场条目 */
  const [pending, setPending] = useState<string | null>(null);
  const [values, setValues] = useState<Record<string, string>>({});
  const [customOpen, setCustomOpen] = useState(false);

  const load = useCallback(async () => {
    try {
      setMarket(await api.mcpMarket());
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const run = async (key: string, fn: () => Promise<McpMarket>) => {
    setBusy(key);
    setErr(null);
    try {
      setMarket(await fn());
      // 插件装了/删了/探测到新工具，左侧「已安装插件」要跟着变。
      // 这里不发 React context：两个面板分属不同子树，一个 window 事件最省事。
      window.dispatchEvent(new CustomEvent("macrpa:mcp-changed"));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const installedIds = useMemo(
    () => new Set((market?.servers ?? []).map((s) => s.catalog_id ?? s.id)),
    [market]
  );

  const entries = useMemo(() => {
    const keyword = q.trim().toLowerCase();
    return (market?.entries ?? []).filter((e) => {
      if (cat !== "all" && e.category !== cat) return false;
      if (!keyword) return true;
      return (
        e.name.toLowerCase().includes(keyword) ||
        e.publisher.toLowerCase().includes(keyword) ||
        e.summary.toLowerCase().includes(keyword) ||
        e.tags.some((tag) => tag.toLowerCase().includes(keyword)) ||
        transportText(e.transport).toLowerCase().includes(keyword)
      );
    });
  }, [market, q, cat]);

  const startInstall = (entry: McpCatalogEntry) => {
    setPending(entry.id);
    setValues({});
  };

  const confirmInstall = async (entry: McpCatalogEntry) => {
    await run(`install:${entry.id}`, async () => {
      const next = await api.installMcpServer(entry.id, values);
      setPending(null);
      return next;
    });
  };

  return (
    <Sheet label={t("插件市场")} width={1060} onClose={onClose} rail={false} inline={inline}>
      <div className="topbar">
        <h1>{t("插件市场")}</h1>
        <span className="topbar-sub">{t("MCP · 给流程接上外部能力")}</span>
        <div className="spacer" />
        <Button
          size="sm"
          variant="outline"
          onClick={() => setCustomOpen((v) => !v)}
          title={t("手填命令或 URL，接自己写的 / 别人的 MCP 服务")}
        >
          <Icon name="plus" size={13} />
          {t("自定义服务")}
        </Button>
        <Button size="sm" variant="outline" onClick={load} disabled={busy === "reload"}>
          <Icon name="refresh" size={13} />
          {t("刷新")}
        </Button>
      </div>

      <div className="content">
        {err && (
          <Alert variant="warning" className="mb-3">
            <Icon name="alert" size={14} />
            <AlertDescription className="text-[12px] text-[var(--warn)]">{err}</AlertDescription>
          </Alert>
        )}

        {/* 运行时与概况 */}
        <Card className="mb-3 gap-0 py-0 shadow-none">
          <CardContent className="px-4 py-[13px]">
            <div className="row" style={{ gap: 26, flexWrap: "wrap" }}>
              <Metric
                label={t("Node.js（npx）")}
                value={market?.runtime.node ?? t("未安装")}
                ok={Boolean(market?.runtime.node)}
              />
              <Metric
                label={t("uv（uvx）")}
                value={market?.runtime.uv ?? t("未安装")}
                ok={Boolean(market?.runtime.uv)}
              />
              <Metric
                label={t("已安装插件")}
                value={String(market?.servers.length ?? 0)}
                ok={Boolean(market?.servers.length)}
              />
              <Metric
                label={t("可用工具")}
                value={String(
                  (market?.servers ?? []).reduce((n, s) => n + s.tools.length, 0)
                )}
                ok={Boolean((market?.servers ?? []).some((s) => s.tools.length))}
              />
              <div className="spacer" />
              <div className="faint tiny" style={{ maxWidth: 300, lineHeight: 1.6 }}>
                {t("MCP 服务是独立进程，MacRPA 通过 JSON-RPC 调它的工具。")}
                {" "}
                {t("没装 Node.js 时，带「需要 Node.js」标记的条目会跑不起来。")}
              </div>
            </div>
          </CardContent>
        </Card>

        {customOpen && (
          <CustomForm
            busy={busy === "custom"}
            onCancel={() => setCustomOpen(false)}
            onSubmit={(form) =>
              run("custom", async () => {
                const next = await api.addMcpServer(form);
                setCustomOpen(false);
                return next;
              })
            }
          />
        )}

        {/* 搜索与分类 */}
        <div className="row" style={{ gap: 8, margin: "4px 0 12px", flexWrap: "wrap" }}>
          <div className="market-search">
            <Icon name="search" size={13} />
            <Input
              className="h-[28px] flex-1 border-transparent bg-transparent px-0 hover:bg-transparent focus-visible:border-transparent focus-visible:bg-transparent focus-visible:ring-0"
              placeholder={t("搜插件、能力或命令…")}
              value={q}
              onChange={(e) => setQ(e.target.value)}
            />
            {q && (
              <Button
                size="icon-xs"
                variant="ghost"
                className="text-[var(--ink-3)] hover:text-[var(--ink)]"
                onClick={() => setQ("")}
              >
                <Icon name="x" size={12} />
              </Button>
            )}
          </div>
          <Tabs
            value={cat}
            onValueChange={setCat}
            activationMode="manual"
            className="w-auto"
          >
            <TabsList className="h-[30px] gap-[2px] rounded-[10px] bg-[var(--panel-3)] p-[2px]">
              {MCP_CATEGORIES.map((c) => (
                <TabsTrigger
                  key={c.key}
                  value={c.key}
                  className="h-[26px] flex-none rounded-[8px] px-[10px] text-[11.5px] text-[var(--ink-2)] hover:text-[var(--ink)] data-[state=active]:bg-white data-[state=active]:font-semibold data-[state=active]:text-[var(--ink)] data-[state=active]:shadow-[var(--shadow-1)]"
                >
                  {t(c.label)}
                </TabsTrigger>
              ))}
            </TabsList>
          </Tabs>
        </div>

        {/* 市场卡片 */}
        {entries.length === 0 ? (
          <div className="empty" style={{ padding: 28 }}>
            {t("没有匹配的插件。换个关键词，或者用「自定义服务」接自己的 MCP。")}
          </div>
        ) : (
          <div className="market-grid">
            {entries.map((entry) => {
              const installed = installedIds.has(entry.id);
              const working = busy === `install:${entry.id}`;
              return (
                <Card
                  key={entry.id}
                  className="gap-[9px] p-[14px] shadow-none hover:border-[var(--line-2)] hover:shadow-[var(--shadow-2)]"
                >
                  <div className="market-card-head">
                    {/* 首字母方块只留一点点分类色做底，字一律用墨色。
                        原来七个分类七种高饱和色的文字挤在三列里，
                        整屏像调色板，反而没人分得清哪个是"文件"哪个是"开发"。 */}
                    <div
                      className="market-mono"
                      style={{ background: `${CAT_COLOR[entry.category] ?? "#667085"}12` }}
                      title={t(CAT_LABEL[entry.category] ?? entry.category)}
                    >
                      {monogram(entry.name)}
                    </div>
                    <div style={{ minWidth: 0 }}>
                      <div className="row" style={{ gap: 6 }}>
                        <span className="market-name">{t(entry.name)}</span>
                        {!entry.ready && (
                          <Badge
                            variant="secondary"
                            className="h-5 gap-1.5 bg-[var(--warn-soft)] px-2 text-[11px] text-[var(--warn)]"
                            title={t(RUNTIME_LABEL[entry.runtime] ?? entry.runtime)}
                          >
                            <span className="dot" />
                            {t(RUNTIME_LABEL[entry.runtime] ?? entry.runtime)}
                          </Badge>
                        )}
                      </div>
                      <div className="faint tiny">{entry.publisher}</div>
                    </div>
                    <div className="spacer" />
                    {installed ? (
                      <Badge
                        variant="secondary"
                        className="h-5 gap-1.5 bg-[var(--ok-soft)] px-2 text-[11px] text-[var(--ok)]"
                      >
                        <span className="dot" />
                        {t("已安装")}
                      </Badge>
                    ) : pending === entry.id ? (
                      <Button size="sm" variant="outline" onClick={() => setPending(null)}>
                        {t("取消")}
                      </Button>
                    ) : (
                      /* 安装是次级动作：卡片本身才是这一屏的主体，
                         七个实心蓝按钮会把"看目录"变成"点安装"。 */
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={() => startInstall(entry)}
                        disabled={working}
                      >
                        {working ? t("安装中…") : t("安装")}
                      </Button>
                    )}
                  </div>

                  <p className="market-summary">{t(entry.summary)}</p>

                  <div className="row" style={{ gap: 5, flexWrap: "wrap" }}>
                    {entry.tags.map((tag) => (
                      <Badge
                        variant="secondary"
                        key={tag}
                        className="h-[19px] rounded-full px-[7px] text-[10.5px] font-medium"
                      >
                        {t(tag)}
                      </Badge>
                    ))}
                    {entry.runtime && (
                      <Badge
                        variant="outline"
                        className="h-[19px] rounded-full px-[7px] text-[10.5px] font-medium text-[var(--ink-3)]"
                      >
                        {entry.runtime === "uv" ? "uvx" : "npx"}
                      </Badge>
                    )}
                  </div>

                  <details className="market-detail">
                    <summary>{t("查看启动命令")}</summary>
                    <div className="mono market-cmd">{transportText(entry.transport)}</div>
                    <div className="faint tiny" style={{ marginTop: 4 }}>
                      {t("来自")} {entry.homepage}
                    </div>
                  </details>

                  {pending === entry.id && (
                    <div className="market-form">
                      {entry.inputs.length === 0 ? (
                        <div className="small muted">
                          {t("这个插件不需要额外配置，确认即可安装。")}
                        </div>
                      ) : (
                        entry.inputs.map((i) => (
                          <div className="field" key={i.key}>
                            <Label className="field-label text-[11.5px]" htmlFor={`mcp-${i.key}`}>
                              {t(i.label)}
                              {i.required && (
                                <span style={{ color: "var(--danger)" }}> *</span>
                              )}
                            </Label>
                            <Input
                              id={`mcp-${i.key}`}
                              type={i.secret ? "password" : "text"}
                              placeholder={i.placeholder ? t(i.placeholder) : undefined}
                              value={values[i.key] ?? ""}
                              onChange={(e) =>
                                setValues((v) => ({ ...v, [i.key]: e.target.value }))
                              }
                            />
                            {i.hint && <span className="field-hint">{t(i.hint)}</span>}
                          </div>
                        ))
                      )}
                      <div className="row" style={{ gap: 8 }}>
                        <Button
                          size="sm"
                          onClick={() => confirmInstall(entry)}
                          disabled={working}
                        >
                          {working ? t("安装并试连…") : t("确认安装")}
                        </Button>
                        <span className="faint tiny">
                          {t("装完会立刻试连一次（首次可能要下载依赖，请稍等）")}
                        </span>
                      </div>
                    </div>
                  )}
                </Card>
              );
            })}
          </div>
        )}

        {/* 已安装 */}
        <Card className="mt-[18px] gap-0 py-0 shadow-none">
          <CardHeader className={HEAD_CLS}>
            <CardTitle className={TITLE_CLS}>
              {t("已安装")}
            </CardTitle>
            <span className="faint tiny">
              {t("{n} 个 · 关掉的不会出现在流程节点里", { n: market?.servers.length ?? 0 })}
            </span>
            <div className="spacer" />
            <span className="faint tiny">{t("在画布上加「插件调用」节点即可使用")}</span>
          </CardHeader>

          {(market?.servers.length ?? 0) === 0 ? (
            <CardContent className="p-0">
              <div className="empty" style={{ padding: 26 }}>
                {t("还没有安装任何插件。建议先装「Everything（自测）」——")}
                {" "}
                {t("它是官方测试服务，能确认这台机器上的 MCP 链路是通的。")}
              </div>
            </CardContent>
          ) : (
            <CardContent className="p-0">
              <div className="col" style={{ gap: 0 }}>
                {market!.servers.map((s) => (
                  <ServerRow
                    key={s.id}
                    server={s}
                    busy={busy === `probe:${s.id}`}
                    onProbe={() => run(`probe:${s.id}`, () => api.probeMcpServer(s.id))}
                    onToggle={() =>
                      run(`toggle:${s.id}`, () => api.setMcpEnabled(s.id, !s.enabled))
                    }
                    onRemove={() =>
                      run(`remove:${s.id}`, () => api.removeMcpServer(s.id))
                    }
                  />
                ))}
              </div>
            </CardContent>
          )}
        </Card>
      </div>
    </Sheet>
  );
}

function Metric({ label, value, ok }: { label: string; value: string; ok: boolean }) {
  return (
    <div>
      <div className="muted tiny">{label}</div>
      <div
        className="row"
        style={{ gap: 5, marginTop: 2, fontSize: 14, fontWeight: 600 }}
        title={value}
      >
        <span className={`dot ${ok ? "dot-ok" : "dot-muted"}`} />
        <span
          style={{
            maxWidth: 190,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
          }}
        >
          {value}
        </span>
      </div>
    </div>
  );
}

function ServerRow({
  server,
  busy,
  onProbe,
  onToggle,
  onRemove,
}: {
  server: McpServer;
  busy: boolean;
  onProbe: () => void;
  onToggle: () => void;
  onRemove: () => void;
}) {
  const [open, setOpen] = useState(false);
  const keys = envKeys(server.transport);
  const connected = !server.last_error && server.tools.length > 0;

  return (
    <div className="market-row">
      <div className="row" style={{ gap: 10, minWidth: 0 }}>
        <Switch
          checked={server.enabled}
          onCheckedChange={() => onToggle()}
          title={server.enabled ? t("点击停用") : t("点击启用")}
        />
        <div style={{ minWidth: 0 }}>
          <div className="row" style={{ gap: 6 }}>
            <span className="market-name" style={{ fontSize: 12.5 }}>
              {t(server.name)}
            </span>
            <span className="mono faint tiny">{server.id}</span>
            {server.enabled ? (
              connected ? (
                <Badge
                  variant="secondary"
                  className="h-5 gap-1.5 bg-[var(--ok-soft)] px-2 text-[11px] text-[var(--ok)]"
                >
                  <span className="dot" />
                  {t("已连接")}
                </Badge>
              ) : server.last_error ? (
                <Badge
                  variant="secondary"
                  className="h-5 gap-1.5 bg-[var(--danger-soft)] px-2 text-[11px] text-[var(--danger)]"
                  title={server.last_error}
                >
                  <span className="dot" />
                  {t("连接失败")}
                </Badge>
              ) : (
                <Badge variant="secondary" className="h-5 gap-1.5 px-2 text-[11px]">
                  <span className="dot" />
                  {t("未测试")}
                </Badge>
              )
            ) : (
              <Badge variant="secondary">{t("已停用")}</Badge>
            )}
          </div>
          <div className="mono faint tiny market-cmd" style={{ marginTop: 2 }}>
            {transportText(server.transport)}
          </div>
        </div>
      </div>

      <div className="spacer" />

      <div className="row" style={{ gap: 6 }}>
        {server.tools.length > 0 && (
          <Button size="sm" variant="ghost" onClick={() => setOpen((v) => !v)}>
            {t("{n} 个工具", { n: server.tools.length })} {open ? "▴" : "▾"}
          </Button>
        )}
        <Button size="sm" variant="outline" onClick={onProbe} disabled={busy}>
          {busy ? t("连接中…") : server.tools.length ? t("重新测试") : t("测试连接")}
        </Button>
        <Button
          size="icon-sm"
          variant="ghost"
          className="text-[var(--ink-3)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
          onClick={onRemove}
          title={t("卸载")}
        >
          <Icon name="trash" size={13} />
        </Button>
      </div>

      {(open || server.last_error) && (
        <div className="market-row-detail">
          {server.last_error && (
            <Alert variant="warning" className="mb-2">
              <Icon name="alert" size={14} />
              <AlertDescription
                className="text-[12px] whitespace-pre-wrap text-[var(--warn)]"
              >
                {server.last_error}
              </AlertDescription>
            </Alert>
          )}

          {server.tools.length > 0 && (
            <>
              <div className="faint tiny" style={{ marginBottom: 5 }}>
                {server.server_name || server.id}
                {server.server_version ? ` · ${server.server_version}` : ""} · {t("协议")}{" "}
                {server.protocol_version || "?"}
                {server.probed_at ? ` · ${server.probed_at} ${t("探测")}` : ""}
                {server.probe_ms ? ` · ${server.probe_ms} ms` : ""}
              </div>
              <div className="row" style={{ gap: 5, flexWrap: "wrap" }}>
                {server.tools.map((tool) => (
                  <Badge
                    variant="secondary"
                    key={tool.name}
                    title={tool.description}
                    className="h-[19px] rounded-full px-[7px] text-[10.5px] font-medium"
                  >
                    {tool.name}
                  </Badge>
                ))}
              </div>
            </>
          )}

          {keys.length > 0 && (
            <div className="faint tiny" style={{ marginTop: 8 }}>
              {t("凭据已保存（不回显）：")}{keys.join(t("、"))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function CustomForm({
  busy,
  onSubmit,
  onCancel,
}: {
  busy: boolean;
  onCancel: () => void;
  onSubmit: (form: {
    name: string;
    kind: "stdio" | "http";
    command: string;
    args: string;
    env: string;
    url: string;
    headers: string;
  }) => void;
}) {
  const [kind, setKind] = useState<"stdio" | "http">("stdio");
  const [name, setName] = useState("");
  const [command, setCommand] = useState("");
  const [args, setArgs] = useState("");
  const [env, setEnv] = useState("");
  const [url, setUrl] = useState("");
  const [headers, setHeaders] = useState("");
  const [local, setLocal] = useState<string | null>(null);

  const submit = () => {
    if (!name.trim()) {
      setLocal(t("给这个插件起个名字"));
      return;
    }
    if (kind === "stdio" && !command.trim()) {
      setLocal(t("没有填启动命令（例如 npx / uvx）"));
      return;
    }
    if (kind === "http" && !/^https?:\/\//.test(url.trim())) {
      setLocal(t("远端 MCP 地址必须以 http:// 或 https:// 开头"));
      return;
    }
    setLocal(null);
    onSubmit({ name, kind, command, args, env, url, headers });
  };

  return (
    <Card className="mb-3 gap-0 py-0 shadow-none">
      <CardHeader className={HEAD_CLS}>
        <CardTitle className={TITLE_CLS}>
          {t("自定义 MCP 服务")}
        </CardTitle>
        <span className="faint tiny">
          {t("自己写的或别人的服务都能接：本地命令走 stdio，远端填 URL")}
        </span>
      </CardHeader>
      <CardContent className="p-4">
        <div className="row" style={{ gap: 10, alignItems: "flex-end" }}>
          <div className="field" style={{ flex: "0 0 200px", margin: 0 }}>
            <Label className="field-label text-[11.5px]" htmlFor="mcp-custom-name">
              {t("名称")}
            </Label>
            <Input
              id="mcp-custom-name"
              placeholder={t("我的知识库")}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </div>
          <div className="field" style={{ flex: "0 0 150px", margin: 0 }}>
            <Label className="field-label text-[11.5px]">{t("传输方式")}</Label>
            <Select
              value={kind}
              onValueChange={(v) => setKind(v as "stdio" | "http")}
            >
              <SelectTrigger className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="stdio">{t("本地命令（stdio）")}</SelectItem>
                <SelectItem value="http">{t("远端地址（HTTP）")}</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div className="spacer" />
          <Button size="sm" variant="outline" onClick={onCancel}>
            {t("取消")}
          </Button>
          <Button size="sm" onClick={submit} disabled={busy}>
            {busy ? t("添加并试连…") : t("添加")}
          </Button>
        </div>

        {kind === "stdio" ? (
          <div className="grid grid-2" style={{ marginTop: 12 }}>
            <div className="field" style={{ margin: 0 }}>
              <Label className="field-label text-[11.5px]" htmlFor="mcp-custom-command">
                {t("启动命令")}
              </Label>
              <Input
                id="mcp-custom-command"
                className="mono"
                placeholder="npx"
                value={command}
                onChange={(e) => setCommand(e.target.value)}
              />
            </div>
            <div className="field" style={{ margin: 0 }}>
              <Label className="field-label text-[11.5px]" htmlFor="mcp-custom-args">
                {t("参数（空格分隔）")}
              </Label>
              <Input
                id="mcp-custom-args"
                className="mono"
                placeholder="-y @your/mcp-server"
                value={args}
                onChange={(e) => setArgs(e.target.value)}
              />
            </div>
            <div className="field" style={{ margin: 0, gridColumn: "1 / -1" }}>
              <Label className="field-label text-[11.5px]" htmlFor="mcp-custom-env">
                {t("环境变量（每行一个 KEY=VALUE）")}
              </Label>
              <Textarea
                id="mcp-custom-env"
                className="mono"
                rows={3}
                placeholder="API_KEY=xxx"
                value={env}
                onChange={(e) => setEnv(e.target.value)}
              />
              <span className="field-hint">
                {t("密钥存本机配置文件（0600），不会写进流程文件，界面也不回显")}
              </span>
            </div>
          </div>
        ) : (
          <div className="grid grid-2" style={{ marginTop: 12 }}>
            <div className="field" style={{ margin: 0, gridColumn: "1 / -1" }}>
              <Label className="field-label text-[11.5px]" htmlFor="mcp-custom-url">
                {t("MCP 端点")}
              </Label>
              <Input
                id="mcp-custom-url"
                className="mono"
                placeholder="https://example.com/mcp"
                value={url}
                onChange={(e) => setUrl(e.target.value)}
              />
            </div>
            <div className="field" style={{ margin: 0, gridColumn: "1 / -1" }}>
              <Label className="field-label text-[11.5px]" htmlFor="mcp-custom-headers">
                {t("请求头（每行一个 Name: Value）")}
              </Label>
              <Textarea
                id="mcp-custom-headers"
                className="mono"
                rows={2}
                placeholder="Authorization: Bearer xxx"
                value={headers}
                onChange={(e) => setHeaders(e.target.value)}
              />
            </div>
          </div>
        )}

        {local && (
          <Alert variant="warning" className="mt-2.5">
            <Icon name="alert" size={14} />
            <AlertDescription className="text-[12px] text-[var(--warn)]">{local}</AlertDescription>
          </Alert>
        )}
      </CardContent>
    </Card>
  );
}
