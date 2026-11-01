import { useEffect, useMemo, useRef, useState } from "react";
import { motion } from "motion/react";
import { pinyinIndex } from "../lib/pinyin";
import { useI18n } from "../lib/i18n";
import type { TemplateMeta } from "../lib/types";
import Icon from "../components/Icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";

interface Props {
  /** 官方模板（后端内置） */
  templates: TemplateMeta[];
  /** 用官方模板新建一条流程 */
  onUseTemplate: (id: string) => void;
  /** 导入 JSON：拿到文件文本，交给上层调后端 */
  onImport: (json: string) => void;
  onClose: () => void;
}

/**
 * 模板库弹窗。
 *
 * 只有**官方模板**这一栏了：自己的流程都在左侧「文件」页签的目录树里，
 * 而且那边能右键新建 / 重命名 / 拷贝粘贴 / 删除——把同一棵树再放进弹窗当
 * 「我的模板」，等于让人在两个地方做同一件事，还都不好做。
 * 这里就专心当"开箱能跑的示例"目录。
 */
export default function TemplateLibrary({ templates, onUseTemplate, onImport, onClose }: Props) {
  const { t } = useI18n();
  const [q, setQ] = useState("");
  /* 搜索框原来挂着一个 inputRef（只写不读）。换成 shadcn <Input> 后它不再转发
     ref（React 18 下函数组件收 ref 只会打警告），这个死引用就去掉了——搜索框
     本来就靠 autoFocus 获得焦点，行为不变。 */
  const fileRef = useRef<HTMLInputElement>(null);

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
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    /* 遮罩 + 弹窗本体交给 shadcn Dialog：换来焦点陷阱、Esc 分层处理和滚动锁定。
       面板自身仍是原来那套「头部 / 搜索 / 卡片网格 / 页脚」的结构。 */
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        /* 这个弹窗没有独立的描述段落，显式声明"无描述"以免 Radix 报警告 */
        aria-describedby={undefined}
        className={[
          /* 沿用旧弹窗的位置感：距顶 16vh、水平居中，而不是垂直居中吊在半空 */
          "left-1/2 top-[16vh] -translate-x-1/2 translate-y-0",
          "w-[760px] max-w-[calc(100vw-40px)] sm:max-w-[calc(100vw-40px)] max-h-[min(560px,78vh)]",
          "flex flex-col gap-0 overflow-hidden rounded-[18px] border-[var(--line-2)] bg-[var(--panel)] p-0",
        ].join(" ")}
      >
        <motion.div
          className="flex min-h-0 flex-1 flex-col"
          initial={{ opacity: 0, y: -14, scale: 0.97 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={{ opacity: 0, y: -10, scale: 0.98 }}
          transition={{ type: "spring", stiffness: 460, damping: 34, mass: 0.7 }}
        >
          <div className="lib-head">
            <Icon name="layers" size={15} />
            <span className="text-[13px] font-semibold tracking-[-0.1px]">{t("模板库")}</span>
            <span className="faint tiny">{t("官方 {n} 条", { n: templates.length })}</span>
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
        </motion.div>
      </DialogContent>
    </Dialog>
  );
}
