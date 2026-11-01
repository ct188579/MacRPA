// 示例参数表，手动维护：参数名与 docs-content/pluginsData.ts 的 tools[].params 保持一致。
//
// 插件还没点过「测试连接」时，左侧「已安装插件」用它列出工具并预填示例参数：
// 参数名取自官网插件文档（pluginsData.ts），值只是可编辑的示例。
// 探测成功后一律以服务端真实 Schema 为准。

export interface McpPresetTool {
  name: string;
  /** 一句话说明（文档原文） */
  what: string;
  /** 关键参数（文档原文，便于在提示里展示） */
  params: string;
  /** 示例参数：用户改值即可运行 */
  args: Record<string, unknown>;
}

export const MCP_PRESETS: Record<string, McpPresetTool[]> = {
  "filesystem": [
    {
      name: "read_text_file",
      what: "读一个文本文件",
      params: "path, head?, tail?",
      args: {
        "path": "/Users/you/Documents/report.txt",
        "head": 20,
        "tail": 20
      },
    },
    {
      name: "read_multiple_files",
      what: "一次读多个文件",
      params: "paths[]",
      args: {
        "paths": [
          "/Users/you/Documents/report.txt"
        ]
      },
    },
    {
      name: "write_file",
      what: "写文件（覆盖）",
      params: "path, content",
      args: {
        "path": "/Users/you/Documents/report.txt",
        "content": "{\"text\":\"你好\"}"
      },
    },
    {
      name: "edit_file",
      what: "按片段替换",
      params: "path, edits[{oldText,newText}]",
      args: {
        "path": "/Users/you/Documents/report.txt",
        "edits": [
          {
            "oldText": "示例",
            "newText": "示例"
          }
        ]
      },
    },
    {
      name: "list_directory",
      what: "列目录",
      params: "path",
      args: {
        "path": "/Users/you/Documents/report.txt"
      },
    },
    {
      name: "directory_tree",
      what: "目录树",
      params: "path",
      args: {
        "path": "/Users/you/Documents/report.txt"
      },
    },
    {
      name: "search_files",
      what: "按文件名 / 内容搜",
      params: "path, pattern",
      args: {
        "path": "/Users/you/Documents/report.txt",
        "pattern": "报表"
      },
    },
    {
      name: "move_file",
      what: "移动 / 重命名",
      params: "source, destination",
      args: {
        "source": "/Users/you/Documents/a.txt",
        "destination": "上海"
      },
    },
    {
      name: "get_file_info",
      what: "文件元信息",
      params: "path",
      args: {
        "path": "/Users/you/Documents/report.txt"
      },
    },
    {
      name: "list_allowed_directories",
      what: "看允许的根目录",
      params: "—",
      args: {},
    },
  ],
  "memory": [
    {
      name: "create_entities",
      what: "新建实体",
      params: "entities[{name,entityType,observations[]}]",
      args: {
        "entities": [
          {
            "name": "示例名称",
            "entityType": "项目",
            "observations": [
              "示例"
            ]
          }
        ]
      },
    },
    {
      name: "create_relations",
      what: "建关系",
      params: "relations[{from,to,relationType}]",
      args: {
        "relations": [
          {
            "from": "示例",
            "to": "示例",
            "relationType": "related"
          }
        ]
      },
    },
    {
      name: "add_observations",
      what: "给实体追加事实",
      params: "observations[{entityName,contents[]}]",
      args: {
        "observations": [
          {
            "entityName": "示例",
            "contents": [
              "示例"
            ]
          }
        ]
      },
    },
    {
      name: "search_nodes",
      what: "按关键词搜",
      params: "query",
      args: {
        "query": "MacRPA 是什么"
      },
    },
    {
      name: "open_nodes",
      what: "按名字取详情",
      params: "names[]",
      args: {
        "names": [
          "日报流程"
        ]
      },
    },
    {
      name: "read_graph",
      what: "读全图",
      params: "—",
      args: {},
    },
    {
      name: "delete_entities",
      what: "删实体",
      params: "entityNames[]",
      args: {
        "entityNames": [
          "日报流程"
        ]
      },
    },
  ],
  "sqlite": [
    {
      name: "read_query",
      what: "执行 SELECT",
      params: "query",
      args: {
        "query": "MacRPA 是什么"
      },
    },
    {
      name: "write_query",
      what: "执行 INSERT / UPDATE / DELETE",
      params: "query",
      args: {
        "query": "MacRPA 是什么"
      },
    },
    {
      name: "create_table",
      what: "建表",
      params: "query",
      args: {
        "query": "MacRPA 是什么"
      },
    },
    {
      name: "list_tables",
      what: "列出所有表",
      params: "—",
      args: {},
    },
    {
      name: "describe_table",
      what: "看表结构",
      params: "table_name",
      args: {
        "table_name": "orders"
      },
    },
    {
      name: "append_insight",
      what: "记一条分析备注",
      params: "insight",
      args: {
        "insight": "本周订单比上周多 12%"
      },
    },
  ],
  "office-excel": [
    {
      name: "excel_info",
      what: "工作表清单与尺寸",
      params: "path",
      args: {
        "path": "/Users/you/Documents/客户名单.xlsx"
      },
    },
    {
      name: "excel_read",
      what: "读内容（rows 二维数组 + records 对象数组）",
      params: "path, sheet?, max_rows?",
      args: {
        "path": "/Users/you/Documents/客户名单.xlsx",
        "sheet": "客户"
      },
    },
    {
      name: "excel_write",
      what: "整本写新工作簿（或 CSV）",
      params: "path, rows, sheet?, bold_header?",
      args: {
        "path": "/Users/you/Documents/客户名单.xlsx",
        "rows": [
          [
            "姓名",
            "电话"
          ],
          [
            "张三",
            "13800000001"
          ]
        ],
        "sheet": "客户"
      },
    },
    {
      name: "excel_append",
      what: "追加行，保留原格式",
      params: "path, rows, sheet?",
      args: {
        "path": "/Users/you/Documents/客户名单.xlsx",
        "rows": [
          [
            "姓名",
            "电话"
          ],
          [
            "张三",
            "13800000001"
          ]
        ],
        "sheet": "客户"
      },
    },
    {
      name: "excel_set_cells",
      what: "改指定单元格，别的不动",
      params: "path, cells, sheet?",
      args: {
        "path": "/Users/you/Documents/客户名单.xlsx",
        "cells": {
          "B2": "张三",
          "C2": 100
        },
        "sheet": "客户"
      },
    },
  ],
  "office-word": [
    {
      name: "word_info",
      what: "段落/表格/字数统计",
      params: "path",
      args: {
        "path": "/Users/you/Documents/合同.docx"
      },
    },
    {
      name: "word_read",
      what: "读成 Markdown",
      params: "path, max_chars?",
      args: {
        "path": "/Users/you/Documents/合同.docx"
      },
    },
    {
      name: "word_write",
      what: "按 Markdown 生成 .docx",
      params: "path, markdown, title?",
      args: {
        "path": "/Users/you/Documents/合同.docx",
        "markdown": "# 项目周报\n\n本周完成 3 项。\n\n- 接口联调\n- 灰度发布",
        "title": "示例标题"
      },
    },
    {
      name: "word_replace",
      what: "替换文字（填模板）",
      params: "path, find, replace?, out?",
      args: {
        "path": "/Users/you/Documents/合同.docx",
        "find": "{{客户名}}",
        "replace": "张三",
        "out": "/Users/you/Documents/合同-已填.docx"
      },
    },
  ],
  "office-pdf": [
    {
      name: "pdf_info",
      what: "页数 / 尺寸 / 元数据",
      params: "path",
      args: {
        "path": "/Users/you/Desktop/年报.pdf"
      },
    },
    {
      name: "pdf_extract",
      what: "按页提取文字",
      params: "path, pages?, max_chars?",
      args: {
        "path": "/Users/you/Desktop/年报.pdf",
        "pages": "1-3"
      },
    },
    {
      name: "pdf_merge",
      what: "按顺序拼合",
      params: "inputs[], output",
      args: {
        "inputs": [
          "/Users/you/Desktop/a.pdf",
          "/Users/you/Desktop/b.pdf"
        ],
        "output": "/Users/you/Desktop/合并.pdf"
      },
    },
    {
      name: "pdf_split",
      what: "抽出指定页（留空 = 全部）",
      params: "path, output, pages?, each?",
      args: {
        "path": "/Users/you/Desktop/年报.pdf",
        "output": "/Users/you/Desktop/合并.pdf",
        "pages": "1-3"
      },
    },
    {
      name: "pdf_create",
      what: "从 Markdown 生成",
      params: "path, markdown, title?, font?",
      args: {
        "path": "/Users/you/Desktop/年报.pdf",
        "markdown": "# 月度小结\n\n本月共处理 128 单。",
        "title": "示例标题"
      },
    },
  ],
  "time": [
    {
      name: "get_current_time",
      what: "取当前时间",
      params: "timezone",
      args: {
        "timezone": "Asia/Shanghai"
      },
    },
    {
      name: "convert_time",
      what: "时区换算",
      params: "source_timezone, time, target_timezone",
      args: {
        "source_timezone": "America/New_York",
        "time": "2026-01-01T09:00:00",
        "target_timezone": "Asia/Shanghai"
      },
    },
  ],
  "markitdown": [
    {
      name: "convert_to_markdown",
      what: "转成 Markdown",
      params: "uri（网址或本地路径）",
      args: {
        "uri": "/Users/you/Documents/年报.pdf"
      },
    },
  ],
  "sequential-thinking": [
    {
      name: "sequentialthinking",
      what: "推进一步思考",
      params: "thought, thoughtNumber, totalThoughts, nextThoughtNeeded",
      args: {
        "thought": "先确认输入文件是否存在",
        "thoughtNumber": 1,
        "totalThoughts": 3,
        "nextThoughtNeeded": true
      },
    },
  ],
  "context7": [
    {
      name: "resolve-library-id",
      what: "库名 → 文档 id",
      params: "libraryName",
      args: {
        "libraryName": "react"
      },
    },
    {
      name: "get-library-docs",
      what: "取文档片段",
      params: "context7CompatibleLibraryID, topic?, tokens?",
      args: {
        "context7CompatibleLibraryID": "/facebook/react",
        "topic": "general",
        "tokens": 2000
      },
    },
  ],
  "everything": [
    {
      name: "echo",
      what: "原样回显",
      params: "message",
      args: {
        "message": "hello"
      },
    },
    {
      name: "add",
      what: "两数相加",
      params: "a, b",
      args: {
        "a": 1,
        "b": 2
      },
    },
    {
      name: "longRunningOperation",
      what: "模拟长任务",
      params: "duration, steps",
      args: {
        "duration": 1,
        "steps": 3
      },
    },
    {
      name: "sampleLLM",
      what: "模拟一次 LLM 调用",
      params: "prompt, maxTokens",
      args: {
        "prompt": "用一句话介绍 MacRPA",
        "maxTokens": 1024
      },
    },
    {
      name: "printEnv",
      what: "打印环境变量",
      params: "—",
      args: {},
    },
  ],
  "git": [
    {
      name: "git_status",
      what: "工作区状态",
      params: "repo_path",
      args: {
        "repo_path": "/Users/you/code/my-project"
      },
    },
    {
      name: "git_diff",
      what: "看 diff",
      params: "repo_path, target?",
      args: {
        "repo_path": "/Users/you/code/my-project"
      },
    },
    {
      name: "git_log",
      what: "提交历史",
      params: "repo_path, max_count?",
      args: {
        "repo_path": "/Users/you/code/my-project",
        "max_count": 10
      },
    },
    {
      name: "git_commit",
      what: "提交",
      params: "repo_path, message",
      args: {
        "repo_path": "/Users/you/code/my-project",
        "message": "hello"
      },
    },
    {
      name: "git_add",
      what: "暂存",
      params: "repo_path, files[]",
      args: {
        "repo_path": "/Users/you/code/my-project",
        "files": [
          "/Users/you/Documents/report.txt"
        ]
      },
    },
    {
      name: "git_create_branch",
      what: "建分支",
      params: "repo_path, branch_name, base_branch?",
      args: {
        "repo_path": "/Users/you/code/my-project",
        "branch_name": "feature/x",
        "base_branch": "main"
      },
    },
    {
      name: "git_checkout",
      what: "切分支",
      params: "repo_path, branch_name",
      args: {
        "repo_path": "/Users/you/code/my-project",
        "branch_name": "feature/x"
      },
    },
    {
      name: "git_show",
      what: "看某个提交",
      params: "repo_path, revision",
      args: {
        "repo_path": "/Users/you/code/my-project",
        "revision": "HEAD"
      },
    },
  ],
  "fetch": [
    {
      name: "fetch",
      what: "抓取并转 Markdown",
      params: "url, max_length?, start_index?, raw?",
      args: {
        "url": "https://example.com",
        "max_length": 5000,
        "start_index": 0,
        "raw": false
      },
    },
  ],
  "firecrawl": [
    {
      name: "firecrawl_scrape",
      what: "抓单页",
      params: "url, formats?, onlyMainContent?",
      args: {
        "url": "https://example.com",
        "formats": [
          "markdown"
        ],
        "onlyMainContent": true
      },
    },
    {
      name: "firecrawl_map",
      what: "列出站点链接",
      params: "url",
      args: {
        "url": "https://example.com"
      },
    },
    {
      name: "firecrawl_crawl",
      what: "整站爬取",
      params: "url, limit?",
      args: {
        "url": "https://example.com",
        "limit": 10
      },
    },
    {
      name: "firecrawl_check_crawl_status",
      what: "查爬取进度",
      params: "id",
      args: {
        "id": "abc123"
      },
    },
    {
      name: "firecrawl_search",
      what: "搜索网页",
      params: "query, limit?",
      args: {
        "query": "MacRPA 是什么",
        "limit": 10
      },
    },
    {
      name: "firecrawl_extract",
      what: "按提示词结构化提取",
      params: "urls[], prompt",
      args: {
        "urls": [
          "https://example.com"
        ],
        "prompt": "用一句话介绍 MacRPA"
      },
    },
  ],
  "github": [
    {
      name: "search_repositories",
      what: "搜仓库",
      params: "query",
      args: {
        "query": "MacRPA 是什么"
      },
    },
    {
      name: "get_file_contents",
      what: "读文件",
      params: "owner, repo, path",
      args: {
        "owner": "your-name",
        "repo": "macrpa",
        "path": "/Users/you/Documents/report.txt"
      },
    },
    {
      name: "create_or_update_file",
      what: "写文件",
      params: "owner, repo, path, content, message, branch",
      args: {
        "owner": "your-name",
        "repo": "macrpa",
        "path": "/Users/you/Documents/report.txt",
        "content": "{\"text\":\"你好\"}",
        "message": "hello",
        "branch": "main"
      },
    },
    {
      name: "create_issue",
      what: "建 issue",
      params: "owner, repo, title, body?",
      args: {
        "owner": "your-name",
        "repo": "macrpa",
        "title": "示例标题",
        "body": "正文内容"
      },
    },
    {
      name: "list_issues",
      what: "列 issue",
      params: "owner, repo, state?",
      args: {
        "owner": "your-name",
        "repo": "macrpa",
        "state": "open"
      },
    },
    {
      name: "create_pull_request",
      what: "建 PR",
      params: "owner, repo, title, head, base, body?",
      args: {
        "owner": "your-name",
        "repo": "macrpa",
        "title": "示例标题",
        "head": 20,
        "base": "示例",
        "body": "正文内容"
      },
    },
    {
      name: "get_pull_request",
      what: "看 PR",
      params: "owner, repo, pull_number",
      args: {
        "owner": "your-name",
        "repo": "macrpa",
        "pull_number": 1
      },
    },
    {
      name: "create_branch",
      what: "建分支",
      params: "owner, repo, branch, from_branch?",
      args: {
        "owner": "your-name",
        "repo": "macrpa",
        "branch": "main",
        "from_branch": "main"
      },
    },
  ],
  "tavily": [
    {
      name: "tavily_search",
      what: "搜索并返回摘要 + 来源",
      params: "query, max_results?, search_depth?, topic?, include_domains?, exclude_domains?, include_raw_content?, time_range?",
      args: {
        "query": "MacRPA 是什么",
        "max_results": 5,
        "search_depth": "basic",
        "topic": "general",
        "include_domains": [],
        "exclude_domains": [],
        "include_raw_content": false
      },
    },
    {
      name: "tavily_extract",
      what: "按 URL 提取正文",
      params: "urls[], extract_depth?",
      args: {
        "urls": [
          "https://example.com"
        ],
        "extract_depth": "basic"
      },
    },
    {
      name: "tavily_crawl",
      what: "爬取站点",
      params: "url, max_depth?, limit?",
      args: {
        "url": "https://example.com",
        "max_depth": 1,
        "limit": 10
      },
    },
    {
      name: "tavily_map",
      what: "列出站点链接",
      params: "url, max_depth?, limit?",
      args: {
        "url": "https://example.com",
        "max_depth": 1,
        "limit": 10
      },
    },
    {
      name: "tavily_research",
      what: "深入检索并给出报告",
      params: "query, model?",
      args: {
        "query": "MacRPA 是什么"
      },
    },
  ],
  "amap": [
    {
      name: "maps_geo",
      what: "地址 → 经纬度",
      params: "address, city?",
      args: {
        "address": "北京市朝阳区望京",
        "city": "北京"
      },
    },
    {
      name: "maps_regeocode",
      what: "经纬度 → 地址",
      params: "location",
      args: {
        "location": "116.397,39.909"
      },
    },
    {
      name: "maps_text_search",
      what: "关键词搜 POI",
      params: "keywords, city?",
      args: {
        "keywords": "咖啡",
        "city": "北京"
      },
    },
    {
      name: "maps_around_search",
      what: "周边搜索",
      params: "keywords, location, radius?",
      args: {
        "keywords": "咖啡",
        "location": "116.397,39.909",
        "radius": 1000
      },
    },
    {
      name: "maps_distance",
      what: "测距",
      params: "origins, destination",
      args: {
        "origins": "116.397,39.909,北京市朝阳区望京",
        "destination": "上海"
      },
    },
    {
      name: "maps_direction_driving",
      what: "驾车路线",
      params: "origin, destination",
      args: {
        "origin": "北京市朝阳区望京",
        "destination": "上海"
      },
    },
    {
      name: "maps_direction_walking",
      what: "步行路线",
      params: "origin, destination",
      args: {
        "origin": "北京市朝阳区望京",
        "destination": "上海"
      },
    },
    {
      name: "maps_direction_transit_integrated",
      what: "公交路线",
      params: "origin, destination, city",
      args: {
        "origin": "北京市朝阳区望京",
        "destination": "上海",
        "city": "北京"
      },
    },
    {
      name: "maps_weather",
      what: "天气",
      params: "city",
      args: {
        "city": "北京"
      },
    },
  ],
  "lark": [
    {
      name: "im.v1.message.create",
      what: "发消息",
      params: "receive_id_type, receive_id, msg_type, content",
      args: {
        "receive_id_type": "open_id",
        "receive_id": "ou_示例",
        "msg_type": "text",
        "content": "{\"text\":\"你好\"}"
      },
    },
    {
      name: "im.v1.message.list",
      what: "拉取消息",
      params: "container_id_type, container_id",
      args: {
        "container_id_type": "chat",
        "container_id": "oc_示例"
      },
    },
    {
      name: "bitable.v1.appTableRecord.create",
      what: "多维表格加记录",
      params: "app_token, table_id, fields",
      args: {
        "app_token": "bascn示例",
        "table_id": "tbl示例",
        "fields": {
          "标题": "示例"
        }
      },
    },
    {
      name: "bitable.v1.appTableRecord.search",
      what: "查记录",
      params: "app_token, table_id, filter",
      args: {
        "app_token": "bascn示例",
        "table_id": "tbl示例",
        "filter": {}
      },
    },
    {
      name: "docx.v1.document.rawContent",
      what: "读文档纯文本",
      params: "document_id",
      args: {
        "document_id": "doxcn示例"
      },
    },
    {
      name: "docx.v1.document.create",
      what: "建文档",
      params: "title, folder_token?",
      args: {
        "title": "示例标题",
        "folder_token": "fldcn示例"
      },
    },
    {
      name: "calendar.v1.event.create",
      what: "建日程",
      params: "calendar_id, summary, start_time, end_time",
      args: {
        "calendar_id": "primary",
        "summary": "每周例会",
        "start_time": "2026-01-01T09:00:00+08:00",
        "end_time": "2026-01-01T10:00:00+08:00"
      },
    },
    {
      name: "task.v1.task.create",
      what: "建任务",
      params: "summary, description?",
      args: {
        "summary": "每周例会",
        "description": "任务说明"
      },
    },
  ],
  "notion": [
    {
      name: "API-post-search",
      what: "搜页面 / 数据库",
      params: "query",
      args: {
        "query": "MacRPA 是什么"
      },
    },
    {
      name: "API-retrieve-a-page",
      what: "读页面属性",
      params: "page_id",
      args: {
        "page_id": "页面 ID"
      },
    },
    {
      name: "API-get-block-children",
      what: "读页面内容块",
      params: "block_id",
      args: {
        "block_id": "block ID"
      },
    },
    {
      name: "API-post-page",
      what: "在父页面下建页",
      params: "parent, properties, children?",
      args: {
        "parent": {
          "page_id": "页面 ID"
        },
        "properties": {
          "title": [
            {
              "text": {
                "content": "示例标题"
              }
            }
          ]
        },
        "children": []
      },
    },
    {
      name: "API-patch-block-children",
      what: "追加内容块",
      params: "block_id, children[]",
      args: {
        "block_id": "block ID",
        "children": []
      },
    },
    {
      name: "API-post-database-query",
      what: "查数据库条目",
      params: "database_id, filter?, sorts?",
      args: {
        "database_id": "database ID",
        "filter": {},
        "sorts": []
      },
    },
  ],
  "playwright": [
    {
      name: "browser_navigate",
      what: "打开网址",
      params: "url",
      args: {
        "url": "https://example.com"
      },
    },
    {
      name: "browser_snapshot",
      what: "拿无障碍快照",
      params: "—",
      args: {},
    },
    {
      name: "browser_click",
      what: "按快照引用点击",
      params: "element, ref",
      args: {
        "element": "搜索框",
        "ref": "e12"
      },
    },
    {
      name: "browser_type",
      what: "输入文本",
      params: "element, ref, text",
      args: {
        "element": "搜索框",
        "ref": "e12",
        "text": "示例文本"
      },
    },
    {
      name: "browser_take_screenshot",
      what: "截图",
      params: "filename?",
      args: {
        "filename": "screenshot.png"
      },
    },
    {
      name: "browser_evaluate",
      what: "执行 JS",
      params: "function",
      args: {
        "function": "() => document.title"
      },
    },
    {
      name: "browser_wait_for",
      what: "等待时间 / 文本",
      params: "time?, text?",
      args: {
        "time": "2026-01-01T09:00:00",
        "text": "示例文本"
      },
    },
    {
      name: "browser_tabs",
      what: "标签页管理",
      params: "action, index?",
      args: {
        "action": "list",
        "index": 0
      },
    },
  ],
  "chrome-devtools": [
    {
      name: "list_pages",
      what: "列出打开的页面",
      params: "—",
      args: {},
    },
    {
      name: "new_page",
      what: "开新页",
      params: "url",
      args: {
        "url": "https://example.com"
      },
    },
    {
      name: "navigate_page",
      what: "跳转",
      params: "url",
      args: {
        "url": "https://example.com"
      },
    },
    {
      name: "take_snapshot",
      what: "页面快照",
      params: "—",
      args: {},
    },
    {
      name: "take_screenshot",
      what: "截图",
      params: "—",
      args: {},
    },
    {
      name: "click",
      what: "点击元素",
      params: "uid",
      args: {
        "uid": "1_3"
      },
    },
    {
      name: "fill",
      what: "填写输入框",
      params: "uid, value",
      args: {
        "uid": "1_3",
        "value": "示例文本"
      },
    },
    {
      name: "console_messages",
      what: "控制台消息",
      params: "—",
      args: {},
    },
    {
      name: "network_requests",
      what: "网络请求",
      params: "—",
      args: {},
    },
    {
      name: "evaluate_script",
      what: "执行 JS",
      params: "function",
      args: {
        "function": "() => document.title"
      },
    },
    {
      name: "performance_start_trace",
      what: "开始性能追踪",
      params: "—",
      args: {},
    },
  ],
  "puppeteer": [
    {
      name: "puppeteer_navigate",
      what: "打开网址",
      params: "url",
      args: {
        "url": "https://example.com"
      },
    },
    {
      name: "puppeteer_screenshot",
      what: "截图",
      params: "name",
      args: {
        "name": "示例名称"
      },
    },
    {
      name: "puppeteer_click",
      what: "点击选择器",
      params: "selector",
      args: {
        "selector": "#login"
      },
    },
    {
      name: "puppeteer_fill",
      what: "填写输入框",
      params: "selector, value",
      args: {
        "selector": "#login",
        "value": "示例文本"
      },
    },
    {
      name: "puppeteer_select",
      what: "选下拉项",
      params: "selector, value",
      args: {
        "selector": "#login",
        "value": "示例文本"
      },
    },
    {
      name: "puppeteer_hover",
      what: "悬停",
      params: "selector",
      args: {
        "selector": "#login"
      },
    },
    {
      name: "puppeteer_evaluate",
      what: "执行 JS",
      params: "script",
      args: {
        "script": "document.title"
      },
    },
  ],
};
