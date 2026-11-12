<!-- 手动维护：与 docs-content/（教程正文、节点参数表、插件数据）保持同步。节点数 124，插件数 22。 -->
# MacRPA 工作流手册

> 这是 MacRPA 内置 AI 小助手使用的知识库（skill），内容取自 `docs-content/`
> 里的教程正文、节点参数表与插件数据（手动同步）。写流程时优先依据
> 这里的字段名、默认值与取值，不要凭记忆编造节点字段。内容跟着代码走。

## 怎么用这份手册

1. 用户要一条新流程：先确认触发方式、数据来源、输出位置，再选节点。
2. 节点字段名、类型、默认值一律以「节点参考」为准；字段直接摊在节点对象上，没有 `data` 层。
3. 写完必须自检：entry 存在、边两端存在、id 不重复、字段类型匹配（数字不加引号）。
4. 插件调用用 `mcp_call`，`args` 是 JSON **字符串**，里面可用 `$变量`。

## 流程文件格式（JSON）

顶层字段：

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | string | 否 | 流程 id，缺省自动补 |
| `name` | string | 否 | 流程名 |
| `version` | number | 否 | 固定 1 |
| `description` | string | 否 | 一句话说明 |
| `variables` | array | 否 | 初始变量 `{name, value, description}` |
| `nodes` | array | 是 | 节点列表，至少一个 |
| `edges` | array | 否 | `{from, to, label?}` |
| `entry` | string | 是 | 入口节点 id |
| `triggers` | array | 否 | 触发方式，缺省手动 |

节点对象 = 公共字段 + 该类型的字段，平铺在同一个对象里：

- `id`：流程内唯一，建议 start / step1 这类可读名字
- `label`：画布显示名
- `type`：节点类型（snake_case）；预设节点用基础类型 + 判别字段
- `retry`：`{max_attempts, delay_ms, backoff}`，backoff = none / linear / exponential
- `on_error`：`abort`（默认）/ `continue` / `{"goto":"节点id"}`
- `position`：`[x, y]`，可省略

边标签：无条件边不用 label；条件节点用 `true` / `false` 两条出边；循环体从循环节点指向体入口用 `body`，体尾连回循环节点；循环出口 / 拆分完成用 `done`；错误边用 `error`。

触发器：`{"type":"manual"}`、`{"type":"schedule","cron":"0 9 * * *"}`、`{"type":"file_watch","path":"~/Desktop/in"}`、`{"type":"hotkey","combo":"cmd+shift+r"}`、`{"type":"login"}`。

变量：字符串字段里写 `$name` 会在运行时替换；整串是 `$var` 时保留类型（表格 / 列表 / 数字）；嵌在文本里转成字符串；变量名可以是中文。

校验规则（不满足就渲染失败）：

1. `nodes` 非空，`entry` 必须指向存在的节点；
2. 节点 id 不重复；
3. 每条边的 from / to 都存在；
4. `on_error.goto`、循环节点的 `body_entry` 都存在；
5. 字段类型匹配（数字不写成字符串、布尔不写成 0/1）；
6. `type` 必须是已知类型，预设节点要带判别字段。

界面节点定位：`target` 是对象，`selector.candidates` 由拾取器生成；空 candidates 会在解析阶段失败，不要手写空 selector。浏览器节点用字符串选择器：CSS、`text=登录`、`role=button[name="提交"]`、`xpath=//td[2]`、`a >>> b`（穿透 shadow DOM）。

## 完整示例

```json
{
  "id": "headlines",
  "name": "抓取头条并写入 Excel",
  "version": 1,
  "variables": [{ "name": "url", "value": "https://news.ycombinator.com", "description": "起始页" }],
  "nodes": [
    { "id": "start", "label": "打开网页", "type": "browser_open", "url": "$url", "headless": true },
    { "id": "wait", "label": "等待列表", "type": "browser_wait", "selector": ".titleline", "state": "visible", "timeout_ms": 15000 },
    { "id": "grab", "label": "抽取标题", "type": "browser_extract", "row": ".titleline", "columns": "标题=a\n链接=a@href", "into": "rows" },
    { "id": "save", "label": "写入 Excel", "type": "mcp_call", "server": "office-excel", "tool": "excel_write", "args": "{\"path\":\"~/Desktop/headlines.xlsx\",\"rows\":\"$rows\"}", "into": "saved" }
  ],
  "edges": [
    { "from": "start", "to": "wait" },
    { "from": "wait", "to": "grab" },
    { "from": "grab", "to": "save" }
  ],
  "entry": "start",
  "triggers": [{ "type": "manual" }]
}
```

## 节点参考

### 分类：界面操作

### 点击（`click`）

> 写操作，会改动本机数据

