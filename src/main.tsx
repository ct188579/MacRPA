import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { initLang } from "./lib/i18n";
import { splashEnabled } from "./lib/splash";
// 顺序有讲究：theme.css 定 token（Tailwind + shadcn 变量），
// styles.css 是还没迁完的旧类名层，压在它上面。
import "./theme.css";
import "./styles.css";

// 语言必须在首次渲染前定下来：否则会先闪一帧中文再切成英文
initLang();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);

/**
 * 收掉 index.html 里的启动视频。
 *
 * 两个条件**都**满足才淡出：
 * - 视频播完（或点了跳过 / 解码失败）；
 * - 首屏真的画出来了（React 的 render 是异步调度的，早揭会露出半张空页面）。
 *
 * 另外留一条兜底：视频卡在解码上时按「时长 + 0.8s」强制收场，
 * 不能让启动动画变成"打不开 App"。
 */
const splash = document.getElementById("boot-splash");
// 设置里关掉开屏动画：直接摘掉遮罩，连视频都不开始播
if (splash && !splashEnabled()) splash.remove();
else if (splash) {
  const video = splash.querySelector<HTMLVideoElement>("video");
  const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  let appPainted = false;
  let videoDone = false;

  const finish = () => {
    if (!appPainted || !videoDone) return;
    splash.classList.add("boot-done");
    // 和 CSS 的 320ms 过渡对齐；提前移除会让淡出直接跳变
    window.setTimeout(() => splash.remove(), 380);
  };

  const endVideo = () => {
    videoDone = true;
    finish();
  };

  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      appPainted = true;
      finish();
    })
  );

  if (!video) {
    videoDone = true;
  } else if (reduce) {
    // 系统开了"减弱动态效果"：直接显示静态兜底画面，不播视频
    splash.classList.add("boot-static");
    videoDone = true;
  } else {
    video.addEventListener("ended", endVideo, { once: true });
    video.addEventListener(
      "error",
      () => {
        // 缺文件 / 解码不支持：换成 logo 静态画面，不留白屏
        splash.classList.add("boot-static");
        endVideo();
      },
      { once: true }
    );
    // 点击任意处跳过：每天开十次的时候，4 秒片头会变得很烦
    splash.addEventListener("pointerdown", endVideo, { once: true });
    video.addEventListener(
      "loadedmetadata",
      () => {
        const dur = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : 4;
        window.setTimeout(endVideo, dur * 1000 + 800);
      },
      { once: true }
    );
    /*
     * WKWebView（打包版）不认 HTML 上的 `muted` 属性——必须在这里把 muted
     * 属性真正写进 JS 对象，否则自动播放会被拦，画面上会盖一个"点击播放"
     * 的按钮。两件事都做：属性 + play()。
     */
    video.muted = true;
    video.defaultMuted = true;
    video.playsInline = true;
    if (!video.getAttribute("src")) {
      // BASE_URL 让同一份代码既能在 Tauri 根路径跑，也能部署到 /demo/ 子路径
      video.setAttribute("src", `${import.meta.env.BASE_URL}splash.mp4`);
      video.load();
    }
    void video.play().catch(() => {
      // 仍然播不了（例如系统禁用自动播放）：退回 logo 静态画面，
      // 别让用户对着一个"点击播放"的按钮发愣
      splash.classList.add("boot-static");
      endVideo();
    });
  }

  finish();
}
