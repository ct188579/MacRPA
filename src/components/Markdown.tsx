// 极简 Markdown 渲染器。
//
// 为什么不用 react-markdown：这里只需要 AI 回复里常见的七八种语法，
// 引入一个带 remark 全家桶的依赖（几十个包）换不来等价的收益；项目里
// 其他"手写替代依赖"的地方（i18n / 拼音检索）也是同一个判断。
//
// 安全：全程用 React 元素拼装，**不碰 dangerouslySetInnerHTML**，
// AI 输出里的 <script> / onerror 一律当普通文本。

import { Fragment, cloneElement, createElement, isValidElement, type ReactNode } from "react";

/** 行内语法：代码、粗体、删除线、链接、斜体 */
function inline(text: string, keyBase: string): ReactNode[] {
  const out: ReactNode[] = [];
  const re =
    /(`[^`\n]+`|\*\*[^*\n]+\*\*|~~[^~\n]+~~|\[[^\]\n]+\]\([^)\s]+\)|\*[^*\n]+\*)/g;
  let last = 0;
  let m: RegExpExecArray | null;
  let n = 0;
  while ((m = re.exec(text))) {
    if (m.index > last) out.push(text.slice(last, m.index));
    const tok = m[0];
    const key = `${keyBase}-${n++}`;
    if (tok.startsWith("`")) {
      out.push(<code key={key}>{tok.slice(1, -1)}</code>);
    } else if (tok.startsWith("**")) {
      out.push(<strong key={key}>{tok.slice(2, -2)}</strong>);
    } else if (tok.startsWith("~~")) {
      out.push(<del key={key}>{tok.slice(2, -2)}</del>);
    } else if (tok.startsWith("[")) {
      const link = /^\[([^\]]+)\]\(([^)]+)\)$/.exec(tok);
      out.push(
        <a key={key} href={link?.[2] ?? "#"} target="_blank" rel="noreferrer noopener">
          {link?.[1] ?? tok}
        </a>
      );
    } else {
      out.push(<em key={key}>{tok.slice(1, -1)}</em>);
    }
    last = re.lastIndex;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

const HEADINGS = ["h1", "h2", "h3", "h4", "h5", "h6"] as const;

function cells(line: string): string[] {
  return line.trim().replace(/^\|/, "").replace(/\|$/, "").split("|").map((c) => c.trim());
}

/**
 * 把 Markdown 文本拆成块级元素。
 *
 * `trailing` 是给流式光标用的：跟在最后一段文字末尾，而不是另起一行。
 */
export default function Markdown({ text, trailing }: { text: string; trailing?: ReactNode }) {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  const blocks: ReactNode[] = [];
  let i = 0;
  let key = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (/^\s*$/.test(line)) {
      i++;
      continue;
    }

    // ```代码块```
    const fence = /^\s*```(\w*)\s*$/.exec(line);
    if (fence) {
      const buf: string[] = [];
      i++;
      while (i < lines.length && !/^\s*```\s*$/.test(lines[i])) buf.push(lines[i++]);
      i++;
      blocks.push(
        <pre key={key++} className="md-pre">
          <code>{buf.join("\n")}</code>
        </pre>
      );
      continue;
    }

    // 标题
    const h = /^(#{1,6})\s+(.*)$/.exec(line);
    if (h) {
      const Tag = HEADINGS[h[1].length - 1];
      blocks.push(createElement(Tag, { key: key++ }, inline(h[2], `h${key}`)));
      i++;
      continue;
    }

    // 分隔线
    if (/^\s*([-*_])\1{2,}\s*$/.test(line)) {
      blocks.push(<hr key={key++} />);
      i++;
      continue;
    }

    // 引用
    if (/^\s*>\s?/.test(line)) {
      const buf: string[] = [];
      while (i < lines.length && /^\s*>\s?/.test(lines[i])) {
        buf.push(lines[i++].replace(/^\s*>\s?/, ""));
      }
      blocks.push(<blockquote key={key++}>{inline(buf.join(" "), `q${key}`)}</blockquote>);
      continue;
    }

    // 表格：至少两行，第二行是 |---|---|
    if (
      /^\s*\|.*\|\s*$/.test(line) &&
      i + 1 < lines.length &&
      /^\s*\|[\s:|-]+\|\s*$/.test(lines[i + 1])
    ) {
      const head = cells(line);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && /^\s*\|.*\|\s*$/.test(lines[i])) rows.push(cells(lines[i++]));
      blocks.push(
        <table key={key++}>
          <thead>
            <tr>
              {head.map((c, n) => (
                <th key={n}>{inline(c, `th${key}-${n}`)}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((r, n) => (
              <tr key={n}>
                {r.map((c, m) => (
                  <td key={m}>{inline(c, `td${key}-${n}-${m}`)}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      );
      continue;
    }

    // 列表（不支持嵌套：AI 回复里出现嵌套时按同层渲染，信息不丢）
    if (/^\s*[-*+]\s+/.test(line) || /^\s*\d+\.\s+/.test(line)) {
      const ordered = /^\s*\d+\.\s+/.test(line);
      const items: string[] = [];
      const marker = ordered ? /^\s*\d+\.\s+/ : /^\s*[-*+]\s+/;
      while (i < lines.length && marker.test(lines[i])) {
        items.push(lines[i++].replace(marker, ""));
      }
      blocks.push(
        createElement(
          ordered ? "ol" : "ul",
          { key: key++ },
          items.map((it, n) => (
            <li key={n}>{inline(it, `li${key}-${n}`)}</li>
          ))
        )
      );
      continue;
    }

    // 段落：吃到空行或下一个块级标记为止
    const buf = [line];
    i++;
    while (
      i < lines.length &&
      !/^\s*$/.test(lines[i]) &&
      !/^\s*(```|#{1,6}\s|>|[-*+]\s|\d+\.\s|\|)/.test(lines[i])
    ) {
      buf.push(lines[i++]);
    }
    blocks.push(<p key={key++}>{inline(buf.join(" "), `p${key}`)}</p>);
  }

  // 流式光标贴在最后一段文字末尾；最后一块不是段落（代码 / 列表）时另起一行
  if (trailing && blocks.length > 0) {
    const last = blocks[blocks.length - 1];
    if (isValidElement(last) && last.type === "p") {
      const props = last.props as { children?: ReactNode };
      blocks[blocks.length - 1] = cloneElement(last, {
        children: (
          <Fragment>
            {props.children}
            {trailing}
          </Fragment>
        ),
      });
    } else {
      blocks.push(
        <span key={key++} className="md-caret-after">
          {trailing}
        </span>
      );
    }
  }

  return <>{blocks}</>;
}