参数：
- `target`（界面元素，默认 {"description":"","app":null,"selector":{"candidates":[],"mi…）：界面元素，用拾取器采（手写空 selector 会在解析阶段失败）。
- `button`（下拉，默认 "left"）：鼠标键：left / right / middle。；可选值 `left` / `right` / `middle`
- `count`（数字，默认 1）：次数。

JSON 写法：

```json
{"id":"n1","label":"点击","type":"click","target":{"description":"","app":null,"selector":{"candidates":[],"min_score":0.75,"min_margin":0.15}},"button":"left","count":1}
```

### 输入文本（`type_text`）

> 写操作，会改动本机数据

参数：
- `target`（界面元素，默认 {"description":"","app":null,"selector":{"candidates":[],"mi…）：界面元素，用拾取器采（手写空 selector 会在解析阶段失败）。
- `text`（多行文本，默认 ""）：文本内容，支持 $变量。
- `clear_first`（开关，默认 false）：开启则先清空输入框再输入。

JSON 写法：

```json
{"id":"n1","label":"输入文本","type":"type_text","target":{"description":"","app":null,"selector":{"candidates":[],"min_score":0.75,"min_margin":0.15}},"text":"","clear_first":false}
```

### 读取文本（`read_text`）

参数：
- `target`（界面元素，默认 {"description":"","app":null,"selector":{"candidates":[],"mi…）：界面元素，用拾取器采（手写空 selector 会在解析阶段失败）。
- `into`（文本，默认 "text"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"读取文本","type":"read_text","target":{"description":"","app":null,"selector":{"candidates":[],"min_score":0.75,"min_margin":0.15}},"into":"text"}
```

### 按下（`press`）

> 写操作，会改动本机数据

参数：
- `target`（界面元素，默认 {"description":"","app":null,"selector":{"candidates":[],"mi…）：界面元素，用拾取器采（手写空 selector 会在解析阶段失败）。

JSON 写法：

```json
{"id":"n1","label":"按下","type":"press","target":{"description":"","app":null,"selector":{"candidates":[],"min_score":0.75,"min_margin":0.15}}}
```

### 滚动（`scroll`）

参数：
- `target`（界面元素，默认 {"description":"","app":null,"selector":{"candidates":[],"mi…）：界面元素，用拾取器采（手写空 selector 会在解析阶段失败）。
- `delta`（数字，默认 -3）：滚动量：正数向下 / 向右，负数反向。

JSON 写法：

```json
{"id":"n1","label":"滚动","type":"scroll","target":{"description":"","app":null,"selector":{"candidates":[],"min_score":0.75,"min_margin":0.15}},"delta":-3}
```

### 悬停（`hover`）

参数：
- `target`（界面元素，默认 {"description":"","app":null,"selector":{"candidates":[],"mi…）：界面元素，用拾取器采（手写空 selector 会在解析阶段失败）。
- `dwell_ms`（数字，默认 400）：光标停在那里多久。菜单类一般 300–600ms 就展开；太短会被当成路过

JSON 写法：

```json
{"id":"n1","label":"悬停","type":"hover","target":{"description":"","app":null,"selector":{"candidates":[],"min_score":0.75,"min_margin":0.15}},"dwell_ms":400}
```

### 拖拽（`drag`）

> 写操作，会改动本机数据

参数：
- `from`（界面元素，默认 {"description":"","app":null,"selector":{"candidates":[],"mi…）：起点（路径 / 节点 / 值，见节点说明）。
- `to`（界面元素，默认 null）：填了就用它的中心；和下面的坐标二选一
- `to_point`（坐标，默认 null）：屏幕点坐标（左上角原点）。不知道元素在哪时用它，如滑块拖到某个位置
- `duration_ms`（数字，默认 600）：拖得越慢越像人手。太短（<100ms）某些控件会不认

JSON 写法：

```json
{"id":"n1","label":"拖拽","type":"drag","from":{"description":"","app":null,"selector":{"candidates":[],"min_score":0.75,"min_margin":0.15}},"to":null,"to_point":null,"duration_ms":600}
```

### 找图点击（`find_image`）

> 写操作，会改动本机数据

参数：
- `template`（文本，默认 ""）：PNG / JPEG，支持 $变量。用「截图」节点先截一块按钮存下来最省事
- `threshold`（数字，默认 0.88）：默认 0.88。同机同主题通常是 0.99+；压到 0.7 会开始乱匹配
- `region`（矩形，默认 null）：留空 = 主屏全屏。给了区域更快，也避免在别的窗口里找到长得一样的东西
- `click`（开关，默认 false）：算写操作；演练模式下只定位不点
- `into`（文本，默认 "hit"）：found / x / y / score；找不到时 found=false（不算失败，交给条件节点分支）

JSON 写法：

```json
{"id":"n1","label":"找图点击","type":"find_image","template":"","threshold":0.88,"region":null,"click":false,"into":"hit"}
```

### 按键（`key`）

参数：
- `combo`（文本，默认 "return"）：如 return / tab / cmd+s / ctrl+a / down；修饰键可用 ⌘⌥⇧⌃ 连写
- `count`（数字，默认 1）：次数。

JSON 写法：

```json
{"id":"n1","label":"按键","type":"key","combo":"return","count":1}
```

### 等待（`wait_for`）

参数：
- `target`（界面元素，默认 {"description":"","app":null,"selector":{"candidates":[],"mi…）：界面元素，用拾取器采（手写空 selector 会在解析阶段失败）。
- `state`（下拉，默认 "exists"）：判定状态：等它出现还是等它消失。；可选值 `exists` / `not_exists` / `enabled` / `value_changed`
- `timeout_ms`（数字，默认 10000）：超时毫秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"等待","type":"wait_for","target":{"description":"","app":null,"selector":{"candidates":[],"min_score":0.75,"min_margin":0.15}},"state":"exists","timeout_ms":10000}
```

### 断言（`assert`）

参数：
- `target`（界面元素，默认 {"description":"","app":null,"selector":{"candidates":[],"mi…）：界面元素，用拾取器采（手写空 selector 会在解析阶段失败）。
- `state`（下拉，默认 "exists"）：判定状态：等它出现还是等它消失。；可选值 `exists` / `not_exists` / `enabled` / `value_changed`

JSON 写法：

```json
{"id":"n1","label":"断言","type":"assert","target":{"description":"","app":null,"selector":{"candidates":[],"min_score":0.75,"min_margin":0.15}},"state":"exists"}
```

### Android 手机操作（`android`）

通过本机 Android SDK Platform-Tools 的 `adb` 控制已连接设备。先安装 Platform-Tools 并确保 `adb` 在 Mac 的 PATH 中；手机开启开发者选项和 USB 调试，连接后在手机上确认 USB 调试授权。运行 `adb devices` 取得设备序列号，将它填入 `device`。无线调试也可用配对后的 ADB serial。

一个 `android` 节点通过 `action` 选择操作：

- `launch`：启动 `package` 指定的应用包名，如 `com.example.app`；
- `tap`：若 `by` 是 `text`、`resource_id` 或 `content_desc`，按 `selector` 从 UIAutomator 控件树定位并点击控件中心；选择 `coordinate` 时点击屏幕坐标 `x`、`y`；
- `type`：将 `text` 输入当前获得焦点的控件。ADB `input text` 主要适合 ASCII；中文、表情和部分特殊字符可能无法输入；
- `swipe`：从 `x`、`y` 滑到 `x2`、`y2`，时长由 `duration_ms` 指定；
- `key`：发送 `keycode`，支持 HOME、BACK、ENTER、TAB、DEL、方向键等常用按键；
- `read_text`：读取当前界面或匹配控件的文本，写入可选变量 `into`；
- `screenshot`：截取设备屏幕并保存到 `path`。

`device`、`package`、`selector`、`text`、`keycode`、`path` 和 `into` 支持变量替换。按控件定位的 `tap` / `read_text` 会每 400ms 重新抓一次控件树，直到 `timeout_ms`（默认 10000）超时；填 0 表示只找一次。定位文本要求与 UIAutomator 返回内容完全匹配；某些游戏、自绘界面或安全页面不暴露控件树，此时改用坐标点击。每台设备必须先通过 USB 调试授权，`unauthorized` 状态下节点会失败。

JSON 示例：

```json
{"id":"n1","label":"点击 Android 按钮","type":"android","action":"tap","device":"R58M123456A","by":"text","selector":"继续","x":0,"y":0,"x2":0,"y2":0,"duration_ms":400}
```

### 分类：数据处理

### 设置变量（`set_var`）

参数：
- `name`（文本，默认 "value"）：名称（变量名要与流程里的写法一致）。
- `value`（值，默认 {"type":"str","value":""}）：值，支持 $变量。

JSON 写法：

```json
{"id":"n1","label":"设置变量","type":"set_var","name":"value","value":{"type":"str","value":""}}
```

### 计算（`compute`）

参数：
- `name`（文本，默认 "result"）：名称（变量名要与流程里的写法一致）。
- `expr`（文本，默认 ""）：支持 + - * / % 比较 and/or/not 括号，以及函数：len/split/join/substr/replace/regex_extract/sum/avg/round/now/format_date/b64encode/md5/sha256…

JSON 写法：

```json
{"id":"n1","label":"计算","type":"compute","name":"result","expr":""}
```

### 正则提取（`regex_extract`）

参数：
- `text`（多行文本，默认 ""）：支持 $变量；网页正文、接口返回、日志都能喂进来
- `pattern`（文本，默认 ""）：Rust 语法（不支持反向引用与环视）。命名组 (?P<名>…) 会变成字段
- `all`（开关，默认 false）：关掉只取第一处
- `ignore_case`（开关，默认 false）：匹配时忽略大小写。
- `into`（文本，默认 "match"）：有命名组 → 对象（all 时是对象数组）；没有 → 字符串（all 时是数组）

JSON 写法：

```json
{"id":"n1","label":"正则提取","type":"regex_extract","text":"","pattern":"","all":false,"ignore_case":false,"into":"match"}
```

### 过滤表格（`table_transform`）

> 面板预设，JSON 里写 `type: "table_transform"` 并固定 `op="filter"`

参数：
- `source`（文本，默认 "rows"）：表格变量名；支持 $sheet.rows 这种点路径
- `condition`（文本，默认 ""）：为真的行留下。$row.列名 取当前行，支持 and/or/not 与函数
- `into`（文本，默认 "result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"过滤表格","type":"table_transform","source":"rows","op":"filter","condition":"","column":"","columns":"","ascending":true,"agg":"count","value_column":"","other":"","right_column":"","into":"result"}
```

### 排序表格（`table_transform`）

> 面板预设，JSON 里写 `type: "table_transform"` 并固定 `op="sort"`

参数：
- `source`（文本，默认 "rows"）：表格变量名；支持 $sheet.rows 这种点路径
- `column`（文本，默认 ""）：列名要与表头完全一致；数字文本按数值排
- `ascending`（开关，默认 true）：开启为升序，关闭为降序。
- `into`（文本，默认 "result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"排序表格","type":"table_transform","source":"rows","op":"sort","condition":"","column":"","columns":"","ascending":true,"agg":"count","value_column":"","other":"","right_column":"","into":"result"}
```

### 去重表格（`table_transform`）

> 面板预设，JSON 里写 `type: "table_transform"` 并固定 `op="dedupe"`

参数：
- `source`（文本，默认 "rows"）：表格变量名；支持 $sheet.rows 这种点路径
- `column`（文本，默认 ""）：同一列值只保留第一次出现的那行
- `into`（文本，默认 "result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"去重表格","type":"table_transform","source":"rows","op":"dedupe","condition":"","column":"","columns":"","ascending":true,"agg":"count","value_column":"","other":"","right_column":"","into":"result"}
```

### 选择列（`table_transform`）

> 面板预设，JSON 里写 `type: "table_transform"` 并固定 `op="select"`

参数：
- `source`（文本，默认 "rows"）：表格变量名；支持 $sheet.rows 这种点路径
- `columns`（文本，默认 ""）：逗号分隔；列名要与表头完全一致
- `into`（文本，默认 "result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"选择列","type":"table_transform","source":"rows","op":"select","condition":"","column":"","columns":"","ascending":true,"agg":"count","value_column":"","other":"","right_column":"","into":"result"}
```

### 分组汇总（`table_transform`）

> 面板预设，JSON 里写 `type: "table_transform"` 并固定 `op="group"`

参数：
- `source`（文本，默认 "rows"）：表格变量名；支持 $sheet.rows 这种点路径
- `column`（文本，默认 ""）：相同的值归成一组
- `agg`（下拉，默认 "count"）：聚合方式。；可选值 `count` / `sum` / `avg` / `min` / `max`
- `value_column`（文本，默认 ""）：求和 / 平均 / 极值要填；计数可以留空
- `into`（文本，默认 "result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"分组汇总","type":"table_transform","source":"rows","op":"group","condition":"","column":"","columns":"","ascending":true,"agg":"count","value_column":"","other":"","right_column":"","into":"result"}
```

### 连接表格（`table_transform`）

> 面板预设，JSON 里写 `type: "table_transform"` 并固定 `op="join"`

参数：
- `source`（文本，默认 "rows"）：表格变量名；支持 $sheet.rows 这种点路径
- `column`（文本，默认 ""）：两张表按这一列对齐
- `other`（文本，默认 ""）：另一张表格变量名（如 $depts.rows）
- `right_column`（文本，默认 ""）：右表的关联列；留空则按同名列关联。
- `columns`（文本，默认 ""）：重名列会自动加 _2，避免取 $row.列名 时取错表
- `into`（文本，默认 "result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"连接表格","type":"table_transform","source":"rows","op":"join","condition":"","column":"","columns":"","ascending":true,"agg":"count","value_column":"","other":"","right_column":"","into":"result"}
```

### 表格变换（`table_transform`）

> 基础节点，节点面板里不显示，但可以直接写进流程 JSON

参数：
- `source`（文本，默认 "rows"）：输入表格变量名；支持 $sheet.rows 这种点路径（office-excel 的 excel_read 结果就是它）。
- `op`（下拉，默认 "filter"）：filter 过滤 / sort 排序 / dedupe 去重 / select 选列 / group 分组聚合 / join 两表关联。；可选值 `filter` / `sort` / `dedupe` / `select` / `group` / `join`
- `condition`（文本，默认 ""）：仅过滤用；$row.列名 取当前行
- `column`（文本，默认 ""）：排序 / 去重 / 分组的列名；连接时是左表键列
- `columns`（文本，默认 ""）：选择列时是要保留的列；连接时是右表要带的列；逗号分隔
- `ascending`（开关，默认 true）：开启为升序，关闭为降序。
- `agg`（下拉，默认 "count"）：聚合方式。；可选值 `count` / `sum` / `avg` / `min` / `max`
- `value_column`（文本，默认 ""）：参与聚合的数值列。
- `other`（文本，默认 ""）：另一张表的变量名（join / 追加时用）。
- `right_column`（文本，默认 ""）：右表的关联列；留空则按同名列关联。
- `into`（文本，默认 "result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"表格变换","type":"table_transform","source":"rows","op":"filter","condition":"","column":"","columns":"","ascending":true,"agg":"count","value_column":"","other":"","right_column":"","into":"result"}
```

### JSON 解析 / 取值（`json_parse`）

参数：
- `source`（文本，默认 "api_resp"）：HTTP / 免费 API / AI 节点的响应变量；也接受已经是对象或列表的变量
- `path`（文本，默认 ""）：点分路径；数组下标写数字段，如 data.items.0.title 或 data.items[0].title
- `table`（开关，默认 false）：勾上后结果为表格，可直接接「表格变换 / 循环 / excel_write」
- `into`（文本，默认 "json_value"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"JSON 解析 / 取值","type":"json_parse","source":"api_resp","path":"","table":false,"into":"json_value"}
```

### 数据库（`database`）

参数：
- `kind`（下拉，默认 "sqlite"）：数据库类型。；可选值 `sqlite` / `mysql` / `postgres` / `mongo`
- `conn`（文本，默认 ""）：SQLite 填数据库文件路径（如 /tmp/a.db、~/data/a.db，文件不存在会自动创建）；MySQL / PostgreSQL / MongoDB 填 host:port/库名（如 127.0.0.1:3306/shop）。支持 $变量
- `user`（文本，默认 null）：SQLite 忽略
- `password`（文本，默认 null）：不进命令行参数，走安全配置
- `action`（下拉，默认 "query"）：动作类型，取值见下方选项。；可选值 `query` / `exec`
- `sql`（多行文本，默认 ""）：MongoDB 填 mongosh 表达式（如 db.users.find({age:{$gt:18}})）
- `into`（文本，默认 "rows"）：仅查询动作需要

JSON 写法：

```json
{"id":"n1","label":"数据库","type":"database","kind":"sqlite","conn":"","user":null,"password":null,"action":"query","sql":"","into":"rows"}
```

### Agent 记忆（`agent_memory`）

> 写操作，会改动本机数据

参数：
- `action`（下拉，默认 "get"）：跨流程保留偏好、上次结果、已处理的 ID；同一条 JSON 文件可被多条流程共用；可选值 `get` / `set` / `append` / `delete`
- `path`（文本，默认 "~/.macrpa/agent-memory.json"）：支持 ~；顶层是 JSON 对象，键名自定
- `key`（文本，默认 ""）：支持 $变量
- `value`（多行文本，默认 null）：整行 $变量 保留原类型；像 JSON 就按 JSON 存，否则存文本
- `into`（文本，默认 null）：读取时留空则用键名当变量名

JSON 写法：

```json
{"id":"n1","label":"Agent 记忆","type":"agent_memory","action":"get","path":"~/.macrpa/agent-memory.json","key":"","value":null,"into":null}
```

### 分类：流程控制

### 等待条件（`wait_until`）

参数：
- `expr`（文本，默认 ""）：为真就往下走。例：$n > 3、file_exists("$out")、file_size("$p") > 0
- `timeout_ms`（数字，默认 30000）：超时毫秒数，超时按节点失败处理。
- `interval_ms`（数字，默认 200）：默认 200ms；太密会空转 CPU

JSON 写法：

```json
{"id":"n1","label":"等待条件","type":"wait_until","expr":"","timeout_ms":30000,"interval_ms":200}
```

### 延时（`sleep`）

参数：
- `seconds`（文本，默认 "1"）：支持小数与 $变量；上限 24 小时，点「停止」会立刻打断

JSON 写法：

```json
{"id":"n1","label":"延时","type":"sleep","seconds":"1"}
```

### 条件（`condition`）

参数：
- `left`（文本，默认 ""）：左操作数，通常写 $变量。
- `op`（下拉，默认 "eq"）：运算类型，取值见下方选项。；可选值 `eq` / `ne` / `gt` / `ge` / `lt` / `le` / `contains` / `starts_with` / `is_empty` / `is_not_empty`
- `right`（文本，默认 ""）：右操作数（常量或 $变量）。
- `expr`（文本）：填了就以它为准，上面三个字段忽略；不填就是普通比较

JSON 写法：

```json
{"id":"n1","label":"条件","type":"condition","left":"","op":"eq","right":""}
```

### 循环（`loop`）

参数：
- `count`（数字，默认 1）：留空则按 over 指定的变量长度
- `over`（文本，默认 null）：填列表 / 表格变量则逐项循环；留空则按 count 循环固定次数。

JSON 写法：

```json
{"id":"n1","label":"循环","type":"loop","count":1,"over":null,"body_entry":""}
```

### 跳出循环（`break`）

无参数。

JSON 写法：

```json
{"id":"n1","label":"跳出循环","type":"break"}
```

### 下一轮（`continue`）

无参数。

JSON 写法：

```json
{"id":"n1","label":"下一轮","type":"continue"}
```

### 并行执行（`parallel`）

参数：
- `flows`（多行列表，默认 []）：每行填一条已保存的流程，写流程名或流程 id 都行，最多 8 条。全部同时开跑，都结束后才继续。变量各跑各的副本，结束后按这里的顺序合并（同名以后面的为准）；分支里要用自己的「打开浏览器」

JSON 写法：

```json
{"id":"n1","label":"并行执行","type":"parallel","flows":[]}
```

### Agent 路由（`agent_route`）

参数：
- `decision`（文本，默认 "agent_decision"）：Agent 的决策结论，存入变量供分支使用。
- `done_label`（文本，默认 "done"）：其它工具调用按「服务ID.工具名」匹配出边标签；缺边会报错并列出已有标签

JSON 写法：

```json
{"id":"n1","label":"Agent 路由","type":"agent_route","decision":"agent_decision","done_label":"done"}
```

### 分类：文件与系统

### 打开 App（`open_app`）

参数：
- `bundle_id`（应用，默认 ""）：应用 Bundle ID（如 com.apple.Safari），也可填应用名。
- `wait_ms`（数字，默认 8000）：等到进程出现为止；0 = 只发启动命令不等
- `wait_window_secs`（数字，默认 10）：进程出现不等于窗口画好了；等到窗口出现再继续（0 = 不等）。超时不报错，无窗口应用也能跑
- `into`（文本，默认 "app_pid"）：后续节点可以用 $app_pid 引用

JSON 写法：

```json
{"id":"n1","label":"打开 App","type":"open_app","bundle_id":"","path":null,"wait_ms":8000,"wait_window_secs":10,"into":"app_pid"}
```

### HTTP 请求（`http`）

参数：
- `mode`（下拉，默认 "request"）：SSE：GET 订阅事件流，收满「最多事件数」或到超时预算为止；可选值 `request` / `sse`
- `method`（下拉，默认 "GET"）：HTTP 方法。；可选值 `GET` / `POST` / `PUT` / `PATCH` / `DELETE`
- `url`（文本，默认 ""）：支持 $变量；必须是 http:// 或 https://
- `headers`（多行列表，默认 []）：请求头，一行一个 key: value。
- `body`（多行文本，默认 null）：留空表示不带 body；不给 Content-Type 时按 application/json 发
- `timeout_secs`（数字，默认 30）：默认 30；下载大文件或慢接口时加大。SSE 模式下是订阅总预算。自动跟随重定向、解压 gzip/brotli
- `max_events`（数字，默认 20）：SSE 模式收到这个数就提前收手，默认 20
- `save_to`（文本，默认 null）：填了就把响应字节存成文件（变量里存路径），适合下载图片/视频/附件；留空则响应文本进变量
- `into`（文本，默认 "resp"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"HTTP 请求","type":"http","method":"GET","url":"","body":null,"headers":[],"into":"resp","timeout_secs":30,"save_to":null,"mode":"request","max_events":20}
```

### WebSocket（`websocket`）

参数：
- `url`（文本，默认 ""）：支持 $变量；wss 走系统 TLS
- `message`（多行文本，默认 null）：留空 = 只收不发；支持 $变量
- `max_messages`（数字，默认 1）：默认 1；对端主动关闭也会提前收手
- `timeout_secs`（数字，默认 10）：连接 + 等消息都在这个时间内，默认 10；一条没收会报错
- `into`（文本，默认 "ws_msgs"）：存成 JSON 数组 [{"kind":"text","text":"…"}]，$变量 取最后一条消息文本

JSON 写法：

```json
{"id":"n1","label":"WebSocket","type":"websocket","url":"","message":null,"max_messages":1,"timeout_secs":10,"into":"ws_msgs"}
```

### SSH 远程执行（`ssh`）

> 写操作，会改动本机数据

参数：
- `host`（文本，默认 ""）：支持 $变量；走系统 ssh，继承 ~/.ssh/config
- `port`（数字，默认 22）：默认 22
- `user`（文本，默认 null）：留空 = 当前用户；支持 $变量
- `password`（文本，默认 null）：密码经 SSH_ASKPASS 注入，不进进程列表、用完即删；支持 $变量
- `command`（多行文本，默认 ""）：支持 $变量；退出码非 0 视为节点失败
- `timeout_secs`（数字，默认 30）：连接 + 远端执行都在这个时间内，默认 30；到点中止本地 ssh
- `into`（文本，默认 "ssh_out"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"SSH 远程执行","type":"ssh","host":"","port":22,"user":null,"password":null,"command":"","timeout_secs":30,"into":"ssh_out"}
```

### Shell（`shell`）

> 写操作，会改动本机数据

参数：
- `program`（文本，默认 "/bin/echo"）：命令或可执行文件路径，如 /bin/ls。
- `args`（多行列表，默认 []）：参数列表，一行一个；不经过 shell，管道符不生效。
- `into`（文本，默认 null）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"Shell","type":"shell","program":"/bin/echo","args":[],"into":null}
```

### AppleScript（`apple_script`）

> 写操作，会改动本机数据

参数：
- `script`（多行文本，默认 ""）：AppleScript 源码，可用 $变量。
- `into`（文本，默认 null）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"AppleScript","type":"apple_script","script":"","into":null}
```

### 文件操作（`file_op`）

> 写操作，会改动本机数据

参数：
- `op`（下拉，默认 "copy"）：运算类型，取值见下方选项。；可选值 `copy` / `move` / `rename` / `delete` / `mkdir`
- `from`（文本，默认 ""）：源路径；rename 时就是原文件名。
- `to`（文本，默认 null）：目标路径；delete 不需要。

JSON 写法：

```json
{"id":"n1","label":"文件操作","type":"file_op","op":"copy","from":"","to":null}
```

### 局域网共享（`lan_share`）

参数：
- `action`（下拉，默认 "start"）：动作类型，取值见下方选项。；可选值 `start` / `stop`
- `paths`（路径列表，默认 []）：每行一个路径，支持 $变量；文件夹会开放整个目录浏览
- `into`（文本，默认 "share_url"）：共享成功后 http://<局域网IP>:<端口>/s/<token> 存进这个变量

JSON 写法：

```json
{"id":"n1","label":"局域网共享","type":"lan_share","action":"start","paths":[],"into":"share_url"}
```

### 截图（`screenshot`）

> macOS 26（Tahoe）上系统截图接口有变更，截图可能只截到桌面壁纸和菜单栏，看不到应用窗口——文件照样生成、尺寸也正常，只是内容是空的。

> 这是已知问题，暂未修复。

> 遇到时：先在「系统设置 → 隐私与安全性 → 屏幕录制」确认本 App 已勾选并重启；仍然不行就改用「浏览器截图」节点，或在 macOS 15 及以下系统上运行。

参数：
- `into`（文本，默认 "shot"）：选「复制到剪贴板」时不产生文件，这个变量不会写入
- `target`（下拉，默认 "file"）：截图去向：存文件还是放剪贴板。；可选值 `file` / `clipboard`
- `path`（文本，默认 ""）：留空就落到临时目录，靠「路径存入变量」往下游传；要长期保留就选个位置。支持 $变量 与 ~，父目录不存在会自动建。只填一个目录也可以，会自动起名
- `delay_secs`（数字，默认 0）：等菜单展开、动画结束再截；0 = 立即截
- `display`（数字，默认 null）：1 = 主屏；留空 = 全部显示器合成一张
- `cursor`（开关，默认 false）：是否把鼠标指针画进截图。

JSON 写法：

```json
{"id":"n1","label":"截图","type":"screenshot","into":"shot","path":"","region":null,"delay_secs":0,"display":null,"cursor":false,"target":"file"}
```

### 快捷指令（`shortcuts`）

> 写操作，会改动本机数据

参数：
- `action`（下拉，默认 "run"）：动作类型，取值见下方选项。；可选值 `run` / `list`
- `name`（文本，默认 ""）：支持 $变量；不确定名字时先用「列出」动作查一遍
- `input`（文本，默认 null）：走 shortcuts run -i；留空 = 不给输入
- `output`（文本，默认 null）：走 shortcuts run -o；留空 = 只要标准输出
- `into`（文本，默认 null）：标准输出内容，或指令名列表
- `timeout_secs`（数字，默认 300）：0 = 一直等；快捷指令里可能有下载、等待

JSON 写法：

```json
{"id":"n1","label":"快捷指令","type":"shortcuts","action":"run","name":"","input":null,"output":null,"into":null,"timeout_secs":300}
```

### Spotlight 搜索（`spotlight`）

参数：
- `query`（文本，默认 ""）：支持 $变量
- `mode`（下拉，默认 "name"）：搜索模式，取值见下方选项。；可选值 `name` / `content` / `tag` / `raw`
- `scope`（文本，默认 null）：留空 = 搜整台机器；支持 ~ 与 $变量
- `limit`（数字，默认 50）：最多返回的条数。
- `into`（文本，默认 "files"）：文件路径列表

JSON 写法：

```json
{"id":"n1","label":"Spotlight 搜索","type":"spotlight","query":"","mode":"name","scope":null,"limit":50,"into":"files"}
```

### 语音朗读（`say`）

参数：
- `text`（多行文本，默认 ""）：支持 $变量；纯本地合成，不消耗 API 额度
- `voice`（文本，默认 null）：终端执行 say -v '?' 可以看到全部音色名
- `rate`（数字，默认 null）：留空 = 系统默认（约 180）

JSON 写法：

```json
{"id":"n1","label":"语音朗读","type":"say","text":"","voice":null,"rate":null}
```

### 剪贴板（`clipboard`）

参数：
- `action`（下拉，默认 "get"）：动作类型，取值见下方选项。；可选值 `get` / `set` / `clear`
- `text`（多行文本，默认 null）：只在「写入」时有效，支持 $变量
- `into`（文本，默认 "clipboard"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"剪贴板","type":"clipboard","action":"get","text":null,"into":"clipboard"}
```

### 系统控制（`sys_control`）

参数：
- `action`（下拉，默认 "volume_get"）：动作类型，取值见下方选项。；可选值 `volume_get` / `volume_set` / `mute_on` / `mute_off` / `brightness_up` / `brightness_down` / `lock` / `dark_on` / `dark_off`
- `value`（文本，默认 null）：设音量填 0–100；亮度填格数（默认 1）；其他动作留空
- `into`（文本，默认 "volume"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"系统控制","type":"sys_control","action":"volume_get","value":null,"into":"volume"}
```

### 窗口管理（`window`）

> 写操作，会改动本机数据

参数：
- `action`（下拉，默认 "activate"）：动作类型，取值见下方选项。；可选值 `activate` / `raise` / `move` / `resize` / `move_resize` / `maximize` / `fullscreen` / `unfullscreen` / `minimize` / `close` / `info`
- `app`（文本，默认 ""）：bundle id / 应用名 / pid 都行；支持 $变量
- `x`（文本，默认 null）：屏幕坐标（点）
- `y`（文本，默认 null）：窗口左上角 Y（屏幕坐标）。
- `w`（文本，默认 null）：窗口宽度（点）。
- `h`（文本，默认 null）：窗口高度（点）。
- `title`（文本，默认 null）：同一应用开了多个窗口时用它挑
- `into`（文本，默认 null）：title / x / y / w / h / fullscreen

JSON 写法：

```json
{"id":"n1","label":"窗口管理","type":"window","action":"activate","app":"","x":null,"y":null,"w":null,"h":null,"title":null,"into":null}
```

### 系统信息（`sys_info`）

参数：
- `what`（下拉，默认 "all"）：要查询的系统信息项。；可选值 `all` / `front_app` / `battery` / `disk` / `memory` / `wifi` / `screen`
- `into`（文本，默认 "sys"）：键值对，如 $sys.battery.percent、$sys.disk.free_gb

JSON 写法：

```json
{"id":"n1","label":"系统信息","type":"sys_info","what":"all","into":"sys"}
```

### 桌面唤醒（`keep_awake`）

参数：
- `seconds`（文本，默认 "1800"）：300=5分钟，1800=30分钟，7200=2小时；上限 24 小时，支持 $变量
- `keep_display`（开关，默认 true）：开启则屏幕不熄，关闭只防系统睡眠。

JSON 写法：

```json
{"id":"n1","label":"桌面唤醒","type":"keep_awake","seconds":"1800","keep_display":true}
```

### Mac 原生操作（`mac_util`）

> 基础节点，节点面板里不显示，但可以直接写进流程 JSON
>
> 写操作，会改动本机数据

参数：
- `action`（下拉，默认 "empty_trash"）：动作类型，取值见下方选项。；可选值 `empty_trash` / `trash` / `zip` / `unzip` / `tar_gz` / `untar_gz` / `reveal`
- `input`（文本，默认 null）：清倒废纸篓不用填；支持 $变量与 ~
- `output`（文本，默认 null）：压缩填 .zip 路径，解压填目标目录
- `into`（文本，默认 null）：输出路径 / 操作摘要

JSON 写法：

```json
{"id":"n1","label":"Mac 原生操作","type":"mac_util","action":"empty_trash","input":null,"output":null,"into":null}
```

### 电源控制（`power`）

> 基础节点，节点面板里不显示，但可以直接写进流程 JSON

参数：
- `action`（下拉，默认 "display_sleep"）：动作类型，取值见下方选项。；可选值 `display_sleep` / `sleep` / `shutdown` / `restart` / `logout`
- `delay_secs`（文本，默认 ""）：支持 $变量；延迟执行不阻塞流程，剩下的节点照跑

JSON 写法：

```json
{"id":"n1","label":"电源控制","type":"power","action":"display_sleep","delay_secs":""}
```

### 清倒废纸篓（`mac_util`）

> 面板预设，JSON 里写 `type: "mac_util"` 并固定 `action="empty_trash"`
>
> 写操作，会改动本机数据

参数：
- `into`（文本，默认 null）：输出路径 / 操作摘要

JSON 写法：

```json
{"id":"n1","label":"清倒废纸篓","type":"mac_util","action":"empty_trash","input":null,"output":null,"into":null}
```

### 移入废纸篓（`mac_util`）

> 面板预设，JSON 里写 `type: "mac_util"` 并固定 `action="trash"`
>
> 写操作，会改动本机数据

参数：
- `input`（文本，默认 null）：支持 $变量与 ~
- `into`（文本，默认 null）：输出路径 / 操作摘要

JSON 写法：

```json
{"id":"n1","label":"移入废纸篓","type":"mac_util","action":"trash","input":null,"output":null,"into":null}
```

### 压缩成 ZIP（`mac_util`）

> 面板预设，JSON 里写 `type: "mac_util"` 并固定 `action="zip"`
>
> 写操作，会改动本机数据

参数：
- `input`（文本，默认 null）：支持 $变量与 ~
- `output`（文本，默认 null）：压缩包路径，通常以 .zip 结尾
- `into`（文本，默认 null）：输出路径 / 操作摘要

JSON 写法：

```json
{"id":"n1","label":"压缩成 ZIP","type":"mac_util","action":"zip","input":null,"output":null,"into":null}
```

### 解压 ZIP（`mac_util`）

> 面板预设，JSON 里写 `type: "mac_util"` 并固定 `action="unzip"`
>
> 写操作，会改动本机数据

参数：
- `input`（文本，默认 null）：支持 $变量与 ~
- `output`（文本，默认 null）：解压到哪个文件夹
- `into`（文本，默认 null）：输出路径 / 操作摘要

JSON 写法：

```json
{"id":"n1","label":"解压 ZIP","type":"mac_util","action":"unzip","input":null,"output":null,"into":null}
```

### 打包 tar.gz（`mac_util`）

> 面板预设，JSON 里写 `type: "mac_util"` 并固定 `action="tar_gz"`
>
> 写操作，会改动本机数据

参数：
- `input`（文本，默认 null）：支持 $变量与 ~
- `output`（文本，默认 null）：压缩包路径，通常以 .zip 结尾
- `into`（文本，默认 null）：输出路径 / 操作摘要

JSON 写法：

```json
{"id":"n1","label":"打包 tar.gz","type":"mac_util","action":"tar_gz","input":null,"output":null,"into":null}
```

### 解包 tar.gz（`mac_util`）

> 面板预设，JSON 里写 `type: "mac_util"` 并固定 `action="untar_gz"`
>
> 写操作，会改动本机数据

参数：
- `input`（文本，默认 null）：支持 $变量与 ~
- `output`（文本，默认 null）：解压到哪个文件夹
- `into`（文本，默认 null）：输出路径 / 操作摘要

JSON 写法：

```json
{"id":"n1","label":"解包 tar.gz","type":"mac_util","action":"untar_gz","input":null,"output":null,"into":null}
```

### 在 Finder 中显示（`mac_util`）

> 面板预设，JSON 里写 `type: "mac_util"` 并固定 `action="reveal"`
>
> 写操作，会改动本机数据

参数：
- `input`（文本，默认 null）：支持 $变量与 ~
- `into`（文本，默认 null）：输出路径 / 操作摘要

JSON 写法：

```json
{"id":"n1","label":"在 Finder 中显示","type":"mac_util","action":"reveal","input":null,"output":null,"into":null}
```

### 息屏（`power`）

> 面板预设，JSON 里写 `type: "power"` 并固定 `action="display_sleep"`

参数：
- `delay_secs`（文本，默认 ""）：支持 $变量。填了延迟就立刻返回，流程剩下的节点照跑，到点才执行

JSON 写法：

```json
{"id":"n1","label":"息屏","type":"power","action":"display_sleep","delay_secs":""}
```

### 睡眠（`power`）

> 面板预设，JSON 里写 `type: "power"` 并固定 `action="sleep"`

参数：
- `delay_secs`（文本，默认 ""）：支持 $变量。填了延迟就立刻返回，流程剩下的节点照跑，到点才执行

JSON 写法：

```json
{"id":"n1","label":"睡眠","type":"power","action":"sleep","delay_secs":""}
```

### 关机（`power`）

> 面板预设，JSON 里写 `type: "power"` 并固定 `action="shutdown"`
>
> 写操作，会改动本机数据

参数：
- `delay_secs`（文本，默认 ""）：支持 $变量。填了延迟就立刻返回，流程剩下的节点照跑，到点才执行

JSON 写法：

```json
{"id":"n1","label":"关机","type":"power","action":"shutdown","delay_secs":""}
```

### 重启（`power`）

> 面板预设，JSON 里写 `type: "power"` 并固定 `action="restart"`
>
> 写操作，会改动本机数据

参数：
- `delay_secs`（文本，默认 ""）：支持 $变量。填了延迟就立刻返回，流程剩下的节点照跑，到点才执行

JSON 写法：

```json
{"id":"n1","label":"重启","type":"power","action":"restart","delay_secs":""}
```

### 注销（`power`）

> 面板预设，JSON 里写 `type: "power"` 并固定 `action="logout"`
>
> 写操作，会改动本机数据

参数：
- `delay_secs`（文本，默认 ""）：支持 $变量。填了延迟就立刻返回，流程剩下的节点照跑，到点才执行

JSON 写法：

```json
{"id":"n1","label":"注销","type":"power","action":"logout","delay_secs":""}
```

### 目录对比（`file_diff`）

参数：
- `action`（下拉，默认 "snapshot"）：动作类型，取值见下方选项。；可选值 `snapshot` / `compare`
- `dir`（文本，默认 ""）：目录路径。
- `baseline`（文本，默认 null）：只在「比较」时有效：填之前「记录快照」存进去的变量名
- `into`（文本，默认 "diff"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"目录对比","type":"file_diff","action":"snapshot","dir":"","baseline":null,"into":"diff"}
```

### 分类：联网工具

### M3U8 下载（`m3u8`）

参数：
- `url`（文本，默认 ""）：master 或媒体播放列表都行；支持 $变量
- `output`（文本，默认 "~/Downloads/"）：给目录就按时间自动命名（.ts / .mp4）；给文件就用这个名字
- `quality`（下拉，默认 "best"）：只在地址是 master 播放列表时生效；可选值 `best` / `720p` / `smallest`
- `concurrency`（数字，默认 4）：同时下几片，默认 4；过高容易被源站限流
- `headers`（多行列表，默认 []）：很多站点要求 Referer 或 Cookie，不带就 403
- `remux`（开关，默认 false）：用本机 ffmpeg 无损转封装（-c copy），需要先装 ffmpeg
- `timeout_secs`（数字，默认 30）：单个分片的请求超时，默认 30；失败会重试 3 次
- `into`（文本，默认 "video_path"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"M3U8 下载","type":"m3u8","url":"","output":"~/Downloads/","quality":"best","concurrency":4,"headers":[],"remux":false,"timeout_secs":30,"into":"video_path"}
```

### 免费API（`free_api`）

> 基础节点，节点面板里不显示，但可以直接写进流程 JSON

参数：
- `api`（下拉，默认 "hash"）：10 个接口：9 个免费接口无需鉴权，短视频解析需要 ALAPI Token（会员接口还需会员）；可选值 `hash` / `captcha` / `qrcode` / `password` / `mock` / `picsum` / `ping` / `mgc` / `bing` / `video_parse`
- `params`（多行列表，默认 []）：按接口填：hash→type/text；qrcode→text（frame/e/size 默认已带）；picsum→width/height；ping→url；mgc→msg；video_parse→url。支持 $变量
- `save_to`（文本，默认 null）：二维码 / Picsum 这类图片接口必须填；JSON 接口留空
- `token`（文本，默认 null）：到 alapi.cn 控制台获取；会明文写进流程文件，分享前清空
- `into`（文本，默认 "api_resp"）：JSON 响应原文 / 图片落盘路径 / 译文
- `url_into`（文本，默认 null）：短视频解析会把 data.video_url 存到这里
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"免费API","type":"free_api","api":"hash","params":[],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30}
```

### 字符串加密（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="hash"`

参数：
- `params`（多行列表，默认 ["type=md5"]）：type(加密算法 md5/md4/sha1/sha256/sha512)、text(要加密的字符串)。支持 $变量
- `into`（文本，默认 "api_resp"）：JSON 响应原文
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"字符串加密","type":"free_api","api":"hash","params":["type=md5"],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30}
```

### 中文运算验证码（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="captcha"`

参数：
- `params`（多行列表，默认 []）：无必填参数；返回 data.id 与 data.url(base64 图片)
- `into`（文本，默认 "api_resp"）：JSON 响应原文
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"中文运算验证码","type":"free_api","api":"captcha","params":[],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30}
```

### 二维码生成（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="qrcode"`

