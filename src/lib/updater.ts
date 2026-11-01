/**
 * 在线热更新：检查 / 下载 / 重启。
 *
 * 走 Tauri 官方 updater 插件：应用从 tauri.conf.json 里配的 latest.json
 * 拉版本信息，**minisign 签名校验通过**才下载安装——这套签名与苹果无关，
 * 所以无证书分发也能安全热更新（见 README「发布与更新」）。
 *
 * 为什么不走 api.ts / mock：更新是插件自身的异步流（check → downloadAndInstall
 * 带进度回调 → relaunch），对象跨不了 mock 边界；浏览器预览里整块禁用即可。
 */

import { isTauri } from "./mock";

export type UpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "upToDate"
  | "downloading"
  | "ready"
  | "error";

export interface UpdateState {
  status: UpdateStatus;
  /** 新版本号（available / ready 时有值） */
  version?: string;
  /** 发布说明（最新一次 tag 的 release notes） */
  notes?: string;
  /** 下载进度 0–100（downloading 时有值） */
  progress?: number;
  /** 失败原因（error 时有值） */
  error?: string;
}

let state: UpdateState = { status: "idle" };
const listeners = new Set<() => void>();

function set(patch: Partial<UpdateState>) {
  state = { ...state, ...patch };
  for (const fn of listeners) fn();
}

export function subscribeUpdate(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function updateState(): UpdateState {
  return state;
}

/**
 * 检查更新。静默检查（启动时）传 `silent = true`：
 * 已经是最新时**不**把状态从 idle 推到 upToDate——那个状态只留给
 * 用户手动点「检查更新」看，避免每次启动都闪一句"已是最新"。
 */
export async function checkForUpdate(silent = false): Promise<boolean> {
  if (!isTauri()) {
    if (!silent) set({ status: "error", error: "浏览器预览里没有更新通道" });
    return false;
  }
  set({ status: "checking", error: undefined });
  try {
    const { check } = await import("@tauri-apps/plugin-updater");
    const update = await check();
    if (update) {
      set({
        status: "available",
        version: update.version,
        notes: update.body ?? "",
      });
      return true;
    }
    set(silent ? { status: "idle" } : { status: "upToDate" });
    return false;
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e);
    set({
      status: "error",
      error: /404|Not Found|endpoint/i.test(msg)
        ? "还没有可用的发布源（检查 tauri.conf.json 里的 endpoints，或看看有没有已发布的 Release）"
        : msg,
    });
    return false;
  }
}

/** 下载并安装，装完**不会**自动重启——交给用户点「重启更新」，心里有数 */
export async function installUpdate(): Promise<void> {
  set({ status: "downloading", progress: 0 });
  try {
    const { check } = await import("@tauri-apps/plugin-updater");
    // 重新 check 拿一份新鲜的 update 对象：上一次的引用不保留（重启 / 长时间
    // 挂机后远端可能已换包），以"现在确实有"为准
    const update = await check();
    if (!update) {
      set({ status: "upToDate" });
      return;
    }
    let total = 0;
    let received = 0;
    await update.downloadAndInstall((event) => {
      if (event.event === "Started") {
        total = event.data.contentLength ?? 0;
      } else if (event.event === "Progress") {
        received += event.data.chunkLength;
        if (total > 0) {
          set({ progress: Math.min(100, Math.round((received / total) * 100)) });
        }
      } else if (event.event === "Finished") {
        set({ progress: 100 });
      }
    });
    set({ status: "ready" });
  } catch (e) {
    set({
      status: "error",
      error: e instanceof Error ? e.message : String(e),
    });
  }
}

/** 重启应用完成更新（插件会退出当前进程并拉起新版本） */
export async function relaunchToUpdate(): Promise<void> {
  const { relaunch } = await import("@tauri-apps/plugin-process");
  await relaunch();
}
