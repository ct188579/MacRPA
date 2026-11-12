/**
 * 启动公告。
 *
 * 只在应用启动时弹一次；点「不再提示」后写进 localStorage，之后不再自动出现。
 * 换一条新公告时把 `NOTICE_ID` 改掉即可——旧 id 的已读记录不会命中新公告。
 * 点右上角 ✕ / 按 Esc / 点「开始使用」只是关掉本次，下次启动还会看到。
 */

import brandIcon from "../assets/brand-icon.png";
import { api } from "../lib/api";
import { useI18n } from "../lib/i18n";
import Icon from "./Icon";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog";

const NOTICE_ID = "2026-11-04";
const NOTICE_KEY = "macrpa.announcement.dismissed";

/** 启动时该不该弹：读不到 localStorage 时宁可弹一次，也别把公告吞掉。 */
export function shouldShowAnnouncement(): boolean {
  try {
    return localStorage.getItem(NOTICE_KEY) !== NOTICE_ID;
  } catch {
    return true;
  }
}

interface Section {
  icon: "sparkle" | "play" | "shield" | "variable" | "book" | "alert";
  title: string;
  items: string[];
}

interface Copy {
  title: string;
  subtitle: string;
  meta: string;
  sections: Section[];
  hint: string;
  never: string;
  start: string;
  closeTitle: string;
  docsBtn: string;
  issuesBtn: string;
}