参数：
- `params`（多行列表，默认 []）：text(二维码内容)；size/e/frame 默认已带全（实测均必填）
- `save_to`（文本，默认 null）：图片接口必须落盘；变量里存的是路径
- `into`（文本，默认 "api_resp"）：图片落盘路径
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"二维码生成","type":"free_api","api":"qrcode","params":[],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30}
```

### 随机密码（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="password"`

参数：
- `params`（多行列表，默认 []）：ss_sz(数字 1/0)、ss_xx(小写)、ss_dx(大写)、ss_fh(符号)、ss_cd(长度)、ss_sl(数量)
- `into`（文本，默认 "api_resp"）：JSON 响应原文
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"随机密码","type":"free_api","api":"password","params":[],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30,"ss_sz":"1"}
```

### 测试数据 Mock（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="mock"`

参数：
- `params`（多行列表，默认 []）：resource(users/posts/comments/photos/todos/albums)，路径参数
- `into`（文本，默认 "api_resp"）：JSON 响应原文
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"测试数据 Mock","type":"free_api","api":"mock","params":[],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30}
```

### 随机图片（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="picsum"`

参数：
- `params`（多行列表，默认 []）：width/height(路径参数，像素)；grayscale(灰度)、blur(模糊 1-10)；图片落盘需配「保存到」
- `save_to`（文本，默认 null）：图片接口必须落盘；变量里存的是路径
- `into`（文本，默认 "api_resp"）：图片落盘路径
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"随机图片","type":"free_api","api":"picsum","params":[],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30}
```

### 网站连通检测（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="ping"`

参数：
- `params`（多行列表，默认 []）：url(要检测的完整网址，如 https://www.baidu.com)；返回 ip / server / 耗时
- `into`（文本，默认 "api_resp"）：JSON 响应原文
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"网站连通检测","type":"free_api","api":"ping","params":[],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30}
```

### 敏感词检测（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="mgc"`

参数：
- `params`（多行列表，默认 []）：msg(要检测的语句)；返回 num=1 表示存在敏感词
- `into`（文本，默认 "api_resp"）：JSON 响应原文
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"敏感词检测","type":"free_api","api":"mgc","params":[],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30}
```

### 必应每日壁纸（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="bing"`

参数：
- `params`（多行列表，默认 []）：无需参数；返回 data 为图片地址（下载图片用 HTTP 节点 + 保存到）
- `into`（文本，默认 "api_resp"）：JSON 响应原文
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"必应每日壁纸","type":"free_api","api":"bing","params":[],"into":"api_resp","save_to":null,"token":null,"url_into":null,"timeout_secs":30}
```

### 短视频聚合解析（需会员）（`free_api`）

> 面板预设，JSON 里写 `type: "free_api"` 并固定 `api="video_parse"`

> 这个接口需要 ALAPI Token，而且属于会员接口（要先开通会员才能调）。

> Token 获取：登录 alapi.cn → 右上角头像「控制台」→ 个人管理「个人中心」→ 复制 Token；也可以走「数据中心 → Token 管理 → 创建 Token」（可顺带设 IP / 接口白名单）。

> 官方图文教程：blog.alapi.cn 搜「创建 Token 以及使用教程」。

> 会员在 alapi.cn「产品定价」页开通。

参数：
- `params`（多行列表，默认 []）：url(短视频分享链接)；返回 data.video_url 直链、data.title、data.cover_url、data.type(1 视频 2 图集)、data.pics。ALAPI 会员接口
- `token`（文本，默认 null）：获取方法：登录 alapi.cn → 控制台 → 个人管理 → 个人中心，复制 Token（官网教程见节点顶部提示）。会明文写进流程文件，分享/上传前请清空
- `into`（文本，默认 "video_json"）：完整 JSON（title / cover_url / type / pics）
- `url_into`（文本，默认 "video_url"）：从响应里提取 data.video_url 单独存一个变量，下载 / 播放直接用
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"短视频聚合解析（需会员）","type":"free_api","api":"video_parse","params":[],"into":"video_json","save_to":null,"token":null,"url_into":"video_url","timeout_secs":30}
```

### 图片转 base64（`img_base64`）

参数：
- `source`（文本，默认 ""）：本地路径或 http(s) 网址，支持 $变量与 ~
- `data_uri`（开关，默认 false）：勾选后结果形如 data:image/png;base64,…，可直接放进 <img src> 或 Markdown
- `into`（文本，默认 "b64"）：base64 字符串（默认存进 $b64）

JSON 写法：

```json
{"id":"n1","label":"图片转 base64","type":"img_base64","source":"","data_uri":false,"into":"b64"}
```

### 分类：AI 节点

### 百度翻译·通用文本（`baidu_translate`）

> 面板预设，JSON 里写 `type: "baidu_translate"`

参数：
- `q`（多行文本，默认 ""）：走百度通用文本翻译接口：快、便宜，适合日常文本。单次建议 2000 字以内（上限 6000 字/字节），超长请先拆分
- `from`（下拉，默认 "auto"）：不确定原文是什么语言就留「自动检测」；可选值 `auto` / `zh` / `en` / `jp` / `kor` / `fra` / `de` / `spa` / `ru` / `cht` / `yue` / `wyw`
- `to`（下拉，默认 "zh"）：目标语言不能是自动检测；可选值 `zh` / `en` / `jp` / `kor` / `fra` / `de` / `spa` / `ru` / `cht` / `yue` / `wyw`
- `into`（文本，默认 "translated"）：纯译文文本；原文有多行时译文也按行返回
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"百度翻译·通用文本","type":"baidu_translate","mode":"nmt","q":"","from":"auto","to":"zh","into":"translated","timeout_secs":30}
```

### 百度翻译·大模型（`baidu_translate`）

> 面板预设，JSON 里写 `type: "baidu_translate"`

> 大模型翻译要先在百度翻译开放平台「开通大模型文本翻译API服务」，并在「管理控制台 → API Key 管理」建一个 API Key 填到设置里（也可以用 APPID + 密钥走签名鉴权，但需同一账号已开通该服务）。

参数：
- `q`（多行文本，默认 ""）：走百度大模型文本翻译接口：上下文更准、可加翻译指令，适合长句/专业内容。同样限制 6000 字以内
- `from`（下拉，默认 "auto"）：不确定原文是什么语言就留「自动检测」；可选值 `auto` / `zh` / `en` / `jp` / `kor` / `fra` / `de` / `spa` / `ru` / `cht` / `yue` / `wyw`
- `to`（下拉，默认 "zh"）：目标语言不能是自动检测；可选值 `zh` / `en` / `jp` / `kor` / `fra` / `de` / `spa` / `ru` / `cht` / `yue` / `wyw`
- `reference`（文本，默认 null）：告诉模型怎么翻：如「采用意译」「保持口语化」「面向小学生」。最多 500 字，只有大模型翻译支持
- `into`（文本，默认 "translated"）：纯译文文本；原文有多行时译文也按行返回
- `timeout_secs`（数字，默认 30）：超时秒数，超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"百度翻译·大模型","type":"baidu_translate","mode":"llm","q":"","from":"auto","to":"zh","reference":null,"into":"translated","timeout_secs":30}
```

### 文字识别（`ocr`）

参数：
- `path`（文本，默认 ""）：通常是上游「截图」节点存下的路径，支持 $变量
- `langs`（文本，默认 "zh-Hans,en-US"）：逗号分隔；留空交给系统判断。中文场景建议保留 zh-Hans
- `fast`（开关，默认 false）：快速模式：牺牲一点精度换速度。
- `into`（文本，默认 "ocr_text"）：结果存进的变量名，下游用 $名字 引用。
- `lines_into`（文本，默认 null）：存成 text / confidence 两列，可循环处理每一行

JSON 写法：

```json
{"id":"n1","label":"文字识别","type":"ocr","path":"","langs":"zh-Hans,en-US","fast":false,"into":"ocr_text","lines_into":null}
```

### AI 对话（`ai`）

参数：
- `system`（多行文本，默认 null）：定角色和输出格式；留空则只用下面的提示词
- `prompt`（多行文本，默认 ""）：支持 $变量 / ${变量}，可以夹在句子里：$Result 请根据以上内容回答
- `input`（多行文本，默认 null）：上游结果直接写 $变量：知识库检索的 $kb_hits、excel_read 的 $sheet.rows 会自动展开成一段段正文（不是 [对象]）
- `json`（开关，默认 false）：开启则要求模型只输出 JSON。
- `model`（文本，默认 null）：便宜模型跑分类，强模型跑抽取
- `temperature`（数字，默认 null）：随机度：0 稳定，1 发散。
- `max_tokens`（数字，默认 null）：回复长度上限（token）。
- `extra`（键值对，默认 null）：自定义参数，界面上按「参数名 = 值」逐行添加，落到流程文件里是一个 JSON 对象字符串，深合并进请求体（top_p / seed / thinking 等厂商可选字段都靠它透传）。数字、true/false 自动按类型写入；嵌套结构切「原始 JSON」。值支持 $变量
- `into`（文本，默认 "ai_result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"AI 对话","type":"ai","system":null,"prompt":"","input":null,"json":false,"model":null,"temperature":null,"max_tokens":null,"into":"ai_result","extra":null}
```

### AI 生图（`ai_image`）

> 写操作，会改动本机数据

参数：
- `prompt`（多行文本，默认 ""）：支持 $变量，比如把表格里的商品名拼进描述
- `model`（文本，默认 null）：留空时优先用设置页「生图模型」档配置的模型；再留空则走内置默认 dall-e-3
- `size`（文本，默认 null）：生成尺寸。
- `extra`（键值对，默认 null）：自定义参数，按「参数名 = 值」逐行添加，流程文件里是 JSON 对象字符串，深合并进请求体（seed / quality / style 等）。值支持 $变量
- `into`（文本，默认 "ai_pic.png"）：目录不存在会自动创建；路径存进变量供下游节点使用

JSON 写法：

```json
{"id":"n1","label":"AI 生图","type":"ai_image","prompt":"","model":null,"size":null,"into":"ai_pic.png","extra":null}
```

### AI 文生视频（`ai_video`）

> 写操作，会改动本机数据

> 端点先按异步提交；如果部署只支持同步（部分标准版），会自动回退为同步等待，无需手动配置请求头。

参数：
- `prompt`（多行文本，默认 ""）：支持 $变量；描述越具体（主体/动作/镜头）效果越稳
- `model`（文本，默认 null）：留空时优先用设置页「视频模型」档配置的模型；环境变量 MACRPA_AI_VIDEO_MODEL 可再全局覆盖。阿里云百炼 / DashScope 原生端点必须填该部署的模型名（如 `wan2.2-t2v-plus`）
- `duration`（数字，默认 null）：生成时长（秒）。
- `size`（下拉，默认 null）：分辨率。像素尺寸 `1280x720` / `720x1280` / `1920x1080` / `1080x1920` / `1024x1024`，或清晰度 `480p` / `720p` / `1080p`——有的端点只收前者，有的只收后者，按端点文档选；留空用端点默认，被拒时先留空
- `poll_secs`（数字，默认 600）：视频普遍 1–5 分钟，默认 600；超时后任务还在端点侧跑着，重跑节点多数能接上
- `extra`（键值对，默认 null）：自定义参数，按「参数名 = 值」逐行添加，流程文件里是 JSON 对象字符串，深合并进请求体；百炼的可选参数放 `parameters`（值填 `{"prompt_extend":false}`），值支持 $变量
- `into`（文本，默认 "ai_clip.mp4"）：目录不存在会自动创建；路径存进变量供下游节点使用

JSON 写法：

```json
{"id":"n1","label":"AI 文生视频","type":"ai_video","prompt":"","model":null,"duration":null,"size":null,"poll_secs":600,"into":"ai_clip.mp4","extra":null}
```

### AI 批量处理表格（`ai_batch`）

> 写操作，会改动本机数据

参数：
- `source`（文本，默认 "rows"）：先用 excel_read 或「JSON 解析（转表格）」拿到表格
- `prompt`（多行文本，默认 ""）：每行渲染一次；$row.列名 取当前行字段，$其他变量 也能用
- `system`（多行文本，默认 null）：系统提示词，给整批调用定调。
- `column`（文本，默认 "AI结果"）：已有同名列就覆盖，否则追加到末尾
- `model`（文本，默认 null）：模型名，留空用「设置 → AI」里的默认模型。
- `limit`（数字，默认 null）：先填 3 行试跑确认提示词，再放开处理全表
- `skip_errors`（开关，默认 false）：失败行写「[失败] 原因」，其余行照常处理；不勾则整批中断
- `into`（文本，默认 "rows_ai"）：原表格不变，结果是一张新表格

JSON 写法：

```json
{"id":"n1","label":"AI 批量处理表格","type":"ai_batch","source":"rows","prompt":"","system":null,"column":"AI结果","model":null,"limit":null,"skip_errors":false,"into":"rows_ai"}
```

### Agent 智能体（`agent`）

> 写操作，会改动本机数据

参数：
- `goal`（多行文本，默认 ""）：写成「要什么结果」而不是「先点哪、再点哪」；模型自己决定调用哪些工具
- `context`（多行文本，默认 null）：支持 $变量；通常是上游抓到的正文、用户问题或历史结论
- `tools`（多行列表，默认 []）：填「服务ID.工具名」；服务在「插件市场 → 已安装」里，server.* 表示该服务全部工具。内置：builtin.http_get / file_read / ax_query / screenshot 只读，builtin.click / type_text / key / open_app 需勾下面的开关
- `max_steps`（数字，默认 8）：一步 = 一次模型调用。到上限还没结论会报错，提示你调大或把目标写具体
- `allow_destructive`（开关，默认 false）：默认拒绝「可能修改外部状态」的工具（写文件、发消息、下单）；确认安全再勾
- `model`（文本，默认 null）：必须支持 tools / function calling
- `temperature`（数字，默认 null）：Agent 建议 0～0.3，减少随意换工具
- `json`（开关，默认 false）：勾上后 $结果.字段 可直接取值；解析失败会明确报错
- `into`（文本，默认 "agent_result"）：结果存进的变量名，下游用 $名字 引用。
- `trace_into`（文本，默认 null）：一张表：步数 / 思考 / 调用 / 参数 / 观察 / 成败 / 耗时，便于排查

JSON 写法：

```json
{"id":"n1","label":"Agent 智能体","type":"agent","goal":"","context":null,"tools":[],"max_steps":8,"allow_destructive":false,"model":null,"temperature":null,"json":false,"into":"agent_result","trace_into":null}
```

### Agent 启动（`agent_start`）

参数：
- `goal`（多行文本，默认 ""）：支持 $变量；写在循环外面时只渲染一次
- `context`（多行文本，默认 null）：给 Agent 的上下文 / 任务描述。
- `tools`（多行列表，默认 []）：「服务ID.工具名」或 server.*；内置：http_get / file_read / ax_query / screenshot 只读，click / type_text / key / open_app 需要「允许破坏性操作」
- `max_steps`（数字，默认 8）：循环体里每圈都会消耗步数，按「一轮工具 + 一次决策」估算
- `allow_destructive`（开关，默认 false）：默认拒绝写操作类工具
- `into`（文本，默认 "agent"）：决策 / 观察节点都读写它，别在循环里改名
- `trace_into`（文本，默认 "agent_trace"）：留空则不记录

JSON 写法：

```json
{"id":"n1","label":"Agent 启动","type":"agent_start","goal":"","context":null,"tools":[],"max_steps":8,"allow_destructive":false,"into":"agent","trace_into":"agent_trace"}
```

### Agent 决策（`agent_decide`）

参数：
- `agent`（文本，默认 "agent"）：接无限循环时，这里保持不变；由「Agent 观察」把结果写回去
- `model`（文本，默认 null）：模型名，留空用「设置 → AI」里的默认模型。
- `temperature`（数字，默认 null）：随机度：0 稳定，1 发散。
- `into`（文本，默认 "agent_decision"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"Agent 决策","type":"agent_decide","agent":"agent","model":null,"temperature":null,"into":"agent_decision"}
```

### Agent 观察（`agent_observe`）

参数：
- `agent`（文本，默认 "agent"）：Agent 输出变量，用来在后续节点判断状态。
- `decision`（文本，默认 "agent_decision"）：Agent 的决策结论，存入变量供分支使用。
- `observation`（文本，默认 ""）：填工具分支节点写入的变量名（不用写 $）
- `ok`（开关，默认 true）：失败时也照样喂给模型，让它换条路；只是轨迹里记为失败
- `ms`（数字，默认 null）：手填或上游计时节点给值，只用于轨迹统计

JSON 写法：

```json
{"id":"n1","label":"Agent 观察","type":"agent_observe","agent":"agent","decision":"agent_decision","observation":"","ok":true,"ms":null}
```

### Agent 交付（`agent_finish`）

参数：
- `decision`（文本，默认 "agent_decision"）：Agent 的决策结论，存入变量供分支使用。
- `agent`（文本，默认 null）：填了就把最终答案也写回草稿本的 final 字段
- `json`（开关，默认 false）：要求模型最后输出的就是 JSON 对象
- `into`（文本，默认 "agent_answer"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"Agent 交付","type":"agent_finish","decision":"agent_decision","agent":null,"json":false,"into":"agent_answer"}
```

### 子 Agent（`agent_handoff`）

> 写操作，会改动本机数据

参数：
- `flow_id`（流程，默认 ""）：把一条独立流程当作「专家」：它可以是另一个 Agent，也可以只是几个固定步骤
- `input`（多行文本，默认 ""）：整行写一个 $变量 时保留原类型（表格 / 列表）；留空则共享当前全部变量
- `output`（文本，默认 ""）：子流程跑完后读这个变量，填错会列出它实际有哪些变量
- `into`（文本，默认 "sub_result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"子 Agent","type":"agent_handoff","flow_id":"","input":"","output":"","into":"sub_result"}
```

### 向量知识库（`vector_store`）

参数：
- `mode`（下拉，默认 "write"）：先把产品手册 / FAQ 分段写入，运行时再用用户的问题检索；可选值 `write` / `query`
- `kb`（文本，默认 ""）：同一名字就是同一个库——多个流程可以共用；文件存本机，不进流程文件
- `text`（多行文本，默认 ""）：支持 $变量——检索模式通常填 $user_input 这类运行期变量
- `top_k`（数字，默认 4）：检索模式返回最相关的几条（默认 4）
- `into`（文本，默认 "kb_hits"）：检索结果存成 [{text, score}]；在 AI 对话的「附带内容」写 $kb_hits，正文会自动拼进提示词

JSON 写法：

```json
{"id":"n1","label":"向量知识库","type":"vector_store","mode":"write","kb":"","text":"","into":"kb_hits","top_k":4}
```

### AI 看图（`vision`）

> 写操作，会改动本机数据

参数：
- `prompt`（多行文本，默认 ""）：用自然语言描述；返回 {found, x, y, text}，坐标为屏幕点（已按 Retina 折算）
- `image`（文本，默认 null）：支持 $变量；填了就分析这张图，不再截屏
- `click`（开关，默认 false）：省一个点击节点；算写操作，演练模式下不点
- `into`（文本，默认 "vision"）：found / x / y / text，x/y 是屏幕点（和点击日志一致），如 $vision.x
- `model`（文本，默认 null）：如 gpt-4o-mini / qwen-vl-max；不支持图片的模型会直接报错
- `timeout_secs`（数字，默认 60）：多模态比纯文本慢，默认 60

JSON 写法：

```json
{"id":"n1","label":"AI 看图","type":"vision","prompt":"","image":null,"into":"vision","click":false,"model":null,"timeout_secs":60}
```

### 分类：浏览器自动化

### 打开浏览器（`browser_open`）

> 填 safari 时走 Safari 自带的 safaridriver（W3C WebDriver），首次使用要先在终端执行一次 sudo safaridriver --enable，并在 Safari 设置里勾选「显示网页开发者功能」→「允许远程自动化」。

> Safari 没有无头模式，也不支持用户目录 / UA / 视口 / 语言 / 代理、网络抓包、请求拦截和 iframe；用到这些能力的节点在 Safari 下会明确报错，需要时把浏览器改回 Chrome。

参数：
- `browser`（文本，默认 null）：也可填可执行文件的完整路径。填 safari 走系统自带的 safaridriver，首次要先执行一次 sudo safaridriver --enable
- `headless`（开关，默认 true）：Safari 没有无头模式，选它时这一项会被忽略
- `port`（数字，默认 0）：0 = 自动挑一个空闲端口（推荐，多流程并行互不干扰）；端口上已有调试浏览器时直接接管。Safari 下这是 safaridriver 的端口
- `profile`（文本，默认 null）：默认用独立目录，不碰你日常浏览器的登录态
- `url`（文本，默认 null）：起始网址；也可用 $变量 提供。
- `keep_open`（开关，默认 false）：只对 MacRPA 自己启动的浏览器生效
- `user_agent`（文本，默认 null）：采集移动版页面、绕过简单的 UA 判断时用
- `viewport`（文本，默认 null）：决定响应式布局；视觉回归比对时务必固定
- `locale`（文本，默认 null）：浏览器语言，如 zh-CN。
- `proxy`（文本，默认 null）：只在启动新实例时生效（接管已有浏览器时忽略）

JSON 写法：

```json
{"id":"n1","label":"打开浏览器","type":"browser_open","browser":null,"headless":true,"port":0,"profile":null,"url":null,"keep_open":false,"user_agent":null,"viewport":null,"locale":null,"proxy":null}
```

### 切换标签页（`browser_tab`）

参数：
- `by`（下拉，默认 "first"）：浏览器按创建时间倒序报标签，顺序≠标签栏左右；要精确请用标题 / 网址；可选值 `first` / `last` / `index` / `title` / `url` / `new`
- `value`（文本，默认 ""）：「最近打开」「最早打开」不用填；支持 $变量

JSON 写法：

```json
{"id":"n1","label":"切换标签页","type":"browser_tab","by":"first","value":""}
```

### 打开网页（`browser_navigate`）

参数：
- `url`（文本，默认 ""）：支持 $变量；等到页面加载完才继续
- `timeout_ms`（数字，默认 15000）：慢站点调大它

JSON 写法：

```json
{"id":"n1","label":"打开网页","type":"browser_navigate","url":"","timeout_ms":15000}
```

### 网页点击（`browser_click`）

> 写操作，会改动本机数据

参数：
- `selector`（文本，默认 ""）：浏览器 F12 → 选中元素 → Copy selector

JSON 写法：

```json
{"id":"n1","label":"网页点击","type":"browser_click","selector":""}
```

### 网页输入（`browser_type`）

> 写操作，会改动本机数据

参数：
- `selector`（文本，默认 ""）：浏览器选择器：CSS / text= / role= / xpath= / >>>。
- `text`（多行文本，默认 ""）：文本内容，支持 $变量。
- `captcha`（文本，默认 null）：验证码元素选择器。填了就忽略 `text`：先截取这个元素，用「设置 → AI → 验证码模型」识别，再把结果自动填进 `selector`。没配验证码模型时回落到 macOS 自带 OCR。

JSON 写法：

```json
{"id":"n1","label":"网页输入","type":"browser_type","selector":"","text":"","captcha":null}
```

### 网页按键（`browser_key`）

> 写操作，会改动本机数据

