/**
 * 变量自动补全：像代码编辑器一样，输入 `$` 弹出候选浮层。
 *
 * 候选来自两处：
 * - 全局环境变量（工具栏「全局变量」里配的）——挂载时拉一次，模块级缓存 30s；
 * - 当前流程会产出的变量（set_var / compute 的 name、http / shell 的 into、
 *   循环内置的 row / __index / __loop_iterations）——由画布算好传进来。
 *
 * 交互：`$` 后继续打字即过滤；↑↓ 选择、Enter / Tab 确认、Esc 关闭、点击插入。
 * 浮层定位偷了个懒：贴在输入框正下方左对齐，而不是精确跟光标——单行框和
 * textarea 都适用，工程量小一个数量级，视觉上也足够近。
 */

import { useEffect, useMemo, useRef, useState } from "react";
import { t } from "../lib/i18n";
import { api } from "../lib/api";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";

// ---------------------------------------------------------------- 全局变量名缓存

let gvarCache: string[] = [];
let gvarAt = 0;

export async function refreshGlobalVarNames(): Promise<string[]> {
  if (gvarCache.length && Date.now() - gvarAt < 30_000) return gvarCache;
  try {
    const g = await api.globalVars();
    gvarCache = Object.keys(g.vars ?? {}).sort((a, b) => a.localeCompare(b));
    gvarAt = Date.now();
  } catch {
    /* 拉不到就用旧缓存；第一次就失败则候选里只剩流程变量 */
  }
  return gvarCache;
}

/** 流程内会产出变量的字段：这两个 key 上的字符串值就是变量名 */
const PRODUCER_KEYS = ["name", "into"] as const;

/**
 * 从流程节点里提取变量名。不校验标识符合法性——引擎侧就是字符串查表，
 * 中文变量名也能用；只挡掉明显不是名字的值（空串 / 带空格换行 / 超长）。
 */
export function flowVarNames(nodes: { [k: string]: unknown }[]): string[] {
  const out = new Set<string>(["row", "__index", "__loop_iterations"]);
  for (const n of nodes) {
    for (const k of PRODUCER_KEYS) {
      const v = n[k];
      if (typeof v === "string" && v && !/[\s\n]/.test(v) && v.length <= 64) out.add(v);
    }
  }
  return [...out];
}

// ---------------------------------------------------------------- 光标处的 $token

interface Token {
  /** `$` 的下标 */
  start: number;
  /** 光标位置（token 末尾） */
  end: number;
  /** `$` 与光标之间的已输入部分（过滤用） */
  q: string;
}

/**
 * 光标左边是否正在打一个 `$name`：往回吃掉标识符字符，再检查是不是 `$`，
 * 且 `$` 前面不是另一个标识符字符（`a$b` 里的 `$b` 不算引用）。
 */
function scanToken(text: string, caret: number): Token | null {
  if (caret <= 0) return null;
  let i = caret - 1;
  const isWord = (ch: string) => /[\w\u4e00-\u9fa5]/.test(ch);
  while (i >= 0 && isWord(text[i]!)) i--;
  if (i < 0 || text[i] !== "$") return null;
  if (i > 0 && (isWord(text[i - 1]!) || text[i - 1] === "$")) return null;
  return { start: i, end: caret, q: text.slice(i + 1, caret) };
}

// ---------------------------------------------------------------- 组件

