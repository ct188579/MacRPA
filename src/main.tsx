import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { initLang } from "./lib/i18n";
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