参数：
- `combo`（文本，默认 "Enter"）：修饰键：Meta / Control / Shift / Alt；方向键写 ArrowUp 等
- `selector`（文本，默认 null）：先点输入框再按回车，和真人顺序一样
- `text`（多行文本，默认 ""）：走真实键盘事件；中文走插入文本，不会丢字
- `delay_ms`（数字，默认 0）：0 = 不限速；有些站点会检测打字速度

JSON 写法：

```json
{"id":"n1","label":"网页按键","type":"browser_key","combo":"Enter","selector":null,"text":"","delay_ms":0}
```

### 读取网页（`browser_read`）

参数：
- `selector`（文本，默认 null）：浏览器选择器：CSS / text= / role= / xpath= / >>>。
- `into`（文本，默认 "web_text"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"读取网页","type":"browser_read","selector":null,"into":"web_text"}
```

### 执行 JS（`browser_eval`）

参数：
- `js`（多行文本，默认 ""）：返回值按结构存进变量（$x.字段 可用）；支持 $变量替换
- `into`（文本，默认 "js_result"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"执行 JS","type":"browser_eval","js":"","into":"js_result"}
```

### 网页截图（`browser_screenshot`）

参数：
- `path`（文本，默认 ""）：目录不存在会自动创建；路径存进同名变量供下游使用

JSON 写法：

```json
{"id":"n1","label":"网页截图","type":"browser_screenshot","path":""}
```

### 等待（`browser_wait`）

参数：
- `selector`（文本，默认 ""）：等网络空闲时可留空；等响应时填网址的一部分
- `state`（下拉，默认 "visible"）：接口返回到页面渲染有延迟时，等 idle 比等元素更稳；可选值 `visible` / `exists` / `hidden` / `gone` / `idle` / `response`
- `timeout_ms`（数字，默认 10000）：超时毫秒数，超时按节点失败处理。
- `idle_ms`（数字，默认 500）：只在「网络空闲」时有意义：连续这么久没有请求才算安静

JSON 写法：

```json
{"id":"n1","label":"等待","type":"browser_wait","selector":"","state":"visible","timeout_ms":10000,"idle_ms":500}
```

### 网页断言（`browser_assert`）

参数：
- `kind`（下拉，默认 "text"）：失败即流程失败；这是自动化测试闭环的关键；可选值 `text` / `count` / `attr` / `value` / `url` / `title` / `js`
- `selector`（文本，默认 ""）：断言网址 / 标题 / JS 时可以留空
- `attr`（文本，默认 ""）：要断言的 HTML 属性名（如 href）。
- `expect`（文本，默认 ""）：期望值；比较方式见节点说明。
- `contains`（开关，默认 false）：不勾 = 必须完全相等
- `js`（多行文本，默认 ""）：在页面里执行的 JS 表达式，返回值参与断言。
- `screenshot`（文本，默认 null）：CI 里失败截图是最有用的证据

JSON 写法：

```json
{"id":"n1","label":"网页断言","type":"browser_assert","kind":"text","selector":"","attr":"","expect":"","js":"","contains":false,"screenshot":null}
```

### 抽取表格（`browser_extract`）

参数：
- `row`（文本，默认 ""）：页面上每个匹配到的元素算一行
- `columns`（多行文本，默认 ""）：格式「列名: 选择器」，可加 @href/@src/@html 取属性或 HTML；选择器留空 = 整行文本
- `into`（文本，默认 "rows"）：结果存进的变量名，下游用 $名字 引用。
- `limit`（数字，默认 0）：最多抽多少行，防止整页几万条把内存打满。
- `next`（文本，默认 ""）：填了就会自动翻页；等第一行内容变化才算翻成功
- `max_pages`（数字，默认 1）：下一页点了没反应会自动停，不会死循环
- `dedupe`（开关，默认 false）：整行内容完全相同才算重复
- `append`（开关，默认 false）：同一变量被多条采集链写入时勾上，覆盖会丢掉前面的结果

JSON 写法：

```json
{"id":"n1","label":"抽取表格","type":"browser_extract","row":"","columns":"","into":"rows","limit":0,"next":"","max_pages":1,"dedupe":false,"append":false}
```

### 请求拦截（`browser_route`）

参数：
- `action`（下拉，默认 "mock"）：测试「接口失败 / 空数据」时不必真等后端配合；可选值 `mock` / `block` / `clear`
- `pattern`（文本，默认 ""）：支持 * 通配；不含通配符时按「包含」匹配
- `status`（数字，默认 200）：打桩响应的状态码。
- `body`（多行文本，默认 ""）：支持 $变量
- `content_type`（文本，默认 "application/json; charset=utf-8"）：打桩响应的 Content-Type。

JSON 写法：

```json
{"id":"n1","label":"请求拦截","type":"browser_route","action":"mock","pattern":"","status":200,"body":"","content_type":"application/json; charset=utf-8"}
```

### 网页录制（`browser_record`）

参数：
- `action`（下拉，默认 "start"）：开始后在页面上点几下、输几个字，结束时就得到一条流程；可选值 `start` / `stop`
- `path`（文本，默认 ""）：文件路径；支持 ~ 与相对流程目录的写法。
- `into`（文本，默认 ""）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"网页录制","type":"browser_record","action":"start","path":"","into":""}
```

### 视觉回归（`browser_visual`）

参数：
- `baseline`（文本，默认 ""）：第一次运行时文件不存在，会把当前画面自动存成基线
- `path`（文本，默认 ""）：失败时用这张图和基线对比
- `threshold`（数字，默认 0.5）：0.5 = 允许 0.5% 的像素变化（抗锯齿、光标闪烁）
- `into`（文本，默认 "visual_diff"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"视觉回归","type":"browser_visual","baseline":"","path":"","threshold":0.5,"into":"visual_diff"}
```

### 网络抓包（`browser_network`）

参数：
- `action`（下拉，默认 "read"）：动作类型，取值见下方选项。；可选值 `start` / `read` / `stop`
- `wait_ms`（数字，默认 1500）：观察窗口（毫秒），只统计这段时间内的请求。
- `filter`（文本，默认 ""）：过滤条件，留空表示不过滤。
- `into`（文本，默认 "net"）：结果存进的变量名，下游用 $名字 引用。

JSON 写法：

```json
{"id":"n1","label":"网络抓包","type":"browser_network","action":"read","wait_ms":1500,"into":"net","filter":""}
```

### 下载文件（`browser_download`）

参数：
- `trigger`（文本，默认 ""）：留空 = 只设置下载目录不等待
- `dir`（文本，默认 ""）：目录路径。
- `into`（文本，默认 "download"）：结果存进的变量名，下游用 $名字 引用。
- `timeout_ms`（数字，默认 60000）：等下载完成的时限。

JSON 写法：

```json
{"id":"n1","label":"下载文件","type":"browser_download","trigger":"","dir":"","into":"download","timeout_ms":60000}
```

### 表单细节（`browser_form`）

参数：
- `action`（下拉，默认 "select"）：动作类型，取值见下方选项。；可选值 `select` / `upload` / `hover` / `iframe` / `main`
- `selector`（文本，默认 ""）：iframe 时填网址片段或序号；回主框架时留空
- `value`（文本，默认 ""）：select=选项值；upload=文件路径；iframe=网址片段或序号

JSON 写法：

```json
{"id":"n1","label":"表单细节","type":"browser_form","action":"select","selector":"","value":""}
```

### Cookie（`browser_cookie`）

> 写操作，会改动本机数据

参数：
- `op`（下拉，默认 "get"）：运算类型，取值见下方选项。；可选值 `get` / `set` / `clear`
- `domain`（文本，默认 null）：留空 = 当前浏览器全部域名。填了就只处理它和它的子域
- `source`（文本，默认 null）：填导出时的那个变量名即可，原样传回
- `into`（文本，默认 "cookies"）：一个数组，元素是 {name, value, domain, path, …}

JSON 写法：

```json
{"id":"n1","label":"Cookie","type":"browser_cookie","op":"get","domain":null,"source":null,"into":"cookies"}
```

### 分类：通知与人工

### 系统通知（`notify`）

参数：
- `title`（文本，默认 "MacRPA"）：标题文字。
- `body`（多行文本，默认 ""）：正文内容，支持 $变量与 markdown。

JSON 写法：

```json
{"id":"n1","label":"系统通知","type":"notify","title":"MacRPA","body":""}
```

### Bark 推送（`bark`）

> 设备 Key 留空就用「设置 → 通知」里的默认值；分组 / 铃声 / 级别同理。

> 适合无人值守流程。

参数：
- `key`（文本，默认 ""）：推到哪台手机是全局设定，在「设置 → 通知」里配一次即可；这里填了以这里为准
- `title`（文本，默认 null）：标题文字。
- `body`（多行文本，默认 ""）：正文内容，支持 $变量与 markdown。
- `group`（文本，默认 null）：通知分组，同一分组会在通知中心折叠。
- `url`（文本，默认 null）：网址（带 scheme，如 https://…）。
- `level`（下拉，默认 null）：推送等级，决定是否响铃 / 震动。；可选值 `` / `active` / `timeSensitive` / `passive`
- `sound`（文本，默认 null）：提示音名称，留空用默认。

JSON 写法：

```json
{"id":"n1","label":"Bark 推送","type":"bark","key":"","title":null,"body":"","group":null,"url":null,"level":null,"sound":null}
```

### Webhook 推送（`webhook`）

> 推送到企业微信 / 飞书 / Slack 的群机器人。

> 地址在「设置 → 通知」里配——webhook 地址本身就是凭证，写进流程文件会跟着导出分享泄露。

参数：
- `channel`（下拉，默认 null）：通道在「设置 → 通知」里配，这里只做选择；只配了一个时可留空。配了多个必须选，免得发错群
- `title`（文本，默认 null）：标题文字。
- `body`（多行文本，默认 ""）：支持 $变量；这几家的纯文本消息没有富文本标题，标题会并成正文第一行

JSON 写法：

```json
{"id":"n1","label":"Webhook 推送","type":"webhook","channel":null,"title":null,"body":""}
```

### 人工接管（`human`）

参数：
- `message`（多行文本，默认 "请完成手动操作后继续"）：显示给人看的提示文字。
- `timeout_ms`（数字，默认 null）：等人处理的时限；超时按节点失败处理。

JSON 写法：

```json
{"id":"n1","label":"人工接管","type":"human","message":"请完成手动操作后继续","timeout_ms":null}
```

### 发送邮件（`email_send`）

> 写操作，会改动本机数据

参数：
- `account`（邮箱账号，默认 ""）：账号与授权码存在本机设置里，不写进流程文件
- `to`（文本，默认 ""）：多人用逗号或分号分隔；支持 $变量
- `cc`（文本，默认 ""）：抄送地址，多个用逗号分隔。
- `subject`（文本，默认 ""）：邮件主题，支持 $变量。
- `body`（多行文本，默认 ""）：默认按纯文本发送；纯文本更不容易被判垃圾邮件
- `html`（开关，默认 false）：开启则正文按 HTML 渲染。
- `attachments`（多行列表，默认 []）：支持 $变量；路径不存在会在发送前报错，不会发出去一半

JSON 写法：

```json
{"id":"n1","label":"发送邮件","type":"email_send","account":"","to":"","cc":"","subject":"","body":"","html":false,"attachments":[]}
```

### 收取邮件（`email_read`）

参数：
- `account`（邮箱账号，默认 ""）：账号需要配置 IMAP
- `mailbox`（文本，默认 ""）：留空 = 收件箱
- `query`（文本，默认 ""）：unseen（默认，未读）/ all / subject:验证码 / from:a@b.com / 正文关键词
- `limit`（数字，默认 5）：最多读几封。
- `into`（文本，默认 "mails"）：表格：uid / from / subject / date / body
- `body_into`（文本，默认 ""）：拿验证码的流程填这里，后面直接 $变量 取全文

JSON 写法：

```json
{"id":"n1","label":"收取邮件","type":"email_read","account":"","mailbox":"","query":"","limit":5,"into":"mails","body_into":""}
```

### 分类：流程组织与扩展

### 子流程（`sub_flow`）

参数：
- `flow_id`（流程，默认 ""）：子流程与当前流程共享变量：它读得到上游的 $x，写下的变量下游也能用

JSON 写法：

```json
{"id":"n1","label":"子流程","type":"sub_flow","flow_id":""}
```

### 插件调用（`mcp_call`）

> 写操作，会改动本机数据

参数：
- `tool`（工具，默认 ""）：已填好时只显示结果；手动加的「插件调用」节点才需要在这里挑一个
- `args`（多行文本，默认 "{}"）：支持 $变量；留空等于 {}。变量值里的引号不会破坏 JSON
- `into`（文本，默认 "result"）：结果是 JSON 时可用 $变量.字段 取值
- `save_to`（文本，默认 null）：把工具返回的文本写到这个文件；文档转换类工具（markitdown 的 convert_to_markdown）用它落盘，不填就只进变量

JSON 写法：

```json
{"id":"n1","label":"插件调用","type":"mcp_call","server":"","tool":"","args":"{}","into":"result","save_to":null}
```

### 自定义节点（`custom`）

> 基础节点，节点面板里不显示，但可以直接写进流程 JSON

参数：
- `node`（文本，默认 ""）：清单里的 id。到「设置 → 自定义节点」里补定义，或者把这里改成已有的 id

JSON 写法：

```json
{"id":"n1","label":"自定义节点","type":"custom","node":""}
```

### 占位（`placeholder`）

参数：
- `note`（文本，默认 ""）：备注，仅给自己看。

JSON 写法：

```json
{"id":"n1","label":"占位","type":"placeholder","note":""}
```

## 插件参考（MCP）

插件由「插件市场」安装，安装时可填参数；流程里用 `mcp_call` 节点调用：

```json
{ "id": "call", "type": "mcp_call", "server": "sqlite", "tool": "read_query", "args": "{\"query\": \"SELECT 1\"}", "into": "rows" }
```

`args` 是 JSON 字符串；结果存进 `into`，是 JSON 时用 `$rows.字段` 取值。Agent 节点也可以在工具白名单里写 `mcp:插件id.工具名`。

### 插件分类：文件

### 文件系统（`filesystem`）

读写、检索、移动本地文件。给流程加一个「自己找文件」的能力。 运行时：node；来源：官方参考实现。

安装参数：
- `dir`（必填）：服务只能在这个目录以内读写；给一个专门的目录比给主目录安全 示例：/Users/你/Documents

常用工具（完整清单以应用里「测试连接」为准）：
- `read_text_file` — 读一个文本文件（参数：path, head?, tail?）
- `read_multiple_files` — 一次读多个文件（参数：paths[]）
- `write_file` — 写文件（覆盖）（参数：path, content）
- `edit_file` — 按片段替换（参数：path, edits[{oldText,newText}]）
- `list_directory` — 列目录（参数：path）
- `directory_tree` — 目录树（参数：path）
- `search_files` — 按文件名 / 内容搜（参数：path, pattern）
- `move_file` — 移动 / 重命名（参数：source, destination）
- `get_file_info` — 文件元信息（参数：path）
- `list_allowed_directories` — 看允许的根目录（参数：—）

用法示例（找报表并读取内容）：

```text
mcp_call  server=filesystem  tool=search_files
          args={"path":"/Users/你/Documents","pattern":"报表"}
          into=found
mcp_call  server=filesystem  tool=read_text_file
          args={"path":"$found.0.path"}
          into=text
```

### 持久记忆（`memory`）

知识图谱式的键值记忆，跨流程保存「上次跑到哪了」这类状态。 运行时：node；来源：官方参考实现。

安装参数：
- `file`（可选）：留空则用服务默认位置 示例：/Users/你/Documents/macrpa-memory.json

常用工具（完整清单以应用里「测试连接」为准）：
- `create_entities` — 新建实体（参数：entities[{name,entityType,observations[]}]）
- `create_relations` — 建关系（参数：relations[{from,to,relationType}]）
- `add_observations` — 给实体追加事实（参数：observations[{entityName,contents[]}]）
- `search_nodes` — 按关键词搜（参数：query）
- `open_nodes` — 按名字取详情（参数：names[]）
- `read_graph` — 读全图（参数：—）
- `delete_entities` — 删实体（参数：entityNames[]）

用法示例（记住上次处理到第几行）：

```text
mcp_call  server=memory  tool=add_observations
          args={"observations":[{"entityName":"日报流程","contents":["last_row=$index"]}]}
```

### 插件分类：数据与时间

### SQLite 数据库（`sqlite`）

直接对本地 .db 跑查询、看表结构，不用先写导出脚本。 运行时：uv；来源：官方参考实现。

安装参数：
- `db`（必填）：文件不存在会新建一个空库 示例：/Users/你/data/app.db

常用工具（完整清单以应用里「测试连接」为准）：
- `read_query` — 执行 SELECT（参数：query）
- `write_query` — 执行 INSERT / UPDATE / DELETE（参数：query）
- `create_table` — 建表（参数：query）
- `list_tables` — 列出所有表（参数：—）
- `describe_table` — 看表结构（参数：table_name）
- `append_insight` — 记一条分析备注（参数：insight）

用法示例（统计订单数并取值）：

```text
mcp_call  server=sqlite  tool=read_query
          args={"query":"SELECT count(*) AS n FROM orders"}
          into=count
set_var   变量=$count.n
```

### 时间与时区（`time`）

时区换算、当前时间；「按纽约时间发通知」不用自己算。 运行时：uv；来源：官方参考实现。

安装参数：
- `tz`（可选）：留空交给系统判断 示例：Asia/Shanghai

常用工具（完整清单以应用里「测试连接」为准）：
- `get_current_time` — 取当前时间（参数：timezone）
- `convert_time` — 时区换算（参数：source_timezone, time, target_timezone）

用法示例（取纽约当前时间）：

```text
mcp_call  server=time  tool=get_current_time
          args={"timezone":"America/New_York"}
          into=now
```

### 网页转 Markdown（`markitdown`）

把网址或本地文件（PDF / Word / PPT / 图片）转成 Markdown，交给 AI 节点读。 运行时：uv；来源：微软 MarkItDown。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `convert_to_markdown` — 转成 Markdown（参数：uri（网址或本地路径））

用法示例（PDF 转 Markdown 再总结）：

```text
mcp_call  server=markitdown  tool=convert_to_markdown
          args={"uri":"/Users/你/Downloads/年报.pdf"}
          into=md
ai        提示词=用三点总结这份年报  附带内容=$md  结果存入 $digest
```

### 插件分类：开发与抓取

### 结构化思考（`sequential-thinking`）

把复杂任务拆成可修订的思考步骤，配合 AI / Agent 做多步推理。 运行时：node；来源：官方参考实现。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `sequentialthinking` — 推进一步思考（参数：thought, thoughtNumber, totalThoughts, nextThoughtNeeded）

### Context7 文档（`context7`）

按库名取最新文档与示例代码；写脚本节点前先查清楚 API，少猜参数。 运行时：node；来源：Upstash。

安装参数：
- `key`（可选，密钥）：留空也能用，只是限流更紧；要更高额度去 context7.com 申请 示例：ctx7sk_...

常用工具（完整清单以应用里「测试连接」为准）：
- `resolve-library-id` — 库名 → 文档 id（参数：libraryName）
- `get-library-docs` — 取文档片段（参数：context7CompatibleLibraryID, topic?, tokens?）

### Everything（自测）（`everything`）

官方测试服务，工具齐全，用来先确认「连接这件事本身」能跑通。 运行时：node；来源：官方参考实现。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `echo` — 原样回显（参数：message）
- `add` — 两数相加（参数：a, b）
- `longRunningOperation` — 模拟长任务（参数：duration, steps）
- `sampleLLM` — 模拟一次 LLM 调用（参数：prompt, maxTokens）
- `printEnv` — 打印环境变量（参数：—）

### Git 仓库（`git`）

查提交、看 diff、读文件历史，给「改完代码自动提交」这类流程用。 运行时：uv；来源：官方参考实现。

安装参数：
- `repo`（可选）：留空则用当前目录 示例：/Users/你/code/my-project

常用工具（完整清单以应用里「测试连接」为准）：
- `git_status` — 工作区状态（参数：repo_path）
- `git_diff` — 看 diff（参数：repo_path, target?）
- `git_log` — 提交历史（参数：repo_path, max_count?）
- `git_commit` — 提交（参数：repo_path, message）
- `git_add` — 暂存（参数：repo_path, files[]）
- `git_create_branch` — 建分支（参数：repo_path, branch_name, base_branch?）
- `git_checkout` — 切分支（参数：repo_path, branch_name）
- `git_show` — 看某个提交（参数：repo_path, revision）

### 网页抓取（`fetch`）

抓网页并转成干净文本，比 HTTP 节点多一步正文提取和格式转换。 运行时：uv；来源：官方参考实现。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `fetch` — 抓取并转 Markdown（参数：url, max_length?, start_index?, raw?）

### Firecrawl 抓取（`firecrawl`）

批量抓取、整站爬取、结构化提取；一次拿一个站的一批页面。 运行时：node；来源：Firecrawl。

安装参数：
- `key`（必填，密钥）：firecrawl.dev 注册后免费额度每月 1000 credits 示例：fc-...

常用工具（完整清单以应用里「测试连接」为准）：
- `firecrawl_scrape` — 抓单页（参数：url, formats?, onlyMainContent?）
- `firecrawl_map` — 列出站点链接（参数：url）
- `firecrawl_crawl` — 整站爬取（参数：url, limit?）
- `firecrawl_check_crawl_status` — 查爬取进度（参数：id）
- `firecrawl_search` — 搜索网页（参数：query, limit?）
- `firecrawl_extract` — 按提示词结构化提取（参数：urls[], prompt）

### GitHub（`github`）

建 issue、查 PR、读仓库；发布后自动开一条变更记录。 运行时：node；来源：官方参考实现。

安装参数：
- `token`（必填，密钥）：只需要 repo 权限；存进本机配置文件（0600），不进流程文件 示例：github_pat_...

常用工具（完整清单以应用里「测试连接」为准）：
- `search_repositories` — 搜仓库（参数：query）
- `get_file_contents` — 读文件（参数：owner, repo, path）
- `create_or_update_file` — 写文件（参数：owner, repo, path, content, message, branch）
- `create_issue` — 建 issue（参数：owner, repo, title, body?）
- `list_issues` — 列 issue（参数：owner, repo, state?）
- `create_pull_request` — 建 PR（参数：owner, repo, title, head, base, body?）
- `get_pull_request` — 看 PR（参数：owner, repo, pull_number）
- `create_branch` — 建分支（参数：owner, repo, branch, from_branch?）

用法示例（发布后开一条 issue）：

```text
mcp_call  server=github  tool=create_issue
          args={"owner":"me","repo":"macrpa","title":"v$version 已发布","body":"$notes"}
          into=issue
```

### 插件分类：搜索与地图

### Tavily 搜索（`tavily`）

面向 AI 的网页搜索：一次调用返回摘要与来源链接。 运行时：node；来源：Tavily。

安装参数：
- `key`（必填，密钥）：在 tavily.com 控制台申请（有免费额度） 示例：tvly-...

