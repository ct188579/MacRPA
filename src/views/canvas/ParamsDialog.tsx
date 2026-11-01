/**
 * 流程入参编辑器。
 *
 * 入参让一条流程像函数：声明"要什么"，手动运行时弹窗填、定时任务用默认值、
 * webhook / macrpa:// 链接按名注入。编辑器就是一张小表——名字、说明、
 * 默认值、必填——存在流程 JSON 的 `variables` 里，不单独设文件。
 */

import { useState } from "react";
import Sheet from "../../components/Sheet";
import Icon from "../../components/Icon";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Checkbox } from "@/components/ui/checkbox";
import { t } from "../../lib/i18n";
import type { FlowParam } from "../../lib/types";

const NAME_RE = /^[a-z_][a-z0-9_]*$/;

interface Props {
  params: FlowParam[];
  onClose: (next: FlowParam[] | null) => void;
}

export default function ParamsDialog({ params, onClose }: Props) {
  const [rows, setRows] = useState<FlowParam[]>(params);
  const [err, setErr] = useState<string | null>(null);

  const update = (i: number, patch: Partial<FlowParam>) => {
    setRows((rs) => rs.map((r, k) => (k === i ? { ...r, ...patch } : r)));
  };

  const add = () => {
    setRows((rs) => [
      ...rs,
      { name: `param_${rs.length + 1}`, value: "", description: "", required: false },
    ]);
  };

  const done = () => {
    // 保存前把关：名字写进流程文件还要变成 $变量，不合规则的后面没法引用
    const seen = new Set<string>();
    for (const r of rows) {
      const name = r.name.trim();
      if (!name) {
        setErr(t("有入参没填名字"));
        return;
      }
      if (!NAME_RE.test(name)) {
        setErr(
          t("名字「{name}」只能用小写字母、数字、下划线，且不能以数字开头", { name })
        );
        return;
      }
      if (seen.has(name)) {
        setErr(t("入参「{name}」重复了", { name }));
        return;
      }
      seen.add(name);
    }
    onClose(rows.map((r) => ({ ...r, name: r.name.trim() })));
  };

  return (
    <Sheet label={t("流程入参")} width={720} onClose={() => onClose(null)}>
      <div className="topbar">
        <h1>{t("流程入参")}</h1>
        <span className="topbar-sub">
          {t(
            "运行时作为 $变量 注入：手动运行弹窗填，定时任务用默认值，webhook 与链接按名传"
          )}
        </span>
        <div className="spacer" />
        <Button size="sm" variant="outline" onClick={add}>
          <Icon name="plus" size={12} />
          {t("添加入参")}
        </Button>
      </div>
      <div className="content">
        <div className="col" style={{ gap: 10 }}>
        {rows.length === 0 && (
          <div className="muted small" style={{ padding: "6px 0" }}>
            {t("还没有入参。比如「要处理哪个文件夹」「搜什么关键词」，填进来这条流程就能被反复复用。")}
          </div>
        )}
        {rows.map((r, i) => (
          <div
            key={i}
            className="row border-b border-border py-2"
            style={{ gap: 8, alignItems: "flex-end" }}
          >
            <label className="field" style={{ flex: "0 0 160px" }}>
              <span className="field-label">{t("变量名")}</span>
              <Input
                className="font-mono text-[12px]"
                value={r.name}
                placeholder="city"
                onChange={(e) => update(i, { name: e.target.value })}
              />
            </label>
            <label className="field" style={{ flex: 1 }}>
              <span className="field-label">{t("说明（界面标签）")}</span>
              <Input
                value={r.description ?? ""}
                placeholder={t("要处理哪个城市")}
                onChange={(e) => update(i, { description: e.target.value })}
              />
            </label>
            <label className="field" style={{ flex: "0 0 160px" }}>
              <span className="field-label">{t("默认值")}</span>
              <Input
                value={typeof r.value === "string" ? r.value : JSON.stringify(r.value ?? "")}
                onChange={(e) => update(i, { value: e.target.value })}
              />
            </label>
            <label className="field field-inline" style={{ flex: "0 0 auto", paddingBottom: 8 }}>
              <Checkbox
                checked={r.required === true}
                onCheckedChange={(v) => update(i, { required: v === true })}
              />
              <span className="field-label" style={{ margin: 0 }}>
                {t("必填")}
              </span>
            </label>
            <Button
              size="icon-sm"
              variant="ghost"
              style={{ marginBottom: 4 }}
              title={t("删除这个入参")}
              onClick={() => setRows((rs) => rs.filter((_, k) => k !== i))}
            >
              <Icon name="trash" size={12} />
            </Button>
          </div>
        ))}

        {err && (
          <div className="small text-destructive">
            {err}
          </div>
        )}

        <div className="row" style={{ justifyContent: "flex-end", gap: 8 }}>
          <Button variant="outline" onClick={() => onClose(null)}>
            {t("取消")}
          </Button>
          <Button onClick={done}>
            {t("确定")}
          </Button>
        </div>
        </div>
      </div>
    </Sheet>
  );
}
