/**
 * 应用内的外部链接。
 * 顶栏的「使用文档」「GitHub 仓库」两个按钮都走这里，改动只动这一处。
 */
export const LINKS = {
  /** 使用文档（官网教程） */
  docs: "https://www.macrpa.cn/#/tutorial/introduction",
  /** GitHub 仓库 */
  repo: "https://github.com/ct188579/MacRPA",
};

/** 链接是否已经配好（空串 = 还没定） */
export const hasLink = (url: string) => url.trim().length > 0;