常用工具（完整清单以应用里「测试连接」为准）：
- `tavily_search` — 搜索并返回摘要 + 来源（参数：query, max_results?, search_depth?, topic?, include_domains?, exclude_domains?, include_raw_content?, time_range?）
- `tavily_extract` — 按 URL 提取正文（参数：urls[], extract_depth?）
- `tavily_crawl` — 爬取站点（参数：url, max_depth?, limit?）
- `tavily_map` — 列出站点链接（参数：url, max_depth?, limit?）
- `tavily_research` — 深入检索并给出报告（参数：query, model?）

用法示例（先查资料再总结）：

```text
mcp_call  server=tavily  tool=tavily_search
          args={"query":"$topic","max_results":5}
          into=search
ai        提示词=根据搜索结果写 200 字摘要  附带内容=$search  结果存入 $digest
```

### 高德地图（`amap`）

地理编码、周边搜索、路线规划、天气；地址转经纬度、按距离筛门店。 运行时：node；来源：高德官方。

安装参数：
- `key`（必填，密钥）：lbs.amap.com → 控制台 → 应用管理；要选 Web 服务，不是 JS API 示例：在控制台创建「Web 服务」类型的 Key

常用工具（完整清单以应用里「测试连接」为准）：
- `maps_geo` — 地址 → 经纬度（参数：address, city?）
- `maps_regeocode` — 经纬度 → 地址（参数：location）
- `maps_text_search` — 关键词搜 POI（参数：keywords, city?）
- `maps_around_search` — 周边搜索（参数：keywords, location, radius?）
- `maps_distance` — 测距（参数：origins, destination）
- `maps_direction_driving` — 驾车路线（参数：origin, destination）
- `maps_direction_walking` — 步行路线（参数：origin, destination）
- `maps_direction_transit_integrated` — 公交路线（参数：origin, destination, city）
- `maps_weather` — 天气（参数：city）

### 插件分类：办公协作

### Excel 表格（`office-excel`）

读写 .xlsx / .xls / .csv：看结构、读区域、新建、追加、改指定单元格。不用装 Node、Python 或 Office。 运行时：builtin；来源：MacRPA 内置。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `excel_info` — 工作表清单与尺寸（参数：path）
- `excel_read` — 读内容（rows 二维数组 + records 对象数组）（参数：path, sheet?, max_rows?）
- `excel_write` — 整本写新工作簿（或 CSV）（参数：path, rows, sheet?, bold_header?）
- `excel_append` — 追加行，保留原格式（参数：path, rows, sheet?）
- `excel_set_cells` — 改指定单元格，别的不动（参数：path, cells, sheet?）

用法示例（读整张表并逐行处理）：

```text
mcp_call  server=office-excel  tool=excel_read
          args={"path":"~/Documents/客户名单.xlsx","sheet":"客户"}
          into=sheet
loop      遍历 over=$sheet.records   body=填单
填单      用 $row.姓名 / $row.电话
```

### Word 文档（`office-word`）

读写 .docx：解析成 Markdown 交给 AI、按 Markdown 生成文档、按模板替换文字。 运行时：builtin；来源：MacRPA 内置。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `word_info` — 段落/表格/字数统计（参数：path）
- `word_read` — 读成 Markdown（参数：path, max_chars?）
- `word_write` — 按 Markdown 生成 .docx（参数：path, markdown, title?）
- `word_replace` — 替换文字（填模板）（参数：path, find, replace?, out?）

用法示例（把合同读成 Markdown 交给 AI）：

```text
mcp_call  server=office-word  tool=word_read
          args={"path":"~/Documents/合同.docx"}
          into=doc
ai        提示词=总结要点：$doc.markdown
```

### PDF 文档（`office-pdf`）

读页数与尺寸、按页提取文字、拼合、拆页、从 Markdown 生成 PDF（嵌入系统中文字体）。 运行时：builtin；来源：MacRPA 内置。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `pdf_info` — 页数 / 尺寸 / 元数据（参数：path）
- `pdf_extract` — 按页提取文字（参数：path, pages?, max_chars?）
- `pdf_merge` — 按顺序拼合（参数：inputs[], output）
- `pdf_split` — 抽出指定页（留空 = 全部）（参数：path, output, pages?, each?）
- `pdf_create` — 从 Markdown 生成（参数：path, markdown, title?, font?）

用法示例（把一堆 PDF 拼成一份）：

```text
mcp_call  server=office-pdf  tool=pdf_merge
          args={"inputs":["~/Desktop/a.pdf","~/Desktop/b.pdf"],"output":"~/Desktop/合并.pdf"}
          into=merged
```

### 飞书（`lark`）

消息、云文档、多维表格、日历、任务、邮箱、云盘——飞书官方 OpenAPI MCP。 运行时：node；来源：飞书官方。

安装参数：
- `app_id`（必填）：飞书开放平台 → 开发者后台 → 创建企业自建应用后拿到 示例：cli_xxxxxxxxxxxx
- `app_secret`（必填，密钥）：还要在「权限管理」里开通 im:message / bitable / docx 等权限并发布版本 示例：应用凭证里的 Secret

常用工具（完整清单以应用里「测试连接」为准）：
- `im.v1.message.create` — 发消息（参数：receive_id_type, receive_id, msg_type, content）
- `im.v1.message.list` — 拉取消息（参数：container_id_type, container_id）
- `bitable.v1.appTableRecord.create` — 多维表格加记录（参数：app_token, table_id, fields）
- `bitable.v1.appTableRecord.search` — 查记录（参数：app_token, table_id, filter）
- `docx.v1.document.rawContent` — 读文档纯文本（参数：document_id）
- `docx.v1.document.create` — 建文档（参数：title, folder_token?）
- `calendar.v1.event.create` — 建日程（参数：calendar_id, summary, start_time, end_time）
- `task.v1.task.create` — 建任务（参数：summary, description?）

用法示例（抓取结果写进多维表格）：

```text
browser_extract  行=.item  列=标题:a  存入 $rows
mcp_call  server=lark  tool=bitable.v1.appTableRecord.create
          args={"app_token":"$base","table_id":"$tbl","fields":{"标题":"$rows.0.标题"}}
          into=record
```

### Notion 知识库（`notion`）

搜页面、读文档、建条目、改属性；抓取结果自动归档到 Notion。 运行时：node；来源：Notion 官方。

安装参数：
- `token`（必填，密钥）：Notion 设置 → 连接 → 开发集成里创建；还要在目标页面的「共享」里把这个集成加上，否则工具只能看到空列表 示例：ntn_...

常用工具（完整清单以应用里「测试连接」为准）：
- `API-post-search` — 搜页面 / 数据库（参数：query）
- `API-retrieve-a-page` — 读页面属性（参数：page_id）
- `API-get-block-children` — 读页面内容块（参数：block_id）
- `API-post-page` — 在父页面下建页（参数：parent, properties, children?）
- `API-patch-block-children` — 追加内容块（参数：block_id, children[]）
- `API-post-database-query` — 查数据库条目（参数：database_id, filter?, sorts?）

### 插件分类：浏览器

### Playwright 浏览器（`playwright`）

带无障碍快照的浏览器操作，比裸 CDP 更适合「按语义点按钮」。 运行时：node；来源：微软。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `browser_navigate` — 打开网址（参数：url）
- `browser_snapshot` — 拿无障碍快照（参数：—）
- `browser_click` — 按快照引用点击（参数：element, ref）
- `browser_type` — 输入文本（参数：element, ref, text）
- `browser_take_screenshot` — 截图（参数：filename?）
- `browser_evaluate` — 执行 JS（参数：function）
- `browser_wait_for` — 等待时间 / 文本（参数：time?, text?）
- `browser_tabs` — 标签页管理（参数：action, index?）

### Chrome 开发者工具（`chrome-devtools`）

性能追踪、控制台报错、网络请求、无障碍快照——负责「诊断」，内置 CDP 节点负责「执行」。 运行时：node；来源：Chrome 团队。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `list_pages` — 列出打开的页面（参数：—）
- `new_page` — 开新页（参数：url）
- `navigate_page` — 跳转（参数：url）
- `take_snapshot` — 页面快照（参数：—）
- `take_screenshot` — 截图（参数：—）
- `click` — 点击元素（参数：uid）
- `fill` — 填写输入框（参数：uid, value）
- `console_messages` — 控制台消息（参数：—）
- `network_requests` — 网络请求（参数：—）
- `evaluate_script` — 执行 JS（参数：function）
- `performance_start_trace` — 开始性能追踪（参数：—）

### Puppeteer 浏览器（`puppeteer`）

自带 Chromium 的浏览器自动化，能截图、执行 JS、点链接。 运行时：node；来源：官方参考实现。

安装参数：无，安装即用。

常用工具（完整清单以应用里「测试连接」为准）：
- `puppeteer_navigate` — 打开网址（参数：url）
- `puppeteer_screenshot` — 截图（参数：name）
- `puppeteer_click` — 点击选择器（参数：selector）
- `puppeteer_fill` — 填写输入框（参数：selector, value）
- `puppeteer_select` — 选下拉项（参数：selector, value）
- `puppeteer_hover` — 悬停（参数：selector）
- `puppeteer_evaluate` — 执行 JS（参数：script）

## 教程原文

### 基础与入门 · 概述

MacRPA 是一款跑在 macOS 上的桌面自动化工具：把「点这里、输入那个、读一下表格、 再让 AI 总结一下」这类重复劳动，拖几个节点连成一条流程，然后一键运行，或者交给定时任务自动跑。

它是原生 .app（Tauri 2 构建），安装包只有十几 MB，不依赖 Python、不依赖浏览器插件。 自动化底座是 macOS 原生的辅助功能（AX）与 CGEvent，浏览器自动化走 CDP 直连 Chromium 内核。

### 基础与入门 · 它能做什么

桌面自动化

点击、输入、读取文本、按键、滚动、悬停、拖拽、找图点击——操作任何 App 的界面

浏览器自动化

CDP 直连 Chrome / Edge / Chromium / Brave：导航、点击、输入、读页面、抽表格、抓包、下载、Cookie

数据处理

Excel / CSV / TSV / JSON 读写，表格变换六件套，SQLite / MySQL / PostgreSQL / MongoDB，正则提取

AI 能力

AI 对话 / 看图 / 生图 / 批量处理表格 / 文生视频，离线 OCR，向量知识库，Agent 智能体（可调用工具）

MCP 插件

内置 22 个插件市场条目：三个办公插件直接编译进主程序，另有文件系统、git、数据库、Notion、飞书、GitHub、地图……一键安装

触发与定时

cron 定时、文件变化监听、全局热键、登录时运行，全部交给 launchd 常驻

通知与协作

系统通知、Bark 推送到手机、群机器人（企业微信 / 飞书 / Slack）、收发邮件、人工接管（流程停下来等人确认）

### 基础与入门 · 适合谁

每天重复同样电脑操作的人：导报表、录数据、群发通知、整理文件。

想让 AI 真正「动手」的人：把 AI 接上工具（浏览器、文件、接口），让 Agent 自己完成多步任务。

零编程基础也够用：节点 + 表单配置，不用写代码；需要时 Shell / AppleScript / JS 节点随时兜底。

### 基础与入门 · 怎么读这份文档

第一次用：按顺序读「开始使用」四篇，15 分钟能跑起第一条流程。

想查某个节点怎么配：直接到「节点教程」按分类找，每个节点都有字段说明和示例。

想接 AI / 插件：看「节点教程 → AI 节点 / Agent 工作流」和「插件与扩展」。

按 ⌘K 随时搜索。

一句话记住它

你在「画布」上把节点连成流程，每个节点做一件小事；流程可以手动跑、定时跑、热键触发；变量把节点之间的数据串起来。理解了这句话，剩下的都是查表。

安装与系统权限

MacRPA 目前只支持 macOS（建议 macOS 13 及以上）。拿到 .app 后拖进 「应用程序」文件夹，双击打开即可——安装就这一步。

### 基础与入门 · 首次启动：授权五件事

macOS 的安全模型要求每类系统能力单独授权。MacRPA 会在第一次用到对应功能时弹窗申请，也可以提前在「系统设置」里一次给全：

什么功能需要它

去哪里开

辅助功能

点击、输入、读取文本、窗口管理——所有 AX 界面操作

屏幕录制

截图、找图点击、AI 看图、OCR

自动化（System Events）

关机 / 重启 / 注销等电源控制

首次触发时弹窗允许；错过可在 隐私与安全性 → 自动化 里补

流程结束时弹系统通知

定位服务（可选）

系统信息节点读 Wi-Fi 名字；不给则返回空值并附说明

授权后要重启应用

辅助功能、屏幕录制这两类权限在勾选后，必须重启 MacRPA 才生效。如果授权后节点还是报「没有辅助功能权限」，先彻底退出应用（⌘Q）再打开。

### 基础与入门 · 检查权限状态

应用内的「设置」面板会显示每类权限的当前状态。截图等能力在 macOS 14+ 会预检权限，缺权限时主动帮你拉起授权弹窗。

### 基础与入门 · 更新与卸载

更新：用新版 .app 覆盖「应用程序」里的旧版即可；流程、设置、记忆文件都在用户目录，不会被清掉。

卸载：把 .app 移到废纸篓。想清干净可顺带删除 ~/.macrpa/（流程与数据）和设置里提到的偏好文件。

Apple 签名说明：首次打开被拦？

MacRPA 的安装包没有做苹果签名公证，首次打开可能提示「无法验证开发者」。三种放行方式任选其一，只需要做一次——之后的应用内热更新不会再遇到这个弹窗：

右键打开：在「应用程序」里右键 MacRPA → 「打开」→ 再点「打开」。这是苹果给未签名应用留的官方入口，最快。

系统设置放行：若直接双击已被拦，去「系统设置 → 隐私与安全性」，拉到底会看到「MacRPA 已被阻止」，点「仍要打开」。

终端命令（最彻底）：清除安装包上的 quarantine 隔离属性，之后连弹窗都不会再出现：

这条命令清除 macOS 给「从网络下载的文件」自动打的隔离标记（-c 清空全部扩展属性，-r 连子目录一起）。命令本身不动应用的任何文件内容； 应用自动更新（设置 → 通用 → 软件更新）替换的包没有隔离标记，不会重新触发验证。

第一个流程：5 分钟上手

我们来做一条最典型的流程：打开计算器 → 等一秒 → 弹一条系统通知。 跑通它，你就理解了 MacRPA 的全部核心概念：节点、连线、变量。

### 基础与入门 · 新建流程

打开 MacRPA，点顶栏 ＋ 新建流程，起个名字，比如 我的第一条流程。

画布上会自动出现一个「开始」节点。流程从它出发，顺着连线往下执行。

### 基础与入门 · 拖三个节点

从左侧节点面板的「界面操作」分类里，把 打开 App 拖到画布，应用填 计算器， 「等待启动」保持默认。

把 延时 拖到它下面，等待 1 秒——给计算器一点启动时间。

把 通知 拖到最下面，标题填 流程跑完了，内容填 计算器已经打开。

### 基础与入门 · 连线

从一个节点的右侧圆点拖到下一个节点的左侧圆点，就完成连线。把节点按顺序连起来：开始 → 打开 App → 延时 → 通知。

也可以不连

同一列上下的节点，不连线时会按从上到下顺序执行。但显式连线更清晰，也方便后面加分支。

### 基础与入门 · 先演练，再真跑

点顶栏的 演练 按钮：流程会「假装运行」——每个节点只检查参数、打印将要发生的事， 不会真的点击或发送。演练通过后点 运行，你会看到节点逐个亮起，最后弹出通知。

### 基础与入门 · 加一点变量

再拖一个 读取文本 节点（界面操作分类），目标元素选计算器窗口里的任意文字， 「存入变量」填 window_text。然后把通知节点的内容改成：

通知内容

「读取文本」会先把读到的文字存进变量，通知节点再把 $window_text 替换成实际内容。这就是 MacRPA 传递数据的方式：上游节点写入变量，下游节点用 $名字 读出来。

### 基础与入门 · 保存并交给定时任务

⌘S 保存。想让它每天自动跑一次？打开「定时任务」面板，给这条流程加一个 cron 表达式（比如每天 9 点 0 9 * * *），安装后 launchd 会在应用没开的时候也照常触发。详见「定时任务与触发」。

界面导览

主窗口从上到下分四块：顶栏、画布、节点面板、运行结果。

### 基础与入门 · 顶栏

流程切换：左上角是当前流程名，点开可切换最近编辑的流程。

运行 / 演练 / 停止：跑流程的三件套。演练（dry run）不执行真实动作。

撤销 / 重做：⌘Z / ⇧⌘Z，最多 50 步，连续打字合并成一条记录。

「节点 / 文件」页签：节点面板与流程目录树二选一。

### 基础与入门 · 画布

React Flow 驱动的有向无环图（DAG）：

拖拽连线：从节点右侧圆点拖到另一节点左侧圆点；拖到空白处会弹出目标选择。

框选多选：按住 空格 拖框选中一片，可批量移动 / 批量删除；直接拖动是平移画布，光标变十字提示框选模式。

断点：点节点左上角圆点打断点，运行到它会暂停，出现「继续 / 步进」操作条。

运行进度：运行时当前节点高亮，跑过的路径有描边动画。

删除确认：Delete 删除选中节点时会弹确认框，Esc 取消、Enter 确认。

### 基础与入门 · 节点面板与文件树

左侧面板有两个页签：节点页签按分类列出全部 116 个可用节点，顶部搜索框支持 名称与拼音首字母（比如输 dj 能找到「点击」）；文件页签是流程目录树， 可以新建文件夹、右键重命名 / 删除。

### 基础与入门 · 属性面板（右侧）

选中节点后，右侧出现该节点的属性表单。字段都是声明式的：填文本、选下拉、勾开关；支持 $变量 的字段会自动补全已有变量名。

### 基础与入门 · 运行结果面板

底部是运行日志：每个节点一条，包含耗时、输出消息和错误。点某一条可以跳到对应节点。流程结束后还能看到变量快照，方便核对中间结果。

### 基础与入门 · 其他入口

定时任务

顶栏「定时任务」

给流程装 cron / 文件监听 / 登录触发（launchd）

热键服务

设置 → 热键服务

打开后全局热键才常驻生效

插件市场

顶栏「插件市场」

安装 / 管理 MCP 插件，测试连接

新建流程时的模板选择

从官方模板一键复制一条现成流程

AI 小助手

顶栏 ✨ 按钮

对话式搭流程、排查报错

菜单栏 MacRPA → 设置…

AI 配置、通知（Bark 推送 / 群机器人 / 邮件账号）、代理、语言、权限状态

### 核心概念 · 概述

节点与连线

流程是一张有向无环图：节点做事情，连线决定顺序。理解三条规则就能画出任何流程：

### 核心概念 · 规则一：执行顺着连线走

引擎从「开始」节点出发，沿着出边走到下一个节点。没有出边时，流程结束。 同一列的节点若没有连线，按从上到下的顺序兜底执行。

### 核心概念 · 规则二：连线可以带标签

连线可以有标签（在连线上双击或在属性里填）。带标签的边只在引擎产出对应标签时才走：

条件节点产出 true / false 两条标签——把「成立」和「不成立」分别连到不同分支。

循环节点的循环体连回循环节点：每圈结束回到循环节点，次数用完或遍历完才继续往下。

Agent 路由按模型的决定选边：工具调用走对应标签的边，完成走 done 边。

缺边会报错，不是静默跳过

引擎产出标签 true 但没有这条边时，流程会失败并列出当前所有可用标签， 帮你发现漏连的分支。

### 核心概念 · 规则三：循环体要「连回来」

「循环」节点本身不包含循环体——它只是每圈做一个决定：再跑一圈（回到循环体入口）或 结束（走下方出边）。画法：

循环的画法

循环体里可以放 跳出循环（提前结束，走循环节点下方的出边）和 下一轮（跳过本圈剩余部分）。

### 核心概念 · 常用的画布操作

从节点右侧圆点拖到目标节点左侧圆点

点选中连线后按 Delete（有确认框）

按住 空格 拖框，可批量移动 / 删除，Esc 取消

平移画布

直接拖动空白处

撤销 / 重做

50 步

点节点左上角圆点

变量与表达式

节点之间传递数据靠变量：上游节点把结果写进变量，下游节点用 $名字 读取。 变量名支持中文，比如 $订单号、$page_text 都合法。

### 核心概念 · 值的类型

怎么来的

文本 / 数字 / 布尔

设置变量、读取文本、HTTP 响应等

正则取全部匹配、JSON 解析、拆分

表格（DataTable）

抽取表格、数据库查询、AI 批量、office-excel 的 excel_read

对象（Map）

系统信息、窗口信息、Agent 草稿本等键值对

### 核心概念 · 两种读法：整串引用与内嵌引用

整串引用：字段整个值就是一个 $变量，保留原始类型—— 在 excel_write 的 rows 参数里整串写 "$表"，写进去的就是真数组， 不会变成「表格 12 行」这种给人看的文字。

内嵌引用：一句话中间夹 $变量，按文本拼进去—— 亲爱的 {' 用户 '}，您的订单 $订单号 已发货。

### 核心概念 · 取对象里的字段：点分路径

对象（Map）变量用点号取字段；列表也能按下标取：

路径取值

表格不是对象

$表格.列名 这种写法只对 Map 生效。表格要整串传给表格类节点， 或先用「表格变换」处理。

### 核心概念 · 设置变量与计算

设置变量直接赋值；计算节点可以写表达式做算术、字符串拼接和比较：

计算节点的表达式

### 核心概念 · 全局变量

在「模板库与全局变量」面板里定义的全局变量，所有流程共享： 常用的 API 域名、默认收件人、输出目录都适合放这里。运行时全局变量先注入， 流程内同名变量会覆盖它。

### 核心概念 · Agent 与循环里的特殊变量

：AI 批量处理表格时自动绑定当前行，循环里也可用。

：Agent 工作流的草稿本与决策对象（见 Agent 工作流篇）。

子流程与主流程共享变量——子流程里改了 $total，回到主流程也是新值。

运行、演练与调试

### 核心概念 · 三种跑法

什么时候用

真实执行：真的点击、真的发邮件

调好了，出结果

演练（dry run）

只检查参数、解析工具/接口，打印「将要做什么」，不执行真实动作

改完流程先过一遍；不花钱、不误触

从指定节点运行

调试模式支持 start_from / stop_after

只想重跑流程中段

养成先演练的习惯

涉及发送邮件、写文件、调用付费 API 的节点，演练都会跳过真实请求（AI 节点还会顺便检查 API Key 是否配置）。演练输出会明确写出「将调用 X 工具 / 接口」。

### 核心概念 · 断点与暂停

点目标节点左上角的圆点，打断点（再点一下取消）。

运行到断点时流程暂停，画布出现操作条：继续、单步（执行下一个节点再停）。

此时可以查看运行结果面板里的变量快照，确认中间状态对不对。

### 核心概念 · 停止

点 停止 会设置取消标记，引擎在每个节点边界检查：当前节点跑完就不再进入下一个。 长耗时节点（AI 生成、HTTP 超时）内的取消可能要等当前调用结束；点停止后最多再执行一个节点。

超时不会自动重试

为了避免「写操作执行两遍」，HTTP / MCP 等节点超时后直接失败，不会自动重试；需要重试时用条件 + 循环自己控制，或等失败后手动再跑。

### 核心概念 · 运行日志怎么读

每个节点一条日志：节点名、耗时、输出消息。

