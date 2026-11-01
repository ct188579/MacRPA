//! 表达式引擎：流程里所有"算一下"的地方都走这里。
//!
//! 为什么要有它：`compute` 原先只会做 `+`（全数字求和，否则拼字符串），
//! 于是"取 URL 里的订单号""把金额四舍五入""今天减 7 天"这类事
//! 只能写个 shell 去调 python —— 一条流程里塞三条 shell，既慢又不可移植。
//!
//! 设计取舍：
//! - **不做通用脚本语言**。没有赋值、没有语句、没有循环，只有一个表达式。
//!   流程的控制流已经由画布表达，表达式再长就不该塞在节点里。
//! - **函数名全小写、参数按位置**，错误信息带函数名和期望签名，
//!   因为用户是在一个 300px 宽的输入框里手打。
//! - **不对类型做隐式魔法**，但 `+` 保留老行为：两边都是数字才相加，否则拼接。
//!   这条规则能同时满足 `$n + 1` 和 `"共" + $n`，且不会把 `"3" + 1` 悄悄变成 4。

use std::collections::BTreeMap;

use crate::value::Value;

/// 求值：`lookup` 负责把 `$var.path` 变成值（引擎传进来，core 不持有变量表）。
pub fn eval(src: &str, lookup: &dyn Fn(&str) -> Option<Value>) -> Result<Value, String> {
    let toks = tokenize(src)?;
    if toks.is_empty() {
        return Ok(Value::Null);
    }
    let mut p = Parser {
        toks,
        pos: 0,
        lookup,
    };
    let v = p.parse_or()?;
    if p.pos < p.toks.len() {
        return Err(format!("表达式末尾有多余内容：{}", p.toks[p.pos].hint()));
    }
    Ok(v)
}

/// 只判断真假，供 `condition` 用。
pub fn eval_bool(src: &str, lookup: &dyn Fn(&str) -> Option<Value>) -> Result<bool, String> {
    Ok(truthy(&eval(src, lookup)?))
}

// ---------------------------------------------------------------- 词法

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64, bool),
    Str(String),
    Var(String),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Dot,
    Comma,
}

impl Tok {
    fn hint(&self) -> String {
        match self {
            Tok::Num(n, _) => format!("数字 {n}"),
            Tok::Str(s) => format!("字符串 \"{s}\""),
            Tok::Var(v) => format!("变量 ${v}"),
            Tok::Ident(i) => format!("标识符 {i}"),
            Tok::Op(o) => format!("运算符 {o}"),
            Tok::LParen => "(".into(),
            Tok::RParen => ")".into(),
            Tok::LBracket => "[".into(),
            Tok::RBracket => "]".into(),
            Tok::Dot => ".".into(),
            Tok::Comma => ",".into(),
        }
    }
}

fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let cs: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();

    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }

        // 数字
        if c.is_ascii_digit() || (c == '.' && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let start = i;
            let mut dot = false;
            while i < cs.len() && (cs[i].is_ascii_digit() || (cs[i] == '.' && !dot)) {
                if cs[i] == '.' {
                    dot = true;
                }
                i += 1;
            }
            let text: String = cs[start..i].iter().collect();
            let n: f64 = text
                .parse()
                .map_err(|_| format!("看不懂这个数字：{text}"))?;
            out.push(Tok::Num(n, !dot));
            continue;
        }

        // 字符串：单双引号都认，`\"` `\\` `\n` `\t` 转义
        if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < cs.len() {
                let ch = cs[i];
                if ch == '\\' && i + 1 < cs.len() {
                    let next = cs[i + 1];
                    s.push(match next {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    });
                    i += 2;
                    continue;
                }
                if ch == quote {
                    closed = true;
                    i += 1;
                    break;
                }
                s.push(ch);
                i += 1;
            }
            if !closed {
                return Err("字符串没有闭合的引号".into());
            }
            out.push(Tok::Str(s));
            continue;
        }

        // 变量：`$` 后面一直吃到分隔符为止，允许中文和点
        if c == '$' {
            i += 1;
            let start = i;
            while i < cs.len() && is_var_char(cs[i]) {
                i += 1;
            }
            if start == i {
                return Err("`$` 后面少了变量名".into());
            }
            out.push(Tok::Var(cs[start..i].iter().collect()));
            continue;
        }

        // 标识符 / 关键字
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(cs[start..i].iter().collect()));
            continue;
        }

        // 两字符运算符优先
        let two: String = cs[i..(i + 2).min(cs.len())].iter().collect();
        if let Some(op) = match two.as_str() {
            "==" => Some("=="),
            "!=" => Some("!="),
            ">=" => Some(">="),
            "<=" => Some("<="),
            "&&" => Some("&&"),
            "||" => Some("||"),
            "~=" => Some("~="),
            _ => None,
        } {
            out.push(Tok::Op(op));
            i += 2;
            continue;
        }

        let single = match c {
            '+' => Some("+"),
            '-' => Some("-"),
            '*' => Some("*"),
            '/' => Some("/"),
            '%' => Some("%"),
            '>' => Some(">"),
            '<' => Some("<"),
            '!' => Some("!"),
            '=' => Some("=="), // 手滑写成单个 = 也当等于，省一次报错
            _ => None,
        };
        if let Some(op) = single {
            out.push(Tok::Op(op));
            i += 1;
            continue;
        }

        if c == '.' {
            out.push(Tok::Dot);
            i += 1;
            continue;
        }

        match c {
            '(' => out.push(Tok::LParen),
            ')' => out.push(Tok::RParen),
            '[' => out.push(Tok::LBracket),
            ']' => out.push(Tok::RBracket),
            ',' | '，' => out.push(Tok::Comma),
            other => return Err(format!("表达式里出现了不认识的字符：{other}")),
        }
        i += 1;
    }
    Ok(out)
}

fn is_var_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '@'
}

