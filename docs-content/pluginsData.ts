// 插件数据：官网「内置插件一览」与 AI 小助手手册共用。
// 由 build-docs-skill.mjs 读取，导出成 Markdown——改这里，两边同时生效。

export type Bi = [zh: string, en: string];

export interface PlugInput {
  key: string;
  label: Bi;
  hint: Bi;
  required?: boolean;
  secret?: boolean;
  example: string;
}

export interface PlugTool {
  name: string;
  what: Bi;
  /** 关键参数；只列常用的，完整 schema 以「测试连接」为准 */
  params: string;
}

export interface Plug {
  id: string;
  name: Bi;
  publisher: string;
  runtime: "node" | "uv" | "builtin";
  group: "files" | "data" | "dev" | "search" | "office" | "browser";
  summary: Bi;
  inputs: PlugInput[];
  tools: PlugTool[];
  /**
   * 参数示例值的覆盖表。生成 `mcpPresets.ts` 时优先于全局默认值——
   * 同名参数在不同插件里含义不一样（`path` 在这里是 .xlsx，在 markitdown 里是任意文件）。
   */
  samples?: Record<string, unknown>;
  recipe?: { title: Bi; code: string };
}

export const GROUPS: { key: Plug["group"]; title: Bi }[] = [
  { key: "files", title: ["文件", "Files"] },
  { key: "data", title: ["数据与时间", "Data & Time"] },
  { key: "dev", title: ["开发与抓取", "Dev & Fetching"] },
  { key: "search", title: ["搜索与地图", "Search & Maps"] },
  { key: "office", title: ["办公协作", "Office"] },
  { key: "browser", title: ["浏览器", "Browser"] },
];

