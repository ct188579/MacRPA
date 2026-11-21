/**
 * 开屏动画开关。
 *
 * 为什么存 localStorage 而不是跟其它设置一起走 settings.json：
 * 启动画面写在 index.html 里，`main.tsx` 一执行就要决定"要不要留它"，
 * 而那时 Tauri 的设置还没读回来。只有同步、本地的存储赶得上这个时间点。
 */
const KEY = "macrpa.splash";

export function splashEnabled(): boolean {
  try {
    return localStorage.getItem(KEY) !== "off";
  } catch {
    // 隐私模式等场景读不到 localStorage：默认播放，不影响主流程
    return true;
  }
}

export function setSplashEnabled(on: boolean): void {
  try {
    if (on) localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, "off");
  } catch {
    /* 写不进去就算了：本次会话照常，下次再试 */
  }
}
