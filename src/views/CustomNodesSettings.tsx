/**
 * 设置 → 自定义节点。
 *
 * 这一页的形态是**一个 JSON 编辑器 + 一个节点列表**，不是一堆表单：
 * 清单要能被复制给别人（"我这个 ERP 节点送你"），也必须能被版本控制，
 * 所以"文件就是真相"，界面只是它的一个视图。
 *
 * 保存走的是 Rust 的 `custom_node::parse`：**解析不过就整份拒绝**，
 * 原来那份不会被覆盖。错误信息原样显示在编辑器下面——包括"第几条、
 * 哪个字段、为什么不行"，因为清单是手写的，含糊的报错等于让人猜。
 */

import { useEffect, useState } from "react";
import { api, errText } from "../lib/api";
import { reloadCustomNodes } from "../lib/customNodes";
import { useI18n } from "../lib/i18n";
import type { CustomNodesView } from "../lib/types";
import Icon from "../components/Icon";
import { askConfirm } from "../components/Confirm";
import { Alert } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Textarea } from "@/components/ui/textarea";

/** 新手引导用的示例：故意同时用到「字段引用」和「存到变量」两个概念 */
const SAMPLE = `[
  {
    "id": "erp_stock",
    "label": "查 ERP 库存",
    "category": "tool",
    "description": "按商品编码查库存",
    "fields": [
      { "key": "sku", "label": "商品编码", "required": true },
      { "key": "out", "label": "存到变量", "default": "stock" }
    ],
    "exec": {
      "kind": "shell",
      "program": "/usr/bin/curl",
      "args": ["-s", "https://erp.example.com/stock?sku=$sku"],
      "into": "$out"
    }
  }
]`;