失败日志带具体原因和下一步建议（比如「未配置 AI API Key：打开设置 → AI 填写」）。

敏感信息（API Token、密钥）在日志里自动打码。

点日志条目可跳转到对应节点。

### 核心概念 · 节点级重试

每个节点的属性里有 retry 配置（最大次数 / 间隔 / 退避方式）。默认 1 次（不重试）。网络类节点建议 2–3 次 + 指数退避。

### 核心概念 · 高级断点

条件断点：表达式为真才停（循环里只关心第 50 轮时不用点 49 次「继续」）。表达式写错按命中处理——调试器宁可多停。

命中计数：第 N 次到达才停；日志断点：到达时写一行进运行日志、不暂停。

暂停时改变量：暂停条上直接改，放行后当前节点用的就是新值。

### 核心概念 · 并行执行节点

「并行执行」节点同时跑最多 8 条已保存的流程，全部结束后才继续。变量各分支从同一份快照拷贝，结束后按声明顺序合并（同名以后者为准，多支共写会在日志里提醒）；主流程点停止会带停所有分支；分支里要用自己的「打开浏览器」。

定时任务与触发

流程除了手动点「运行」，还能被五类事件触发。打开「定时任务」面板，选一条流程、选触发方式、安装即可。

### 核心概念 · 五种触发方式

由谁执行

应用内点运行

定时（cron）

5 段表达式：分 时 日 月 周

launchd 常驻（应用没开也跑）

文件变化

监听的文件 / 目录路径

全局热键

组合键，如 cmd+shift+r

应用内常驻监听（需开热键服务）

launchd（等于登录项）

token URL，query / JSON 体传流程入参

应用常驻本地端口（默认 127.0.0.1:8787）

已配置的邮箱 + 查询条件（未读 / subject: / from:）

应用常驻轮询（每 2 分钟）

### 核心概念 · 流程入参

在画布工具栏点「入参」给流程声明要什么：变量名、说明、默认值、必填与否。运行时它们作为 $变量 注入——手动运行弹窗填、定时任务用默认值、Webhook 和 macrpa:// 链接按名字传参。必填的参数空着不会开跑，报错直接点名缺哪个。

### 核心概念 · Webhook：把流程变成一个端点

「Webhook 触发」卡片给流程生成 http://127.0.0.1:8787/run/<token>?名字=值。token 就是授权——泄露等于别人能在这台机器跑这条流程；日志里只显示前 8 位。默认只监听本机，要让手机快捷指令等局域网设备调用需显式打开「允许局域网访问」。URL 加 &wait=1 会同步等跑完并返回状态与最终变量（每项截 500 字符）；POST JSON 体同样传参，覆盖 query 同名项。

### 核心概念 · 邮件触发

选流程 + 已配置的邮箱 + 查询条件（留空 = 未读，或 subject:报告 / from:boss@x.com）。守护每 2 分钟查一次，命中即跑，发件人 / 主题 / 正文 / 日期放在 $email_from / $email_subject / $email_body / $email_date。取信只读不改已读；处理过的信记在本机，不重复触发；首次建立的基线轮只记账——历史未读不会雪崩。

### 核心概念 · cron 怎么写

每天 9:00

工作日 8:30

每 2 小时整点

每月 1 号 12:00

每 10 分钟

面板会实时把表达式翻译成人话（「每天 09:00」），填错会标红并提示原因。

### 核心概念 · 安装到 launchd

在定时任务面板选流程、选触发、填参数。

点安装：MacRPA 生成一个 launchd 任务（plist），交给系统调度。

面板里可以随时暂停 / 恢复 / 卸载；每条任务的最近运行状态可见。

launchd 与热键的区别

cron / 文件监听 / 登录触发都交给 launchd，MacRPA 没开也会按时跑； 全局热键必须由运行中的应用监听——在「设置 → 热键服务」打开开关后才会生效， 且只在应用运行期间有效。

### 核心概念 · 典型用法

每天抓报表：cron 0 9 * * 1-5 + 浏览器采集 + 邮件发送。

下载目录整理：文件变化监听 ~/Downloads，新文件自动归类。

一键操作：热键触发「截图 → OCR → 复制文本」。

开机自检：登录时跑「系统信息 + 通知」流程。

### customNodes · 概述

自定义节点

内置节点没有你要的能力时，不必等版本更新：到 设置 → 自定义节点 写一段 JSON， 保存后节点面板里立刻多出这些节点。它们和内置节点一样能拖上画布、填表单、存变量、参与分支和循环。

它不是「随便加一种节点类型」。节点类型在引擎里是编译期枚举， 一个不认识的类型会让整条流程反序列化失败——文件打不开、画布空白，而不是「这个节点跑不了」。 所以所有自定义节点共用同一个类型，差异全写在你那份清单里。

### customNodes · 先想清楚：自定义节点还是 MCP 插件

两者都能扩能力，分界线是「能力从哪来」：

已经有现成工具（Notion、GitHub、Excel、数据库、某个服务商的 MCP 服务器）→ 去 插件市场 装 MCP 插件，再用「插件调用」节点。别自己包一层 shell 去调它。

本机的一条命令 / 一个内部接口（公司 ERP 的命令行、内网的库存查询 API）→ 自定义节点。 这是它最典型的用法。

想要的是一条完整流程（二十个节点串起来的那种）→ 用「子流程」节点， 或者直接让 AI 小助手搭一条。

### customNodes · 五分钟做一个

打开 设置 → 自定义节点，编辑器里是一份 JSON 数组。点「插入示例」可以拿到一条能跑的骨架， 改掉名字和命令就能用。下面这条把公司的 ERP 命令行包成节点：

点「保存」，面板里就多出「Tools → 查 ERP 库存」。拖到画布上，属性面板自动生成两个字段： 商品编码（必填）和存到变量（默认 stock）。跑完 $stock 里就是命令的 stdout。

想先确认命令能不能跑通，点该条目右侧的试跑：它会用字段默认值搭一条单节点流程跑一遍， 把最后一句日志给你看。这比拖到画布上试快得多。

### customNodes · 清单里能写什么

id：节点 id，小写字母开头，只含小写字母、数字、下划线。写进流程文件的就是它，改 id 等于换节点。

label：面板和卡片上显示的名字。

category：落在面板哪个分组，默认 ext（扩展）。可选 ui / data / control / system / tool / human / ai / browser / ext。

description：一句话说明。不写就用 exec 自动生成（「跑命令 xxx」之类），卡片摘要也不会空着。

destructive：标成写操作，运行时多一道确认。只能往上加：shell 恒为写操作，http 的非 GET 也恒为写操作，标 false 也改不掉。

fields[]：属性面板的字段列表，见下一节。

exec：真正干活的部分，三选一 shell / http / mcp。

### customNodes · 字段（fields）

每个字段是 key、label、kind、default、hint、 options、required、picker 八个键。 kind 决定面板渲染成什么：text 单行、textarea 多行、number 数字、 bool 开关、select 下拉（配 options）、lines 一行一条的列表。 默认 text。

不写 default 时按 kind 给空值：开关是关、数字是 0、列表是空、其余是空串。 不会给 null——开关拿到 null 会渲染成三态，数字拿到 null 会显示 NaN。

picker 给路径字段加一个「浏览…」按钮，值取 save（保存对话框）、 open（打开文件）、dir（选目录）。required: true 的字段没填时， 保存流程可以，运行会直接报错并把所有缺的字段一起列出来——一次填完，不用改一个跑一次。

### customNodes · exec 三选一

shell：本机命令、脚本、CLI 工具。stdout 存进 into 指定的变量，失败时把 stderr 带进报错。

http：内部接口、Webhook、任何 HTTP 服务。method 默认 GET；headers 写 "Key: Value" 形式。

mcp：调已装 MCP 插件的某个工具。server 写插件名，tool 写工具名，args 是 JSON 对象。

into 写结果存到哪个变量。可以直接写变量名（stock），也可以写 $out——意思是「用字段 out 里填的名字」，这样用户在面板里就能改存到哪。 不写 into 就只执行、不留结果。

shell 的超时是真的会杀掉进程：到点就 kill，不会留一个后台进程占着端口。 默认超时够用就别改；跑长任务（导出、打包）记得按实际耗时调大。

### customNodes · 字段值里的变量

字段值支持两种引用：$变量 取流程变量（$result、$row.列名）， $字段名 取同一个节点里其它字段的值。取值顺序是先流程变量、再节点字段—— 反过来会让用户填的密码或模板文本里带的 $ 被再展开一次，值被悄悄改掉。

整串引用保留原始类型："$rows" 会变成真数组，而不是字符串「[表格 3 行]」， 所以能直接喂给下游的表格节点。句中引用（"前缀 $sku 后缀"）才按文本替换。 替换按最长标识符匹配，字段 sku 不会把 $sku_code 啃成 A1_code。

三条硬规矩

① 清单里不要放密码和 token——它会跟着流程导出分享出去，用流程变量或环境变量传。② 字段 key 不能叫 type / id / label / node / position / retry / on_error / disabled，字段是平铺在节点上的，撞名会被节点自己的字段吃掉，表现是「面板里填了值，跑起来却是空的」。③ 保存时整份校验，一条不合法就整份拒绝，原来那份不会被覆盖，报错会说清第几条、哪个字段。

### customNodes · 导出给别人时

流程文件里只存节点 id 和你填的字段值——一个 type 为 custom 的对象， 带 node 和每个字段的键值，不存清单本身。 所以对方也要在设置里放一份同样的清单才能跑； 没放的话，跑到那个节点会报「自定义节点「erp_stock」不在清单里（当前有：…）」并列出他有哪些， 而不是整条流程打不开。

### customNodes · 排错

保存后面板里没有新节点：检查是否保存成功（报错会停在编辑器顶部）， 再看节点面板的分组——分类写错会落到「扩展」，而不是你以为的那一组。

报「不在清单里」：流程里的 id 和清单里的 id 对不上。注意 id 区分大小写， 而且清单里写 erp_stock 时流程里也必须是 erp_stock。

报「缺必填字段」：报错里会点名是哪个字段的 label，回面板填上即可。 一次会把所有缺的都列出来。

报「执行失败（退出码 N）」：后面跟着 stderr 的尾部。先照那段文本排查， 多半是命令路径不对（GUI 应用的 PATH 比终端短，用绝对路径最稳）。

### flowJson · 概述

流程文件格式（JSON）

一条流程就是一个 JSON 文件：节点 + 带标签的边。它没有隐藏状态， 可以直接读、手改、进版本库，也可以由 AI 生成。这一页给出完整字段与 校验规则——照着写出来的文件，导入后一定能渲染。

### flowJson · 顶层结构

流程 id；缺省时导入会补一个。

流程名。

当前固定写 1。

一句话说明。

初始变量：{name, value, description}。

节点列表，至少一个。

{from, to, label?}，from/to 必须是已存在的节点 id。

入口节点 id，必须存在于 nodes 里。

触发方式，缺省按手动执行。

### flowJson · 节点对象

节点是「公共字段 + 该节点自己的字段」摊平在同一个对象上， 没有 data 这一层。节点自己的字段名见 节点参数总表 。

流程内唯一。建议 start / step1 这种可读名字。

画布上显示的名字。

节点类型，snake_case。预设节点用基础类型 + 判别字段（见参数总表）。

其他字段

各类型自定义

如 browser_click 的 selector、http 的 url/method。

abort（默认）/ continue / {"goto":"节点id"}。

画布坐标，可省略；省略时自动排布。

变量的写法

字符串字段里写 $name 就会在运行时替换成变量值；整串就是 $var 时保留类型（表格、列表、数字），嵌在文本里则转成字符串。 变量名支持中文。variables 里的值用普通 JSON 写，数字不要加引号。

### flowJson · 边与标签

无条件边：只有 from / to，按顺序执行。

条件边：label 写 true / false，条件节点据此二选一。

循环体边：从循环节点指向循环体入口，label 写 body；循环体末尾再连回循环节点。

循环出口 / 拆分完成：label 写 done。

错误边：label 写 error，配合 on_error = continue 使用。

### flowJson · 触发器

手动运行（默认）。

5 段 cron：分 时 日 月 周。

目录 / 文件变化时触发。

全局热键。

登录时触发。

### flowJson · 校验规则

保存 / 导入时会跑同一套校验；任何一条不满足，流程都会拒绝渲染：

nodes 不能为空，entry 必须指向一个存在的节点；

节点 id 不能重复；

每条边的 from / to 都必须存在；

on_error 的 goto 目标、循环节点的 body_entry 都必须存在；

节点字段的类型要匹配（数字别写成字符串、布尔别写成 0/1）；

type 必须是已知类型，预设节点记得同时写判别字段（如 free_api 要带 api）。

### flowJson · 完整示例

一条「打开网页 → 等列表 → 抽标题 → 写表格」的流程，可直接另存为 .json 导入：

### flowJson · 界面节点怎么定位

浏览器节点用字符串选择器；界面操作节点（click / type_text / read_text…）用 target 对象：

不要手写空 selector

candidates 为空时，运行会在「解析目标」阶段直接失败。界面节点的 target 请在应用里用拾取器采，或者在流程 JSON 里复用已有流程的目标片段。

浏览器选择器语法

文本：text=登录（按可见文本匹配）

角色：role=button[name="提交"]

穿透 shadow DOM：a >>> b

### 疑难与帮助 · 概述

常见问题

### 疑难与帮助 · 应用怎么更新？要重新下载安装包吗？

不用。应用启动后会自动检查更新，发现新版本时左下角会出现提示，也可以到「设置 → 通用 → 软件更新」手动检查。下载完成后点「重启更新」即可——更新在原地替换应用，流程与设置都保留，也不会再次触发 Gatekeeper 验证。

### 疑难与帮助 · 拾取不到元素、点击全都没反应？

九成是辅助功能权限没给：系统设置 → 隐私与安全性 → 辅助功能 → 勾选 MacRPA；截图类功能另需「屏幕录制」权限。给完权限把 MacRPA 完全退出（⌘Q）再打开。

### 疑难与帮助 · AI 节点报「未配置 API Key」？

打开「设置 → AI」填 Base URL 与 API Key，点连通性测试；

或设环境变量 MACRPA_AI_KEY（OPENAI_API_KEY 也认）；

国产模型记得改 Base URL，例如 DeepSeek：https://api.deepseek.com/v1。

### 疑难与帮助 · 发邮件报 535？

用了登录密码。QQ/163 邮箱要在邮箱设置里开启 SMTP 服务并生成「授权码」，把授权码填进「设置 → 邮件」。

### 疑难与帮助 · MCP 插件安装报 ENOENT / 测试连接失败？

运行时缺失——node 类插件要装 Node.js（npx），uv 类要装 uv（uvx）；

参数没填对：必填参数（目录、数据库路径、Key）缺失时拉不起进程；

先单独「测试连接」，通过后再进流程；

MCP 调用超时不重试——网络类插件看一眼代理设置。

### 疑难与帮助 · 定时任务没跑？

定时任务面板里确认任务状态是「已安装」而不是「已暂停」；

cron 写错会标红，鼠标放上去看原因；

热键触发不是定时任务：热键要开「设置 → 热键服务」且应用在运行；

launchd 任务在合盖睡眠时不会跑，重要任务前加「桌面唤醒」。

### 疑难与帮助 · 流程跑到一半失败了，怎么快速定位？

运行结果面板点失败那条日志，画布自动跳到出错节点；日志里带具体原因和下一步建议，敏感信息已自动打码。

### 疑难与帮助 · 找图点击老是找不到？

模板图与屏幕显示尺寸必须一致（Retina 截图别缩放）；

相似度下限 0.8 起步，误点就调高，找不到就调低一点；

用「只在区域里找」缩小范围；

目标会滚动的话，先滚动再截图，模板从最新截图裁。

键盘快捷键

撤销（最近 50 步）

空格 + 拖框

框选节点，可批量移动 / 删除

删除选中节点或连线（删线有确认框）

取消框选 / 关闭弹层

唤起搜索（本站也是）

双击连线

编辑连线标签

拖节点右侧圆点

拉线连接到目标节点

点节点左上角圆点

打断点 / 取消断点

画布导航

拖动空白处平移画布；触控板双指滚动同样有效。

已知限制

把取舍摆在台面上——这些是目前明确不做或做不到位的事，选型时请知晓：

原因与替代方案

仅支持 macOS

底座是 AX / CGEvent / launchd 这些 macOS 原生设施。Windows 上的等价物是 UIA，架构不同，暂不计划。

macOS 26 上截图可能只截到壁纸

macOS 26（Tahoe）的系统截图接口有变更，截图可能只包含桌面壁纸与菜单栏，看不到应用窗口——文件照样生成、尺寸也正常，只是内容是空的。先确认「屏幕录制」权限已勾选并重启 App；仍不行就改用「浏览器截图」节点，或在 macOS 15 及以下系统上运行。

Firefox / Safari 没有浏览器自动化节点

CDP 路线只覆盖 Chromium 系（Chrome / Edge / Chromium / Brave）。Safari 走 AppleScript + 界面操作兜底。

Excel 追加写入有限制

追加模式对 .xlsx 支持有限，复杂追加建议先读出再合并写入，或用 CSV 追加。

WebSocket 是「收一批」不是常驻订阅

按条数 / 时间预算收完即返回，适合快照式场景；常驻长连接场景请用 Shell + 自己的脚本。

超时不自动重试

刻意为之：避免「写操作执行两遍」。需要重试时用条件 + 循环自己控制。

免费第三方聚合 API 生命周期不可控

「免费 API」节点里的接口可能随上游变动失效；核心业务请自备官方 API。

节点级重试的退避策略选项有限

支持固定间隔与指数退避；更复杂的策略用条件 + 循环表达。

关于路线图

功能按投入产出比排序：优先做高频、低成本、用户立刻可感知的；产品化与架构级功能（如更多协作模式、云端调度）在后续版本逐步补齐。

### AI、插件与扩展节点 · 概述

AI 对话

需配置 API Key

调 OpenAI 兼容接口（OpenAI / DeepSeek / Kimi / 通义 / Ollama 都行）完成一次对话，结果存变量。

系统提示词

给模型定角色和规矩

任务描述，支持 $变量

附带内容

要处理的原文，如 $page_text

要求返回 JSON

开启后可用 JSON 解析节点按字段取值

留空用「设置 → AI」里的默认

API Key 只存在本机设置或环境变量，永远不写进流程文件——流程是要分享的，Key 不能跟着走。

AI 看图

需支持图片的模型

把图片交给多模态模型，问「图里有什么 / 在哪」，可要求找到后直接点击坐标——界面看不懂时的视觉兜底。

要找什么

如「红色关闭按钮」

图片路径

本地图片，可先截图

找到后直接点击

开启 = 解析坐标直接点击

结果存入变量

模型的回答或坐标

需支持图片输入

AI 生图

文生图，产出保存为本地图片文件。

画面描述

越具体越好

模型 / 尺寸

按服务商填

保存路径

如 ~/Desktop/cover.png

百度翻译

需配置百度翻译凭证

通用文本翻译：走百度 NMT 接口，快、便宜，适合日常文本。凭证在「设置 → AI → 百度翻译」里配，节点里不存。

要翻译的文本

支持 $变量；建议单次 2000 字以内（上限 6000 字）

不确定就留「自动检测」

目标语言

不能选自动检测

纯译文；原文多行时译文也按行返回

凭证在百度翻译开放平台 申请（实名认证后每月有免费标准额度）。要更好的上下文理解和自定义指令，用「百度翻译·大模型」节点（需在同一平台开通大模型服务）。

百度翻译·大模型

需开通大模型翻译服务

走百度大模型文本翻译接口：上下文更准、可加翻译指令，适合长句和专业内容，上限 6000 字。要先在百度翻译开放平台 开通大模型服务并建 API Key。

支持 $变量

源语言 / 目标语言

源语言可自动检测，目标语言必填

翻译指令（可选）

如「采用学术风格」「保持口语化」，最多 500 字

默认 translated

超时（秒）

默认 30

长句、专业文档、需要控制语气或术语一致性的翻译。

AI 文生视频

提交文生视频任务并轮询直到完成，保存 mp4。生成要几分钟，节点会一直等到出片或超时。

镜头、主体、风格

时长（秒）/ 尺寸

按服务商支持填

最长等待（秒）

超时失败，费用已产生需自行斟酌

mp4 输出位置

AI 批量处理表格

表格神器

对表格的每一行渲染提示词、调一次 AI，结果写回新列或新表。内置试跑、单行失败容错、中断检查。

来源表格变量

上游表格

每行的提示词

用 $row.列名 引用当前行

系统提示（可选）

统一角色设定

结果写入列

新列名；留空则整表存变量

最多处理前 N 行

试水先跑 5 行

单行失败时继续

失败的行留空/标记，不整批中断

处理后表格存入变量

接 office-excel 的 excel_write

100 条商品名 → 逐条生成卖点

文字识别（OCR）

macOS 原生 Vision 框架离线识别图片文字，不联网、不花钱；可选输出逐行表格。

可先「截图」再识别

识别语言

快速模式

快 2–3 倍，小字更容易错

逐行表格存入变量

每行文字一条记录

向量知识库

文本入库做语义检索：write 模式把文本写进本地知识库，query 模式按语义找最相关的几条——给 AI 节点喂「参考资料」。

写入 / 检索

知识库名

如 product-faq

文本内容 / 查询词

write 存什么、query 找什么

返回条数

检索几条

结果变量

检索结果列表

AI 节点

AI 节点把大模型接进流程。MacRPA 不锁厂商：任何 OpenAI 兼容端点都能用 （OpenAI、DeepSeek、Kimi、通义、OpenRouter，本地 Ollama 也行），改个 base_url 即可切换。 API Key 在「设置 → AI」里配，支持环境变量兜底。

省钱三招

先「演练」再运行——演练会检查配置但不真正调用；

AI 批量先「最多前 N 行 = 5」试水，效果对了再放开；

能离线的用「文字识别」，别为 OCR 花 token。

### AI、插件与扩展节点 · 节点一览

Agent 智能体（一体化）

推荐入门

单节点跑完整个 Agent 循环：模型思考 → 调用工具 → 观察 → 再思考，直到给出最终答案。工具白名单里勾选 MCP 工具，步数上限防失控。

任务目标

要完成什么，描述越清楚越好

已知信息（可选）

背景资料、约束条件

可用工具（每行一个）

MCP 插件工具，或内置工具 builtin.xxx；空白名单 = 禁止一切外部工具

最多几步

默认 30；同一动作连续重复 3 次自动中止（防死循环）

允许破坏性操作

默认关；破坏性工具会请求人工确认

结果存入变量 / 轨迹存入变量

最终答案与逐步轨迹表

先在演练模式跑：演练会解析工具、打印计划，但不真实调用——确认无误再实跑。

Agent 启动

可视化 Agent 流程的入口：设定任务目标、已知信息、工具白名单与步数上限，初始化草稿本 $agent。

任务目标 / 已知信息

同一体化节点

可用工具 / 最多几步 / 允许破坏性操作

草稿本存入变量

默认 $agent

轨迹表存入变量

逐步轨迹，可回放审计

Agent 决策

把草稿本交给模型，决定下一步：调用某个工具，还是宣布完成。产出 $agent_decision。

草稿本变量

温度（可空）

越低越稳