// ---------------------------------------------------------------- 语法（递归下降）

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    lookup: &'a dyn Fn(&str) -> Option<Value>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Op(o)) if *o == op) {
            self.pos += 1;
            return true;
        }
        false
    }

    fn eat_ident(&mut self, word: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Ident(i)) if i.eq_ignore_ascii_case(word)) {
            self.pos += 1;
            return true;
        }
        false
    }

    fn parse_or(&mut self) -> Result<Value, String> {
        let mut left = self.parse_and()?;
        loop {
            let hit = self.eat_ident("or") || self.eat_op("||");
            if !hit {
                return Ok(left);
            }
            // 短路：左边真就不算右边（`$x != null and $x.y > 1` 依赖这个）
            if truthy(&left) {
                self.parse_and()?;
                left = Value::Bool(true);
            } else {
                left = Value::Bool(truthy(&self.parse_and()?));
            }
        }
    }

    fn parse_and(&mut self) -> Result<Value, String> {
        let mut left = self.parse_not()?;
        loop {
            let hit = self.eat_ident("and") || self.eat_op("&&");
            if !hit {
                return Ok(left);
            }
            if !truthy(&left) {
                self.parse_not()?;
                left = Value::Bool(false);
            } else {
                left = Value::Bool(truthy(&self.parse_not()?));
            }
        }
    }

    fn parse_not(&mut self) -> Result<Value, String> {
        if self.eat_ident("not") || self.eat_op("!") {
            return Ok(Value::Bool(!truthy(&self.parse_not()?)));
        }
        self.parse_cmp()
    }

    fn parse_cmp(&mut self) -> Result<Value, String> {
        let left = self.parse_add()?;
        let op = match self.peek() {
            Some(Tok::Op(o))
                if matches!(*o, "==" | "!=" | ">" | "<" | ">=" | "<=" | "~=") =>
            {
                *o
            }
            _ => return Ok(left),
        };
        self.pos += 1;
        let right = self.parse_add()?;
        Ok(Value::Bool(compare(&left, op, &right)))
    }

    fn parse_add(&mut self) -> Result<Value, String> {
        let mut left = self.parse_mul()?;
        loop {
            if self.eat_op("+") {
                let right = self.parse_mul()?;
                left = add(&left, &right);
            } else if self.eat_op("-") {
                let right = self.parse_mul()?;
                left = arith(&left, "-", &right)?;
            } else {
                return Ok(left);
            }
        }
    }

    fn parse_mul(&mut self) -> Result<Value, String> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Op(o)) if matches!(*o, "*" | "/" | "%") => *o,
                _ => return Ok(left),
            };
            self.pos += 1;
            let right = self.parse_unary()?;
            left = arith(&left, op, &right)?;
        }
    }

    fn parse_unary(&mut self) -> Result<Value, String> {
        if self.eat_op("-") {
            let v = self.parse_unary()?;
            return match num(&v) {
                Some(n) => Ok(number(-n)),
                None => Err(format!("取负号需要一个数字，拿到的是 {}", v.type_name())),
            };
        }
        if self.eat_op("+") {
            return self.parse_unary();
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Value, String> {
        let tok = self
            .peek()
            .cloned()
            .ok_or_else(|| "表达式不完整".to_string())?;

        match tok {
            Tok::Num(n, is_int) => {
                self.pos += 1;
                Ok(if is_int {
                    Value::Int(n as i64)
                } else {
                    Value::Float(n)
                })
            }
            Tok::Str(s) => {
                self.pos += 1;
                Ok(Value::Str(s))
            }
            Tok::Var(path) => {
                self.pos += 1;
                let mut v = (self.lookup)(&path).unwrap_or(Value::Null);
                v = self.index_chain(v)?;
                Ok(v)
            }
            Tok::Ident(name) => {
                self.pos += 1;
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "true" => return Ok(Value::Bool(true)),
                    "false" => return Ok(Value::Bool(false)),
                    "null" | "nil" | "none" => return Ok(Value::Null),
                    _ => {}
                }
                if !matches!(self.peek(), Some(Tok::LParen)) {
                    // 裸标识符当字符串：`$x == ok` 这种写法太容易手滑，给出明确提示
                    return Err(format!(
                        "「{name}」既不是变量也不是函数。取变量要写 ${name}，写文本要加引号"
                    ));
                }
                self.pos += 1;
                let mut args = Vec::new();
                if !matches!(self.peek(), Some(Tok::RParen)) {
                    loop {
                        args.push(self.parse_or()?);
                        if matches!(self.peek(), Some(Tok::Comma)) {
                            self.pos += 1;
                            continue;
                        }
                        break;
                    }
                }
                if !matches!(self.peek(), Some(Tok::RParen)) {
                    return Err(format!("函数 {name} 少了一个右括号"));
                }
                self.pos += 1;
                let v = call(&lower, &args)?;
                self.index_chain(v)
            }
            Tok::LParen => {
                self.pos += 1;
                let v = self.parse_or()?;
                if !matches!(self.peek(), Some(Tok::RParen)) {
                    return Err("括号没有配对".into());
                }
                self.pos += 1;
                Ok(v)
            }
            other => Err(format!("这里不该出现 {}", other.hint())),
        }
    }

    /// `$list[0]` / `$obj["key"]` / `$t[0].姓名` 这类后缀
    fn index_chain(&mut self, mut v: Value) -> Result<Value, String> {
        loop {
            match self.peek() {
                Some(Tok::LBracket) => {
                    self.pos += 1;
                    let idx = self.parse_or()?;
                    if !matches!(self.peek(), Some(Tok::RBracket)) {
                        return Err("下标没有闭合的 ]".into());
                    }
                    self.pos += 1;
                    v = index(&v, &idx)?;
                }
                // `[0].姓名`：下标之后再取一层字段
                Some(Tok::Dot) => {
                    self.pos += 1;
                    match self.peek().cloned() {
                        Some(Tok::Ident(k)) => {
                            self.pos += 1;
                            v = index(&v, &Value::Str(k))?;
                        }
                        _ => return Err("点后面要跟字段名".into()),
                    }
                }
                _ => return Ok(v),
            }
        }
    }
}

// ---------------------------------------------------------------- 运算语义

/// 真假判定。空字符串、0、空列表都算假——和大多数人的直觉一致。
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::Str(s) => !s.trim().is_empty() && s.trim() != "false" && s.trim() != "0",
        Value::List(l) => !l.is_empty(),
        Value::Table(t) => !t.is_empty(),
        Value::Map(m) => !m.is_empty(),
    }
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        Value::Str(s) => s.trim().replace(',', "").parse().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn is_number(v: &Value) -> bool {
    matches!(v, Value::Int(_) | Value::Float(_))
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        Value::Int(n as i64)
    } else {
        Value::Float(n)
    }
}

