import { useEffect, useMemo, useRef, useState } from "react";
import { motion } from "motion/react";
import { pinyinIndex } from "../lib/pinyin";
import { useI18n } from "../lib/i18n";
import { errText } from "../lib/api";
import type { TemplateMeta } from "../lib/types";
import Icon from "../components/Icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

interface Props {
  /** 官方模板（后端内置） */
  templates: TemplateMeta[];
  /** 用官方模板新建一条流程 */
  onUseTemplate: (id: string) => void;
  /** 导入 JSON：拿到文件文本，交给上层调后端 */
  onImport: (json: string) => void;
  onClose: () => void;
  /** 当前画布上打开的流程；没有流程时只能看不能存 */
  currentFlow: { id: string; name: string } | null;
  /** 把当前流程另存为模板；成功后由上层刷新列表 */
  onCreateTemplate: (name: string, description: string) => Promise<void>;
}

/**
 * 模板库（主区域视图）。
 *
 * 只有**官方模板**这一栏了：自己的流程都在侧边栏的目录树里，
 * 而且那边能右键新建 / 重命名 / 拷贝粘贴 / 删除——把同一棵树再放进这里当
 * 「我的模板」，等于让人在两个地方做同一件事，还都不好做。
 * 这里就专心当"开箱能跑的示例"目录。
 */
