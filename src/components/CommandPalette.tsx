import { useMemo, useState } from "react";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import Icon, { type IconName } from "./Icon";
import { t } from "../lib/i18n";

export interface Command {
  id: string;
  label: string;
  hint?: string;
  icon: IconName;
  run: () => void;
}

interface Props {
  commands: Command[];
  onClose: () => void;
}

/**
 * ⌘K 命令面板。
 *
 * 底下是 shadcn/ui 的 Command（cmdk）：键盘上下选择、回车执行、悬停高亮
 * 都交给它，不用自己再维护一份光标下标。
 */
export default function CommandPalette({ commands, onClose }: Props) {
  const [q, setQ] = useState("");

  const hits = useMemo(() => {
    const k = q.trim().toLowerCase();
    if (!k) return commands;
    return commands.filter(
      (c) => c.label.toLowerCase().includes(k) || (c.hint ?? "").toLowerCase().includes(k)
    );
  }, [q, commands]);

  const fire = (c?: Command) => {
    if (!c) return;
    onClose();
    c.run();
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
        aria-label={t("命令面板")}
        overlayClassName="bg-[var(--overlay)] backdrop-blur-[5px] backdrop-saturate-[0.9]"
        className={[
          "left-1/2 top-[16vh] -translate-x-1/2 translate-y-0",
          "w-[560px] max-w-[calc(100%-2rem)] sm:max-w-[92vw]",
          "gap-0 overflow-hidden rounded-[12px] border border-[var(--line-2)] bg-[var(--panel)] p-0",
          "shadow-[var(--shadow-3)]",
          "data-[state=open]:slide-in-from-top-2 data-[state=open]:fade-in-0",
        ].join(" ")}
      >
        <Command shouldFilter={false} className="bg-[var(--panel)]">
          <CommandInput
            value={q}
            onValueChange={setQ}
            placeholder={t("搜索页面、动作…")}
            className="text-[13px]"
          />
          <CommandList className="max-h-[360px] p-1.5">
            {hits.length === 0 && (
              <CommandEmpty>{t("没有匹配项")}</CommandEmpty>
            )}
            <CommandGroup>
              {hits.map((c) => (
                <CommandItem
                  key={c.id}
                  value={c.id}
                  onSelect={() => fire(c)}
                  className="h-[30px] gap-2 rounded-[6px] px-2 text-[13px] text-[var(--ink)] data-[selected=true]:bg-brand-soft data-[selected=true]:text-brand-ink"
                >
                  <span className="grid size-[18px] place-items-center text-[var(--ink-3)]">
                    <Icon name={c.icon} size={13} />
                  </span>
                  {c.label}
                  {c.hint && (
                    <span className="ml-auto text-[11px] text-[var(--ink-3)]">{c.hint}</span>
                  )}
                </CommandItem>
              ))}
            </CommandGroup>
          </CommandList>
        </Command>
        <div className="cmd-foot">
          <span>
            <span className="kbd">↑</span> <span className="kbd">↓</span>
            {t("选择")}
          </span>
          <span>
            <span className="kbd">↵</span>
            {t("执行")}
          </span>
          <span>
            <span className="kbd">esc</span>
            {t("关闭")}
          </span>
        </div>
      </DialogContent>
    </Dialog>
  );
}