Agent 路由

按决策分流：模型选择「finish」走 done 边，选择了工具则走对应标签的边。

完成时走哪条边

默认 done

Agent 观察

把工具执行结果写回草稿本，让模型在下一轮决策时「看得见」发生了什么。

工具结果变量

工具节点输出的变量

这次调用成功

失败也如实记录，模型才能换思路

耗时毫秒（可空）

Agent 交付

宣布任务完成：从草稿本提取最终答案（可选按 JSON 解析），写入结果变量。

草稿本变量（可选）

按 JSON 解析

答案按 JSON 解析后按字段取值

子 Agent

调用另一条流程当「子 Agent」：传输入参数，等它跑完，把指定变量带回来。复用画布上的复杂逻辑。

调用哪条流程

子流程名

输入（每行 name=value）

传给子流程的变量

从哪个变量取结果

子流程的哪个变量带回来

Agent 记忆

本地记忆文件：读取 / 写入 / 追加 / 删除。跨流程、跨运行的长期记忆。

读取 / 写入（覆盖）/ 追加到列表 / 删除

记忆文件

如 user-prefs

写入 / 追加的内容

读取结果存入变量

读取模式用

Agent 工作流

Agent 节点让模型自己决定下一步做什么：给它目标、给它工具，它来思考、调用、观察、再思考。 MacRPA 提供两种写法：一体化单节点（简单任务一步到位）和 可视化五节点（想看/想改每一步时用）。

### AI、插件与扩展节点 · 内置工具：Agent 的「手」

光有 MCP 工具，Agent 只能查数据和调接口，碰不到屏幕。内置工具补上这一块—— 它们是编译进主程序的，不需要装任何插件，填进「可用工具」即可：

只读（可用 builtin.* 一次全开）

写操作（必须逐个点名）

只读四件：http_get 抓网址正文、file_read 读本地文件、ax_query 列出一个应用里能点的元素（角色 / 标题 / 标识）、screenshot 截屏存 PNG。

写操作四件：click 点元素、type_text 写文本、key 发组合键（如 Meta+S）、open_app 启动应用并等它就绪。

为什么不给坐标，也不给编号

模型没有可靠的屏幕坐标概念，让它输出 (x, y) 的结果是「点了别处还不报错」，比失败更糟——所以 click 只认「应用 + 角色/标题/标识」，坐标由引擎从辅助功能树里读。同理不提供「上一轮第 3 个元素」这种引用：界面会在两次调用之间变化（弹窗关掉、列表加载完），旧编号可能指向另一个元素且不报错。每次动作都重新查树，把 ax_query 看到的 role/title 原样抄过来即可。

写工具是两道门

builtin.* 只展开只读工具。click / type_text / key / open_app 必须逐个写进白名单，并且勾上「允许破坏性操作」，两道门缺一不可——「一键全开」不该顺手打开「能点别人界面」这个最危险的权限。

### AI、插件与扩展节点 · 写法二：可视化五节点

把 Agent 的每一步摊在画布上：工具就是一个个普通节点，路由决定循环，观察把结果喂回去——你可以插自己的判断、自己的兜底。

可视化 Agent 的骨架

轨迹表：每一步的思考、动作、参数、观察都记录在案，可回放、可中断、可审计；

防死循环：同一 action+args 连续重复 3 次自动中止，默认最多 30 步；

安全默认：工具白名单空白 = 禁止一切外部工具；破坏性工具默认要人工确认。

系统通知

发一条 macOS 系统通知。

标题 / 正文

支持 $变量

Bark 推送

把通知推到 iPhone（Bark App）。流程在 Mac 上跑，人不在电脑前也能收到结果。设备 Key、默认分组 / 铃声 / 级别在「设置 → 通知」里配一次，节点里留空就用它。

设备 Key

留空 = 用设置里的默认设备

推送内容

通知级别

active 正常 / timeSensitive 时效 / passive 静默

分组 / 声音

留空 = 用设置里的默认值

Webhook 推送

推到团队群：企业微信、飞书、Slack 的自定义机器人。适合「流程跑完/报错要通知一屋子人」的场景。Webhook 地址在「设置 → 通知」里配一次——地址里带着 key，写进流程文件会跟着导出分享泄露，所以节点里只存通道名。

发到哪个群

设置里配的通道；只配了一个可留空

纯文本消息没有独立标题，标题会并成第一行

人工接管

流程会暂停

流程停下来弹窗等人确认：可以让人填值、确认继续或选择取消。审批、抽检、敏感操作前的把关。

问人的话，说清背景

填值字段（可选）

让人填一个值存进变量

答案存入变量

人的选择 / 输入

批量发邮件前让人看一眼内容；Agent 允许破坏性操作时的确认环节。

发送邮件

用 SMTP 发邮件，支持附件。发件账号在「设置 → 邮件」里配（QQ/163 邮箱要用授权码，不是登录密码）。

发件账号

设置里配好的账号

收件人 / 抄送

多个用逗号分隔

主题 / 正文

附件路径

每行一个

QQ 邮箱：设置 → 账户 → 开启 SMTP → 生成授权码；报错 535 基本都是用了登录密码而不是授权码。

收取邮件

按邮件夹和搜索条件拉取邮件列表，可把最新一封正文单独存变量——做「邮件驱动的自动化」。

INBOX 等

搜索条件

如 UNSEEN（未读）/ FROM x

邮件列表存入变量

对象列表 $mail_list

最新一封正文存入变量

单独取最新正文

收到邮件 → 取附件里的报表

通知与人机协作

自动化不是「全交给机器」：通知让人随时知道流程进展， 人工接管在关键节点把控制权交还给人——这是无人值守流程的安全阀。

### AI、插件与扩展节点 · 节点一览

在当前流程里调用另一条流程，共享变量——子流程里改了 $total，回来也是新值。公共逻辑抽成一条流程到处复用。

调用哪条流程

流程列表里选

子流程与主流程顺序执行；子流程失败会带停主流程，记得在子流程里自兜底。

插件调用（MCP）

需先在插件市场安装

直接调用已安装 MCP 插件的某个工具：选插件、选工具、按 JSON Schema 填参数（表单会自动生成）、结果存变量。

已安装的 MCP 插件

该插件的工具

参数（JSON 对象）

按表单提示填

结果存入变量

工具输出

会话按「插件 + 配置」复用，不会每次调用都冷启动；超时 10 分钟回收。参数表单由工具的 JSON Schema 自动生成，不容易填错。

自定义节点

在「设置 → 自定义节点」里定义

你自己造的节点。在设置里写一段 JSON，声明它的名字、分类、有哪些输入字段、以及跑起来做什么 （跑命令 / 打接口 / 调已装的 MCP 插件），保存后它就以自己的名字出现在面板的「扩展」分类里， 拖到画布上的用法和内置节点完全一样。

节点 id

清单里的 id；改 id 会让旧流程找不到它

（其余字段）

由清单里的 fields 决定，面板自动生成

字段值里可以写 $变量（流程变量）和 $字段名（这个节点上填的值）；exec.into 决定结果存到哪个变量。清单里不要放密码和 token——它会跟着流程导出、分享一起泄露。

什么都不做的节点，用来在画布上留位置、当汇合点或写注释。

流程组织与扩展

流程变大之后的三件事：拆（子流程复用逻辑）、扩（MCP 插件引入外部能力）、 留白（占位让画布保持可读）。

### AI、插件与扩展节点 · 缺节点怎么办

内置节点没有你要的能力时，不必等版本更新：到 设置 → 自定义节点 写一段 JSON， 面板里就多出这些节点。它和「插件市场」的分工、清单怎么写、三条硬规矩， 在 自定义节点 一页有完整说明。

### AI、插件与扩展节点 · 控制类节点也在这

条件、循环、跳出循环、下一轮、延时、等待条件这些「控制流」节点在「节点与连线」一页有详细说明，此处不重复。

### 数据与网络节点 · 概述

设置变量

把一个值写进变量，是流程里最常用的「记账」节点。

如 total、订单号（支持中文）

整串引用 $变量 保留类型；内嵌在文本里则转成字符串

对表达式求值并把结果存入变量：算术、字符串拼接、比较、三元判断、len() 等函数。

如 $total * 1.06

存入变量

结果保存的变量名

正则提取

对源文本跑正则：捕获组决定存什么，多个匹配可存列表。

通常是 $page_text 这类上游结果

捕获组 () 决定存什么

结果变量名

内置插件

读写 xlsx / docx / pdf 不再有专门的节点，改由「调用 MCP 工具」节点调三个内置插件：office-excel、office-word、office-pdf。它们编译进主程序，在插件市场点一次「安装」即可，不需要 Node / Python，也不用额外下载。

见下方工具表

参数 JSON

JSON 对象；整串 $变量 会替换成真实值，表格变量变成数组

如 $sheet

excel_read 存下来的是 {rows, records, row_count}：rows 是含表头的二维数组，写回文件能原样往返；records 是 {列名: 值} 对象数组，遍历时必须用它（$row.姓名 只有对象才有效），所以循环的遍历变量要填 $sheet.records。

表格变换

一个节点搞定六种表格加工：过滤、排序、去重、选择列、分组汇总、连接两张表。原表格不变，结果存入新变量。

表格变量

输入表格

变换方式

过滤条件

filter 用：如 价格 > 100

sort 排序键（列:方向）/ select 保留列

分组列 / 聚合列

group 用：按什么分组、对哪列做什么（计数/求和/平均/最值）

右表变量 / 键列 / 带的列

join 用：跟哪张表、用什么键连、带哪些列过来

订单表：过滤 → 分组汇总 → 写 Excel

JSON 解析 / 取值

把字符串解析成 JSON 并按点分路径取值；自动剥代码围栏、容忍常见格式瑕疵；对象数组可直接转表格。

JSON 变量

待解析的 $变量

取值路径

留空 = 整个 JSON；data.0.name 这样取

对象数组转成表格

结果为对象数组时转成 DataTable

AI 节点勾了「要求返回 JSON」时，用它接住输出最稳：路径写错会明确报错并给出可用的路径。

对 SQLite / MySQL / PostgreSQL / MongoDB 执行查询或写入，查询结果转成表格变量。

SQLite 填文件路径；其余填主机/库/用户/密码

查询（SELECT）或执行（INSERT/UPDATE/DELETE）

SQL / 语句

支持 $变量 注入参数

结果存入变量

查询结果（表格）

图片转 base64

把本地图片转成 base64 文本（可选 data URI 前缀），给 AI 看图节点或 HTTP 上传用。

图片来源

文件路径或 $变量

加 data URI 前缀

输出 data:image/png;base64,... 完整格式

如 $img64

数据处理

数据节点负责流程里的「算账」：存值、算数、正则提取、表格加工、JSON 取数、查数据库。 表格（DataTable）是这一族的主角——「excel_read → 表格变换 → AI 批量 → excel_write」 是最常见的骨架（读写文件由 office-excel 插件负责）。

表格是「一等公民」

表格变量要整串传（$表，而不是 $表.列名）。想取单行单列，用表格变换过滤/选择，或 AI 批量里的 $row.列名。

### 数据与网络节点 · 节点一览

打开 App

按名字启动一个应用，可等待启动完成并把 pid 存进变量。

如 Safari、WeChat

等待启动（毫秒）

给 App 一点加载时间

pid 存入变量

进程号存变量

执行一条 shell 命令，stdout / 退出码都能存变量——接住 ffmpeg、python、git 等一切命令行工具。

整条命令，支持 $变量

超时（秒）

超时杀进程

结果存入变量

stdout 存哪

要用绝对路径或确认 PATH 里有该工具——launchd 定时任务的 PATH 很短，请写全路径。

执行一段 AppleScript，把「系统级 plumbing」交给 macOS 原生脚本：Finder 操作、Mail、日历、任何支持脚本字典的 App。

osascript 能跑的都行，支持 $变量

脚本 return 的值

文件操作

复制、移动、重命名、移到废纸篓、建目录。路径支持 ~ 与 $变量。

复制 / 移动 / 重命名 / 移到废纸篓 / 建目录

输入路径

源文件或目录

输出路径

目标位置（废纸篓不需要）

「删除」走的是废纸篓，可恢复——做清理类流程时不用提心吊胆。

需要屏幕录制权限

截取全屏或指定窗口，存成 PNG 文件；常配合「找图点击」和「文字识别」。

保存路径

如 ~/Desktop/shot.png

macOS 26（Tahoe）已知问题：系统截图接口有变更，截图可能只截到桌面壁纸和菜单栏，看不到应用窗口——文件照样生成、尺寸也正常，只是内容是空的。遇到时先确认「屏幕录制」权限已勾选并重启 App；仍不行就改用「浏览器截图」节点，或在 macOS 15 及以下系统上运行。

读取、写入或清空系统剪贴板。

读取 / 写入 / 清空

写入内容

写入模式用，支持 $变量

存入变量

读取模式用

系统控制

音量、亮度、静音、锁屏、深浅色外观等系统级开关。

读取音量 / 设置音量 / 静音 / 亮度 ± / 锁屏 / 深色 / 浅色

设置音量 0–100

窗口管理

按应用名 + 窗口标题定位窗口，激活、移动、调整大小、最大化、全屏、最小化、关闭，或读取窗口信息。

激活 / 移动到 / 调整大小 / 最大化 / 全屏 / 最小化 / 关闭 / 读取信息

哪个应用的窗口

窗口标题包含

区分同名多窗口

运行前把窗口摆到固定位置，让后续「找图点击」更稳。

系统信息

读取前台应用、电池、磁盘、内存、Wi-Fi、屏幕尺寸，存成对象变量（$info.battery.percent 这样取）。

全部 / 前台应用 / 电池 / 磁盘 / 内存 / Wi-Fi / 屏幕

对象变量名

Spotlight 搜索

mdfind 走系统索引搜文件：按名称、正文内容、Finder 标签或原生表达式，结果输出成文件路径列表。

搜索内容

支持 $变量

搜索方式

文件名 / 正文 / 标签 / 表达式（进阶）

限定目录（可选）

只在某目录下搜

条数上限 / 结果存入

默认 50 条，路径列表进 $files

「找到上周下载的那个报表再处理」——比遍历目录快，也不用授权。

桌面唤醒

在指定秒数内阻止 Mac 睡眠（可选只保持屏幕亮）——跑长任务前开一下，防止半路熄火。

保持唤醒（秒）

如 3600 = 一小时

只保持屏幕亮

关闭时同时阻止系统睡眠

Mac 原生操作

清倒废纸篓、移入废纸篓、ZIP 压缩解压、tar.gz 打包解包、在 Finder 中显示。

输入路径 / 输出路径

作用的文件与产物位置

电源控制

谨慎使用

息屏、睡眠、关机、重启、注销，可设延迟。

息屏 / 睡眠 / 关机 / 重启 / 注销

延迟（秒）

留出保存时间

「定时下班关机」= cron 触发 + 电源控制（延迟 60 秒），取消窗口里还能反悔。

目录对比

对一个目录记录快照，之后与快照比较，得到新增 / 修改 / 删除的文件清单——监控文件夹变化的利器。

记录快照 / 与快照比较

要盯的文件夹

快照变量

存快照的变量名

差异清单

文件与系统

系统节点让流程能「动手」：开 App、跑命令、操作文件和窗口、读系统状态、控制电源。 Shell 与 AppleScript 是两个「逃生舱」——MacRPA 没有内置的能力，都可以借它们实现。

### 数据与网络节点 · 节点一览

PDF 不再是节点

合并、拆分、提取文本、生成 PDF 都改由「调用 MCP 工具」节点调内置插件 office-pdf（工具：pdf_merge / pdf_split / pdf_extract / pdf_info / pdf_create）。 Word 与 Excel 同理，分别对应 office-word 与 office-excel。三者都编译进主程序， 在插件市场点一次「安装」即可，不需要装 Node 或 Python。

HTTP 请求

两种模式

发 HTTP 请求拿响应；SSE 模式订阅流式事件（LLM 流式输出、消息推送）。支持自定义请求头、请求体、超时，响应可存变量或存文件。

普通请求 / SSE 流式订阅

支持 $变量

每行一个 Name: Value（Token 记得放这）

POST 等用的内容，常配 Content-Type: application/json

超时（秒）

超时不自动重试

最多收事件数（SSE）

收够即停

存文件（可选）

下载二进制时用

M3U8 下载

纯本地实现

把 HLS 流（m3u8）下成本地文件：自动在主播放列表里选清晰度、并发拉分片、失败重试、AES-128 解密，按顺序拼成 .ts；开了「转封装」会用本机 ffmpeg 无损转成 mp4。不走任何第三方解析服务。

m3u8 地址

master 或媒体播放列表都行

给目录就按时间命名；给文件就用这个名字

最高 / 不超过 720p / 最低

默认 4，最多 16

防盗链站点要带 Referer / Cookie

转封装成 mp4

需要本机装 ffmpeg

单片超时（秒）

单片失败重试 3 次

DRM 保护的流（SAMPLE-AES / FairPlay / Widevine）会直接报错，不做绕过；直播流没有结束标记，只录执行那一刻的窗口。

连一个 WebSocket 服务，可选连接后发一条消息，收够条数或到时间预算即返回，消息列表存变量。

ws:// 或 wss://

连接后发送

订阅类服务的 subscribe 消息

最多收几条

总预算（秒）

硬性时间上限

消息存入变量

消息列表

SSH 远程执行

SSH 到远程主机执行命令，拿回 stdout——批量运维、触发服务器脚本。

user@host 或 IP

密码（可选）

留空走本机 SSH 密钥

要执行的命令

远程跑什么

超时即失败

结果存入变量

局域网共享

把文件或文件夹临时共享给局域网内其他设备，返回可直接打开的 http 地址——跨设备传文件不用网盘。

开始共享 / 停止共享

要共享的文件 / 文件夹

想共享的东西

访问地址存入变量

如 $share_url

同一 Wi-Fi 下的手机浏览器打开 $share_url 就能下载；共享是临时的，流程结束记得 stop。

免费 API

10 个内置接口

一个节点内置 10 个常用接口的预设：字符串加密、验证码、二维码、随机密码、Mock 数据、随机图片、连通检测、敏感词检测、必应壁纸，以及短视频聚合解析（需 ALAPI 会员）。选接口、填参数、拿结果。翻译另用「百度翻译」节点。

拖节点时已选好，参数按接口提示填

参数（每行 name=value）

每行一个参数

只有短视频解析需要；点此注册获取 Token （会员接口需开通会员）；留空读环境变量 ALAPI_TOKEN

接口返回的数据

直链存入变量（可选）

短视频解析的 video_url 等直链单独存

「短视频聚合解析」需要 ALAPI Token（会员接口还需会员）—— 在 ALAPI 注册并获取 Token ；节点名称里已标注「（需会员）」。文本翻译用「百度翻译」节点（凭证在 设置 → AI → 百度翻译，百度翻译开放平台申请）。 免费接口不保证长期可用，核心业务请自备 API。

网络与通信

网络节点负责「出网」：调接口、订阅流、连 WebSocket、跑远程命令、共享文件。 所有网络节点都遵守一条铁律——超时不自动重试，避免写操作执行两遍； 需要重试时用条件 + 循环自己控制。

### 数据与网络节点 · 调用自家 API 的标准姿势

HTTP → JSON 解析

### nodesRef · 概述

节点参数总表

全部 个节点的完整参数：流程 JSON 里的 type、 每个字段的 key、值类型、默认值、可选值与填写提示。表格由节点目录生成， 与属性面板同源，不会出现「文档写 left、实际存 primary」的偏差。

查一个节点：按 Ctrl/⌘+F 搜中文名或 type（如 browser_click）。

写流程 JSON：节点字段直接摊在节点对象上，不放在 data 里；除了 type 专属字段，还有 id / label / retry / on_error / position。

预设节点（如「字符串加密」）：面板里是一个独立节点，存进文件时 type 用基础类型，并固定一个判别字段——表里会写明。

### nodesRef · 小节

面板预设

基础节点（面板不显示）

流程 JSON：

，并固定

字段（JSON key）

没有可配置字段。

流程 JSON 骨架

### 界面与系统节点 · 概述

有真实效果

对目标元素执行鼠标点击：左键 / 右键 / 中键，可选单击或双击。

目标元素

要点的控件，用拾取器选（见下）

左键 / 右键 / 中键

1 = 单击，2 = 双击

输入文本

先把焦点给目标元素，再像真人一样逐字输入文本；可选先清空原内容。

要输入的内容，支持 $变量

输入前先清空输入框

读取文本

读取目标元素的可见文本（值），存进变量。不改变界面，是最安全的节点之一。

要读的控件

存入变量

结果保存的变量名，如 $title

读标题再让 AI 总结

对目标元素执行 AXPress——相当于按钮的「按下去」，不移动鼠标。

按钮在后台、或不想干扰鼠标位置时，比「点击」更稳。

在目标位置滚动滚轮。行数为负向下滚、正数向上滚。

滚动发生在哪（可选）

负=向下，正=向上

把鼠标移到目标上并停留指定毫秒，触发悬停菜单、tooltip 等。

停留（毫秒）

默认 400

从起点按住左键拖到终点坐标（或目标元素），可调拖动时长。

起点元素或坐标

终点坐标

终点 X / Y 或元素

拖动时长（毫秒）

太快手速太快会被应用忽略，200–600 比较稳

发送按键组合，如 cmd+c、cmd+shift+t、enter、esc。

按键组合

用 + 连接，如 cmd+shift+4

修饰键写法：cmd / alt(option) / ctrl / shift。回车写 enter，退出写 esc。

找图点击

需要屏幕录制权限

截屏后用模板图片做匹配，找到相似度最高的位置并点击中心。AX 定位不到的 canvas、游戏、自绘界面靠它兜底。

模板图片

要找的小图（用截图工具截下来）

相似度下限

0–1，默认 0.8；太低会误点

只在区域里找

限定搜索范围，更快更准

找到就点它的中心

开启 = 找到即点击

结果存入变量

把坐标存进变量

模板图要和屏幕上显示的一模一样大小；Retina 屏截的图别缩放。找不到时会失败——先用「截图」节点保存屏幕，再比对裁剪。

等目标元素出现 / 消失 / 可点击 / 值变化，条件满足才继续，超时报错。

盯哪个控件

等到什么

出现 / 消失 / 可点击 / 值变化

超时（秒）

等不到就失败

点击前等弹窗出现、下载后等按钮变可用。

等待条件

轮询任意表达式，为真才继续：文件落盘、变量到位、长任务把 $done 置 1 都行。超时报错并带出表达式原文——比固定 sleep 稳。

条件表达式

如 file_exists("$p")、$n > 3、file_size("$p") > 0

超时（毫秒）

下限 100

检查间隔（毫秒）

默认 200；太密会空转 CPU

等导出文件出现、等另一个流程把标记变量写好。

校验目标元素状态或变量取值，不满足时让流程失败——用来守住「后面每一步都依赖这里成功」的关键点。

断言什么

元素存在 / 值等于 / 变量非空等

比较目标

界面操作

界面操作节点驱动任何 App 的原生界面。底座是 macOS 辅助功能（AX）： MacRPA 读取别的应用的 UI 树，按「应用 → 窗口 → 控件路径」精确定位元素， 再执行点击 / 输入 / 读取。不需要坐标硬编码——窗口挪了、缩放了照样找得到。

