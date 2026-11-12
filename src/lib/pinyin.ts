// 拼音检索：让"djk"能搜到「打开」、"duqu"能搜到「读取文本」。
//
// 为什么手写字符表而不引 `pinyin` 库：
// 那类库连词库带索引动辄几百 KB，而我们的节点名总共只用了几十个汉字。
// 22 个节点手写一张小表，比多一个依赖便宜得多。
// **等节点数超过 60 个、或者要支持用户自定义节点名时，再换成真正的库。**
//
// 表里没有的字不丢，原样拼进去 —— 至少还能按字面搜到，
// 而且以后加节点忘了补表也不会"搜不到"这种更难查的故障。

/** 汉字 → 无声调拼音。多音字取在该词里最常见的读音。 */
const PINYIN: Record<string, string> = {
  // —— 节点名用到的字 ——
  点: "dian", 击: "ji", 输: "shu", 入: "ru", 文: "wen", 本: "ben",
  读: "du", 取: "qu", 按: "an", 下: "xia", 滚: "gun", 动: "dong",
  键: "jian", 等: "deng", 待: "dai", 延: "yan", 断: "duan", 言: "yan", 设: "she",
  批: "pi", 析: "xi", 处: "chu",
  置: "zhi", 变: "bian", 量: "liang", 计: "ji", 算: "suan", 表: "biao",
  自: "zi", 义: "yi",
  格: "ge", 写: "xie", 条: "tiao", 件: "jian", 循: "xun", 环: "huan",
  跳: "tiao", 轮: "lun", 一: "yi", 切: "qie", 签: "qian",
  打: "da", 开: "kai", 请: "qing", 求: "qiu", 操: "cao", 作: "zuo",
  截: "jie", 图: "tu", 通: "tong", 知: "zhi", 人: "ren", 工: "gong",
  接: "jie", 管: "guan", 子: "zi", 流: "liu", 程: "cheng", 节: "jie",
  占: "zhan", 位: "wei",
  // —— 分类名用到的字 ——
  界: "jie", 面: "mian", 数: "shu", 据: "ju", 控: "kong", 制: "zhi",
  系: "xi", 统: "tong", 机: "ji", 协: "xie", 扩: "kuo", 展: "zhan", 插: "cha",
  具: "ju",
  局: "ju", 域: "yu", 共: "gong", 享: "xiang",
  收: "shou", 送: "song", 推: "tui", 手: "shou",
  // —— 常用动作/名词，给以后加节点留余量 ——
  复: "fu", 粘: "zhan", 贴: "tie", 移: "yi", 除: "chu", 删: "shan",
  保: "bao", 存: "cun", 导: "dao", 出: "chu", 判: "pan", 比: "bi",
  视: "shi", 频: "pin",
  较: "jiao", 常: "chang", 用: "yong", 高: "gao", 级: "ji", 像: "xiang",
  识: "shi", 别: "bie", 语: "yu", 音: "yin", 邮: "you", 库: "ku",
  网: "wang", 页: "ye", 浏: "liu", 览: "lan", 器: "qi", 弹: "dan",
  归: "gui", 拦: "lan", 觉: "jue",
  窗: "chuang", 口: "kou", 拖: "tuo", 拽: "zhuai", 悬: "xuan", 停: "ting",
  添: "tian", 加: "jia", 更: "geng", 新: "xin", 查: "cha", 找: "zhao",
  定: "ding", 目: "mu", 标: "biao", 元: "yuan", 素: "su", 搜: "sou",
  索: "suo", 提: "ti", 示: "shi", 错: "cuo", 误: "wu",
  // 正则：zhengze。这两个字目前只出现在「正则提取」里
  正: "zheng", 则: "ze",
  // 图片转 base64 节点的「片」；「图」在下面已有
  片: "pian",
  // 重：本项目的「重」几乎都读 chong（重试 / 重启），不取 zhong
  重: "chong",
  试: "shi", 失: "shi", 败: "bai", 成: "cheng", 功: "gong", 始: "shi",
  束: "shu", 分: "fen", 支: "zhi", 合: "he", 并: "bing", 转: "zhuan",
  换: "huan", 式: "shi", 字: "zi", 符: "fu", 串: "chuan", 列: "lie",
  抓: "zhua", 包: "bao", 抽: "chou", 络: "luo", 载: "zai", 细: "xi",
  选: "xuan", 择: "ze", 框: "kuang", 架: "jia", 录: "lu", 响: "xiang", 向: "xiang",
  剪: "jian", 板: "ban", 寻: "xun", 快: "kuai", 照: "zhao", 深: "shen",
  浅: "qian", 锁: "suo", 屏: "ping", 亮: "liang", 暗: "an", 静: "jing",
  增: "zeng", 状: "zhuang", 态: "tai", 化: "hua", 差: "cha", 异: "yi",
  行: "xing", 单: "dan", 颜: "yan", 色: "se", 时: "shi", 间: "jian",
  日: "ri", 期: "qi", 任: "ren", 务: "wu", 触: "chu", 发: "fa",
  热: "re", 监: "jian", 记: "ji", 回: "hui", 放: "fang",
  演: "yan", 练: "lian", 调: "diao", 值: "zhi", 类: "lei", 型: "xing",
  远: "yuan",
  执: "zhi",
  对: "dui", 象: "xiang", 属: "shu", 性: "xing", 方: "fang", 法: "fa",
  参: "can", 返: "fan", 智: "zhi", 能: "neng", 模: "mo",
  服: "fu", 端: "duan", 密: "mi", 钥: "yao",
  生: "sheng", 话: "hua",
  桌: "zhuo", 唤: "huan", 醒: "xing", 原: "yuan", 压: "ya", 缩: "suo",
  解: "jie", 废: "fei", 纸: "zhi", 篓: "lou", 显: "xian",
  免: "mian", 费: "fei",
  // 电源组：息屏 / 睡眠 / 关机 / 重启 / 注销
  息: "xi", 睡: "shui", 眠: "mian", 关: "guan", 启: "qi",
  注: "zhu", 销: "xiao", 电: "dian", 源: "yuan",
  // 窗口 / 看图 / 系统信息
  看: "kan", 信: "xin", 理: "li",
  // macOS 原生组：快捷指令 / Spotlight 搜索 / 语音朗读
  捷: "jie", 指: "zhi", 令: "ling", 朗: "lang",
  // Agent 组：智能体 / 启动 / 决策 / 路由 / 观察 / 交付 / 记忆
  体: "ti", 决: "jue", 策: "ce", 路: "lu", 由: "you",
  观: "guan", 察: "cha", 交: "jiao", 付: "fu", 忆: "yi",
};