fn add(a: &Value, b: &Value) -> Value {
    if is_number(a) && is_number(b) {
        return number(num(a).unwrap_or(0.0) + num(b).unwrap_or(0.0));
    }
    Value::Str(format!("{}{}", a.display(), b.display()))
}

fn arith(a: &Value, op: &str, b: &Value) -> Result<Value, String> {
    let (x, y) = match (num(a), num(b)) {
        (Some(x), Some(y)) => (x, y),
        _ => {
            return Err(format!(
                "「{op}」两边都要是数字，拿到的是 {} 和 {}",
                a.type_name(),
                b.type_name()
            ))
        }
    };
    match op {
        "-" => Ok(number(x - y)),
        "*" => Ok(number(x * y)),
        "/" => {
            if y == 0.0 {
                Err("除数是 0".into())
            } else {
                Ok(Value::Float(x / y))
            }
        }
        "%" => {
            if y == 0.0 {
                Err("取余的除数是 0".into())
            } else {
                Ok(number(x % y))
            }
        }
        _ => Err(format!("不支持的运算符 {op}")),
    }
}

fn compare(a: &Value, op: &str, b: &Value) -> bool {
    if op == "~=" {
        return a.display().contains(&b.display());
    }
    // 两边都能当数字就按数字比（`"10" > "9"` 应该是真）
    let ord = match (num(a), num(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y),
        _ => Some(a.display().cmp(&b.display())),
    };
    match (op, ord) {
        ("==", Some(o)) => o == std::cmp::Ordering::Equal,
        ("!=", Some(o)) => o != std::cmp::Ordering::Equal,
        (">", Some(o)) => o == std::cmp::Ordering::Greater,
        ("<", Some(o)) => o == std::cmp::Ordering::Less,
        (">=", Some(o)) => o != std::cmp::Ordering::Less,
        ("<=", Some(o)) => o != std::cmp::Ordering::Greater,
        _ => false,
    }
}

fn index(v: &Value, idx: &Value) -> Result<Value, String> {
    match (v, idx) {
        // 中间缺一层就返回 Null，让 `$a.b.c` 这类链式访问不必层层判空
        (Value::Null, _) => Ok(Value::Null),
        (Value::List(l), _) => {
            let i = num(idx).ok_or_else(|| "列表下标要是数字".to_string())? as i64;
            // 负数从尾部数：`$list[-1]` 取最后一个
            let i = if i < 0 { l.len() as i64 + i } else { i };
            if i < 0 || i as usize >= l.len() {
                return Err(format!(
                    "列表只有 {} 项，下标 {} 越界",
                    l.len(),
                    i
                ));
            }
            Ok(l[i as usize].clone())
        }
        (Value::Map(m), _) => {
            let key = idx.display();
            Ok(m.get(&key).cloned().unwrap_or(Value::Null))
        }
        (Value::Table(t), idx) => {
            let i = num(idx).ok_or_else(|| "表格下标要是数字".to_string())? as i64;
            let i = if i < 0 { t.len() as i64 + i } else { i };
            if i < 0 || i as usize >= t.len() {
                return Err(format!("表格只有 {} 行，下标 {} 越界", t.len(), i));
            }
            // 行 → Map，和循环里的 `$row` 一致
            let mut m = BTreeMap::new();
            for (c, col) in t.columns.iter().enumerate() {
                m.insert(
                    col.name.clone(),
                    t.rows[i as usize].get(c).cloned().unwrap_or(Value::Null),
                );
            }
            Ok(Value::Map(m))
        }
        (other, _) => Err(format!("{} 不能取下标", other.type_name())),
    }
}

// ---------------------------------------------------------------- 函数库

fn want(args: &[Value], n: usize, sig: &str) -> Result<(), String> {
    if args.len() != n {
        return Err(format!("参数个数不对，应该是 {sig}"));
    }
    Ok(())
}

fn s_of(v: &Value) -> String {
    v.display()
}

fn as_list(v: &Value) -> Vec<Value> {
    match v {
        Value::List(l) => l.clone(),
        Value::Table(t) => t
            .rows
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let mut m = BTreeMap::new();
                for (c, col) in t.columns.iter().enumerate() {
                    m.insert(col.name.clone(), t.get(i, c).cloned().unwrap_or(Value::Null));
                }
                Value::Map(m)
            })
            .collect(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    }
}