export default function CustomNodesSettings() {
  const { t } = useI18n();
  const [view, setView] = useState<CustomNodesView | null>(null);
  const [draft, setDraft] = useState("");
  const [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [tested, setTested] = useState<{ id: string; text: string } | null>(null);

  const apply = (v: CustomNodesView) => {
    setView(v);
    setDraft(v.raw);
    setDirty(false);
  };

  useEffect(() => {
    api
      .customNodesView()
      .then(apply)
      .catch((e) => setErr(errText(e)));
  }, []);

  const save = async () => {
    setBusy("save");
    setErr(null);
    setNote(null);
    try {
      const next = await api.customNodesSave(draft);
      apply(next);
      // 面板里要立刻出现 / 消失，否则用户会以为没保存上
      await reloadCustomNodes();
      setNote(t("已保存，节点面板里已更新"));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const reload = async () => {
    setBusy("reload");
    setErr(null);
    setNote(null);
    try {
      apply(await api.customNodesView());
      await reloadCustomNodes();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  /** 格式化只在能解析时生效：解析不了就保留原文，别把用户写坏的东西再改一遍 */
  const format = () => {
    setErr(null);
    setNote(null);
    try {
      setDraft(JSON.stringify(JSON.parse(draft || "[]"), null, 2));
      setDirty(true);
    } catch (e) {
      setErr(`${t("不是合法 JSON")}：${errText(e)}`);
    }
  };

  const insertSample = () => {
    setErr(null);
    setNote(null);
    // 已经有内容就追加一条，别把用户写的东西冲掉
    let next = SAMPLE;
    if (draft.trim()) {
      try {
        const cur = JSON.parse(draft);
        const add = JSON.parse(SAMPLE);
        next = JSON.stringify(
          Array.isArray(cur) ? [...cur, ...add] : { nodes: [...(cur.nodes ?? []), ...add] },
          null,
          2
        );
      } catch {
        setErr(t("当前内容不是合法 JSON，先修好再插入示例"));
        return;
      }
    }
    setDraft(next);
    setDirty(true);
  };

  const test = async (id: string) => {
    setBusy(`test:${id}`);
    setErr(null);
    setTested(null);
    try {
      const text = await api.customNodesTest(id);
      setTested({ id, text });
    } catch (e) {
      setTested({ id, text: `✗ ${errText(e)}` });
    } finally {
      setBusy(null);
    }
  };

  /**
   * 删掉一条自定义节点。
   *
   * 清单就是真相，所以删除也走"改 JSON → 同一条保存校验路径"：
   * 从当前草稿里过滤掉这个 id，再交给 Rust 复核。JSON 已经写坏时不动手，
   * 免得把用户没保存修好的内容一起冲掉。
   */
  const removeNode = async (n: { id: string; label: string }) => {
    const ok = await askConfirm(
      t("确定删除自定义节点「{name}」？保存后左侧节点面板里也会消失。", { name: n.label }),
      { ok: t("删除") }
    );
    if (!ok) return;
    setBusy(`del:${n.id}`);
    setErr(null);
    setNote(null);
    setTested(null);
    try {
      const cur = JSON.parse(draft || "[]") as
        | { id?: string }[]
        | { nodes?: { id?: string }[] };
      const nextRaw = Array.isArray(cur)
        ? JSON.stringify(
            cur.filter((x) => x?.id !== n.id),
            null,
            2
          )
        : JSON.stringify(
            {
              ...cur,
              nodes: (cur.nodes ?? []).filter((x) => x?.id !== n.id),
            },
            null,
            2
          );
      apply(await api.customNodesSave(nextRaw));
      await reloadCustomNodes();
      setNote(t("已删除，节点面板里已更新"));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
          {t("自定义节点")}
        </CardTitle>
        <div className="spacer" />
        <Button variant="outline" size="sm" onClick={insertSample}>
          {t("插入示例")}
        </Button>
        <Button variant="outline" size="sm" onClick={format} disabled={busy !== null}>
          {t("格式化")}
        </Button>
        <Button variant="outline" size="sm" onClick={reload} disabled={busy !== null}>
          {t("重新加载")}
        </Button>
        <Button size="sm" onClick={save} disabled={busy !== null || !dirty}>
          {busy === "save" ? t("保存中…") : t("保存")}
        </Button>
      </CardHeader>
      <CardContent className="border-t border-border px-4 py-4">
        <div className="muted small" style={{ lineHeight: 1.8, marginBottom: 10 }}>
          {t(
            "这里定义的节点会出现在左侧「扩展」分类里，用法和内置节点完全一样。清单只描述三件事：面板上长什么样（label / category / fields）、跑起来做什么（exec：shell 跑命令 / http 打接口 / mcp 调插件）、哪些字段必填。"
          )}
          <br />
          {t(
            "字段值里可以写 $变量（流程变量）和 $字段名（这个节点上填的值）；exec.into 写结果存到哪个变量，比如 $out 表示「用字段 out 里填的名字」。清单里不要放密码和 token——它会跟着导出、分享一起泄露。"
          )}
        </div>

        {view && (
          <div className="muted font-mono text-[11px]" style={{ marginBottom: 8 }}>
            {view.path}
          </div>
        )}

        <Textarea
          className="field-sizing-fixed min-h-[280px] w-full resize-y font-mono text-[12px] leading-[1.6] md:text-[12px]"
          value={draft}
          spellCheck={false}
          onChange={(e) => {
            setDraft(e.target.value);
            setDirty(true);
          }}
          placeholder={SAMPLE}
        />

        {err && (
          <Alert variant="destructive" className="mt-2.5">
            <Icon name="alert" size={14} />
            <div
              className="max-h-[200px] overflow-auto whitespace-pre-wrap font-mono text-[12px]"
            >
              {err}
            </div>
          </Alert>
        )}
        {note && (
          <Alert variant="success" className="mt-2.5">
            <Icon name="check" size={14} />
            <div className="text-[12px]">{note}</div>
          </Alert>
        )}

        <div style={{ marginTop: 16 }}>
          <div className="muted small" style={{ marginBottom: 6 }}>
            {t("已生效的节点（{n} 个）", { n: String(view?.nodes.length ?? 0) })}
          </div>
          {(view?.nodes.length ?? 0) === 0 && (
            <div className="muted small">
              {t("还没有自定义节点。点「插入示例」看一眼长什么样，改成自己的再保存。")}
            </div>
          )}
          {(view?.nodes ?? []).map((n) => (
            <div
              key={n.id}
              className="row border-t border-border"
              style={{
                padding: "10px 0",
                alignItems: "flex-start",
                gap: 8,
              }}
            >
              <div style={{ flex: 1, minWidth: 0 }}>
                <div style={{ fontWeight: 500 }}>
                  {n.label}
                  <span className="muted ml-2 font-mono text-[11px]">{n.id}</span>
                  {n.destructive && (
                    <Badge variant="secondary" className="ml-2">
                      {t("写操作")}
                    </Badge>
                  )}
                </div>
                <div className="muted text-[11px]" style={{ marginTop: 3 }}>
                  {n.description?.trim() || `${n.exec.kind}`}
                  {(n.fields?.length ?? 0) > 0 && (
                    <>
                      {" · "}
                      {t("{n} 个字段", { n: String(n.fields?.length ?? 0) })}
                    </>
                  )}
                </div>
                {tested?.id === n.id && (
                  <div
                    className="mt-1.5 whitespace-pre-wrap font-mono text-[11px]"
                    style={{
                      color: tested.text.startsWith("✗") ? "var(--danger)" : "var(--ok)",
                    }}
                  >
                    {tested.text}
                  </div>
                )}
              </div>
              <Button
                variant="outline"
                size="sm"
                onClick={() => test(n.id)}
                disabled={busy !== null}
                title={t("用默认值跑一次，看命令 / 接口通不通")}
              >
                <Icon name="play" size={12} />
                {busy === `test:${n.id}` ? t("试跑中…") : t("试跑")}
              </Button>
              <Button
                variant="outline"
                size="sm"
                className="text-[var(--danger)] hover:border-[var(--danger)] hover:text-[var(--danger)]"
                onClick={() => removeNode(n)}
                disabled={busy !== null}
                title={t("从清单里删掉这个节点，保存后节点面板同步消失")}
              >
                <Icon name="trash" size={12} />
                {busy === `del:${n.id}` ? t("删除中…") : t("删除")}
              </Button>
            </div>
          ))}
        </div>
      </CardContent>
    </Card>
  );
}
