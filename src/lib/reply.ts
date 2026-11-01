/**
 * 历史消息里的「协议原文」兜底清洗。
 *
 * 小助手只该把 `reply` 字段当正文显示。但模型偶尔会把同一份结果连写两遍
 * （一遍紧凑、一遍美化）——后端旧逻辑整段解析失败，按设计降级成纯文本，
 * 气泡里于是出现 `{"reply":"…","action":{…}}`。后端已改成按括号深度逐个
 * 顶层对象挑，这里只兜 localStorage 里已经存下来的旧消息：面板打开时洗一遍，
 * 历史记录跟着修好，新回复不再需要它。
 *
 * 刻意只处理「整条消息就是 JSON」的形态（开头是 `{`，或者围栏里直接是 `{`）。
 * 正常回答里引用一段协议示例时，前面一定有说明文字，不会被误伤成只剩一段 reply。
 */

/** 解析单个对象串；拿不到非空 reply 就返回 null */
function tryReply(src: string): string | null {
  let v: unknown;
  try {
    v = JSON.parse(src);
  } catch {
    return null;
  }
  if (!v || typeof v !== "object") return null;
  const reply = (v as { reply?: unknown }).reply;
  if (typeof reply !== "string") return null;
  const trimmed = reply.trim();
  return trimmed || null;
}

/**
 * 按括号深度切出所有顶层对象（字符串与转义感知）。
 *
 * 不能用「第一个 `{` 到最后一个 `}`」代替：中间夹着两个对象时切出来的
 * 那一段本身就不是合法 JSON —— 这正是当初没渲染出来的原因。
 */
function topLevelObjects(src: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let start = 0;
  let inStr = false;
  let escaped = false;

  for (let i = 0; i < src.length; i++) {
    const c = src[i];
    if (inStr) {
      if (escaped) escaped = false;
      else if (c === "\\") escaped = true;
      else if (c === '"') inStr = false;
      continue;
    }
    if (c === '"') inStr = true;
    else if (c === "{") {
      if (depth === 0) start = i;
      depth++;
    } else if (c === "}") {
      if (depth > 0) {
        depth--;
        if (depth === 0) out.push(src.slice(start, i + 1));
      }
    }
  }
  return out;
}

/** 把「整条消息就是协议 JSON」的文本换成里面的 reply；其它一律原样返回 */
export function unwrapReply(text: string): string {
  const trimmed = text.trim();
  if (!trimmed) return text;

  // 围栏只在「整条被包着」时剥，回答中间出现的代码块不动
  const body = trimmed
    .replace(/^```(?:json)?[ \t]*\r?\n?/i, "")
    .replace(/\r?\n?```$/, "")
    .trim();
  if (!body.startsWith("{")) return text;

  const single = tryReply(body);
  if (single) return single;

  for (const obj of topLevelObjects(body)) {
    const r = tryReply(obj);
    if (r) return r;
  }
  return text;
}

/**
 * 去掉模型/端点漏在思考内容外面的 `<think>` 标签。
 *
 * 后端已经按同样的规则洗过一遍（含"标签被拆成两段增量"的情况），这里只兜
 * localStorage 里的旧记录：折叠区第一行顶着个 `<think>` 是历史遗留。
 */
export function stripThinkTags(text: string): string {
  return text
    .replace(/<\/?think(?:ing)?>/gi, "")
    .replace(/<\|(?:start|end)_of_thought\|>/gi, "")
    .trimStart();
}

/**
 * 这句话是不是在"宣告已经建好了一条流程"？
 *
 * 小模型（尤其带推理的那种）常犯一个毛病：嘴上说「已为您生成流程…」，
 * 却把 `action` 填成了 null。用户回到画布什么都没有，还会以为保存到别处了。
 * 与其让模型的口头承诺悬空，不如照它说的真做一次——判定要收紧到"开头就是
 * 完成式 + 明确提到流程"，避免把「如果需要，我可以帮你生成流程」这种
 * 假设句也当成已完成的宣告。
 */
export function claimsBuiltFlow(text: string): boolean {
  const head = text.trim().slice(0, 60);
  if (!/^已(?:经)?/.test(head)) return false;
  return /(?:流程|工作流)/.test(head) && /(生成|创建|搭建|搭好|建好|做好)/.test(head);
}