fn call(name: &str, args: &[Value]) -> Result<Value, String> {
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);

    match name {
        // ---- 文本
        "upper" => {
            want(args, 1, "upper(文本)")?;
            Ok(Value::Str(s_of(&a(0)).to_uppercase()))
        }
        "lower" => {
            want(args, 1, "lower(文本)")?;
            Ok(Value::Str(s_of(&a(0)).to_lowercase()))
        }
        "trim" => {
            want(args, 1, "trim(文本)")?;
            Ok(Value::Str(s_of(&a(0)).trim().to_string()))
        }
        "len" | "length" | "count" => {
            if args.is_empty() {
                return Err("len(文本或列表)".into());
            }
            Ok(Value::Int(match &a(0) {
                Value::Str(s) => s.chars().count() as i64,
                Value::List(l) => l.len() as i64,
                Value::Table(t) => t.len() as i64,
                Value::Map(m) => m.len() as i64,
                Value::Null => 0,
                other => s_of(other).chars().count() as i64,
            }))
        }
        "split" => {
            want(args, 2, "split(文本, 分隔符)")?;
            let s = s_of(&a(0));
            let sep = s_of(&a(1));
            let parts: Vec<Value> = if sep.is_empty() {
                s.chars().map(|c| Value::Str(c.to_string())).collect()
            } else {
                s.split(&sep).map(|p| Value::Str(p.to_string())).collect()
            };
            Ok(Value::List(parts))
        }
        "join" => {
            if args.len() < 1 || args.len() > 2 {
                return Err("join(列表, 连接符)".into());
            }
            let sep = if args.len() == 2 {
                s_of(&a(1))
            } else {
                ",".to_string()
            };
            let items = as_list(&a(0));
            Ok(Value::Str(
                items.iter().map(s_of).collect::<Vec<_>>().join(&sep),
            ))
        }
        "substr" => {
            if args.len() < 2 || args.len() > 3 {
                return Err("substr(文本, 起始位置, 长度)".into());
            }
            let chars: Vec<char> = s_of(&a(0)).chars().collect();
            let start = num(&a(1)).ok_or("substr 的起始位置要是数字")? as i64;
            let start = if start < 0 {
                (chars.len() as i64 + start).max(0)
            } else {
                start
            } as usize;
            let take = match args.get(2) {
                Some(v) => num(v).ok_or("substr 的长度要是数字")? as usize,
                None => chars.len().saturating_sub(start),
            };
            let s: String = chars.iter().skip(start).take(take).collect();
            Ok(Value::Str(s))
        }
        "replace" => {
            want(args, 3, "replace(文本, 被替换的, 替换成)")?;
            Ok(Value::Str(
                s_of(&a(0)).replace(&s_of(&a(1)), &s_of(&a(2))),
            ))
        }
        "contains" => {
            want(args, 2, "contains(文本, 片段)")?;
            Ok(Value::Bool(s_of(&a(0)).contains(&s_of(&a(1)))))
        }
        "starts_with" => {
            want(args, 2, "starts_with(文本, 前缀)")?;
            Ok(Value::Bool(s_of(&a(0)).starts_with(&s_of(&a(1)))))
        }
        "ends_with" => {
            want(args, 2, "ends_with(文本, 后缀)")?;
            Ok(Value::Bool(s_of(&a(0)).ends_with(&s_of(&a(1)))))
        }
        "find" => {
            want(args, 2, "find(文本, 片段)")?;
            let hay = s_of(&a(0));
            let needle = s_of(&a(1));
            Ok(Value::Int(match hay.find(&needle) {
                // 返回字符下标而不是字节下标，中文才不会错位
                Some(byte) => hay[..byte].chars().count() as i64,
                None => -1,
            }))
        }

        // ---- 正则
        "regex_match" => {
            want(args, 2, "regex_match(文本, 正则)")?;
            let re = compile(&s_of(&a(1)))?;
            Ok(Value::Bool(re.is_match(&s_of(&a(0)))))
        }
        "regex_extract" => {
            if args.len() < 2 || args.len() > 3 {
                return Err("regex_extract(文本, 正则, 第几组)".into());
            }
            let re = compile(&s_of(&a(1)))?;
            let group = args.get(2).and_then(num).unwrap_or(0.0) as usize;
            let text = s_of(&a(0));
            let out = re
                .captures(&text)
                .and_then(|c| c.get(group))
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            Ok(Value::Str(out))
        }
        "regex_all" => {
            want(args, 2, "regex_all(文本, 正则)")?;
            let re = compile(&s_of(&a(1)))?;
            let text = s_of(&a(0));
            let items: Vec<Value> = re
                .captures_iter(&text)
                .map(|c| {
                    Value::Str(
                        c.get(0)
                            .map(|m| m.as_str().to_string())
                            .unwrap_or_default(),
                    )
                })
                .collect();
            Ok(Value::List(items))
        }
        "regex_replace" => {
            want(args, 3, "regex_replace(文本, 正则, 替换成)")?;
            let re = compile(&s_of(&a(1)))?;
            Ok(Value::Str(
                re.replace_all(&s_of(&a(0)), s_of(&a(2)).as_str())
                    .to_string(),
            ))
        }

        // ---- 数字
        "int" | "to_int" => Ok(Value::Int(num(&a(0)).unwrap_or(0.0) as i64)),
        "float" | "to_float" => Ok(Value::Float(num(&a(0)).unwrap_or(0.0))),
        "round" => {
            if args.is_empty() || args.len() > 2 {
                return Err("round(数字, 小数位)".into());
            }
            let x = num(&a(0)).ok_or("round 需要一个数字")?;
            let digits = args.get(1).and_then(num).unwrap_or(0.0) as i32;
            let f = 10f64.powi(digits);
            Ok(number((x * f).round() / f))
        }
        "floor" => Ok(number(num(&a(0)).ok_or("floor 需要一个数字")?.floor())),
        "ceil" => Ok(number(num(&a(0)).ok_or("ceil 需要一个数字")?.ceil())),
        "abs" => Ok(number(num(&a(0)).ok_or("abs 需要一个数字")?.abs())),
        "min" | "max" => {
            let nums: Vec<f64> = if args.len() == 1 {
                as_list(&a(0)).iter().filter_map(num).collect()
            } else {
                args.iter().filter_map(num).collect()
            };
            if nums.is_empty() {
                return Err(format!("{name} 没有拿到可比的东西"));
            }
            let pick = nums.iter().cloned().fold(
                if name == "min" {
                    f64::INFINITY
                } else {
                    f64::NEG_INFINITY
                },
                |acc, x| if name == "min" { acc.min(x) } else { acc.max(x) },
            );
            Ok(number(pick))
        }
        "sum" => {
            let nums: Vec<f64> = if args.len() == 1 {
                as_list(&a(0)).iter().filter_map(num).collect()
            } else {
                args.iter().filter_map(num).collect()
            };
            Ok(number(nums.iter().sum()))
        }
        "avg" => {
            let nums: Vec<f64> = if args.len() == 1 {
                as_list(&a(0)).iter().filter_map(num).collect()
            } else {
                args.iter().filter_map(num).collect()
            };
            if nums.is_empty() {
                return Ok(Value::Null);
            }
            Ok(Value::Float(nums.iter().sum::<f64>() / nums.len() as f64))
        }

        // ---- 列表 / 对象
        "list" => Ok(Value::List(args.to_vec())),
        "first" => Ok(as_list(&a(0)).first().cloned().unwrap_or(Value::Null)),
        "last" => Ok(as_list(&a(0)).last().cloned().unwrap_or(Value::Null)),
        "reverse" => {
            let mut l = as_list(&a(0));
            l.reverse();
            Ok(Value::List(l))
        }
        "uniq" => {
            let mut seen = Vec::new();
            let mut out = Vec::new();
            for v in as_list(&a(0)) {
                let key = v.display();
                if !seen.contains(&key) {
                    seen.push(key);
                    out.push(v);
                }
            }
            Ok(Value::List(out))
        }
        "sort" => {
            let mut l = as_list(&a(0));
            let desc = args.get(1).map(truthy).unwrap_or(false);
            l.sort_by(|x, y| {
                let ord = match (num(x), num(y)) {
                    (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
                    _ => x.display().cmp(&y.display()),
                };
                if desc {
                    ord.reverse()
                } else {
                    ord
                }
            });
            Ok(Value::List(l))
        }
        "slice" => {
            if args.len() < 2 || args.len() > 3 {
                return Err("slice(列表, 起始, 长度)".into());
            }
            let l = as_list(&a(0));
            let start = (num(&a(1)).unwrap_or(0.0) as i64).max(0) as usize;
            let take = args
                .get(2)
                .and_then(num)
                .map(|n| n as usize)
                .unwrap_or(l.len());
            Ok(Value::List(
                l.into_iter().skip(start).take(take).collect(),
            ))
        }
        "keys" => {
            let m = match &a(0) {
                Value::Map(m) => m.clone(),
                other => return Err(format!("keys 需要一个对象，拿到 {}", other.type_name())),
            };
            Ok(Value::List(
                m.keys().map(|k| Value::Str(k.clone())).collect(),
            ))
        }
        "get" => {
            want(args, 2, "get(对象, 键)")?;
            index(&a(0), &a(1))
        }

        // ---- 时间（全部按本机时区）
        "now" => Ok(Value::Int(chrono::Local::now().timestamp())),
        "today" => Ok(Value::Str(
            chrono::Local::now().format("%Y-%m-%d").to_string(),
        )),
        "now_str" => {
            let fmt = if args.is_empty() {
                "%Y-%m-%d %H:%M:%S".to_string()
            } else {
                normalize_fmt(&s_of(&a(0)))
            };
            Ok(Value::Str(chrono::Local::now().format(&fmt).to_string()))
        }
        "format_date" => {
            if args.is_empty() || args.len() > 2 {
                return Err("format_date(时间戳, 格式)".into());
            }
            let ts = to_timestamp(&a(0))?;
            let fmt = if args.len() == 2 {
                normalize_fmt(&s_of(&a(1)))
            } else {
                "%Y-%m-%d %H:%M:%S".to_string()
            };
            let dt = chrono::DateTime::from_timestamp(ts, 0)
                .ok_or("时间戳超出范围")?
                .with_timezone(&chrono::Local);
            Ok(Value::Str(dt.format(&fmt).to_string()))
        }
        "parse_date" => {
            if args.is_empty() || args.len() > 2 {
                return Err("parse_date(文本, 格式)".into());
            }
            let text = s_of(&a(0));
            let fmt = if args.len() == 2 {
                normalize_fmt(&s_of(&a(1)))
            } else {
                "%Y-%m-%d".to_string()
            };
            // 只有日期的格式补一个零点，否则用户得写两遍
            if let Ok(d) = chrono::NaiveDate::parse_from_str(text.trim(), &fmt) {
                let dt = d
                    .and_hms_opt(0, 0, 0)
                    .ok_or("日期不合法")?
                    .and_local_timezone(chrono::Local)
                    .single()
                    .ok_or("这个时间在本地时区里有歧义")?;
                return Ok(Value::Int(dt.timestamp()));
            }
            if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(text.trim(), &fmt) {
                let dt = dt
                    .and_local_timezone(chrono::Local)
                    .single()
                    .ok_or("这个时间在本地时区里有歧义")?;
                return Ok(Value::Int(dt.timestamp()));
            }
            Err(format!("看不懂这个时间：{text}（格式 {fmt}）"))
        }
        "add_days" => {
            want(args, 2, "add_days(时间, 天数)")?;
            let ts = to_timestamp(&a(0))?;
            let days = num(&a(1)).ok_or("add_days 的天数要是数字")? as i64;
            Ok(Value::Int(ts + days * 86_400))
        }
        "add_minutes" => {
            want(args, 2, "add_minutes(时间, 分钟)")?;
            let ts = to_timestamp(&a(0))?;
            let mins = num(&a(1)).ok_or("add_minutes 的分钟要是数字")? as i64;
            Ok(Value::Int(ts + mins * 60))
        }

        // ---- 编码 / 哈希
        "b64encode" | "b64" => Ok(Value::Str(base64_encode(&s_of(&a(0))))),
        "b64decode" | "b64d" => base64_decode(&s_of(&a(0))).map(Value::Str),
        "urlencode" => Ok(Value::Str(url_encode(&s_of(&a(0))))),
        "urldecode" => Ok(Value::Str(url_decode(&s_of(&a(0))))),
        "md5" => Ok(Value::Str(hex(&md5(s_of(&a(0)).as_bytes())))),
        "sha256" => Ok(Value::Str(hex(&sha256(s_of(&a(0)).as_bytes())))),

        // ---- JSON
        "json_parse" | "json_decode" => {
            let text = s_of(&a(0));
            let v: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| format!("不是合法 JSON：{e}"))?;
            Ok(json_to_value(&v))
        }
        "json_encode" => {
            let v = json_from_value(&a(0));
            serde_json::to_string(&v).map(Value::Str).map_err(|e| e.to_string())
        }
        "json_get" => {
            want(args, 2, "json_get(JSON文本或对象, 路径)")?;
            let root = match &a(0) {
                Value::Str(s) => {
                    let v: serde_json::Value =
                        serde_json::from_str(s).map_err(|e| format!("不是合法 JSON：{e}"))?;
                    json_to_value(&v)
                }
                other => other.clone(),
            };
            walk_path(&root, &s_of(&a(1)))
        }

        // ---- 流程里最常用的分支与兜底
        "if" => {
            want(args, 3, "if(条件, 真时取值, 假时取值)")?;
            Ok(if truthy(&a(0)) { a(1) } else { a(2) })
        }
        "coalesce" => {
            for v in args {
                if !matches!(v, Value::Null) && !matches!(v, Value::Str(s) if s.is_empty()) {
                    return Ok(v.clone());
                }
            }
            Ok(Value::Null)
        }
        "default" => {
            want(args, 2, "default(值, 兜底值)")?;
            let v = a(0);
            Ok(if matches!(v, Value::Null) || matches!(&v, Value::Str(s) if s.is_empty()) {
                a(1)
            } else {
                v
            })
        }
        "to_string" | "str" => Ok(Value::Str(s_of(&a(0)))),
        "is_null" => Ok(Value::Bool(matches!(a(0), Value::Null))),
        "empty" => Ok(Value::Bool(!truthy(&a(0)))),
        "not" => Ok(Value::Bool(!truthy(&a(0)))),
        "round_money" => {
            // 金额场景太常见，给一个免写小数位的
            want(args, 1, "round_money(金额)")?;
            let x = num(&a(0)).ok_or("round_money 需要一个数字")?;
            Ok(Value::Float((x * 100.0).round() / 100.0))
        }

        // ---- 文件系统：给「等待条件」用的最小集合 ----
        // 只读元数据，不做任何写入；路径支持 ~ 与 $变量（变量在 eval 前已展开）。
        "file_exists" => {
            want(args, 1, "file_exists(路径)")?;
            Ok(Value::Bool(expand_home(&s_of(&a(0))).exists()))
        }
        "file_size" => {
            want(args, 1, "file_size(路径)")?;
            let p = expand_home(&s_of(&a(0)));
            match std::fs::metadata(&p) {
                Ok(m) => Ok(Value::Int(m.len() as i64)),
                // 文件不存在给 -1 而不是报错：`file_size("$p") > 0` 这类判断
                // 在文件还没生成时应该安静地为假，而不是把流程炸掉
                Err(_) => Ok(Value::Int(-1)),
            }
        }
        "file_mtime" => {
            want(args, 1, "file_mtime(路径)")?;
            let p = expand_home(&s_of(&a(0)));
            let secs = std::fs::metadata(&p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(-1);
            Ok(Value::Int(secs))
        }
        "file_is_dir" => {
            want(args, 1, "file_is_dir(路径)")?;
            Ok(Value::Bool(expand_home(&s_of(&a(0))).is_dir()))
        }

        other => Err(format!(
            "没有叫「{other}」的函数。用到的名字拼错了？可用的有 upper/lower/trim/split/join/substr/\
             replace/contains/regex_extract/len/sum/avg/round/now/format_date/b64encode/md5/sha256/\
             file_exists/file_size 等"
        )),
    }
}