export const PLUGINS: Plug[] = [
  // ---------------------------------------------------------------- 文件
  {
    id: "filesystem",
    name: ["文件系统", "Filesystem"],
    publisher: "官方参考实现",
    runtime: "node",
    group: "files",
    summary: [
      "读写、检索、移动本地文件。给流程加一个「自己找文件」的能力。",
      "Read, search and move local files — lets a flow find files on its own.",
    ],
    inputs: [
      {
        key: "dir",
        label: ["允许访问的目录", "Allowed directory"],
        hint: [
          "服务只能在这个目录以内读写；给一个专门的目录比给主目录安全",
          "The server can only touch this directory; a dedicated folder is safer than your home",
        ],
        required: true,
        example: "/Users/你/Documents",
      },
    ],
    tools: [
      { name: "read_text_file", what: ["读一个文本文件", "Read one text file"], params: "path, head?, tail?" },
      { name: "read_multiple_files", what: ["一次读多个文件", "Read several files"], params: "paths[]" },
      { name: "write_file", what: ["写文件（覆盖）", "Write a file"], params: "path, content" },
      { name: "edit_file", what: ["按片段替换", "Patch by snippet"], params: "path, edits[{oldText,newText}]" },
      { name: "list_directory", what: ["列目录", "List a directory"], params: "path" },
      { name: "directory_tree", what: ["目录树", "Directory tree"], params: "path" },
      { name: "search_files", what: ["按文件名 / 内容搜", "Search names or content"], params: "path, pattern" },
      { name: "move_file", what: ["移动 / 重命名", "Move or rename"], params: "source, destination" },
      { name: "get_file_info", what: ["文件元信息", "File metadata"], params: "path" },
      { name: "list_allowed_directories", what: ["看允许的根目录", "Show allowed roots"], params: "—" },
    ],
    recipe: {
      title: ["找报表并读取内容", "Find a report and read it"],
      code: `mcp_call  server=filesystem  tool=search_files
          args={"path":"/Users/你/Documents","pattern":"报表"}
          into=found
mcp_call  server=filesystem  tool=read_text_file
          args={"path":"$found.0.path"}
          into=text`,
    },
  },
  {
    id: "memory",
    name: ["持久记忆", "Memory"],
    publisher: "官方参考实现",
    runtime: "node",
    group: "files",
    summary: [
      "知识图谱式的键值记忆，跨流程保存「上次跑到哪了」这类状态。",
      "Knowledge-graph memory for cross-flow state like where you left off.",
    ],
    inputs: [
      {
        key: "file",
        label: ["记忆文件（可留空）", "Memory file (optional)"],
        hint: ["留空则用服务默认位置", "Blank uses the server default"],
        example: "/Users/你/Documents/macrpa-memory.json",
      },
    ],
    tools: [
      { name: "create_entities", what: ["新建实体", "Create entities"], params: "entities[{name,entityType,observations[]}]" },
      { name: "create_relations", what: ["建关系", "Create relations"], params: "relations[{from,to,relationType}]" },
      { name: "add_observations", what: ["给实体追加事实", "Append facts"], params: "observations[{entityName,contents[]}]" },
      { name: "search_nodes", what: ["按关键词搜", "Search by keyword"], params: "query" },
      { name: "open_nodes", what: ["按名字取详情", "Fetch by name"], params: "names[]" },
      { name: "read_graph", what: ["读全图", "Read the whole graph"], params: "—" },
      { name: "delete_entities", what: ["删实体", "Delete entities"], params: "entityNames[]" },
    ],
    recipe: {
      title: ["记住上次处理到第几行", "Remember the last processed row"],
      code: `mcp_call  server=memory  tool=add_observations
          args={"observations":[{"entityName":"日报流程","contents":["last_row=$index"]}]}`,
    },
  },
  // ---------------------------------------------------------------- 数据与时间
  {
    id: "sqlite",
    name: ["SQLite 数据库", "SQLite Database"],
    publisher: "官方参考实现",
    runtime: "uv",
    group: "data",
    summary: [
      "直接对本地 .db 跑查询、看表结构，不用先写导出脚本。",
      "Query local .db files and inspect schemas directly — no export scripts.",
    ],
    inputs: [
      {
        key: "db",
        label: ["数据库文件", "Database file"],
        hint: ["文件不存在会新建一个空库", "A missing file is created as an empty database"],
        required: true,
        example: "/Users/你/data/app.db",
      },
    ],
    tools: [
      { name: "read_query", what: ["执行 SELECT", "Run a SELECT"], params: "query" },
      { name: "write_query", what: ["执行 INSERT / UPDATE / DELETE", "Run a write"], params: "query" },
      { name: "create_table", what: ["建表", "Create a table"], params: "query" },
      { name: "list_tables", what: ["列出所有表", "List tables"], params: "—" },
      { name: "describe_table", what: ["看表结构", "Describe a table"], params: "table_name" },
      { name: "append_insight", what: ["记一条分析备注", "Record an insight"], params: "insight" },
    ],
    recipe: {
      title: ["统计订单数并取值", "Count orders and read the value"],
      code: `mcp_call  server=sqlite  tool=read_query
          args={"query":"SELECT count(*) AS n FROM orders"}
          into=count
set_var   变量=$count.n`,
    },
  },
  {
    id: "office-excel",
    name: ["Excel 表格", "Excel"],
    publisher: "MacRPA 内置",
    runtime: "builtin",
    group: "office",
    summary: [
      "读写 .xlsx / .xls / .csv：看结构、读区域、新建、追加、改指定单元格。不用装 Node、Python 或 Office。",
      "Read and write .xlsx / .xls / .csv — inspect, read, create, append, patch cells. No Node, Python or Office needed.",
    ],
    inputs: [],
    samples: {
      path: "/Users/you/Documents/客户名单.xlsx",
      sheet: "客户",
      rows: [
        ["姓名", "电话"],
        ["张三", "13800000001"],
      ],
      cells: { B2: "张三", C2: 100 },
    },
    tools: [
      { name: "excel_info", what: ["工作表清单与尺寸", "Sheets and dimensions"], params: "path" },
      { name: "excel_read", what: ["读内容（rows 二维数组 + records 对象数组）", "Read rows / records"], params: "path, sheet?, max_rows?" },
      { name: "excel_write", what: ["整本写新工作簿（或 CSV）", "Write a new workbook"], params: "path, rows, sheet?, bold_header?" },
      { name: "excel_append", what: ["追加行，保留原格式", "Append rows, keep formatting"], params: "path, rows, sheet?" },
      { name: "excel_set_cells", what: ["改指定单元格，别的不动", "Patch specific cells"], params: "path, cells, sheet?" },
    ],
    recipe: {
      title: ["读整张表并逐行处理", "Read a sheet and loop its rows"],
      code: `mcp_call  server=office-excel  tool=excel_read
          args={"path":"~/Documents/客户名单.xlsx","sheet":"客户"}
          into=sheet
loop      遍历 over=$sheet.records   body=填单
填单      用 $row.姓名 / $row.电话`,
    },
  },
  {
    id: "office-word",
    name: ["Word 文档", "Word"],
    publisher: "MacRPA 内置",
    runtime: "builtin",
    group: "office",
    summary: [
      "读写 .docx：解析成 Markdown 交给 AI、按 Markdown 生成文档、按模板替换文字。",
      "Read and write .docx — convert to Markdown for AI, generate from Markdown, fill templates.",
    ],
    inputs: [],
    samples: {
      path: "/Users/you/Documents/合同.docx",
      out: "/Users/you/Documents/合同-已填.docx",
      markdown: "# 项目周报\n\n本周完成 3 项。\n\n- 接口联调\n- 灰度发布",
      find: "{{客户名}}",
      replace: "张三",
    },
    tools: [
      { name: "word_info", what: ["段落/表格/字数统计", "Paragraph, table and word counts"], params: "path" },
      { name: "word_read", what: ["读成 Markdown", "Read as Markdown"], params: "path, max_chars?" },
      { name: "word_write", what: ["按 Markdown 生成 .docx", "Generate .docx from Markdown"], params: "path, markdown, title?" },
      { name: "word_replace", what: ["替换文字（填模板）", "Replace text (fill templates)"], params: "path, find, replace?, out?" },
    ],
    recipe: {
      title: ["把合同读成 Markdown 交给 AI", "Turn a contract into Markdown for AI"],
      code: `mcp_call  server=office-word  tool=word_read
          args={"path":"~/Documents/合同.docx"}
          into=doc
ai        提示词=总结要点：$doc.markdown`,
    },
  },
  {
    id: "office-pdf",
    name: ["PDF 文档", "PDF"],
    publisher: "MacRPA 内置",
    runtime: "builtin",
    group: "office",
    summary: [
      "读页数与尺寸、按页提取文字、拼合、拆页、从 Markdown 生成 PDF（嵌入系统中文字体）。",
      "Inspect, extract text by page, merge, split, and generate PDFs from Markdown with embedded CJK fonts.",
    ],
    inputs: [],
    samples: {
      path: "/Users/you/Desktop/年报.pdf",
      inputs: ["/Users/you/Desktop/a.pdf", "/Users/you/Desktop/b.pdf"],
      output: "/Users/you/Desktop/合并.pdf",
      pages: "1-3",
      markdown: "# 月度小结\n\n本月共处理 128 单。",
    },
    tools: [
      { name: "pdf_info", what: ["页数 / 尺寸 / 元数据", "Pages, size, metadata"], params: "path" },
      { name: "pdf_extract", what: ["按页提取文字", "Extract text by page"], params: "path, pages?, max_chars?" },
      { name: "pdf_merge", what: ["按顺序拼合", "Merge in order"], params: "inputs[], output" },
      { name: "pdf_split", what: ["抽出指定页（留空 = 全部）", "Extract pages (blank = all)"], params: "path, output, pages?, each?" },
      { name: "pdf_create", what: ["从 Markdown 生成", "Generate from Markdown"], params: "path, markdown, title?, font?" },
    ],
    recipe: {
      title: ["把一堆 PDF 拼成一份", "Merge a batch of PDFs"],
      code: `mcp_call  server=office-pdf  tool=pdf_merge
          args={"inputs":["~/Desktop/a.pdf","~/Desktop/b.pdf"],"output":"~/Desktop/合并.pdf"}
          into=merged`,
    },
  },
  {
    id: "time",
    name: ["时间与时区", "Time"],
    publisher: "官方参考实现",
    runtime: "uv",
    group: "data",
    summary: [
      "时区换算、当前时间；「按纽约时间发通知」不用自己算。",
      "Timezone conversion and current time — no manual math for cross-timezone flows.",
    ],
    inputs: [
      {
        key: "tz",
        label: ["本地时区（可留空）", "Timezone (optional)"],
        hint: ["留空交给系统判断", "Blank lets the system decide"],
        example: "Asia/Shanghai",
      },
    ],
    tools: [
      { name: "get_current_time", what: ["取当前时间", "Current time"], params: "timezone" },
      { name: "convert_time", what: ["时区换算", "Convert between zones"], params: "source_timezone, time, target_timezone" },
    ],
    recipe: {
      title: ["取纽约当前时间", "Current time in New York"],
      code: `mcp_call  server=time  tool=get_current_time
          args={"timezone":"America/New_York"}
          into=now`,
    },
  },
  {
    id: "markitdown",
    name: ["网页转 Markdown", "MarkItDown"],
    publisher: "微软 MarkItDown",
    runtime: "uv",
    group: "data",
    summary: [
      "把网址或本地文件（PDF / Word / PPT / 图片）转成 Markdown，交给 AI 节点读。",
      "Converts URLs or local files (PDF / Word / PPT / images) into Markdown for AI nodes.",
    ],
    inputs: [],
    tools: [
      { name: "convert_to_markdown", what: ["转成 Markdown", "Convert to Markdown"], params: "uri（网址或本地路径）" },
    ],
    recipe: {
      title: ["PDF 转 Markdown 再总结", "PDF → Markdown → summary"],
      code: `mcp_call  server=markitdown  tool=convert_to_markdown
          args={"uri":"/Users/你/Downloads/年报.pdf"}
          into=md
ai        提示词=用三点总结这份年报  附带内容=$md  结果存入 $digest`,
    },
  },
  // ---------------------------------------------------------------- 开发与抓取
  {
    id: "sequential-thinking",
    name: ["结构化思考", "Sequential Thinking"],
    publisher: "官方参考实现",
    runtime: "node",
    group: "dev",
    summary: [
      "把复杂任务拆成可修订的思考步骤，配合 AI / Agent 做多步推理。",
      "Breaks complex tasks into revisable thinking steps for AI / Agent reasoning.",
    ],
    inputs: [],
    tools: [
      {
        name: "sequentialthinking",
        what: ["推进一步思考", "Advance one thought"],
        params: "thought, thoughtNumber, totalThoughts, nextThoughtNeeded",
      },
    ],
  },
  {
    id: "context7",
    name: ["Context7 文档", "Context7 Docs"],
    publisher: "Upstash",
    runtime: "node",
    group: "dev",
    summary: [
      "按库名取最新文档与示例代码；写脚本节点前先查清楚 API，少猜参数。",
      "Fetches up-to-date docs and examples per library; check APIs before writing script nodes.",
    ],
    inputs: [
      {
        key: "key",
        label: ["Context7 API Key（可留空）", "Context7 API key (optional)"],
        hint: ["留空也能用，只是限流更紧；要更高额度去 context7.com 申请", "Works without one with tighter limits; get more at context7.com"],
        secret: true,
        example: "ctx7sk_...",
      },
    ],
    tools: [
      { name: "resolve-library-id", what: ["库名 → 文档 id", "Library name → doc id"], params: "libraryName" },
      { name: "get-library-docs", what: ["取文档片段", "Fetch docs"], params: "context7CompatibleLibraryID, topic?, tokens?" },
    ],
  },
  {
    id: "everything",
    name: ["Everything（自测）", "Everything (self-test)"],
    publisher: "官方参考实现",
    runtime: "node",
    group: "dev",
    summary: [
      "官方测试服务，工具齐全，用来先确认「连接这件事本身」能跑通。",
      "The official test server with a bit of everything — proves connectivity works.",
    ],
    inputs: [],
    tools: [
      { name: "echo", what: ["原样回显", "Echo back"], params: "message" },
      { name: "add", what: ["两数相加", "Add two numbers"], params: "a, b" },
      { name: "longRunningOperation", what: ["模拟长任务", "Simulate a long task"], params: "duration, steps" },
      { name: "sampleLLM", what: ["模拟一次 LLM 调用", "Simulate an LLM call"], params: "prompt, maxTokens" },
      { name: "printEnv", what: ["打印环境变量", "Print the environment"], params: "—" },
    ],
  },
  {
    id: "git",
    name: ["Git 仓库", "Git Repository"],
    publisher: "官方参考实现",
    runtime: "uv",
    group: "dev",
    summary: [
      "查提交、看 diff、读文件历史，给「改完代码自动提交」这类流程用。",
      "Inspect commits, diffs and file history for auto-commit style flows.",
    ],
    inputs: [
      {
        key: "repo",
        label: ["仓库路径", "Repo path"],
        hint: ["留空则用当前目录", "Blank uses the current directory"],
        example: "/Users/你/code/my-project",
      },
    ],
    tools: [
      { name: "git_status", what: ["工作区状态", "Working tree status"], params: "repo_path" },
      { name: "git_diff", what: ["看 diff", "Show a diff"], params: "repo_path, target?" },
      { name: "git_log", what: ["提交历史", "Commit log"], params: "repo_path, max_count?" },
      { name: "git_commit", what: ["提交", "Commit"], params: "repo_path, message" },
      { name: "git_add", what: ["暂存", "Stage"], params: "repo_path, files[]" },
      { name: "git_create_branch", what: ["建分支", "Create a branch"], params: "repo_path, branch_name, base_branch?" },
      { name: "git_checkout", what: ["切分支", "Check out"], params: "repo_path, branch_name" },
      { name: "git_show", what: ["看某个提交", "Show a revision"], params: "repo_path, revision" },
    ],
  },
  {
    id: "fetch",
    name: ["网页抓取", "Fetch"],
    publisher: "官方参考实现",
    runtime: "uv",
    group: "dev",
    summary: [
      "抓网页并转成干净文本，比 HTTP 节点多一步正文提取和格式转换。",
      "Fetches pages as clean text — adds extraction and formatting on top of plain HTTP.",
    ],
    inputs: [],
    tools: [
      { name: "fetch", what: ["抓取并转 Markdown", "Fetch as Markdown"], params: "url, max_length?, start_index?, raw?" },
    ],
  },
  {
    id: "firecrawl",
    name: ["Firecrawl 抓取", "Firecrawl"],
    publisher: "Firecrawl",
    runtime: "node",
    group: "dev",
    summary: [
      "批量抓取、整站爬取、结构化提取；一次拿一个站的一批页面。",
      "Batch / site-wide crawling and structured extraction at scale.",
    ],
    inputs: [
      {
        key: "key",
        label: ["Firecrawl API Key", "Firecrawl API key"],
        hint: ["firecrawl.dev 注册后免费额度每月 1000 credits", "1,000 free credits per month after signing up at firecrawl.dev"],
        required: true,
        secret: true,
        example: "fc-...",
      },
    ],
    tools: [
      { name: "firecrawl_scrape", what: ["抓单页", "Scrape one page"], params: "url, formats?, onlyMainContent?" },
      { name: "firecrawl_map", what: ["列出站点链接", "List site URLs"], params: "url" },
      { name: "firecrawl_crawl", what: ["整站爬取", "Crawl a site"], params: "url, limit?" },
      { name: "firecrawl_check_crawl_status", what: ["查爬取进度", "Check crawl status"], params: "id" },
      { name: "firecrawl_search", what: ["搜索网页", "Search the web"], params: "query, limit?" },
      { name: "firecrawl_extract", what: ["按提示词结构化提取", "Structured extraction"], params: "urls[], prompt" },
    ],
  },
  {
    id: "github",
    name: ["GitHub", "GitHub"],
    publisher: "官方参考实现",
    runtime: "node",
    group: "dev",
    summary: [
      "建 issue、查 PR、读仓库；发布后自动开一条变更记录。",
      "Create issues, inspect PRs, read repos — e.g. auto changelog after release.",
    ],
    inputs: [
      {
        key: "token",
        label: ["Personal Access Token", "Personal access token"],
        hint: ["只需要 repo 权限；存进本机配置文件（0600），不进流程文件", "Only repo scope; stored locally (0600), never in flow files"],
        required: true,
        secret: true,
        example: "github_pat_...",
      },
    ],
    tools: [
      { name: "search_repositories", what: ["搜仓库", "Search repos"], params: "query" },
      { name: "get_file_contents", what: ["读文件", "Read a file"], params: "owner, repo, path" },
      { name: "create_or_update_file", what: ["写文件", "Write a file"], params: "owner, repo, path, content, message, branch" },
      { name: "create_issue", what: ["建 issue", "Create an issue"], params: "owner, repo, title, body?" },
      { name: "list_issues", what: ["列 issue", "List issues"], params: "owner, repo, state?" },
      { name: "create_pull_request", what: ["建 PR", "Create a PR"], params: "owner, repo, title, head, base, body?" },
      { name: "get_pull_request", what: ["看 PR", "Get a PR"], params: "owner, repo, pull_number" },
      { name: "create_branch", what: ["建分支", "Create a branch"], params: "owner, repo, branch, from_branch?" },
    ],
    recipe: {
      title: ["发布后开一条 issue", "Open an issue after a release"],
      code: `mcp_call  server=github  tool=create_issue
          args={"owner":"me","repo":"macrpa","title":"v$version 已发布","body":"$notes"}
          into=issue`,
    },
  },
  // ---------------------------------------------------------------- 搜索与地图
  {
    id: "tavily",
    name: ["Tavily 搜索", "Tavily Search"],
    publisher: "Tavily",
    runtime: "node",
    group: "search",
    summary: [
      "面向 AI 的网页搜索：一次调用返回摘要与来源链接。",
      "AI-oriented web search: one call returns summaries with source links.",
    ],
    inputs: [
      {
        key: "key",
        label: ["Tavily API Key", "Tavily API key"],
        hint: ["在 tavily.com 控制台申请（有免费额度）", "Get one in the tavily.com console (free tier available)"],
        required: true,
        secret: true,
        example: "tvly-...",
      },
    ],
    // 工具名以 tavily-mcp 实际 `tools/list` 为准：用下划线，
    // 写成 tavily-search 会在运行时撞 -32601 Unknown tool。
    tools: [
      { name: "tavily_search", what: ["搜索并返回摘要 + 来源", "Search with summaries and sources"], params: "query, max_results?, search_depth?, topic?, include_domains?, exclude_domains?, include_raw_content?, time_range?" },
      { name: "tavily_extract", what: ["按 URL 提取正文", "Extract page content"], params: "urls[], extract_depth?" },
      { name: "tavily_crawl", what: ["爬取站点", "Crawl a site"], params: "url, max_depth?, limit?" },
      { name: "tavily_map", what: ["列出站点链接", "Map site URLs"], params: "url, max_depth?, limit?" },
      { name: "tavily_research", what: ["深入检索并给出报告", "Deep research report"], params: "query, model?" },
    ],
    recipe: {
      title: ["先查资料再总结", "Search, then summarize"],
      code: `mcp_call  server=tavily  tool=tavily_search
          args={"query":"$topic","max_results":5}
          into=search
ai        提示词=根据搜索结果写 200 字摘要  附带内容=$search  结果存入 $digest`,
    },
  },
  {
    id: "amap",
    name: ["高德地图", "AMap"],
    publisher: "高德官方",
    runtime: "node",
    group: "search",
    summary: [
      "地理编码、周边搜索、路线规划、天气；地址转经纬度、按距离筛门店。",
      "Geocoding, POI search, routing, weather; address → coordinates, distance filters.",
    ],
    inputs: [
      {
        key: "key",
        label: ["高德 API Key", "AMap API key"],
        hint: [
          "lbs.amap.com → 控制台 → 应用管理；要选 Web 服务，不是 JS API",
          "lbs.amap.com → console → app management; choose Web Service, not JS API",
        ],
        required: true,
        secret: true,
        example: "在控制台创建「Web 服务」类型的 Key",
      },
    ],
    tools: [
      { name: "maps_geo", what: ["地址 → 经纬度", "Address → coordinates"], params: "address, city?" },
      { name: "maps_regeocode", what: ["经纬度 → 地址", "Coordinates → address"], params: "location" },
      { name: "maps_text_search", what: ["关键词搜 POI", "Search POIs"], params: "keywords, city?" },
      { name: "maps_around_search", what: ["周边搜索", "Search nearby"], params: "keywords, location, radius?" },
      { name: "maps_distance", what: ["测距", "Distance"], params: "origins, destination" },
      { name: "maps_direction_driving", what: ["驾车路线", "Driving route"], params: "origin, destination" },
      { name: "maps_direction_walking", what: ["步行路线", "Walking route"], params: "origin, destination" },
      { name: "maps_direction_transit_integrated", what: ["公交路线", "Transit route"], params: "origin, destination, city" },
      { name: "maps_weather", what: ["天气", "Weather"], params: "city" },
    ],
  },
  // ---------------------------------------------------------------- 办公协作
  {
    id: "lark",
    name: ["飞书", "Lark / Feishu"],
    publisher: "飞书官方",
    runtime: "node",
    group: "office",
    summary: [
      "消息、云文档、多维表格、日历、任务、邮箱、云盘——飞书官方 OpenAPI MCP。",
      "Messaging, docs, Base, calendar, tasks, mail, Drive — the official Lark OpenAPI MCP.",
    ],
    inputs: [
      {
        key: "app_id",
        label: ["App ID", "App ID"],
        hint: ["飞书开放平台 → 开发者后台 → 创建企业自建应用后拿到", "Create a custom app in the Lark developer console"],
        required: true,
        example: "cli_xxxxxxxxxxxx",
      },
      {
        key: "app_secret",
        label: ["App Secret", "App Secret"],
        hint: [
          "还要在「权限管理」里开通 im:message / bitable / docx 等权限并发布版本",
          "Also grant im:message / bitable / docx scopes and publish a version",
        ],
        required: true,
        secret: true,
        example: "应用凭证里的 Secret",
      },
    ],
    tools: [
      { name: "im.v1.message.create", what: ["发消息", "Send a message"], params: "receive_id_type, receive_id, msg_type, content" },
      { name: "im.v1.message.list", what: ["拉取消息", "List messages"], params: "container_id_type, container_id" },
      { name: "bitable.v1.appTableRecord.create", what: ["多维表格加记录", "Append a Base record"], params: "app_token, table_id, fields" },
      { name: "bitable.v1.appTableRecord.search", what: ["查记录", "Search records"], params: "app_token, table_id, filter" },
      { name: "docx.v1.document.rawContent", what: ["读文档纯文本", "Read doc text"], params: "document_id" },
      { name: "docx.v1.document.create", what: ["建文档", "Create a doc"], params: "title, folder_token?" },
      { name: "calendar.v1.event.create", what: ["建日程", "Create an event"], params: "calendar_id, summary, start_time, end_time" },
      { name: "task.v1.task.create", what: ["建任务", "Create a task"], params: "summary, description?" },
    ],
    recipe: {
      title: ["抓取结果写进多维表格", "Append scrape results to a Base"],
      code: `browser_extract  行=.item  列=标题:a  存入 $rows
mcp_call  server=lark  tool=bitable.v1.appTableRecord.create
          args={"app_token":"$base","table_id":"$tbl","fields":{"标题":"$rows.0.标题"}}
          into=record`,
    },
  },
  {
    id: "notion",
    name: ["Notion 知识库", "Notion"],
    publisher: "Notion 官方",
    runtime: "node",
    group: "office",
    summary: [
      "搜页面、读文档、建条目、改属性；抓取结果自动归档到 Notion。",
      "Search pages, read docs, create entries, edit properties; archive results into Notion.",
    ],
    inputs: [
      {
        key: "token",
        label: ["集成 Token", "Integration token"],
        hint: [
          "Notion 设置 → 连接 → 开发集成里创建；还要在目标页面的「共享」里把这个集成加上，否则工具只能看到空列表",
          "Create it under Settings → Connections → Develop integrations, and share the target page with it — otherwise tools see an empty list",
        ],
        required: true,
        secret: true,
        example: "ntn_...",
      },
    ],
    tools: [
      { name: "API-post-search", what: ["搜页面 / 数据库", "Search pages and databases"], params: "query" },
      { name: "API-retrieve-a-page", what: ["读页面属性", "Read page properties"], params: "page_id" },
      { name: "API-get-block-children", what: ["读页面内容块", "Read child blocks"], params: "block_id" },
      { name: "API-post-page", what: ["在父页面下建页", "Create a page"], params: "parent, properties, children?" },
      { name: "API-patch-block-children", what: ["追加内容块", "Append blocks"], params: "block_id, children[]" },
      { name: "API-post-database-query", what: ["查数据库条目", "Query a database"], params: "database_id, filter?, sorts?" },
    ],
  },
  // ---------------------------------------------------------------- 浏览器
  {
    id: "playwright",
    name: ["Playwright 浏览器", "Playwright Browser"],
    publisher: "微软",
    runtime: "node",
    group: "browser",
    summary: [
      "带无障碍快照的浏览器操作，比裸 CDP 更适合「按语义点按钮」。",
      "Browser control with accessibility snapshots — semantic clicking beyond raw CDP.",
    ],
    inputs: [],
    tools: [
      { name: "browser_navigate", what: ["打开网址", "Navigate"], params: "url" },
      { name: "browser_snapshot", what: ["拿无障碍快照", "Accessibility snapshot"], params: "—" },
      { name: "browser_click", what: ["按快照引用点击", "Click by snapshot ref"], params: "element, ref" },
      { name: "browser_type", what: ["输入文本", "Type text"], params: "element, ref, text" },
      { name: "browser_take_screenshot", what: ["截图", "Screenshot"], params: "filename?" },
      { name: "browser_evaluate", what: ["执行 JS", "Evaluate JS"], params: "function" },
      { name: "browser_wait_for", what: ["等待时间 / 文本", "Wait for time or text"], params: "time?, text?" },
      { name: "browser_tabs", what: ["标签页管理", "Tab management"], params: "action, index?" },
    ],
  },
  {
    id: "chrome-devtools",
    name: ["Chrome 开发者工具", "Chrome DevTools"],
    publisher: "Chrome 团队",
    runtime: "node",
    group: "browser",
    summary: [
      "性能追踪、控制台报错、网络请求、无障碍快照——负责「诊断」，内置 CDP 节点负责「执行」。",
      "Perf traces, console errors, network, a11y snapshots — it diagnoses while built-in CDP nodes execute.",
    ],
    inputs: [],
    tools: [
      { name: "list_pages", what: ["列出打开的页面", "List open pages"], params: "—" },
      { name: "new_page", what: ["开新页", "Open a page"], params: "url" },
      { name: "navigate_page", what: ["跳转", "Navigate"], params: "url" },
      { name: "take_snapshot", what: ["页面快照", "Page snapshot"], params: "—" },
      { name: "take_screenshot", what: ["截图", "Screenshot"], params: "—" },
      { name: "click", what: ["点击元素", "Click an element"], params: "uid" },
      { name: "fill", what: ["填写输入框", "Fill an input"], params: "uid, value" },
      { name: "console_messages", what: ["控制台消息", "Console messages"], params: "—" },
      { name: "network_requests", what: ["网络请求", "Network requests"], params: "—" },
      { name: "evaluate_script", what: ["执行 JS", "Evaluate JS"], params: "function" },
      { name: "performance_start_trace", what: ["开始性能追踪", "Start a perf trace"], params: "—" },
    ],
  },
  {
    id: "puppeteer",
    name: ["Puppeteer 浏览器", "Puppeteer Browser"],
    publisher: "官方参考实现",
    runtime: "node",
    group: "browser",
    summary: [
      "自带 Chromium 的浏览器自动化，能截图、执行 JS、点链接。",
      "Browser automation with bundled Chromium: screenshot, JS, click links.",
    ],
    inputs: [],
    tools: [
      { name: "puppeteer_navigate", what: ["打开网址", "Navigate"], params: "url" },
      { name: "puppeteer_screenshot", what: ["截图", "Screenshot"], params: "name" },
      { name: "puppeteer_click", what: ["点击选择器", "Click a selector"], params: "selector" },
      { name: "puppeteer_fill", what: ["填写输入框", "Fill an input"], params: "selector, value" },
      { name: "puppeteer_select", what: ["选下拉项", "Select an option"], params: "selector, value" },
      { name: "puppeteer_hover", what: ["悬停", "Hover"], params: "selector" },
      { name: "puppeteer_evaluate", what: ["执行 JS", "Evaluate JS"], params: "script" },
    ],
  },
];