const COPY: Record<"zh" | "en", Copy> = {
  zh: {
    title: "欢迎使用 MacRPA",
    subtitle: "把重复的桌面操作，变成一条可复用的流程。",
    meta: "v0.1.0 · 更新于 2026-11-04",
    sections: [
      {
        icon: "sparkle",
        title: "最近更新",
        items: [
          "验证码识别升级：设置 → AI 新增「验证码模型」档，用支持图片输入的模型识别网页验证码，比系统 OCR 准得多；不配置时自动回落系统 OCR。",
          "坐标拾取：点击、拖动节点的屏幕坐标支持「拾取」按钮——点一下后 3 秒内把鼠标移到目标位置，x / y 自动填好。",
          "运行面板：变量值不再被省略号截断，长文本 / JSON 可一键展开查看完整内容。",
          "悬浮球：修复按住左侧图标拖动、松手后仍跟着鼠标走的问题。",
          "主窗口：修复点红叉关闭后再点 Dock 图标打不开的问题。",
        ],
      },
      {
        icon: "play",
        title: "三步上手",
        items: [
          "新建流程：点左上角「新建流程」，从左侧节点面板把节点拖到画布。",
          "配置节点：属性面板里用拾取器选元素；界面没有稳定标识时，改用「坐标点击 + 拾取光标」。",
          "运行与排错：点顶部「运行」；失败时可以交给「AI 诊断」，定位原因并一键应用修复。",
        ],
      },
      {
        icon: "shield",
        title: "权限提醒",
        items: [
          "辅助功能：读取其他 App 的界面树、执行点击、监听全局热键——RPA 的核心权限。",
          "屏幕录制：截图、OCR、找图定位；macOS 15 起授权后需要重启 App 才生效。",
          "自动化：通过 AppleScript 控制其他 App，首次调用时由系统弹窗询问。",
          "入口：系统设置 → 隐私与安全性；本 App 的「设置 → 权限」页可以一键检测和重置。",
        ],
      },
      {
        icon: "variable",
        title: "隐私与数据",
        items: [
          "流程以 JSON 存在本机数据目录，可以直接纳入 Git；运行历史、版本快照、日志同样只在本机。",
          "API Key 存 macOS 钥匙串（权限 0600），不写进流程文件，分享流程不会带上它。",
          "截图与验证码默认只在本机处理；只有在「验证码模型」里配置了端点，验证码图片才会发到该端点。",
          "没有账号体系，不上传流程内容。",
        ],
      },
      {
        icon: "alert",
        title: "合法使用与责任",
        items: [
          "本软件仅用于个人或组织内部的合法自动化。禁止用于任何违反法律法规的行为，包括但不限于：未经授权控制他人设备、绕过平台风控、批量注册或刷单、盗取账号与数据、发送垃圾信息、攻击网站或服务。",
          "用自动化操作第三方网站 / App 时，必须遵守对方的服务条款、robots 协议与接口使用规范；因违规导致的封号、数据丢失、服务中断等后果，由使用者自行承担。",
          "流程里涉及的账号、密码、API Key、验证码和个人数据，请确认你拥有合法使用权；不得用于未授权的数据采集、隐私侵犯或其他侵权用途。",
          "因使用本软件产生的任何直接或间接损失及法律责任，均由使用者自行承担，开发者不提供合规担保。发现明显违规的使用，我们有权拒绝提供支持。",
          "如果不确定某项自动化是否合规，请先咨询法律顾问，或取得相关方的书面授权。",
        ],
      },
      {
        icon: "book",
        title: "需要帮助",
        items: [
          "在线文档：安装步骤、节点参数、触发器与实战教程都在官网。",
          "AI 小助手：右下角悬浮球，用一句话描述目标，它会帮你搭建或排查流程。",
          "问题反馈：GitHub Issues；附上运行日志和复现步骤会快很多。",
        ],
      },
    ],
    hint: "点「不再提示」后，这条公告不会再自动出现。",
    never: "不再提示",
    start: "开始使用",
    closeTitle: "关闭（Esc）",
    docsBtn: "在线文档",
    issuesBtn: "GitHub Issues",
  },
  en: {
    title: "Welcome to MacRPA",
    subtitle: "Turn repetitive desktop work into reusable flows.",
    meta: "v0.1.0 · updated 2026-11-04",
    sections: [
      {
        icon: "sparkle",
        title: "What's new",
        items: [
          "Captcha recognition: Preferences → AI has a new Captcha model tier. A vision-capable model reads web captchas far better than system OCR; leave it blank to fall back to system OCR.",
          "Coordinate picking: screen coordinates in click / drag nodes can be captured with the new Pick button — click it, move the pointer to the target within 3 seconds, and x / y fill themselves in.",
          "Run panel: variable values are no longer cut off with an ellipsis; long text / JSON can be expanded in one click.",
          "Floating pill: fixed the bug where dragging by the icon left the pill following the pointer after release.",
          "Main window: fixed the Dock icon not reopening the app after closing the window.",
        ],
      },
      {
        icon: "play",
        title: "Three steps to start",
        items: [
          "New flow: hit New flow in the top-left, then drag nodes from the left panel onto the canvas.",
          "Configure: pick elements with the inspector. No stable identifier? Use coordinate click plus the Pick cursor button.",
          "Run & debug: press Run; if it fails, let AI Diagnose find the cause and apply a fix.",
        ],
      },
      {
        icon: "shield",
        title: "Permissions",
        items: [
          "Accessibility: read other apps' UI trees, perform clicks, listen to global hotkeys — the core RPA permission.",
          "Screen Recording: screenshots, OCR, image matching. On macOS 15+ the app must restart after granting.",
          "Automation: control other apps through AppleScript; macOS asks on first use.",
          "Where: System Settings → Privacy & Security. The Preferences → Permissions tab can check and reset them.",
        ],
      },
      {
        icon: "variable",
        title: "Privacy & data",
        items: [
          "Flows are plain JSON in your local data directory, ready for Git. Run history, snapshots and logs also stay local.",
          "API keys live in the macOS Keychain (mode 0600) and are never written into flow files, so sharing a flow never leaks them.",
          "Screenshots and captchas are processed locally by default; captcha images are sent to an endpoint only when a Captcha model is configured.",
          "There is no account system and no flow content is uploaded.",
        ],
      },
      {
        icon: "alert",
        title: "Lawful use & liability",
        items: [
          "This software is for lawful automation only, whether personal or internal to an organization. It must not be used for anything that violates the law, including but not limited to: controlling others' devices without authorization, bypassing platform risk controls, bulk registration or fake orders, stealing accounts or data, sending spam, or attacking websites and services.",
          "When automating third-party sites or apps, you must comply with their terms of service, robots policy and API rules. Account bans, data loss, service interruptions and similar consequences caused by violations are your responsibility.",
          "Make sure you have the legal right to use any accounts, passwords, API keys, captchas and personal data involved in your flows. Do not use the app for unauthorized data collection, privacy invasion or other infringements.",
          "Any direct or indirect loss or legal liability arising from use of this software is borne by the user. The developer provides no compliance guarantee and may decline support for clearly abusive use.",
          "If you are unsure whether an automation is compliant, consult a legal advisor or obtain written authorization from the relevant party first.",
        ],
      },
      {
        icon: "book",
        title: "Need help",
        items: [
          "Online docs: installation, node reference, triggers and cookbook on the official site.",
          "AI Assistant: the floating pill at the bottom-right builds or debugs flows from a one-line goal.",
          "Feedback: GitHub Issues — include the run log and reproduction steps.",
        ],
      },
    ],
    hint: "After you click “Don't show again”, this announcement will not reappear automatically.",
    never: "Don't show again",
    start: "Get started",
    closeTitle: "Close (Esc)",
    docsBtn: "Documentation",
    issuesBtn: "GitHub Issues",
  },
};