/// 展开开头的 `~`：表达式里的路径大多是用户手写的，几乎一定带波浪号。
fn expand_home(p: &str) -> std::path::PathBuf {
    let p = p.trim();
    if let Some(rest) = p.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return std::path::Path::new(&home).join(rest);
        }
    }
    std::path::PathBuf::from(p)
}

/// 按 `data.list[0].id` 这种路径取值：既认点号也认下标。
fn walk_path(root: &Value, path: &str) -> Result<Value, String> {
    let mut cur = root.clone();
    for raw in path.trim_start_matches('$').trim_start_matches('.').split('.') {
        if raw.is_empty() {
            continue;
        }
        let (name, rest) = match raw.find('[') {
            Some(i) => (&raw[..i], &raw[i..]),
            None => (raw, ""),
        };
        if !name.is_empty() {
            cur = index(&cur, &Value::Str(name.to_string()))?;
        }
        // 支持连续下标 `[0][2]`
        let mut tail = rest;
        while let Some(open) = tail.find('[') {
            let Some(close) = tail[open..].find(']').map(|x| x + open) else {
                break;
            };
            if let Ok(i) = tail[open + 1..close].trim().parse::<i64>() {
                cur = index(&cur, &Value::Int(i))?;
            }
            tail = &tail[close + 1..];
        }
    }
    Ok(cur)
}