export interface PinyinIndex {
  /** 全拼，例如「读取文本」→ "duquwenben" */
  full: string;
  /** 首字母，例如「读取文本」→ "dqwb" */
  initials: string;
}

/**
 * 生成检索用的拼音索引。
 *
 * 非汉字（字母、数字）原样保留并转小写，所以 `HTTP 请求` 得到
 * `full = "httpqingqiu"`、`initials = "hq"`，搜 `http` 也能命中。
 */
export function pinyinIndex(text: string): PinyinIndex {
  let full = "";
  let initials = "";
  for (const ch of text.toLowerCase()) {
    if (ch === " " || ch === "-" || ch === "_") continue;
    const py = PINYIN[ch];
    if (py) {
      full += py;
      initials += py[0];
    } else {
      full += ch;
      // 字母数字也算一个"字"的首字母，中文里夹英文时 `打开 App` → `dkapp`
      if (/[a-z0-9]/.test(ch)) initials += ch;
    }
  }
  return { full, initials };
}

/** 供自检脚本使用：列出表里缺哪些字 */
export function missingChars(texts: string[]): string[] {
  const missing = new Set<string>();
  for (const t of texts) {
    for (const ch of t) {
      if (/[\u4e00-\u9fa5]/.test(ch) && !PINYIN[ch]) missing.add(ch);
    }
  }
  return [...missing].sort();
}