export default function Announcement({ onClose }: { onClose: () => void }) {
  const { lang } = useI18n();
  const c = COPY[lang === "en" ? "en" : "zh"];

  const dismiss = () => {
    try {
      localStorage.setItem(NOTICE_KEY, NOTICE_ID);
    } catch {
      // 存不下就算了，至少这次已经关掉
    }
    onClose();
  };

  const open = (url: string) => {
    void api.openExternal(url).catch(() => {
      /* 浏览器预览里没有这个命令，忽略 */
    });
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        showCloseButton={false}
        style={{ width: 640 }}
        className="w-[640px] max-w-[calc(100%-2rem)] gap-0 overflow-hidden rounded-[16px] border border-[var(--line-2)] bg-[var(--panel)] p-0 sm:max-w-[94vw]"
      >
        <div className="flex items-start gap-3 border-b border-border px-6 pb-4 pt-5">
          <span className="assistant-dot" style={{ width: 34, height: 34, borderRadius: 9 }}>
            <img src={brandIcon} alt="" aria-hidden="true" draggable={false} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle className="m-0 text-[16px] font-semibold tracking-[-0.2px] text-[var(--ink)]">
              {c.title}
            </DialogTitle>
            <DialogDescription className="mt-1 text-[12.5px] leading-[1.6] text-[var(--ink-3)]">
              {c.subtitle}
            </DialogDescription>
            <div className="mt-1.5 text-[11px] text-[var(--ink-3)]">{c.meta}</div>
          </div>
          <Button
            variant="ghost"
            size="icon-sm"
            className="-mr-1 rounded-[8px] text-[var(--ink-3)] hover:bg-brand-soft hover:text-brand-ink"
            onClick={onClose}
            title={c.closeTitle}
            aria-label={c.closeTitle}
          >
            <Icon name="x" size={13} strokeWidth={2.2} />
          </Button>
        </div>

        <div className="max-h-[58vh] overflow-y-auto px-6 py-5">
          {c.sections.map((s) => (
            <section key={s.title} className="mb-5 last:mb-0">
              <h3 className="mb-2 flex items-center gap-1.5 text-[12.5px] font-semibold text-[var(--ink)]">
                <Icon name={s.icon} size={13} strokeWidth={1.8} className="text-brand-ink" />
                {s.title}
              </h3>
              <ul className="m-0 list-disc space-y-1.5 pl-[18px] text-[12px] leading-[1.8] text-[var(--ink-3)]">
                {s.items.map((item, i) => (
                  <li key={i}>{item}</li>
                ))}
              </ul>
            </section>
          ))}

          <div className="mt-1 flex flex-wrap gap-2">
            <Button variant="outline" size="sm" onClick={() => open("https://www.macrpa.cn/#/tutorial/introduction")}>
              <Icon name="book" size={13} />
              {c.docsBtn}
            </Button>
            <Button variant="outline" size="sm" onClick={() => open("https://github.com/ct188579/MacRPA/issues")}>
              <Icon name="github" size={13} />
              {c.issuesBtn}
            </Button>
          </div>
        </div>

        <div className="flex items-center gap-2 border-t border-border px-6 py-4">
          <span className="text-[11px] leading-[1.5] text-[var(--ink-3)] opacity-70">{c.hint}</span>
          <div className="spacer" />
          <Button variant="outline" size="sm" onClick={dismiss}>
            {c.never}
          </Button>
          <Button size="sm" onClick={onClose}>
            {c.start}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