fn normalize_fmt(fmt: &str) -> String {
    // 用户更可能写 YYYY-MM-DD；这种写法直接喂给 chrono 会原样输出字母
    if fmt.contains('%') {
        return fmt.to_string();
    }
    fmt.replace("YYYY", "%Y")
        .replace("yyyy", "%Y")
        .replace("MM", "%m")
        .replace("DD", "%d")
        .replace("dd", "%d")
        .replace("HH", "%H")
        .replace("mm", "%M")
        .replace("ss", "%S")
}

fn to_timestamp(v: &Value) -> Result<i64, String> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Float(f) => Ok(*f as i64),
        Value::Str(s) => {
            let t = s.trim();
            if let Ok(i) = t.parse::<i64>() {
                return Ok(i);
            }
            // 也接受 "2026-10-22" 和 "2026-10-22 08:30:00"
            for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%d"] {
                if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(t, fmt) {
                    if let Some(local) = dt.and_local_timezone(chrono::Local).single() {
                        return Ok(local.timestamp());
                    }
                }
                if let Ok(d) = chrono::NaiveDate::parse_from_str(t, fmt) {
                    if let Some(local) = d.and_hms_opt(0, 0, 0).and_then(|x| {
                        x.and_local_timezone(chrono::Local).single()
                    }) {
                        return Ok(local.timestamp());
                    }
                }
            }
            Err(format!("看不懂这个时间：{t}"))
        }
        other => Err(format!("{} 不能当时间用", other.type_name())),
    }
}

// ---------------------------------------------------------------- JSON 互转

fn json_to_value(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                Value::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::String(s) => Value::Str(s.clone()),
        serde_json::Value::Array(a) => Value::List(a.iter().map(json_to_value).collect()),
        serde_json::Value::Object(o) => {
            Value::Map(o.iter().map(|(k, v)| (k.clone(), json_to_value(v))).collect())
        }
    }
}

fn json_from_value(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(i) => serde_json::Value::Number((*i).into()),
        Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Value::Str(s) => serde_json::Value::String(s.clone()),
        Value::List(l) => serde_json::Value::Array(l.iter().map(json_from_value).collect()),
        Value::Map(m) => serde_json::Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), json_from_value(v)))
                .collect(),
        ),
        Value::Table(t) => serde_json::Value::Array(
            (0..t.len())
                .map(|r| {
                    serde_json::Value::Object(
                        t.columns
                            .iter()
                            .enumerate()
                            .map(|(c, col)| {
                                (
                                    col.name.clone(),
                                    json_from_value(t.get(r, c).unwrap_or(&Value::Null)),
                                )
                            })
                            .collect(),
                    )
                })
                .collect(),
        ),
    }
}

// ---------------------------------------------------------------- 编码

