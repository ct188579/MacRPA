/// <reference types="vite/client" />

// 这一行不是可选的：它把 `*.css` / `*.svg` / `*.png` 这些「非代码模块」的
// 类型声明带进来，`import "./styles.css"` 才不会被判成「找不到模块」。
//
// TypeScript 7 默认开启 noUncheckedSideEffectImports（5.x 默认关闭），
// 缺了这个文件会在 `src/main.tsx` 和 FlowCanvas 的样式导入上直接报 TS2882。
// 官网（MacRPA_website）一直有同名文件，主应用之前漏了。