export default function VarInput({
  value,
  onChange,
  placeholder,
  flowVars = [],
  multiline = false,
  rows = 3,
  bare = false,
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  /** 当前流程产出的变量名 */
  flowVars?: string[];
  multiline?: boolean;
  rows?: number;
  /**
   * 「变量名」字段专用：选中候选后只插入名字，**不加 `$`**。
   *
   * `source` / `into` / `name` 这类字段填的是变量名本身，引擎那边是
   * `vars.get(source)` / `vars.insert(into, …)` 直接查表——表里的 key 从不带
   * `$`。以前补全一律插入 `$ai_result`，用户点一下候选就埋了雷：
   * 运行时查 `$ai_result` 查不到，报「变量 $ai_result 不存在」。
   * 而文本模板字段（提示词 / JSON 参数 / 通知内容）必须带 `$`，所以做成开关。
   */
  bare?: boolean;
}) {
  const [globals, setGlobals] = useState<string[]>(gvarCache);
  const [token, setToken] = useState<Token | null>(null);
  const [hi, setHi] = useState(0);
  const wrapRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement | HTMLTextAreaElement | null>(null);

  useEffect(() => {
    let alive = true;
    refreshGlobalVarNames().then((l) => alive && setGlobals(l));
    return () => {
      alive = false;
    };
  }, []);

  const all = useMemo(() => {
    const seen = new Set<string>();
    return [...globals, ...flowVars].filter((v) => (seen.has(v) ? false : seen.add(v) !== undefined));
  }, [globals, flowVars]);

  const matched = useMemo(() => {
    if (!token) return [];
    const q = token.q.toLowerCase();
    return all
      .filter((v) => v.toLowerCase().startsWith(q))
      .sort((a, b) => a.length - b.length || a.localeCompare(b));
  }, [token, all]);

  /** 浮层打开 = 光标在 token 上，且（有候选，或刚打完 $ 还没打字） */
  const open = token !== null && (matched.length > 0 || token.q === "");

  useEffect(() => {
    setHi(0);
  }, [token?.q]);

  /** onChange / 按键 / 点击后都重新扫一遍光标 */
  const sync = (el: HTMLInputElement | HTMLTextAreaElement) => {
    setToken(scanToken(el.value, el.selectionStart ?? el.value.length));
  };

  const accept = (name: string) => {
    if (!token) return;
    // 变量名字段插入裸名（`ai_result`），文本模板字段插入 `$ai_result`。
    // token.start 指向用户敲的那个 `$`，两种情况都要把它替换掉。
    const inserted = bare ? name : `$${name}`;
    const next = value.slice(0, token.start) + inserted + value.slice(token.end);
    onChange(next);
    setToken(null);
    const el = inputRef.current;
    if (el) {
      const pos = token.start + inserted.length;
      requestAnimationFrame(() => {
        el.focus();
        el.setSelectionRange(pos, pos);
      });
    }
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!open) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setHi((h) => (matched.length ? (h + 1) % matched.length : 0));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setHi((h) => (matched.length ? (h - 1 + matched.length) % matched.length : 0));
    } else if (e.key === "Enter" || e.key === "Tab") {
      if (matched[hi]) {
        e.preventDefault(); // textarea 里 Enter 不能换行，Enter 的换行语义让位给补全
        accept(matched[hi]!);
      }
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      setToken(null);
    }
  };

  const common = {
    ref: inputRef as React.Ref<HTMLInputElement & HTMLTextAreaElement>,
    value,
    placeholder,
    onChange: (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      onChange(e.target.value);
      sync(e.target);
    },
    onKeyUp: (e: React.SyntheticEvent) => sync(e.target as HTMLInputElement),
    onClick: (e: React.SyntheticEvent) => sync(e.target as HTMLInputElement),
    onSelect: (e: React.SyntheticEvent) => sync(e.target as HTMLInputElement),
    onKeyDown,
    onBlur: () => setTimeout(() => setToken(null), 140), // 给点击候选留一拍
    spellCheck: false,
  };

  const popup =
    open || (token !== null && matched.length === 0 && token.q !== "") ? (
      <div className="var-suggest" role="listbox">
        {matched.map((v, i) => (
          <button
            type="button"
            key={v}
            className={`var-suggest-item ${i === hi ? "is-hi" : ""}`}
            onMouseDown={(e) => {
              e.preventDefault(); // 别让输入框失焦
              accept(v);
            }}
            onMouseEnter={() => setHi(i)}
          >
            <span className="mono">{"$" + v}</span>
            <span className={`var-origin ${globals.includes(v) ? "is-global" : ""}`}>
              {globals.includes(v) ? t("全局") : t("流程")}
            </span>
          </button>
        ))}
        {matched.length === 0 && (
          <div className="var-suggest-empty">{t("没有匹配的变量——可在工具栏「全局变量」里新增")}</div>
        )}
      </div>
    ) : null;

  return (
    <div className="var-wrap" ref={wrapRef}>
      {multiline ? (
        <Textarea rows={rows} {...common} />
      ) : (
        <Input {...common} />
      )}
      {popup}
    </div>
  );
}