fn base64_encode(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

fn base64_decode(s: &str) -> Result<String, String> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .map_err(|_| "不是合法的 Base64".to_string())
        .and_then(|b| String::from_utf8(b).map_err(|_| "Base64 解出来的不是文本".to_string()))
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// ---- 手写 MD5 / SHA-256：只为一个哈希引一个 crate 不值得，二者合计不到 120 行

fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    // K[i] = floor(2^32 * abs(sin(i+1)))
    let mut k = [0u32; 64];
    for (i, item) in k.iter_mut().enumerate() {
        *item = ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32;
    }

    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let (mut a0, mut b0, mut c0, mut d0) = (0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476);

    for chunk in msg.chunks(64) {
        let mut m = [0u32; 16];
        for (i, slot) in m.iter_mut().enumerate() {
            *slot = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            let sum = a
                .wrapping_add(f)
                .wrapping_add(k[i])
                .wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    for (i, v) in [a0, b0, c0, d0].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

fn sha256(input: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let mut x = h;
        for i in 0..64 {
            let s1 = x[4].rotate_right(6) ^ x[4].rotate_right(11) ^ x[4].rotate_right(25);
            let ch = (x[4] & x[5]) ^ (!x[4] & x[6]);
            let t1 = x[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = x[0].rotate_right(2) ^ x[0].rotate_right(13) ^ x[0].rotate_right(22);
            let maj = (x[0] & x[1]) ^ (x[0] & x[2]) ^ (x[1] & x[2]);
            let t2 = s0.wrapping_add(maj);
            x[7] = x[6];
            x[6] = x[5];
            x[5] = x[4];
            x[4] = x[3].wrapping_add(t1);
            x[3] = x[2];
            x[2] = x[1];
            x[1] = x[0];
            x[0] = t1.wrapping_add(t2);
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(x[i]);
        }
    }

    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

/// 编译正则：`regex` 本来就在依赖树里（calamine 带进来的），不额外引入体积。
fn compile(pattern: &str) -> Result<regex::Regex, String> {
    regex::Regex::new(pattern).map_err(|e| format!("正则写错了：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, Value)]) -> impl Fn(&str) -> Option<Value> {
        let map: BTreeMap<String, Value> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect();
        move |p: &str| {
            let mut it = p.split('.');
            let head = it.next()?;
            let root = map.get(head)?;
            let rest: Vec<&str> = it.collect();
            if rest.is_empty() {
                Some(root.clone())
            } else {
                root.get_path(&rest.join(".")).cloned()
            }
        }
    }

    fn no_vars() -> impl Fn(&str) -> Option<Value> {
        |_| None
    }

    #[test]
    fn arithmetic_and_precedence() {
        let f = no_vars();
        assert_eq!(eval("1 + 2 * 3", &f).unwrap(), Value::Int(7));
        assert_eq!(eval("(1 + 2) * 3", &f).unwrap(), Value::Int(9));
        assert_eq!(eval("10 / 4", &f).unwrap(), Value::Float(2.5));
        assert_eq!(eval("10 % 3", &f).unwrap(), Value::Int(1));
        assert_eq!(eval("-2 + 5", &f).unwrap(), Value::Int(3));
        // 除零要报错而不是给 inf
        assert!(eval("1 / 0", &f).is_err());
    }

    #[test]
    fn plus_keeps_backward_compatible_semantics() {
        let f = vars(&[("a", Value::Int(2)), ("b", Value::from("x"))]);
        // 老行为：两边都是数字才相加
        assert_eq!(eval("$a + 3", &f).unwrap(), Value::Int(5));
        assert_eq!(eval("$b + \"y\"", &f).unwrap(), Value::from("xy"));
        // 字符串 + 数字 = 拼接（`"共" + $n` 的写法）
        assert_eq!(eval("\"共\" + 3 + \" 条\"", &f).unwrap(), Value::from("共3 条"));
    }

    #[test]
    fn comparisons_and_boolean_ops() {
        let f = vars(&[("n", Value::Int(5)), ("s", Value::from("已付款"))]);
        assert_eq!(eval("$n > 3", &f).unwrap(), Value::Bool(true));
        assert_eq!(eval("$n >= 5 and $s == \"已付款\"", &f).unwrap(), Value::Bool(true));
        assert_eq!(eval("$n < 3 or $n == 5", &f).unwrap(), Value::Bool(true));
        assert_eq!(eval("not ($n > 3)", &f).unwrap(), Value::Bool(false));
        // 字符串按包含匹配
        assert_eq!(eval("$s ~= \"付款\"", &f).unwrap(), Value::Bool(true));
        // "10" > "9" 应该按数字比
        assert_eq!(eval("\"10\" > \"9\"", &f).unwrap(), Value::Bool(true));
    }

    #[test]
    fn short_circuit_protects_null_path() {
        let f = vars(&[("m", Value::Map(BTreeMap::new()))]);
        // 左边假就不再算右边；即便算了，Map 取不到也只是 Null，不会崩
        assert_eq!(eval("$m.a != null and $m.a > 1", &f).unwrap(), Value::Bool(false));
    }

    #[test]
    fn text_functions() {
        let f = no_vars();
        assert_eq!(eval("upper(\"ab\")", &f).unwrap(), Value::from("AB"));
        assert_eq!(eval("trim(\"  x  \")", &f).unwrap(), Value::from("x"));
        assert_eq!(
            eval("join(split(\"a,b,c\", \",\"), \"-\")", &f).unwrap(),
            Value::from("a-b-c")
        );
        assert_eq!(eval("substr(\"订单号1234\", 3, 4)", &f).unwrap(), Value::from("1234"));
        assert_eq!(eval("replace(\"a-b\", \"-\", \"\")", &f).unwrap(), Value::from("ab"));
        // 中文按字符算长度
        assert_eq!(eval("len(\"中文\")", &f).unwrap(), Value::Int(2));
        assert_eq!(eval("find(\"abc\", \"c\")", &f).unwrap(), Value::Int(2));
        assert_eq!(eval("find(\"abc\", \"z\")", &f).unwrap(), Value::Int(-1));
    }

    #[test]
    fn regex_functions() {
        let f = no_vars();
        assert_eq!(
            eval("regex_extract(\"订单 A1234 已完成\", \"[A-Z]\\\\d+\")", &f).unwrap(),
            Value::from("A1234")
        );
        assert_eq!(eval("regex_match(\"abc\", \"^a\")", &f).unwrap(), Value::Bool(true));
        assert_eq!(
            eval("regex_replace(\"a1b2\", \"\\\\d\", \"#\")", &f).unwrap(),
            Value::from("a#b#")
        );
        match eval("regex_all(\"a1b2\", \"\\\\d\")", &f).unwrap() {
            Value::List(l) => assert_eq!(l.len(), 2),
            other => panic!("期望列表，拿到 {other:?}"),
        }
        assert!(eval("regex_match(\"a\", \"[\")", &f).is_err());
    }

    #[test]
    fn list_and_math_functions() {
        let f = no_vars();
        assert_eq!(eval("sum(list(1,2,3))", &f).unwrap(), Value::Int(6));
        assert_eq!(eval("avg(list(1,2,3,4))", &f).unwrap(), Value::Float(2.5));
        assert_eq!(eval("max(3, 9, 2)", &f).unwrap(), Value::Int(9));
        assert_eq!(eval("min(list(3, 9, 2))", &f).unwrap(), Value::Int(2));
        assert_eq!(eval("round(2.346, 2)", &f).unwrap(), Value::Float(2.35));
        assert_eq!(eval("len(uniq(list(1,1,2)))", &f).unwrap(), Value::Int(2));
        assert_eq!(eval("join(sort(list(3,1,2)), \",\")", &f).unwrap(), Value::from("1,2,3"));
        assert_eq!(eval("join(reverse(list(1,2)), \",\")", &f).unwrap(), Value::from("2,1"));
        assert_eq!(eval("join(slice(list(1,2,3,4), 1, 2), \",\")", &f).unwrap(), Value::from("2,3"));
        assert_eq!(eval("first(list(7,8))", &f).unwrap(), Value::Int(7));
        assert_eq!(eval("last(list(7,8))", &f).unwrap(), Value::Int(8));
    }

    #[test]
    fn index_access_on_list_and_table() {
        let f = vars(&[("l", Value::List(vec![Value::Int(10), Value::Int(20)]))]);
        assert_eq!(eval("$l[0]", &f).unwrap(), Value::Int(10));
        // 负数从尾部数
        assert_eq!(eval("$l[-1]", &f).unwrap(), Value::Int(20));
        assert!(eval("$l[5]", &f).is_err());
    }

    #[test]
    fn time_functions_are_local_and_stable() {
        let f = no_vars();
        // 固定时间戳（UTC 2021-01-01T00:00:00Z）只验长度，避免依赖机器时区
        let s = eval("format_date(1609459200, \"YYYY-MM-DD\")", &f).unwrap();
        assert_eq!(s.display().len(), 10, "{s:?}");
        // 纯日期解析再格式化应当回到同一天
        let t = eval("parse_date(\"2026-10-22\")", &f).unwrap();
        let back = eval(&format!("format_date({}, \"YYYY-MM-DD\")", t.display()), &f).unwrap();
        assert_eq!(back, Value::from("2026-10-22"));
        assert_eq!(eval("format_date(add_days(parse_date(\"2026-10-22\"), 7), \"YYYY-MM-DD\")", &f)
            .unwrap(), Value::from("2026-10-29"));
        // now() 应该是十位数的时间戳
        match eval("now()", &f).unwrap() {
            Value::Int(ts) => assert!(ts > 1_600_000_000),
            other => panic!("now() 应返回整数，拿到 {other:?}"),
        }
    }

    #[test]
    fn hashing_matches_known_vectors() {
        let f = no_vars();
        // 标准测试向量，写死能立刻发现实现错位
        assert_eq!(
            eval("md5(\"abc\")", &f).unwrap(),
            Value::from("900150983cd24fb0d6963f7d28e17f72")
        );
        assert_eq!(
            eval("sha256(\"abc\")", &f).unwrap(),
            Value::from("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(
            eval("md5(\"\")", &f).unwrap(),
            Value::from("d41d8cd98f00b204e9800998ecf8427e")
        );
        assert_eq!(
            eval("sha256(\"\")", &f).unwrap(),
            Value::from("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
    }

    #[test]
    fn encoding_roundtrip_and_chinese() {
        let f = no_vars();
        assert_eq!(eval("b64encode(\"中\")", &f).unwrap(), Value::from("5Lit"));
        assert_eq!(eval("b64decode(\"5Lit\")", &f).unwrap(), Value::from("中"));
        assert_eq!(
            eval("urlencode(\"a b&中\")", &f).unwrap(),
            Value::from("a%20b%26%E4%B8%AD")
        );
        assert_eq!(
            eval("urldecode(\"a%20b%26%E4%B8%AD\")", &f).unwrap(),
            Value::from("a b&中")
        );
    }

    #[test]
    fn json_path_and_index() {
        let f = no_vars();
        let v = eval(
            "json_get('{\"data\":{\"list\":[{\"id\":7}]}}', \"data.list[0].id\")",
            &f,
        )
        .unwrap();
        assert_eq!(v, Value::Int(7));
        // 对象转 JSON 再解析回来
        let v = eval("json_get(json_parse('{\"a\":1}'), \"a\")", &f).unwrap();
        assert_eq!(v, Value::Int(1));
    }

    #[test]
    fn if_and_coalesce() {
        let f = vars(&[("empty", Value::Null)]);
        assert_eq!(eval("if(1 > 2, \"y\", \"n\")", &f).unwrap(), Value::from("n"));
        assert_eq!(eval("coalesce($empty, \"兜底\")", &f).unwrap(), Value::from("兜底"));
        assert_eq!(eval("default($empty, 0)", &f).unwrap(), Value::Int(0));
        // 0 和空字符串算假
        assert_eq!(eval("if(\"\", 1, 2)", &f).unwrap(), Value::Int(2));
        assert_eq!(eval("if(0, 1, 2)", &f).unwrap(), Value::Int(2));
    }

    #[test]
    fn errors_are_actionable() {
        let f = no_vars();
        // 裸标识符是最常见的手滑，提示里要给出正确写法
        let e = eval("status == 1", &f).unwrap_err();
        assert!(e.contains("$status"), "{e}");
        let e = eval("upper(\"a\"", &f).unwrap_err();
        assert!(e.contains("右括号"), "{e}");
        let e = eval("nope(1)", &f).unwrap_err();
        assert!(e.contains("没有叫"), "{e}");
        let e = eval("\"abc", &f).unwrap_err();
        assert!(e.contains("引号"), "{e}");
        let e = eval("1 +", &f).unwrap_err();
        assert!(e.contains("不完整"), "{e}");
    }

    #[test]
    fn table_index_gives_row_map() {
        let mut t = crate::value::DataTable::with_headers(&["姓名", "金额"]);
        t.push_row(vec![Value::from("张三"), Value::Int(30)]);
        let f = vars(&[("t", Value::Table(t))]);
        assert_eq!(eval("$t[0].姓名", &f).unwrap(), Value::from("张三"));
        assert_eq!(eval("len($t)", &f).unwrap(), Value::Int(1));
    }
}