### 界面与系统节点 · 目标元素怎么选

在节点属性里点「目标元素」字段的拾取按钮，倒计时 3 秒。

把鼠标移到目标控件上（也可以先点目标 App 把它带到前台），MacRPA 会高亮识别到的元素。

点「拾取光标位置」完成。选择器会记录元素路径，下次运行时重新解析。

定位失败的排查顺序

系统设置 → 隐私与安全性 → 辅助功能里是否勾了 MacRPA（没勾什么都拾取不到）；

目标 App 是否更新过界面结构——重新拾取一次即可；

动态界面（网页内嵌、自绘控件）AX 读不到 → 改用「找图点击」。

### 界面与系统节点 · 组合套路

导出报表四件套

更多实操组合见「第一个流程」和各数据、网络节点的示例。

打开浏览器

流程的第一步

以调试模式（CDP）启动 Chrome / Edge / Chromium / Brave，后续浏览器节点都通过这个连接工作。填 safari 则改用系统自带的 safaridriver（W3C WebDriver）。

调试端口

0 = 自动挑空闲端口（并行跑多条流程时用）；Safari 下这是 safaridriver 的端口

用户数据目录

带登录态启动——已登录的网站不用再登录；不同端口自动分目录

打开后导航到

启动后直接打开的网址

留空 = 浏览器默认；模拟手机 / 爬虫识别时可覆盖

如 1280x800、390x844（手机尺寸）

如 zh-CN、en-US，影响 Accept-Language 与页面语言

如 127.0.0.1:8080、http://host:port

流程结束后保留浏览器

调试时勾上，浏览器不会被关掉

带用户数据目录启动时，先完全退出该浏览器（⌘Q），否则调试端口开不起来。接在已有浏览器上时，UA / 视口 / 语言会用 CDP 覆盖补上。Safari 不支持这些启动参数，填了会被忽略并提示。

切换标签页

在多个标签页之间切换：按最新 / 最早 / 序号 / 标题包含 / 网址包含定位，或新建一个。

定位方式

匹配内容

配合 title / url / index 使用

打开网页

当前标签页跳转到指定网址，等加载完成后继续。

支持 $变量 拼接

等待加载（毫秒）

加载完成后再额外等待的时间，给 JS 渲染留时间

网页点击

点击页面上匹配选择器的元素。

CSS 之外还支持 text=登录、role=button、xpath=//…、a >>> b 穿透 shadow DOM

网页输入

往输入框里填文本，可先清空。

输入框选择器

要输入的内容

网页按键

在当前页面（或指定元素上）按键或逐字输入：Enter / Tab / Esc / 方向键 / F1–F12，以及 Meta、Ctrl、Shift、Alt 组合键。

按键组合

如 Enter、Tab、Meta+Enter、Ctrl+a、Shift+Tab

先聚焦选择器

可空；填了先点/聚焦这个元素再按

逐字输入

按真实键盘事件一个字一个字地敲，适合联想搜索框

逐字间隔（毫秒）

0 = 不等待

搜索框要「输入 + 回车」，或关闭弹窗（Esc）、切换焦点（Tab）时用它；批量填表仍用「网页输入」更快。

读取网页

读取某个元素的文本（或整页文本），存入变量。

CSS 选择器

留空读整页

存入变量

如 $page_text

执行 JS

在页面里执行任意 JavaScript，返回值存入变量——处理复杂取数、滚动加载、触发页面事件。

最后一句的值作为返回值

结果保存的变量名

网页截图

把当前页面截图存成文件。

保存路径

如 ~/Desktop/page.png

等页面进入某个状态：元素可见 / 存在 / 不可见 / 消失、网络空闲，或某个接口响应回来。

等到什么状态

可见 / 存在 / 不可见 / 消失 / 网络空闲 / 指定响应

选择器 / 响应网址片段

元素状态填选择器；「指定响应」填接口网址里的一段

空累计时长（毫秒）

网络空闲：连续这么久没有在途请求才算稳定

「网络空闲」适合等整页渲染完（比固定 sleep 稳）；「指定响应」适合等 XHR 接口回来，再配合「网络抓包」读接口 JSON。

网页断言

自动化测试

检查页面是否符合预期：文本、元素数量、属性、输入值、网址、标题，或一段 JS 返回真值。不满足就失败（可自动截图留证）。

断言类型

文本 / 数量 / 属性 / 值 / 网址 / 标题 / JS

除网址 / 标题 / JS 外必填

断言类型=属性 时填，如 href、data-id

数量留空 = 至少 1 个；文本默认包含匹配

包含匹配

勾上 = 子串命中，去掉 = 全等

JS 表达式

断言类型=JS 时填，真值即通过

失败截图

填路径则断言失败时自动截图

流程跑完要出一份「通过 / 失败」报告时，在每个关键页面后加一条断言；失败截图会一起写进报告。

抽取表格

爬取主力

按「行选择器 + 列定义」把页面上重复结构的数据抽成表格变量，直接接「AI 批量」或 office-excel 的 excel_write。

行选择器

每条记录的选择器，如 table tbody tr

每行一条：列名=子选择器（@attr 取属性）

最多行数

0 = 最多 5000 行

下一页选择器

填了就自动翻页：点它 → 等内容变化 → 再抽

最多页数

留空 = 1 页（不翻页）

跨页去重

整行相同的记录只留第一份

追加到已有表格

勾上 = 追加到变量里的旧表，不覆盖

抓商品列表

网络抓包

记录页面发出的网络请求：开始记录 → 触发页面动作 → 读取，能拿到接口返回的 JSON（比解析 HTML 干净得多）。

开始记录 / 读取（边等边收）/ 停止记录

网址过滤

只记 URL 包含这段的请求

页面数据来自 XHR 接口时，抓接口比抓 DOM 稳定。

请求拦截

测试打桩

拦截页面对指定网址的请求：返回一段自定义响应（打桩），或直接拦截失败，也可以一键清除所有桩。

返回自定义响应 / 拦截失败 / 清除全部

网址匹配

支持 * 通配，如 */api/user

打桩响应的 HTTP 状态码

响应内容

打桩响应体，如 {"ok":true}

内容类型

默认 application/json

自动化测试里固定接口返回值（不依赖后端），或屏蔽广告 / 统计请求让页面更快更稳。

下载文件

点击触发下载的元素，等文件落盘后返回保存路径。

触发下载的选择器

点了就开始下载的元素

保存目录

文件保存到哪

表单细节

处理普通点击 / 输入覆盖不到的表单操作：下拉选择、上传文件、悬停、进入 iframe / 回主框架。

下拉选择 / 上传文件 / 悬停 / 进入子框架 / 回主框架

目标元素

选项值或文件路径

iframe 里的元素要先「进入子框架」再操作，完了记得「回主框架」。

导出 / 写入 / 清除 Cookie。把登录态导出存下来，下次直接注入，跳过登录步骤。

导出到变量 / 从变量写入 / 清除

限定域名，如 .example.com

来源变量 / 存入变量

写入来源或导出目标

网页录制

开始录制后，你在页面里的点击 / 输入 / 下拉 / 按键会被记下来；停止时把这些动作直接生成一条可运行的流程文件。

开始录制 / 停止并生成流程

流程保存路径

停止时必填，如 ~/Desktop/录制流程.json

提示存入变量

可空；保存路径等提示信息写入变量

先在页面上手工走一遍流程，停止后立刻得到骨架流程，再回编辑器里补等待和断言，比从空白画布拖节点快得多。

视觉回归

截图和基线图逐像素比对，变化率超过阈值就判失败——抓「样式错位、组件被挤掉」这类断言看不出来的问题。

基线截图

首次运行会自动把当前截图存成基线

当前截图路径

留空 = 截到临时文件

阈值（%）

默认 0.5；变化像素占比超过它算失败

变化率存入变量

如 $diff，0.0 表示完全一致

基线要提交到版本库；改了页面就删掉基线重跑一次，让它重新生成。

浏览器自动化

浏览器节点通过 CDP（Chrome DevTools 协议）直连 Chromium 内核浏览器： Chrome、Edge、Chromium、Brave 都支持，不需要装任何浏览器扩展。 与「界面操作」的 AX 路线相比，CDP 看到的是网页内部（DOM、网络、下载、Cookie）， 更适合做网页数据抓取和表单提交。

没装 Chrome 也能用：把「打开浏览器」的浏览器填成 safari，MacRPA 改用系统自带的 safaridriver（W3C WebDriver）。点击 / 输入 / 读文本 / 抽取 / 截图 / 断言 / 翻页在 Safari 下同样可用——因为这些动作底层都是「在页面里跑一段 JS」。

Safari 的三条限制

① 首次使用要先在终端执行一次 sudo safaridriver --enable，并在 Safari 设置里勾选「显示网页开发者功能」→「允许远程自动化」；② Safari 没有无头模式，也不能指定用户数据目录 / UA / 视口 / 语言 / 代理（填了会被忽略并提示）；③ 网络抓包、请求拦截、iframe 和指定下载目录在 Safari 下没有对应能力，用到时会明确报错。需要这三样就把浏览器改回 Chrome。

### 界面与系统节点 · 一条典型的抓取流程

「打开浏览器」带上用户数据目录（保住登录态），导航到目标页。

「等待元素」等列表渲染出来；有分页就套循环 + 点「下一页」。

「抽取表格」把列表抽成表格；接口型页面改用「网络抓包」。

用 office-excel 的 excel_write 落盘成 Excel，或先「AI 批量处理表格」逐行总结再写。

怎么找 CSS 选择器

在页面上右键 → 检查， Elements 面板里右键节点 → Copy → Copy selector。优先用 id 和稳定的 class，避免自动生成的随机 class（如 css-1x2y3z）。

### 界面与系统节点 · 例子：抓 Hacker News 首页标题

19 个浏览器节点覆盖「开页面 → 定位 → 取数 → 断言 → 交数据」全链路；选择器统一支持 text= / role= / xpath= / >>> 穿透，测试场景可配「网页断言」「请求拦截」「视觉回归」，再用 CLI 导出 JUnit / HTML 报告。

### 插件市场 · 概述

插件市场（MCP）

插件市场把 MCP（Model Context Protocol）服务器变成即装即用的能力包： 每个条目都是官方或可信来源的 MCP 服务，填好参数一键安装， 之后用「插件调用」节点或 Agent 工具白名单引用。MacRPA 内置 22 个条目， 覆盖文件、数据、开发、搜索、办公、浏览器六大类。

### 插件市场 · 安装一个插件

打开「插件市场」面板，按分类或搜索找到插件，点开卡片。

按表单填写参数：每个字段都有说明与示例（如「允许访问的目录」「API Key」）。敏感字段会以密码框显示并只存本机。

点「安装」。MacRPA 会检查运行时（node / uv）是否可用，然后注册该服务。

点「测试连接」：真实拉起进程、列出工具，成功会显示工具清单——这一步失败通常意味着参数或运行时没就绪。

运行时依赖

Node 类插件需要 npx（装 Node.js 即有）；uv 类插件需要 uvx （安装 uv）。没装运行时，安装插件会直接报 ENOENT——市场条目上线前都已用真实凭证跑通， 但跑通的前提是运行时存在。

### 插件市场 · 已安装插件的管理

会话复用：同一「插件 + 配置」的会话会复用进程，避免每次调用冷启动；

空闲回收：10 分钟没用到的会话自动回收；

超时直失败：MCP 调用超时不重试，避免写操作执行两遍；

参数表单：工具参数按 JSON Schema 自动生成表单，减少手写 JSON 的错误；

日志打码：Token 类参数在执行日志中自动打码。

### 插件市场 · 在流程里用插件

插件调用节点

server 填插件的 id（见下表）；tool 填工具名；args 是一个 JSON 字符串，不是对象——流程文件里要转义引号。

args 里的字符串支持 $变量；变量值里本身带引号也不会破坏 JSON。

结果存进 into 指定的变量；是 JSON 时可以用 $count.n 这样取值。

或在 Agent 节点的「可用工具」白名单里写 mcp:sqlite.read_query， 让 Agent 自己决定何时调用。

内置插件一览

22 个市场条目全部离线可装。三个办公插件（office-excel / office-word / office-pdf）直接编译进主程序，装完不占额外空间、也不需要 Node 或 Python；其余条目首次使用时才拉包，之后本地运行。每个插件都给出安装参数、常用工具与关键参数；标「必需」的参数不填无法安装。

工具清单以「测试连接」为准

MCP 服务的工具由服务自己上报，上游升级可能增删或改名。表里列的是稳定、常用的那些；装好后点「测试连接」，会显示这台机器上真实可用的完整清单。

必需参数

### 插件市场 · 小节

安装参数

无需参数，安装即用。

常用工具

关键参数

用法示例

### 插件市场 · 安全习惯

filesystem / excel 的目录尽量给专门目录，不给主目录；

Token 只存本机配置（安装表单里填），不写进流程文件；

先「测试连接」再写流程，插件问题当场暴露。

### 效率与实战 · 概述

不会画流程？录一遍。打开录制器后你去正常操作电脑，MacRPA 把你的点击、输入、按键 实时转成节点，停止录制后生成一条可编辑的草稿流程——改改参数就能跑。

### 效率与实战 · 怎么录

顶栏点「录制器」，点开始。MacRPA 会倒计时几秒，然后缩到角落监听操作。

像平常一样操作：点按钮、填表单、按快捷键。面板实时显示已捕获的动作。

点停止。选择「生成流程」——点击/输入变成 ui 节点，文本输入合并成输入节点，快捷键变成按键节点。

在画布上修剪：删掉误触节点、把不确定的目标重新拾取一遍，然后先演练再运行。

### 效率与实战 · 录制出什么

你的操作

生成的节点

点按钮 / 菜单

连续打字

type_text（整段合并）

⌘C / 回车 等快捷键

切到某个 App

窗口管理（激活）

浏览器预览模式录不了

浏览器页面内的操作请用「浏览器自动化」节点（CDP）来写，录制器只负责原生界面操作。

录制只是起点

录出的流程是「能跑的初稿」。正式使用前：把固定等待换成「等待」节点、给关键步骤加断言、敏感输入（密码）改用变量。

模板库与全局变量

### 效率与实战 · 模板库

模板是「常用的流程片段」：一段抓取 + 写表、一组通知三件套、你调好的 AI 总结组合。 在画布里选中若干节点存为模板，之后任何流程里一键插入—— 比「再搭一遍」快得多，也比「复制整条流程再删」干净。

框选（按住 空格 拖框）或点选要保存的节点。

右键 →「存为模板」，起个名字。

在其他流程里：右键画布 →「插入模板」。节点间的连线关系会一起保存。

### 效率与实战 · 全局变量

全局变量在「模板库与全局变量」面板里定义，所有流程共享。 适合放：API 域名、默认收件人、输出目录、报告模板路径这类「每条流程都要用」的值。

覆盖顺序

运行时先注入全局变量，流程内的同名变量会覆盖它；热键服务、邮件账号这类「应用级配置」在偏好设置里，不在这里。

分享：导出导入与局域网共享

### 效率与实战 · 导出 / 导入流程文件

每条流程就是一个 .json 文件。右键流程 → 导出，得到单文件； 对方双击导入或拖进 MacRPA 窗口即可。API Key 永远不会导出—— Key 只存本机，流程文件里只有提示词和参数。

导出内容：节点、连线、变量引用、触发器配置（定时任务需重新安装才生效）；

导入后变量、子流程引用要检查一遍——引用的子流程也要一并导出导入；

版本库友好：JSON 是人可读的，diff 一眼看出改了哪。

### 效率与实战 · 局域网共享（临时传文件）

流程里产生的文件要发给同一 Wi-Fi 下的其他设备（手机看报表、同事拿压缩包）， 用「局域网共享」节点：开始共享 → 拿到 http://192.168.x.x:port/ 地址 → 通知或邮件发给对方 → 结束后停止共享。

只在可信网络用

共享地址在局域网内无鉴权，不要在咖啡馆等公共 Wi-Fi 上共享敏感文件，用完立即停止。

AI 小助手

小助手是常驻右下角的对话窗口，背后用的也是「设置 → AI」里的模型。它能干两件事： 搭流程——你用大白话描述要做什么，它生成流程草稿丢进画布； 排查问题——把报错日志发给它，它解释原因并给出改法。

### 效率与实战 · 让它搭流程

对话示例

生成的草稿会直接铺到画布上，你可以逐个节点检查、改目标、换模型——把它当「更快的第一版」，而不是最终版。

### 效率与实战 · 让它排查问题

复制运行日志里的失败条目，直接粘进对话；

它会指出常见根因：权限未授予、选择器失效、Key 未配置、535 授权码等；

给出的修改建议若涉及节点参数，可以直接按它说的改。

前置条件

小助手需要「设置 → AI」里配置好 API Key；未配置时会明确提示，而不是静默失败。

偏好设置

设置集中在画布右上角的「设置」面板。这里存放的是本机配置——导出流程时不会带走。

### 效率与实战 · AI 配置

OpenAI 兼容端点，默认官方；DeepSeek/Kimi/Ollama 换这里

存在本机；环境变量 MACRPA_AI_KEY / OPENAI_API_KEY 可兜底

默认 gpt-4o-mini，可改任意兼容模型名

连通性测试

点一下发真实请求，验证 Key 和端点

### 效率与实战 · 通知：手机推送与邮件

设置里的「通知」页放三类东西：iPhone 的 Bark 推送（设备 Key、默认分组 / 铃声 / 级别）、团队群机器人（企业微信 / 飞书 / Slack），和收发邮件用的账号。

Bark 的 Key 只存本机（0600），不写进流程文件；流程里的「Bark 推送」节点留空就用这里的默认值，想推到另一台设备再在节点里单独填。填好点一次「发送测试推送」，手机上收到就算通了。

群机器人（企业微信 / 飞书 / Slack）也在这一页：可以配多个通道，比如「运维群」和「发布群」，流程里按名字选。地址里带着 key，所以和 API Key 一样只存本机、只回掩码；节点里只存通道引用，流程导出分享不会把机器人一起送出去。

邮件：发件用 SMTP、收件用 IMAP，各填一份。QQ / 163 等国内邮箱必须用「授权码」而不是登录密码；535 报错几乎都是这个原因。

### 效率与实战 · 热键服务

全局热键触发需要应用常驻监听。在这里打开开关后，你给流程配的热键才会生效， 且只在应用运行期间有效（launchd 管不了热键）。

### 效率与实战 · 其他

界面语言：中文 / English，切换即时生效；

外观：跟随系统或手动切换亮暗（文档站右上角也有同款开关）；

代理：给 HTTP / 浏览器节点统一出口；

数据目录：流程 JSON 与运行记录的存放位置。

### triggers · 概述

流程搭好只是"能跑"，这一章讲的是"什么时候自动跑"和"跑的时候要什么参数"。MacRPA 的触发器一共有六种：手动、定时（launchd）、文件夹监听（launchd WatchPaths）、登录时、全局热键、Webhook、邮件——后三种由常驻应用负责，前面几种交给出厂自带的 launchd，各管各的战线。

### triggers · 流程入参：让流程像函数一样被复用

一条流程写死了"处理 ~/Downloads 里的文件"，下次想处理别的目录就得复制一条改路径。入参解决这个问题：画布工具栏点「入参」，声明这条流程要什么（变量名、说明、默认值、必填与否），运行时这些值会作为 `$变量` 注入。

同一个入参有三种喂法：

1. **手动运行**：点「运行」会弹窗让你填（默认值已经带上了，回车就过）；
2. **定时任务**：无人值守，用声明里的默认值；
3. **Webhook / `macrpa://` 链接**：按变量名从请求里取值。

必填的入参空着不会开跑——引擎在第一个节点之前就拦下，报错直接点名缺哪个参数。入参存在流程 JSON 的 `variables` 字段里，优先级高于全局环境变量（自己的入参当然比全局共享的那份更具体）。

### triggers · Webhook 触发：把流程变成一个 HTTP 端点

定时任务页有一张「Webhook 触发」卡片。给某条流程点「生成触发地址」，会得到：

```
http://127.0.0.1:8787/run/<token>?参数名=值
```

- **token 就是授权**：泄露等于任何人能在这台机器上跑这条流程。它只在应用里可见，日志里只显示前 8 位。
- **默认只监听本机**（127.0.0.1）。要让手机快捷指令、局域网里的其他设备调用，点「允许局域网访问」——这是你对网络环境的信任声明，应用不会替你默认打开。
- URL 加 `&wait=1` 会同步等流程跑完再返回，响应里带状态和最终变量（每项截断 500 字符）——"查个库存、手机上直接看到结果"就是这条链路。
- POST 一个 JSON 对象体同样能传参数，会覆盖 URL query 里的同名参数。

服务在应用运行期间常驻；要它"重启后还在"，去开登录项。

### triggers · 邮件触发：新邮件自动跑流程

定时任务页的「邮件触发」卡片：选一条流程 + 一个已配置的邮箱 + 查询条件（留空 = 未读，也可以写 `subject:报告` / `from:boss@x.com`）。守护进程每 2 分钟查一次邮箱，命中条件的新邮件就跑流程，发件人、主题、正文、日期分别放在 `$email_from` / `$email_subject` / `$email_body` / `$email_date` 里。

两个刻意的安全阀：

- **取信只读**：不改已读状态（和「收邮件」节点同一套 BODY.PEEK 语义）；
- **处理过的信记在本机**（`email-trigger-state.json`），不会重复触发；第一次建立的基线轮只记账不触发——不然应用每次启动都会把历史未读跑一遍。

### triggers · URL Scheme：系统级的入口

`macrpa://run/<流程id>?参数=值` 运行流程，`macrpa://open/<流程id>` 打开到画布。注册了 scheme 之后，macOS 快捷指令、Alfred、Raycast、浏览器收藏夹都能一键调起——和 Webhook 是同一条入参管线，query 参数按名字注入。

### triggers · 运行失败自动告警

设置 → 通知 → 「失败自动告警」：勾选 Bark / 群机器人 / 邮箱，**定时任务和热键触发**的流程跑失败时自动推一条（失败几步、耗时、最后一个错误）。手动运行不推——你正看着屏幕。

### triggers · 其他这批的新能力速览

- **右键 / 中键点击**：点击节点的「按键」字段终于全量生效——右键走 HID 合成到元素中心（AX 没有右键按下动作）；
- **打开 App 等窗口就绪**：新字段 `wait_window_secs`（默认 10 秒），等到窗口真的画出来再继续，超时不报错（无窗口应用是合法形态）；
- **锁屏延后**：无人值守运行开始前检测锁屏，等解锁再跑（上限 30 分钟），等不到记为失败并走告警；
- **调试器增强**：断点支持条件表达式（`$i >= 50` 为真才停）、命中计数（第 N 次到达才停）、日志断点（写一行日志不暂停）、暂停时改变量（改完放行即生效）；
- **并行执行节点**：最多 8 条已保存流程同时跑，全部结束后按声明顺序合并变量（同名以后者为准）；
- **AI 语义自愈**（默认关）：四条规则自愈都救不回来时，让模型从真实快照里认领目标元素；
- **Keychain 凭证**：AI Key、Bark Key、邮箱授权码保存后进钥匙串，配置文件里只留 `$keychain` 哨兵——导出、备份、同步都不会再带出真值。