export default function TemplateLibrary({
  templates,
  onUseTemplate,
  onImport,
  onClose,
  currentFlow,
  onCreateTemplate,
}: Props) {
  const { t } = useI18n();
  const [q, setQ] = useState("");
  /* 搜索框原来挂着一个 inputRef（只写不读）。换成 shadcn <Input> 后它不再转发
     ref（React 18 下函数组件收 ref 只会打警告），这个死引用就去掉了——搜索框
     本来就靠 autoFocus 获得焦点，行为不变。 */
  const fileRef = useRef<HTMLInputElement>(null);

  // 「创建模板」弹层：名称默认沿用当前流程名，改一下就能存
  const [creating, setCreating] = useState(false);
  const [draftName, setDraftName] = useState("");
  const [draftDesc, setDraftDesc] = useState("");
  const [saving, setSaving] = useState(false);
  const [saveErr, setSaveErr] = useState<string | null>(null);

  const builtinCount = templates.filter((x) => !x.id.startsWith("user:")).length;

  const openCreate = () => {
    if (!currentFlow) return;
    setDraftName(currentFlow.name);
    setDraftDesc("");
    setSaveErr(null);
    setCreating(true);
  };

  const submitCreate = async () => {
    const name = draftName.trim();
    if (!name) {
      setSaveErr(t("模板名称不能为空"));
      return;
    }
    setSaving(true);
    try {
      await onCreateTemplate(name, draftDesc.trim());
      setCreating(false);
    } catch (e) {
      setSaveErr(errText(e));
    } finally {
      setSaving(false);
    }
  };

  const keyword = q.trim().toLowerCase();
  const match = (name: string, desc: string) => {
    if (!keyword) return true;
    if (name.toLowerCase().includes(keyword) || desc.toLowerCase().includes(keyword)) return true;
    const py = pinyinIndex(name);
    return py.full.includes(keyword) || py.initials.includes(keyword);
  };

  const tplHits = useMemo(
    () => templates.filter((t) => match(t.name, t.description)),
    [templates, keyword]
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // 弹层开着时 Esc 只关弹层，别把整个模板库一起关掉
      if (e.key === "Escape" && !creating) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, creating]);

  return (
    /* 主区域视图：铺满 .main-view，头部 / 搜索 / 卡片网格 / 页脚结构不变。 */
    <motion.section
      aria-label={t("模板库")}
      className="templates-view flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--panel)]"
      initial={{ opacity: 0, scale: 0.99 }}
      animate={{ opacity: 1, scale: 1 }}
      transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
    >
          <div className="lib-head templates-head">
            <Icon name="layers" size={15} />
            <span className="text-[15px] font-semibold tracking-[-0.1px]">{t("模板库")}</span>
            <span className="faint tiny">{t("官方 {n} 条", { n: builtinCount })}</span>
            <div className="spacer" />
            {/* 用隐藏的 file input 而不是系统对话框插件：导入只需要一个文件选择，
                为它引 tauri-plugin-dialog 不值得（导出则直接写 ~/Downloads）。 */}
            <input
              ref={fileRef}
              type="file"
              accept=".json,application/json"
              hidden
              onChange={async (e) => {
                const file = e.target.files?.[0];
                // 清掉 value：否则连续导入同一个文件不会再触发 change
                e.target.value = "";
                if (!file) return;
                onImport(await file.text());
              }}
            />
            <Button size="sm" variant="outline" onClick={() => fileRef.current?.click()}>
              <Icon name="upload" size={12} />
              {t("导入 JSON")}
            </Button>
            {/* 关闭入口留给 Esc / 左侧导航；这里换成更有用的动作：
                把画布上正在编辑的流程另存为模板 */}
            <Button
              size="sm"
              variant="secondary"
              onClick={openCreate}
              disabled={!currentFlow}
              title={
                currentFlow
                  ? t("把当前流程「{name}」另存为模板", { name: currentFlow.name })
                  : t("先在画布打开一条流程，再另存为模板")
              }
            >
              <Icon name="plus" size={12} />
              {t("创建模板")}
            </Button>
          </div>

          <div className="lib-search">
            <span className="palette-search-icon">
              <Icon name="search" size={12} />
            </span>
            <Input
              className="pl-[30px]"
              autoFocus
              placeholder={t("搜索官方模板…（支持拼音 / 首字母）")}
              value={q}
              onChange={(e) => setQ(e.target.value)}
            />
          </div>

          <div className="lib-tpl-grid">
            {tplHits.length === 0 ? (
              <div className="empty" style={{ padding: "34px 16px" }}>
                {t("没有匹配的模板")}
              </div>
            ) : (
              tplHits.map((tpl) => (
                <div key={tpl.id} className="lib-tpl">
                  <div className="lib-tpl-head">
                    <span className="lib-tpl-name">{tpl.name}</span>
                    <Badge variant="secondary">{tpl.category}</Badge>
                  </div>
                  <div className="lib-tpl-desc">{tpl.description}</div>
                  <div className="lib-tpl-foot">
                    <span className="faint tiny">{t("{n} 节点", { n: tpl.node_count })}</span>
                    {tpl.needs.length > 0 ? (
                      <span className="faint tiny" title={tpl.needs.join(" / ")}>
                        {t("· 需要 {name}", { name: tpl.needs[0] })}
                        {tpl.needs.length > 1 ? t(" 等 {n} 项", { n: tpl.needs.length }) : ""}
                      </span>
                    ) : (
                      <span className="faint tiny">{t("· 开箱即用")}</span>
                    )}
                    <div className="spacer" />
                    {/* 八张卡各挂一个实心主按钮等于"八件同等重要"，
                        反而没人知道该点哪张——压成描边档，靠卡片本身的悬停提示位置。 */}
                    <Button size="sm" variant="outline" onClick={() => onUseTemplate(tpl.id)}>
                      {t("用这个模板")}
                    </Button>
                  </div>
                </div>
              ))
            )}
          </div>

          <div className="lib-foot">
            {t("官方模板开箱能跑，改几个字段就能用在你的场景 · 自己的流程在左侧「文件」里右键管理")}
          </div>

          <Dialog
            open={creating}
            onOpenChange={(open) => {
              if (!open && !saving) setCreating(false);
            }}
          >
            <DialogContent className="sm:max-w-[430px]">
              <DialogHeader>
                <DialogTitle>{t("创建模板")}</DialogTitle>
                <DialogDescription className="leading-[1.7]">
                  {t("把当前流程另存为模板，之后在模板库里点「用这个模板」就能复制一份。触发器（定时 / 热键）不会被带走。")}
                </DialogDescription>
              </DialogHeader>
              <div className="grid gap-3">
                <div className="grid gap-1.5">
                  <Label htmlFor="tpl-name">{t("模板名称")}</Label>
                  <Input
                    id="tpl-name"
                    autoFocus
                    value={draftName}
                    onChange={(e) => setDraftName(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void submitCreate();
                    }}
                  />
                </div>
                <div className="grid gap-1.5">
                  <Label htmlFor="tpl-desc">{t("模板描述")}</Label>
                  <Input
                    id="tpl-desc"
                    value={draftDesc}
                    placeholder={t("这条模板适合什么场景（可留空）")}
                    onChange={(e) => setDraftDesc(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void submitCreate();
                    }}
                  />
                </div>
                {saveErr && (
                  <div className="text-[12px] text-[var(--danger)]">{saveErr}</div>
                )}
              </div>
              <DialogFooter>
                <Button variant="ghost" onClick={() => setCreating(false)} disabled={saving}>
                  {t("取消")}
                </Button>
                <Button onClick={() => void submitCreate()} disabled={saving}>
                  {saving ? t("保存中…") : t("保存")}
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
    </motion.section>
  );
}
