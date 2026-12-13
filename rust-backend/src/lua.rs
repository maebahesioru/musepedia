// Lua subset interpreter (port of server/src/luaSubset.ts).
// Tree-walking, no eval. Limits: steps/time/output/string/table/depth.
// Included into main.rs via include!.
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
enum LVal {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    Table(Rc<RefCell<LTable>>),
    Func(Rc<LFunc>),
}
#[derive(Clone, PartialEq, Eq, Hash)]
enum LKey { Str(String), Num(u64), Bool(bool) }
struct LTable {
    map: HashMap<LKey, LVal>,
    order: Vec<LKey>,
    metatable: Option<Rc<RefCell<LTable>>>,
}
impl LTable {
    fn new() -> Self { Self { map: HashMap::new(), order: Vec::new(), metatable: None } }
    fn key_of(v: &LVal) -> Option<LKey> {
        match v {
            LVal::Str(s) => Some(LKey::Str(s.clone())),
            LVal::Num(n) => {
                if n.is_nan() { None } else { Some(LKey::Num(n.to_bits())) }
            }
            LVal::Bool(b) => Some(LKey::Bool(*b)),
            _ => None,
        }
    }
    fn get(&self, v: &LVal) -> LVal {
        match Self::key_of(v) {
            Some(k) => self.map.get(&k).cloned().unwrap_or(LVal::Nil),
            None => LVal::Nil,
        }
    }
    fn set(&mut self, k: &LVal, v: LVal) -> Result<(), LuaErr> {
        let Some(key) = Self::key_of(k) else {
            return Err(lua_err("runtime_error",
                "table index is nil or an unsupported type (only string/number/boolean keys)"));
        };
        if matches!(v, LVal::Nil) {
            if self.map.remove(&key).is_some() {
                self.order.retain(|x| x != &key);
            }
        } else {
            if !self.map.contains_key(&key) {
                if self.map.len() >= 10_000 {
                    return Err(lua_err("table_limit", "table size limit exceeded"));
                }
                self.order.push(key.clone());
            }
            self.map.insert(key, v);
        }
        Ok(())
    }
    fn len_border(&self) -> i64 {
        let mut n = 0i64;
        while !matches!(self.get(&LVal::Num((n + 1) as f64)), LVal::Nil) { n += 1; }
        n
    }
}
struct LFunc {
    params: Vec<String>,
    vararg: bool,
    body: Rc<Vec<LStmt>>,
    env: LEnv,
    builtin: Option<&'static str>,
    upvalues: Vec<LVal>,
}
impl LFunc {
    fn builtin(name: &'static str) -> LVal {
        LVal::Func(Rc::new(LFunc {
            params: Vec::new(), vararg: true, body: Rc::new(Vec::new()),
            env: Rc::new(RefCell::new(LScope { vars: HashMap::new(), parent: None })),
            builtin: Some(name), upvalues: Vec::new(),
        }))
    }
    fn builtin_up(name: &'static str, upvalues: Vec<LVal>) -> LVal {
        LVal::Func(Rc::new(LFunc {
            params: Vec::new(), vararg: true, body: Rc::new(Vec::new()),
            env: Rc::new(RefCell::new(LScope { vars: HashMap::new(), parent: None })),
            builtin: Some(name), upvalues,
        }))
    }
}
struct LScope {
    vars: HashMap<String, LVal>,
    parent: Option<LEnv>,
}
type LEnv = Rc<RefCell<LScope>>;
fn env_child(parent: &LEnv) -> LEnv {
    Rc::new(RefCell::new(LScope { vars: HashMap::new(), parent: Some(parent.clone()) }))
}
fn env_get(env: &LEnv, name: &str) -> Option<LVal> {
    let (value, parent) = {
        let scope = env.borrow();
        (scope.vars.get(name).cloned(), scope.parent.clone())
    };
    match value {
        Some(v) => Some(v),
        None => parent.and_then(|p| env_get(&p, name)),
    }
}
fn env_set(env: &LEnv, name: &str, value: LVal) -> bool {
    {
        let mut scope = env.borrow_mut();
        if scope.vars.contains_key(name) {
            scope.vars.insert(name.to_string(), value);
            return true;
        }
    }
    let parent = env.borrow().parent.clone();
    match parent {
        Some(p) => env_set(&p, name, value),
        None => false,
    }
}
#[derive(Debug, Clone)]
struct LuaErr { code: &'static str, msg: String }
fn lua_err(code: &'static str, msg: impl Into<String>) -> LuaErr {
    LuaErr { code, msg: msg.into() }
}
type LR<T> = Result<T, LuaErr>;
enum Flow { Normal, Break, Return(Vec<LVal>) }

/* ---------------- lexer ---------------- */
#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Name(String), Num(f64), Str(String), Sym(&'static str), Eof,
}
fn lua_lex(src: &str) -> LR<Vec<Tok>> {
    let chars: Vec<char> = src.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0usize;
    let long_bracket = |chars: &[char], at: usize| -> Option<(usize, usize)> {
        // at points at '['; returns (level, content_start)
        if chars.get(at) != Some(&'[') { return None; }
        let mut j = at + 1;
        let mut level = 0;
        while chars.get(j) == Some(&'=') { level += 1; j += 1; }
        if chars.get(j) == Some(&'[') { Some((level, j + 1)) } else { None }
    };
    let read_long = |chars: &[char], level: usize, start: usize| -> LR<(String, usize)> {
        let mut j = start;
        if chars.get(j) == Some(&'\n') { j += 1; }
        let content_start = j;
        while j < chars.len() {
            if chars[j] == ']' {
                let mut k = j + 1;
                let mut lv = 0;
                while chars.get(k) == Some(&'=') { lv += 1; k += 1; }
                if lv == level && chars.get(k) == Some(&']') {
                    return Ok((chars[content_start..j].iter().collect(), k + 1));
                }
            }
            j += 1;
        }
        Err(lua_err("syntax_error", "unfinished long string/comment"))
    };
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() { i += 1; continue; }
        if c == '-' && chars.get(i + 1) == Some(&'-') {
            if let Some((level, start)) = long_bracket(&chars, i + 2) {
                let (_, next) = read_long(&chars, level, start)?;
                i = next;
            } else {
                while i < chars.len() && chars[i] != '\n' { i += 1; }
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') { i += 1; }
            toks.push(Tok::Name(chars[start..i].iter().collect()));
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).map(|d| d.is_ascii_digit()).unwrap_or(false)) {
            let start = i;
            if c == '0' && matches!(chars.get(i + 1), Some('x') | Some('X')) {
                i += 2;
                while i < chars.len() && chars[i].is_ascii_hexdigit() { i += 1; }
                let text: String = chars[start + 2..i].iter().collect();
                let v = i64::from_str_radix(&text, 16).unwrap_or(0) as f64;
                toks.push(Tok::Num(v));
                continue;
            }
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                if chars[i] == '.' && chars.get(i + 1) == Some(&'.') { break; }
                i += 1;
            }
            if matches!(chars.get(i), Some('e') | Some('E')) {
                i += 1;
                if matches!(chars.get(i), Some('+') | Some('-')) { i += 1; }
                while i < chars.len() && chars[i].is_ascii_digit() { i += 1; }
            }
            let text: String = chars[start..i].iter().collect();
            toks.push(Tok::Num(text.parse().unwrap_or(0.0)));
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            let mut out = String::new();
            loop {
                let Some(&ch) = chars.get(i) else {
                    return Err(lua_err("syntax_error", "unfinished string"));
                };
                if ch == quote { i += 1; break; }
                if ch == '\n' { return Err(lua_err("syntax_error", "unfinished string")); }
                if ch == '\\' {
                    i += 1;
                    let Some(&e) = chars.get(i) else {
                        return Err(lua_err("syntax_error", "unfinished string escape"));
                    };
                    match e {
                        'n' => { out.push('\n'); i += 1; }
                        't' => { out.push('\t'); i += 1; }
                        'r' => { out.push('\r'); i += 1; }
                        'a' => { out.push('\u{7}'); i += 1; }
                        'b' => { out.push('\u{8}'); i += 1; }
                        'f' => { out.push('\u{c}'); i += 1; }
                        'v' => { out.push('\u{b}'); i += 1; }
                        '\\' => { out.push('\\'); i += 1; }
                        '"' => { out.push('"'); i += 1; }
                        '\'' => { out.push('\''); i += 1; }
                        '\n' => { out.push('\n'); i += 1; }
                        'x' => {
                            let hex: String = chars[i + 1..(i + 3).min(chars.len())].iter().collect();
                            let v = u8::from_str_radix(&hex, 16).unwrap_or(0);
                            out.push(v as char);
                            i += 3;
                        }
                        'u' => {
                            // \u{XXXX}
                            let mut j = i + 1;
                            if chars.get(j) == Some(&'{') {
                                j += 1;
                                let start = j;
                                while j < chars.len() && chars[j] != '}' { j += 1; }
                                let hex: String = chars[start..j].iter().collect();
                                let v = u32::from_str_radix(&hex, 16).unwrap_or(0xfffd);
                                out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                                i = j + 1;
                            } else { i += 1; }
                        }
                        'z' => {
                            i += 1;
                            while i < chars.len() && chars[i].is_whitespace() { i += 1; }
                        }
                        d if d.is_ascii_digit() => {
                            let mut j = i;
                            let mut text = String::new();
                            while j < chars.len() && text.len() < 3 && chars[j].is_ascii_digit() {
                                text.push(chars[j]);
                                j += 1;
                            }
                            let v: u32 = text.parse().unwrap_or(0);
                            out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                            i = j;
                        }
                        other => { out.push(other); i += 1; }
                    }
                    continue;
                }
                out.push(ch);
                i += 1;
            }
            toks.push(Tok::Str(out));
            continue;
        }
        if c == '[' {
            if let Some((level, start)) = long_bracket(&chars, i) {
                let (text, next) = read_long(&chars, level, start)?;
                toks.push(Tok::Str(text));
                i = next;
                continue;
            }
        }
        let three: String = chars[i..(i + 3).min(chars.len())].iter().collect();
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        if three == "..." { toks.push(Tok::Sym("...")); i += 3; continue; }
        let sym2 = match two.as_str() {
            ".." => Some(".."), "==" => Some("=="), "~=" => Some("~="),
            "<=" => Some("<="), ">=" => Some(">="), "//" => Some("//"),
            "<<" => Some("<<"), ">>" => Some(">>"), "::" => Some("::"),
            _ => None,
        };
        if let Some(s) = sym2 { toks.push(Tok::Sym(s)); i += 2; continue; }
        let sym1 = match c {
            '+' => "+", '-' => "-", '*' => "*", '/' => "/", '%' => "%", '^' => "^",
            '#' => "#", '&' => "&", '|' => "|", '~' => "~", '<' => "<", '>' => ">",
            '=' => "=", '(' => "(", ')' => ")", '{' => "{", '}' => "}", '[' => "[",
            ']' => "]", ';' => ";", ':' => ":", ',' => ",", '.' => ".",
            _ => return Err(lua_err("syntax_error", format!("unexpected character '{c}'"))),
        };
        toks.push(Tok::Sym(sym1));
        i += 1;
    }
    toks.push(Tok::Eof);
    Ok(toks)
}

/* ---------------- AST + parser ---------------- */
#[derive(Clone)]
enum LExpr {
    Nil, Bool(bool), Num(f64), Str(String), Vararg,
    Name(String),
    Index(Box<LExpr>, Box<LExpr>),
    Call(Box<LExpr>, Vec<LExpr>),
    MethodCall(Box<LExpr>, String, Vec<LExpr>),
    Func(Vec<String>, bool, Rc<Vec<LStmt>>),
    Table(Vec<(Option<LExpr>, LExpr)>),
    Bin(&'static str, Box<LExpr>, Box<LExpr>),
    Un(&'static str, Box<LExpr>),
}
#[derive(Clone)]
enum LStmt {
    Do(Vec<LStmt>),
    While(LExpr, Vec<LStmt>),
    Repeat(Vec<LStmt>, LExpr),
    If(Vec<(LExpr, Vec<LStmt>)>, Option<Vec<LStmt>>),
    ForNum(String, LExpr, LExpr, Option<LExpr>, Vec<LStmt>),
    ForGen(Vec<String>, Vec<LExpr>, Vec<LStmt>),
    LocalFunc(String, Vec<String>, bool, Rc<Vec<LStmt>>),
    Local(Vec<String>, Vec<LExpr>),
    Assign(Vec<LExpr>, Vec<LExpr>),
    CallStmt(LExpr),
    Return(Vec<LExpr>),
    Break,
}
struct LParser { toks: Vec<Tok>, pos: usize }
const LUA_KEYWORDS: [&str; 21] = ["and", "break", "do", "else", "elseif", "end", "false",
    "for", "function", "goto", "if", "in", "local", "nil", "not", "or", "repeat",
    "return", "then", "true", "until"];
impl LParser {
    fn peek(&self) -> &Tok { &self.toks[self.pos.min(self.toks.len() - 1)] }
    fn next(&mut self) -> Tok {
        let t = self.peek().clone();
        if self.pos < self.toks.len() - 1 { self.pos += 1; }
        t
    }
    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Tok::Name(n) if n == kw)
    }
    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) { self.pos += 1; true } else { false }
    }
    fn expect_kw(&mut self, kw: &str) -> LR<()> {
        if self.eat_kw(kw) { Ok(()) }
        else { Err(lua_err("syntax_error", format!("'{kw}' expected near {:?}", self.peek()))) }
    }
    fn is_sym(&self, s: &str) -> bool { matches!(self.peek(), Tok::Sym(v) if *v == s) }
    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) { self.pos += 1; true } else { false }
    }
    fn expect_sym(&mut self, s: &str) -> LR<()> {
        if self.eat_sym(s) { Ok(()) }
        else { Err(lua_err("syntax_error", format!("'{s}' expected near {:?}", self.peek()))) }
    }
    fn expect_name(&mut self) -> LR<String> {
        match self.next() {
            Tok::Name(n) if !LUA_KEYWORDS.contains(&n.as_str()) && n != "while" => Ok(n),
            other => Err(lua_err("syntax_error", format!("name expected near {other:?}"))),
        }
    }
    fn parse_block(&mut self) -> LR<Vec<LStmt>> {
        let mut stmts = Vec::new();
        loop {
            match self.peek() {
                Tok::Eof => break,
                Tok::Name(n) if ["end", "else", "elseif", "until"].contains(&n.as_str()) => break,
                _ => {}
            }
            if self.eat_sym(";") { continue; }
            if self.is_kw("return") {
                self.pos += 1;
                let mut values = Vec::new();
                let follows = matches!(self.peek(), Tok::Eof)
                    || matches!(self.peek(), Tok::Name(n) if ["end","else","elseif","until"].contains(&n.as_str()))
                    || self.is_sym(";");
                if !follows { values = self.parse_explist()?; }
                self.eat_sym(";");
                stmts.push(LStmt::Return(values));
                break;
            }
            stmts.push(self.parse_stmt()?);
        }
        Ok(stmts)
    }
    fn parse_stmt(&mut self) -> LR<LStmt> {
        if self.eat_kw("do") {
            let body = self.parse_block()?;
            self.expect_kw("end")?;
            return Ok(LStmt::Do(body));
        }
        if self.eat_kw("while") {
            let cond = self.parse_expr()?;
            self.expect_kw("do")?;
            let body = self.parse_block()?;
            self.expect_kw("end")?;
            return Ok(LStmt::While(cond, body));
        }
        if self.eat_kw("repeat") {
            let body = self.parse_block()?;
            self.expect_kw("until")?;
            let cond = self.parse_expr()?;
            return Ok(LStmt::Repeat(body, cond));
        }
        if self.eat_kw("if") {
            let mut branches = Vec::new();
            let cond = self.parse_expr()?;
            self.expect_kw("then")?;
            branches.push((cond, self.parse_block()?));
            while self.eat_kw("elseif") {
                let c = self.parse_expr()?;
                self.expect_kw("then")?;
                branches.push((c, self.parse_block()?));
            }
            let else_body = if self.eat_kw("else") { Some(self.parse_block()?) } else { None };
            self.expect_kw("end")?;
            return Ok(LStmt::If(branches, else_body));
        }
        if self.eat_kw("for") {
            let first = self.expect_name()?;
            if self.eat_sym("=") {
                let start = self.parse_expr()?;
                self.expect_sym(",")?;
                let stop = self.parse_expr()?;
                let step = if self.eat_sym(",") { Some(self.parse_expr()?) } else { None };
                self.expect_kw("do")?;
                let body = self.parse_block()?;
                self.expect_kw("end")?;
                return Ok(LStmt::ForNum(first, start, stop, step, body));
            }
            let mut names = vec![first];
            while self.eat_sym(",") { names.push(self.expect_name()?); }
            self.expect_kw("in")?;
            let exprs = self.parse_explist()?;
            self.expect_kw("do")?;
            let body = self.parse_block()?;
            self.expect_kw("end")?;
            return Ok(LStmt::ForGen(names, exprs, body));
        }
        if self.eat_kw("function") {
            // function a.b.c:m(...) end  ==  a.b.c.m = function(self, ...) end
            let mut target = LExpr::Name(self.expect_name()?);
            let mut is_method = false;
            loop {
                if self.eat_sym(".") {
                    let field = self.expect_name()?;
                    target = LExpr::Index(Box::new(target), Box::new(LExpr::Str(field)));
                } else if self.eat_sym(":") {
                    let field = self.expect_name()?;
                    target = LExpr::Index(Box::new(target), Box::new(LExpr::Str(field)));
                    is_method = true;
                    break;
                } else { break; }
            }
            let (mut params, vararg, body) = self.parse_func_body()?;
            if is_method { params.insert(0, "self".to_string()); }
            return Ok(LStmt::Assign(vec![target],
                vec![LExpr::Func(params, vararg, body)]));
        }
        if self.eat_kw("local") {
            if self.eat_kw("function") {
                let name = self.expect_name()?;
                let (params, vararg, body) = self.parse_func_body()?;
                return Ok(LStmt::LocalFunc(name, params, vararg, body));
            }
            let mut names = vec![self.expect_name()?];
            while self.eat_sym(",") { names.push(self.expect_name()?); }
            let values = if self.eat_sym("=") { self.parse_explist()? } else { Vec::new() };
            return Ok(LStmt::Local(names, values));
        }
        if self.eat_kw("break") { return Ok(LStmt::Break); }
        // assignment or call statement
        let first = self.parse_prefix_expr()?;
        if self.is_sym("=") || self.is_sym(",") {
            let mut targets = vec![first];
            while self.eat_sym(",") { targets.push(self.parse_prefix_expr()?); }
            self.expect_sym("=")?;
            let values = self.parse_explist()?;
            return Ok(LStmt::Assign(targets, values));
        }
        match first {
            LExpr::Call(..) | LExpr::MethodCall(..) => Ok(LStmt::CallStmt(first)),
            _ => Err(lua_err("syntax_error", "syntax error: expected assignment or function call")),
        }
    }
    fn parse_func_body(&mut self) -> LR<(Vec<String>, bool, Rc<Vec<LStmt>>)> {
        self.expect_sym("(")?;
        let mut params = Vec::new();
        let mut vararg = false;
        if !self.is_sym(")") {
            loop {
                if self.eat_sym("...") { vararg = true; break; }
                params.push(self.expect_name()?);
                if !self.eat_sym(",") { break; }
            }
        }
        self.expect_sym(")")?;
        let body = self.parse_block()?;
        self.expect_kw("end")?;
        Ok((params, vararg, Rc::new(body)))
    }
    fn parse_explist(&mut self) -> LR<Vec<LExpr>> {
        let mut out = vec![self.parse_expr()?];
        while self.eat_sym(",") { out.push(self.parse_expr()?); }
        Ok(out)
    }
    fn parse_expr(&mut self) -> LR<LExpr> { self.parse_bin(0) }
    fn bin_op(&self) -> Option<(&'static str, u8, bool)> {
        // (op, precedence, right_assoc)
        match self.peek() {
            Tok::Name(n) if n == "or" => Some(("or", 1, false)),
            Tok::Name(n) if n == "and" => Some(("and", 2, false)),
            Tok::Sym(s) => match *s {
                "<" => Some(("<", 3, false)), ">" => Some((">", 3, false)),
                "<=" => Some(("<=", 3, false)), ">=" => Some((">=", 3, false)),
                "~=" => Some(("~=", 3, false)), "==" => Some(("==", 3, false)),
                "|" => Some(("|", 4, false)), "~" => Some(("~", 5, false)),
                "&" => Some(("&", 6, false)), "<<" => Some(("<<", 7, false)),
                ">>" => Some((">>", 7, false)), ".." => Some(("..", 8, true)),
                "+" => Some(("+", 9, false)), "-" => Some(("-", 9, false)),
                "*" => Some(("*", 10, false)), "/" => Some(("/", 10, false)),
                "//" => Some(("//", 10, false)), "%" => Some(("%", 10, false)),
                "^" => Some(("^", 12, true)),
                _ => None,
            },
            _ => None,
        }
    }
    fn parse_bin(&mut self, min_prec: u8) -> LR<LExpr> {
        let mut lhs = self.parse_unary()?;
        loop {
            let Some((op, prec, right)) = self.bin_op() else { break };
            if prec < min_prec { break; }
            self.pos += 1;
            let rhs = self.parse_bin(if right { prec } else { prec + 1 })?;
            lhs = LExpr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }
    fn parse_unary(&mut self) -> LR<LExpr> {
        if self.eat_kw("not") {
            return Ok(LExpr::Un("not", Box::new(self.parse_bin(11)?)));
        }
        if self.eat_sym("-") {
            return Ok(LExpr::Un("-", Box::new(self.parse_bin(11)?)));
        }
        if self.eat_sym("#") {
            return Ok(LExpr::Un("#", Box::new(self.parse_bin(11)?)));
        }
        if self.eat_sym("~") {
            return Ok(LExpr::Un("~", Box::new(self.parse_bin(11)?)));
        }
        self.parse_simple_expr()
    }
    fn parse_simple_expr(&mut self) -> LR<LExpr> {
        match self.peek().clone() {
            Tok::Name(n) if n == "nil" => { self.pos += 1; Ok(LExpr::Nil) }
            Tok::Name(n) if n == "true" => { self.pos += 1; Ok(LExpr::Bool(true)) }
            Tok::Name(n) if n == "false" => { self.pos += 1; Ok(LExpr::Bool(false)) }
            Tok::Num(v) => { self.pos += 1; Ok(LExpr::Num(v)) }
            Tok::Str(s) => { self.pos += 1; Ok(LExpr::Str(s)) }
            Tok::Sym("...") => { self.pos += 1; Ok(LExpr::Vararg) }
            Tok::Name(n) if n == "function" => {
                self.pos += 1;
                let (params, vararg, body) = self.parse_func_body()?;
                Ok(LExpr::Func(params, vararg, body))
            }
            Tok::Sym("{") => self.parse_table(),
            _ => self.parse_prefix_expr(),
        }
    }
    fn parse_table(&mut self) -> LR<LExpr> {
        self.expect_sym("{")?;
        let mut fields: Vec<(Option<LExpr>, LExpr)> = Vec::new();
        loop {
            if self.eat_sym("}") { break; }
            if self.is_sym("[") {
                self.pos += 1;
                let key = self.parse_expr()?;
                self.expect_sym("]")?;
                self.expect_sym("=")?;
                let value = self.parse_expr()?;
                fields.push((Some(key), value));
            } else if matches!(self.peek(), Tok::Name(n) if !LUA_KEYWORDS.contains(&n.as_str()))
                && matches!(self.toks.get(self.pos + 1), Some(Tok::Sym("="))) {
                let name = self.expect_name()?;
                self.expect_sym("=")?;
                let value = self.parse_expr()?;
                fields.push((Some(LExpr::Str(name)), value));
            } else {
                let value = self.parse_expr()?;
                fields.push((None, value));
            }
            if !(self.eat_sym(",") || self.eat_sym(";")) {
                self.expect_sym("}")?;
                break;
            }
        }
        Ok(LExpr::Table(fields))
    }
    fn parse_prefix_expr(&mut self) -> LR<LExpr> {
        let mut expr = match self.peek().clone() {
            Tok::Name(n) if !LUA_KEYWORDS.contains(&n.as_str()) => {
                self.pos += 1;
                LExpr::Name(n)
            }
            Tok::Sym("(") => {
                self.pos += 1;
                let inner = self.parse_expr()?;
                self.expect_sym(")")?;
                inner
            }
            other => return Err(lua_err("syntax_error", format!("unexpected token {other:?}"))),
        };
        loop {
            if self.eat_sym(".") {
                let field = self.expect_name()?;
                expr = LExpr::Index(Box::new(expr), Box::new(LExpr::Str(field)));
            } else if self.is_sym("[") {
                self.pos += 1;
                let key = self.parse_expr()?;
                self.expect_sym("]")?;
                expr = LExpr::Index(Box::new(expr), Box::new(key));
            } else if self.eat_sym(":") {
                let method = self.expect_name()?;
                let args = self.parse_call_args()?;
                expr = LExpr::MethodCall(Box::new(expr), method, args);
            } else if self.is_sym("(") || matches!(self.peek(), Tok::Str(_)) || self.is_sym("{") {
                let args = self.parse_call_args()?;
                expr = LExpr::Call(Box::new(expr), args);
            } else { break; }
        }
        Ok(expr)
    }
    fn parse_call_args(&mut self) -> LR<Vec<LExpr>> {
        if self.eat_sym("(") {
            if self.eat_sym(")") { return Ok(Vec::new()); }
            let args = self.parse_explist()?;
            self.expect_sym(")")?;
            return Ok(args);
        }
        match self.peek().clone() {
            Tok::Str(s) => { self.pos += 1; Ok(vec![LExpr::Str(s)]) }
            Tok::Sym("{") => Ok(vec![self.parse_table()?]),
            other => Err(lua_err("syntax_error", format!("function arguments expected near {other:?}"))),
        }
    }
}
fn lua_parse(src: &str) -> LR<Vec<LStmt>> {
    if src.chars().count() > 30_000 {
        return Err(lua_err("source_limit", "module source exceeds 30000 characters"));
    }
    let toks = lua_lex(src)?;
    let mut parser = LParser { toks, pos: 0 };
    let body = parser.parse_block()?;
    if !matches!(parser.peek(), Tok::Eof) {
        return Err(lua_err("syntax_error", format!("unexpected token {:?}", parser.peek())));
    }
    Ok(body)
}

/* ---------------- interpreter ---------------- */
struct Interp {
    steps: u64,
    started: Instant,
    depth: usize,
    prints: Vec<String>,
    globals: LEnv,
    frame_args: Rc<RefCell<LTable>>,
    parent_args: Option<Rc<RefCell<LTable>>>,
    title: String,
    language: String,
    rand_state: u64,
}
fn lua_truthy(v: &LVal) -> bool {
    !matches!(v, LVal::Nil | LVal::Bool(false))
}
fn lua_type_name(v: &LVal) -> &'static str {
    match v {
        LVal::Nil => "nil", LVal::Bool(_) => "boolean", LVal::Num(_) => "number",
        LVal::Str(_) => "string", LVal::Table(_) => "table", LVal::Func(_) => "function",
    }
}
fn lua_num_str(n: f64) -> String {
    if n.is_nan() { return "nan".to_string(); }
    if n.is_infinite() { return if n > 0.0 { "inf".into() } else { "-inf".into() }; }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    let s = format!("{n:.14e}");
    // %.14g-ish: trim mantissa zeros, choose fixed for moderate exponents
    if let Some((mant, exp)) = s.split_once('e') {
        let exp: i32 = exp.parse().unwrap_or(0);
        if (-4..15).contains(&exp) {
            let fixed = format!("{n:.10}");
            let fixed = fixed.trim_end_matches('0').trim_end_matches('.').to_string();
            return fixed;
        }
        let mant = mant.trim_end_matches('0').trim_end_matches('.');
        return format!("{mant}e{exp:+03}");
    }
    s
}
fn lua_tostring_plain(v: &LVal) -> String {
    match v {
        LVal::Nil => "nil".into(),
        LVal::Bool(b) => b.to_string(),
        LVal::Num(n) => lua_num_str(*n),
        LVal::Str(s) => s.clone(),
        LVal::Table(t) => format!("table: {:p}", Rc::as_ptr(t)),
        LVal::Func(f) => format!("function: {:p}", Rc::as_ptr(f)),
    }
}
fn lua_to_number(v: &LVal) -> Option<f64> {
    match v {
        LVal::Num(n) => Some(*n),
        LVal::Str(s) => {
            let t = s.trim();
            if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                return i64::from_str_radix(hex, 16).ok().map(|v| v as f64);
            }
            t.parse::<f64>().ok()
        }
        _ => None,
    }
}
impl Interp {
    fn new(title: &str, language: &str) -> Self {
        let globals: LEnv = Rc::new(RefCell::new(LScope { vars: HashMap::new(), parent: None }));
        let mut interp = Interp {
            steps: 0, started: Instant::now(), depth: 0, prints: Vec::new(),
            globals: globals.clone(),
            frame_args: Rc::new(RefCell::new(LTable::new())),
            parent_args: None, title: title.to_string(), language: language.to_string(),
            rand_state: (Utc::now().timestamp_millis() as u64) ^ 0x9e3779b97f4a7c15,
        };
        interp.install_globals();
        interp
    }
    fn tick(&mut self) -> LR<()> {
        self.steps += 1;
        if self.steps > 100_000 {
            return Err(lua_err("step_limit", "step limit exceeded (100000)"));
        }
        if self.steps % 1024 == 0 && self.started.elapsed() > Duration::from_millis(500) {
            return Err(lua_err("time_limit", "time limit exceeded (500ms)"));
        }
        Ok(())
    }
    fn check_string(&self, s: &str) -> LR<()> {
        if s.chars().count() > 50_000 {
            return Err(lua_err("string_limit", "string size limit exceeded"));
        }
        Ok(())
    }
    fn metatable_of(&self, v: &LVal) -> Option<Rc<RefCell<LTable>>> {
        match v {
            LVal::Table(t) => t.borrow().metatable.clone(),
            _ => None,
        }
    }
    fn meta_field(&self, v: &LVal, field: &str) -> LVal {
        match self.metatable_of(v) {
            Some(mt) => mt.borrow().get(&LVal::Str(field.to_string())),
            None => LVal::Nil,
        }
    }
    fn index(&mut self, obj: &LVal, key: &LVal) -> LR<LVal> {
        self.tick()?;
        match obj {
            LVal::Table(t) => {
                let value = t.borrow().get(key);
                if !matches!(value, LVal::Nil) { return Ok(value); }
                let meta = self.meta_field(obj, "__index");
                match meta {
                    LVal::Table(_) => self.index(&meta, key),
                    LVal::Func(_) => {
                        let out = self.call_value(&meta, vec![obj.clone(), key.clone()])?;
                        Ok(out.into_iter().next().unwrap_or(LVal::Nil))
                    }
                    _ => Ok(LVal::Nil),
                }
            }
            LVal::Str(_) => {
                if let LVal::Str(name) = key {
                    let id = string_lib_id(name);
                    if let Some(id) = id { return Ok(LFunc::builtin(id)); }
                }
                Ok(LVal::Nil)
            }
            _ => Err(lua_err("runtime_error",
                format!("attempt to index a {} value", lua_type_name(obj)))),
        }
    }
    fn newindex(&mut self, obj: &LVal, key: &LVal, value: LVal) -> LR<()> {
        self.tick()?;
        match obj {
            LVal::Table(t) => {
                let existing = t.borrow().get(key);
                if matches!(existing, LVal::Nil) {
                    let meta = self.meta_field(obj, "__newindex");
                    match meta {
                        LVal::Table(_) => return self.newindex(&meta, key, value),
                        LVal::Func(_) => {
                            self.call_value(&meta, vec![obj.clone(), key.clone(), value])?;
                            return Ok(());
                        }
                        _ => {}
                    }
                }
                t.borrow_mut().set(key, value)
            }
            _ => Err(lua_err("runtime_error",
                format!("attempt to index a {} value", lua_type_name(obj)))),
        }
    }
    fn call_value(&mut self, func: &LVal, args: Vec<LVal>) -> LR<Vec<LVal>> {
        self.tick()?;
        match func {
            LVal::Func(f) => {
                if self.depth >= 50 {
                    return Err(lua_err("depth_limit", "call depth limit exceeded"));
                }
                if let Some(id) = f.builtin {
                    self.depth += 1;
                    let result = self.call_builtin(id, &f.upvalues, args);
                    self.depth -= 1;
                    return result;
                }
                let scope = env_child(&f.env);
                {
                    let mut s = scope.borrow_mut();
                    for (i, param) in f.params.iter().enumerate() {
                        s.vars.insert(param.clone(),
                            args.get(i).cloned().unwrap_or(LVal::Nil));
                    }
                    let varargs: Vec<LVal> = if args.len() > f.params.len() {
                        args[f.params.len()..].to_vec()
                    } else { Vec::new() };
                    s.vars.insert("\0vararg".to_string(),
                        LVal::Table(Rc::new(RefCell::new(array_table(varargs)))));
                }
                self.depth += 1;
                let result = self.exec_block(&f.body, &scope);
                self.depth -= 1;
                match result? {
                    Flow::Return(values) => Ok(values),
                    _ => Ok(Vec::new()),
                }
            }
            LVal::Table(_) => {
                let meta = self.meta_field(func, "__call");
                if matches!(meta, LVal::Func(_)) {
                    let mut full = vec![func.clone()];
                    full.extend(args);
                    return self.call_value(&meta, full);
                }
                Err(lua_err("runtime_error", "attempt to call a table value"))
            }
            _ => Err(lua_err("runtime_error",
                format!("attempt to call a {} value", lua_type_name(func)))),
        }
    }
    fn exec_block(&mut self, stmts: &[LStmt], env: &LEnv) -> LR<Flow> {
        for stmt in stmts {
            match self.exec_stmt(stmt, env)? {
                Flow::Normal => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal)
    }
    fn exec_stmt(&mut self, stmt: &LStmt, env: &LEnv) -> LR<Flow> {
        self.tick()?;
        match stmt {
            LStmt::Do(body) => self.exec_block(body, &env_child(env)),
            LStmt::While(cond, body) => {
                loop {
                    self.tick()?;
                    if !lua_truthy(&self.eval(cond, env)?) { break; }
                    match self.exec_block(body, &env_child(env))? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        Flow::Normal => {}
                    }
                }
                Ok(Flow::Normal)
            }
            LStmt::Repeat(body, cond) => {
                loop {
                    self.tick()?;
                    let scope = env_child(env);
                    match self.exec_block(body, &scope)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        Flow::Normal => {}
                    }
                    if lua_truthy(&self.eval(cond, &scope)?) { break; }
                }
                Ok(Flow::Normal)
            }
            LStmt::If(branches, else_body) => {
                for (cond, body) in branches {
                    if lua_truthy(&self.eval(cond, env)?) {
                        return self.exec_block(body, &env_child(env));
                    }
                }
                match else_body {
                    Some(body) => self.exec_block(body, &env_child(env)),
                    None => Ok(Flow::Normal),
                }
            }
            LStmt::ForNum(name, start, stop, step, body) => {
                let start = lua_to_number(&self.eval(start, env)?)
                    .ok_or_else(|| lua_err("runtime_error", "'for' initial value must be a number"))?;
                let stop = lua_to_number(&self.eval(stop, env)?)
                    .ok_or_else(|| lua_err("runtime_error", "'for' limit must be a number"))?;
                let step = match step {
                    Some(s) => lua_to_number(&self.eval(s, env)?)
                        .ok_or_else(|| lua_err("runtime_error", "'for' step must be a number"))?,
                    None => 1.0,
                };
                if step == 0.0 {
                    return Err(lua_err("runtime_error", "'for' step is zero"));
                }
                let mut i = start;
                loop {
                    self.tick()?;
                    if (step > 0.0 && i > stop) || (step < 0.0 && i < stop) { break; }
                    let scope = env_child(env);
                    scope.borrow_mut().vars.insert(name.clone(), LVal::Num(i));
                    match self.exec_block(body, &scope)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        Flow::Normal => {}
                    }
                    i += step;
                }
                Ok(Flow::Normal)
            }
            LStmt::ForGen(names, exprs, body) => {
                let values = self.eval_explist(exprs, env)?;
                let iter = values.first().cloned().unwrap_or(LVal::Nil);
                let state = values.get(1).cloned().unwrap_or(LVal::Nil);
                let mut control = values.get(2).cloned().unwrap_or(LVal::Nil);
                loop {
                    self.tick()?;
                    let out = self.call_value(&iter, vec![state.clone(), control.clone()])?;
                    if out.is_empty() || matches!(out[0], LVal::Nil) { break; }
                    control = out[0].clone();
                    let scope = env_child(env);
                    {
                        let mut s = scope.borrow_mut();
                        for (i, name) in names.iter().enumerate() {
                            s.vars.insert(name.clone(),
                                out.get(i).cloned().unwrap_or(LVal::Nil));
                        }
                    }
                    match self.exec_block(body, &scope)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        Flow::Normal => {}
                    }
                }
                Ok(Flow::Normal)
            }
            LStmt::LocalFunc(name, params, vararg, body) => {
                let func = LVal::Func(Rc::new(LFunc {
                    params: params.clone(), vararg: *vararg, body: body.clone(),
                    env: env.clone(), builtin: None, upvalues: Vec::new(),
                }));
                env.borrow_mut().vars.insert(name.clone(), func);
                Ok(Flow::Normal)
            }
            LStmt::Local(names, values) => {
                let values = self.eval_explist(values, env)?;
                let mut scope = env.borrow_mut();
                for (i, name) in names.iter().enumerate() {
                    scope.vars.insert(name.clone(),
                        values.get(i).cloned().unwrap_or(LVal::Nil));
                }
                Ok(Flow::Normal)
            }
            LStmt::Assign(targets, values) => {
                let values = self.eval_explist(values, env)?;
                for (i, target) in targets.iter().enumerate() {
                    let value = values.get(i).cloned().unwrap_or(LVal::Nil);
                    self.assign(target, value, env)?;
                }
                Ok(Flow::Normal)
            }
            LStmt::CallStmt(expr) => {
                self.eval(expr, env)?;
                Ok(Flow::Normal)
            }
            LStmt::Return(values) => Ok(Flow::Return(self.eval_explist(values, env)?)),
            LStmt::Break => Ok(Flow::Break),
        }
    }
    fn assign(&mut self, target: &LExpr, value: LVal, env: &LEnv) -> LR<()> {
        match target {
            LExpr::Name(name) => {
                if !env_set(env, name, value.clone()) {
                    self.globals.borrow_mut().vars.insert(name.clone(), value);
                }
                Ok(())
            }
            LExpr::Index(obj, key) => {
                let obj = self.eval(obj, env)?;
                let key = self.eval(key, env)?;
                self.newindex(&obj, &key, value)
            }
            _ => Err(lua_err("syntax_error", "cannot assign to this expression")),
        }
    }
    fn eval_explist(&mut self, exprs: &[LExpr], env: &LEnv) -> LR<Vec<LVal>> {
        let mut out = Vec::new();
        for (i, expr) in exprs.iter().enumerate() {
            if i + 1 == exprs.len() {
                out.extend(self.eval_multi(expr, env)?);
            } else {
                out.push(self.eval(expr, env)?);
            }
        }
        Ok(out)
    }
    fn eval_multi(&mut self, expr: &LExpr, env: &LEnv) -> LR<Vec<LVal>> {
        match expr {
            LExpr::Vararg => Ok(self.varargs(env)),
            LExpr::Call(func, args) => {
                let func = self.eval(func, env)?;
                let args = self.eval_explist(args, env)?;
                self.call_value(&func, args)
            }
            LExpr::MethodCall(obj, method, args) => {
                let obj = self.eval(obj, env)?;
                let func = self.index(&obj, &LVal::Str(method.clone()))?;
                let mut full = vec![obj];
                full.extend(self.eval_explist(args, env)?);
                self.call_value(&func, full)
            }
            _ => Ok(vec![self.eval(expr, env)?]),
        }
    }
    fn varargs(&self, env: &LEnv) -> Vec<LVal> {
        match env_get(env, "\0vararg") {
            Some(LVal::Table(t)) => {
                let table = t.borrow();
                let n = table.len_border();
                (1..=n).map(|i| table.get(&LVal::Num(i as f64))).collect()
            }
            _ => Vec::new(),
        }
    }
    fn eval(&mut self, expr: &LExpr, env: &LEnv) -> LR<LVal> {
        self.tick()?;
        match expr {
            LExpr::Nil => Ok(LVal::Nil),
            LExpr::Bool(b) => Ok(LVal::Bool(*b)),
            LExpr::Num(n) => Ok(LVal::Num(*n)),
            LExpr::Str(s) => Ok(LVal::Str(s.clone())),
            LExpr::Vararg => Ok(self.varargs(env).into_iter().next().unwrap_or(LVal::Nil)),
            LExpr::Name(name) => Ok(env_get(env, name)
                .or_else(|| env_get(&self.globals, name))
                .unwrap_or(LVal::Nil)),
            LExpr::Index(obj, key) => {
                let obj = self.eval(obj, env)?;
                let key = self.eval(key, env)?;
                self.index(&obj, &key)
            }
            LExpr::Call(..) | LExpr::MethodCall(..) => {
                Ok(self.eval_multi(expr, env)?.into_iter().next().unwrap_or(LVal::Nil))
            }
            LExpr::Func(params, vararg, body) => Ok(LVal::Func(Rc::new(LFunc {
                params: params.clone(), vararg: *vararg, body: body.clone(),
                env: env.clone(), builtin: None, upvalues: Vec::new(),
            }))),
            LExpr::Table(fields) => {
                let table = Rc::new(RefCell::new(LTable::new()));
                let mut array_index = 1i64;
                for (i, (key, value)) in fields.iter().enumerate() {
                    match key {
                        Some(key_expr) => {
                            let k = self.eval(key_expr, env)?;
                            let v = self.eval(value, env)?;
                            table.borrow_mut().set(&k, v)?;
                        }
                        None => {
                            if i + 1 == fields.len() {
                                for v in self.eval_multi(value, env)? {
                                    table.borrow_mut()
                                        .set(&LVal::Num(array_index as f64), v)?;
                                    array_index += 1;
                                }
                            } else {
                                let v = self.eval(value, env)?;
                                table.borrow_mut()
                                    .set(&LVal::Num(array_index as f64), v)?;
                                array_index += 1;
                            }
                        }
                    }
                }
                Ok(LVal::Table(table))
            }
            LExpr::Un(op, inner) => {
                let v = self.eval(inner, env)?;
                match *op {
                    "not" => Ok(LVal::Bool(!lua_truthy(&v))),
                    "-" => {
                        let n = lua_to_number(&v).ok_or_else(|| lua_err(
                            "runtime_error",
                            format!("attempt to perform arithmetic on a {} value", lua_type_name(&v))))?;
                        Ok(LVal::Num(-n))
                    }
                    "#" => match &v {
                        LVal::Str(s) => Ok(LVal::Num(s.len() as f64)),
                        LVal::Table(t) => Ok(LVal::Num(t.borrow().len_border() as f64)),
                        _ => Err(lua_err("runtime_error",
                            format!("attempt to get length of a {} value", lua_type_name(&v)))),
                    },
                    "~" => {
                        let n = lua_to_number(&v).ok_or_else(|| lua_err(
                            "runtime_error", "bitwise not on non-number"))?;
                        Ok(LVal::Num((!(n as i64)) as f64))
                    }
                    _ => unreachable!(),
                }
            }
            LExpr::Bin(op, lhs, rhs) => self.eval_bin(op, lhs, rhs, env),
        }
    }
    fn eval_bin(&mut self, op: &str, lhs: &LExpr, rhs: &LExpr, env: &LEnv) -> LR<LVal> {
        match op {
            "and" => {
                let l = self.eval(lhs, env)?;
                if !lua_truthy(&l) { return Ok(l); }
                return self.eval(rhs, env);
            }
            "or" => {
                let l = self.eval(lhs, env)?;
                if lua_truthy(&l) { return Ok(l); }
                return self.eval(rhs, env);
            }
            _ => {}
        }
        let l = self.eval(lhs, env)?;
        let r = self.eval(rhs, env)?;
        match op {
            "==" => Ok(LVal::Bool(lua_equals(&l, &r))),
            "~=" => Ok(LVal::Bool(!lua_equals(&l, &r))),
            "<" | "<=" | ">" | ">=" => {
                let ord = match (&l, &r) {
                    (LVal::Num(a), LVal::Num(b)) => a.partial_cmp(b),
                    (LVal::Str(a), LVal::Str(b)) => Some(a.cmp(b)),
                    _ => None,
                };
                match ord {
                    Some(o) => Ok(LVal::Bool(match op {
                        "<" => o == std::cmp::Ordering::Less,
                        "<=" => o != std::cmp::Ordering::Greater,
                        ">" => o == std::cmp::Ordering::Greater,
                        _ => o != std::cmp::Ordering::Less,
                    })),
                    None => Err(lua_err("runtime_error", format!(
                        "attempt to compare {} with {}", lua_type_name(&l), lua_type_name(&r)))),
                }
            }
            ".." => {
                let ls = match &l {
                    LVal::Str(s) => s.clone(),
                    LVal::Num(n) => lua_num_str(*n),
                    _ => return Err(lua_err("runtime_error", format!(
                        "attempt to concatenate a {} value", lua_type_name(&l)))),
                };
                let rs = match &r {
                    LVal::Str(s) => s.clone(),
                    LVal::Num(n) => lua_num_str(*n),
                    _ => return Err(lua_err("runtime_error", format!(
                        "attempt to concatenate a {} value", lua_type_name(&r)))),
                };
                let out = format!("{ls}{rs}");
                self.check_string(&out)?;
                Ok(LVal::Str(out))
            }
            "&" | "|" | "~" | "<<" | ">>" => {
                let a = lua_to_number(&l).ok_or_else(|| lua_err("runtime_error", "bitwise on non-number"))? as i64;
                let b = lua_to_number(&r).ok_or_else(|| lua_err("runtime_error", "bitwise on non-number"))? as i64;
                let v = match op {
                    "&" => a & b, "|" => a | b, "~" => a ^ b,
                    "<<" => a.wrapping_shl(b as u32), _ => a.wrapping_shr(b as u32),
                };
                Ok(LVal::Num(v as f64))
            }
            _ => {
                let a = lua_to_number(&l).ok_or_else(|| lua_err("runtime_error", format!(
                    "attempt to perform arithmetic on a {} value", lua_type_name(&l))))?;
                let b = lua_to_number(&r).ok_or_else(|| lua_err("runtime_error", format!(
                    "attempt to perform arithmetic on a {} value", lua_type_name(&r))))?;
                let v = match op {
                    "+" => a + b, "-" => a - b, "*" => a * b, "/" => a / b,
                    "//" => (a / b).floor(),
                    "%" => a - (a / b).floor() * b,
                    "^" => a.powf(b),
                    _ => unreachable!(),
                };
                Ok(LVal::Num(v))
            }
        }
    }
    fn tostring_value(&mut self, v: &LVal) -> LR<String> {
        let meta = self.meta_field(v, "__tostring");
        if matches!(meta, LVal::Func(_)) {
            let out = self.call_value(&meta, vec![v.clone()])?;
            return Ok(match out.into_iter().next() {
                Some(LVal::Str(s)) => s,
                Some(other) => lua_tostring_plain(&other),
                None => String::new(),
            });
        }
        Ok(lua_tostring_plain(v))
    }
}
fn lua_equals(a: &LVal, b: &LVal) -> bool {
    match (a, b) {
        (LVal::Nil, LVal::Nil) => true,
        (LVal::Bool(x), LVal::Bool(y)) => x == y,
        (LVal::Num(x), LVal::Num(y)) => x == y,
        (LVal::Str(x), LVal::Str(y)) => x == y,
        (LVal::Table(x), LVal::Table(y)) => Rc::ptr_eq(x, y),
        (LVal::Func(x), LVal::Func(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}
fn array_table(values: Vec<LVal>) -> LTable {
    let mut table = LTable::new();
    for (i, v) in values.into_iter().enumerate() {
        let _ = table.set(&LVal::Num((i + 1) as f64), v);
    }
    table
}
fn string_lib_id(name: &str) -> Option<&'static str> {
    match name {
        "len" => Some("string.len"), "sub" => Some("string.sub"),
        "upper" => Some("string.upper"), "lower" => Some("string.lower"),
        "rep" => Some("string.rep"), "reverse" => Some("string.reverse"),
        "format" => Some("string.format"), "byte" => Some("string.byte"),
        "char" => Some("string.char"), "find" => Some("string.find"),
        "match" => Some("string.match"), "gmatch" => Some("string.gmatch"),
        "gsub" => Some("string.gsub"),
        _ => None,
    }
}

/* ---------------- Lua patterns ---------------- */
#[derive(Clone)]
enum PatClass { Any, Char(char), Class(u8, bool), Set(Vec<(char, char)>, Vec<(u8, bool)>, bool) }
#[derive(Clone)]
enum PatItem {
    Single(PatClass, u8), // quantifier: 0 none, * + - ?
    CaptureStart(usize),
    CaptureEnd(usize),
    Backref(usize, u8),
    Balanced(char, char),
    AnchorEnd,
}
fn pat_class_matches(kind: u8, c: char) -> bool {
    let base = match kind.to_ascii_lowercase() {
        b'a' => c.is_alphabetic(),
        b'c' => (c as u32) < 0x20 || c as u32 == 0x7f,
        b'd' => c.is_ascii_digit(),
        b'g' => !c.is_whitespace() && (c as u32) >= 0x21,
        b'l' => c.is_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        b's' => c.is_whitespace(),
        b'u' => c.is_uppercase(),
        b'w' => c.is_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        _ => c == kind as char,
    };
    if kind.is_ascii_uppercase() && b"acdg lpsuwx".contains(&kind.to_ascii_lowercase()) {
        !base
    } else { base }
}
fn parse_lua_pattern(pattern: &str) -> LR<(bool, Vec<PatItem>, usize)> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut items: Vec<PatItem> = Vec::new();
    let mut i = 0;
    let mut anchor_start = false;
    if chars.first() == Some(&'^') { anchor_start = true; i = 1; }
    let mut captures = 0usize;
    let mut open: Vec<usize> = Vec::new();
    let quant = |chars: &[char], i: &mut usize| -> u8 {
        match chars.get(*i) {
            Some('*') => { *i += 1; b'*' }
            Some('+') => { *i += 1; b'+' }
            Some('-') => { *i += 1; b'-' }
            Some('?') => { *i += 1; b'?' }
            _ => 0,
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '$' && i + 1 == chars.len() {
            items.push(PatItem::AnchorEnd);
            i += 1;
            continue;
        }
        if c == '(' {
            captures += 1;
            open.push(captures);
            items.push(PatItem::CaptureStart(captures));
            i += 1;
            continue;
        }
        if c == ')' {
            let Some(idx) = open.pop() else {
                return Err(lua_err("runtime_error", "invalid pattern capture"));
            };
            items.push(PatItem::CaptureEnd(idx));
            i += 1;
            continue;
        }
        if c == '%' {
            let Some(&e) = chars.get(i + 1) else {
                return Err(lua_err("runtime_error", "malformed pattern (ends with %)"));
            };
            if e.is_ascii_digit() && e != '0' {
                let idx = e as usize - '0' as usize;
                i += 2;
                let q = quant(&chars, &mut i);
                items.push(PatItem::Backref(idx, q));
                continue;
            }
            if e == 'b' {
                let (Some(&b), Some(&en)) = (chars.get(i + 2), chars.get(i + 3)) else {
                    return Err(lua_err("runtime_error", "missing arguments to %b in pattern"));
                };
                items.push(PatItem::Balanced(b, en));
                i += 4;
                continue;
            }
            if e == 'f' {
                // frontier pattern: treat as zero-width any (approximation)
                i += 2;
                if chars.get(i) == Some(&'[') {
                    while i < chars.len() && chars[i] != ']' { i += 1; }
                    i += 1;
                }
                continue;
            }
            let class = if e.is_ascii_alphabetic() {
                PatClass::Class(e as u8, false)
            } else {
                PatClass::Char(e)
            };
            i += 2;
            let q = quant(&chars, &mut i);
            items.push(PatItem::Single(class, q));
            continue;
        }
        if c == '[' {
            i += 1;
            let mut neg = false;
            if chars.get(i) == Some(&'^') { neg = true; i += 1; }
            let mut ranges: Vec<(char, char)> = Vec::new();
            let mut classes: Vec<(u8, bool)> = Vec::new();
            let mut first = true;
            loop {
                let Some(&ch) = chars.get(i) else {
                    return Err(lua_err("runtime_error", "malformed pattern (missing ])"));
                };
                if ch == ']' && !first { i += 1; break; }
                first = false;
                if ch == '%' {
                    if let Some(&e) = chars.get(i + 1) {
                        if e.is_ascii_alphabetic() {
                            classes.push((e as u8, false));
                        } else {
                            ranges.push((e, e));
                        }
                        i += 2;
                        continue;
                    }
                }
                if chars.get(i + 1) == Some(&'-')
                    && chars.get(i + 2).map(|n| *n != ']').unwrap_or(false) {
                    ranges.push((ch, chars[i + 2]));
                    i += 3;
                } else {
                    ranges.push((ch, ch));
                    i += 1;
                }
            }
            let q = quant(&chars, &mut i);
            items.push(PatItem::Single(PatClass::Set(ranges, classes, neg), q));
            continue;
        }
        let class = if c == '.' { PatClass::Any } else { PatClass::Char(c) };
        i += 1;
        let q = quant(&chars, &mut i);
        items.push(PatItem::Single(class, q));
    }
    if !open.is_empty() {
        return Err(lua_err("runtime_error", "unfinished capture in pattern"));
    }
    Ok((anchor_start, items, captures))
}
fn pat_single_matches(class: &PatClass, c: char) -> bool {
    match class {
        PatClass::Any => true,
        PatClass::Char(expected) => c == *expected,
        PatClass::Class(kind, _) => pat_class_matches(*kind, c),
        PatClass::Set(ranges, classes, neg) => {
            let hit = ranges.iter().any(|(lo, hi)| c >= *lo && c <= *hi)
                || classes.iter().any(|(kind, _)| pat_class_matches(*kind, c));
            hit != *neg
        }
    }
}
struct PatMatch { end: usize, captures: Vec<Option<(usize, usize)>> }
fn pat_match_at(text: &[char], items: &[PatItem], item_idx: usize, pos: usize,
    captures: &mut Vec<Option<(usize, usize)>>, open: &mut Vec<(usize, usize)>,
    budget: &mut u64) -> Option<usize> {
    if *budget == 0 { return None; }
    *budget -= 1;
    if item_idx >= items.len() { return Some(pos); }
    match &items[item_idx] {
        PatItem::AnchorEnd => {
            if pos == text.len() { Some(pos) } else { None }
        }
        PatItem::CaptureStart(idx) => {
            open.push((*idx, pos));
            let result = pat_match_at(text, items, item_idx + 1, pos, captures, open, budget);
            if result.is_none() { open.pop(); }
            result
        }
        PatItem::CaptureEnd(idx) => {
            let start = open.iter().rev().find(|(i, _)| i == idx).map(|(_, s)| *s)?;
            let saved = captures.get(*idx - 1).cloned().flatten();
            if captures.len() < *idx { captures.resize(*idx, None); }
            captures[*idx - 1] = Some((start, pos));
            let result = pat_match_at(text, items, item_idx + 1, pos, captures, open, budget);
            if result.is_none() {
                if captures.len() >= *idx { captures[*idx - 1] = saved; }
            }
            result
        }
        PatItem::Balanced(begin, end) => {
            if text.get(pos) != Some(begin) { return None; }
            let mut depth = 0i32;
            let mut i = pos;
            while i < text.len() {
                if text[i] == *begin { depth += 1; }
                if text[i] == *end {
                    depth -= 1;
                    if depth == 0 {
                        return pat_match_at(text, items, item_idx + 1, i + 1, captures, open, budget);
                    }
                }
                i += 1;
            }
            None
        }
        PatItem::Backref(idx, q) => {
            let Some(Some((s, e))) = captures.get(*idx - 1) else { return None };
            let captured: Vec<char> = text[*s..*e].to_vec();
            let matches_at = |at: usize| -> bool {
                at + captured.len() <= text.len()
                    && text[at..at + captured.len()] == captured[..]
            };
            match q {
                0 => {
                    if matches_at(pos) {
                        pat_match_at(text, items, item_idx + 1, pos + captured.len(), captures, open, budget)
                    } else { None }
                }
                b'?' => {
                    if matches_at(pos) {
                        if let Some(r) = pat_match_at(text, items, item_idx + 1, pos + captured.len(), captures, open, budget) {
                            return Some(r);
                        }
                    }
                    pat_match_at(text, items, item_idx + 1, pos, captures, open, budget)
                }
                _ => {
                    let mut positions = vec![pos];
                    let mut at = pos;
                    while matches_at(at) && !captured.is_empty() {
                        at += captured.len();
                        positions.push(at);
                    }
                    if *q == b'+' && positions.len() < 2 { return None; }
                    let order: Vec<usize> = if *q == b'-' {
                        positions.clone()
                    } else { positions.iter().rev().cloned().collect() };
                    for p in order {
                        if let Some(r) = pat_match_at(text, items, item_idx + 1, p, captures, open, budget) {
                            return Some(r);
                        }
                    }
                    None
                }
            }
        }
        PatItem::Single(class, q) => {
            match q {
                0 => {
                    if pos < text.len() && pat_single_matches(class, text[pos]) {
                        pat_match_at(text, items, item_idx + 1, pos + 1, captures, open, budget)
                    } else { None }
                }
                b'?' => {
                    if pos < text.len() && pat_single_matches(class, text[pos]) {
                        if let Some(r) = pat_match_at(text, items, item_idx + 1, pos + 1, captures, open, budget) {
                            return Some(r);
                        }
                    }
                    pat_match_at(text, items, item_idx + 1, pos, captures, open, budget)
                }
                b'*' | b'+' => {
                    let mut count = 0usize;
                    while pos + count < text.len() && pat_single_matches(class, text[pos + count]) {
                        count += 1;
                    }
                    let min = if *q == b'+' { 1 } else { 0 };
                    let mut take = count;
                    loop {
                        if take >= min {
                            if let Some(r) = pat_match_at(text, items, item_idx + 1, pos + take, captures, open, budget) {
                                return Some(r);
                            }
                        }
                        if take == 0 { break; }
                        take -= 1;
                    }
                    None
                }
                b'-' => {
                    let mut take = 0usize;
                    loop {
                        if let Some(r) = pat_match_at(text, items, item_idx + 1, pos + take, captures, open, budget) {
                            return Some(r);
                        }
                        if pos + take >= text.len() || !pat_single_matches(class, text[pos + take]) {
                            return None;
                        }
                        take += 1;
                    }
                }
                _ => None,
            }
        }
    }
}
fn lua_pattern_find(text: &str, pattern: &str, init: usize) -> LR<Option<(usize, usize, Vec<String>)>> {
    let (anchor, items, _) = parse_lua_pattern(pattern)?;
    let chars: Vec<char> = text.chars().collect();
    let starts: Vec<usize> = if anchor {
        vec![init.min(chars.len())]
    } else {
        (init.min(chars.len())..=chars.len()).collect()
    };
    for start in starts {
        let mut captures: Vec<Option<(usize, usize)>> = Vec::new();
        let mut open = Vec::new();
        let mut budget = 200_000u64;
        if let Some(end) = pat_match_at(&chars, &items, 0, start, &mut captures, &mut open, &mut budget) {
            let caps: Vec<String> = captures.iter().map(|c| match c {
                Some((s, e)) => chars[*s..*e].iter().collect(),
                None => String::new(),
            }).collect();
            return Ok(Some((start, end, caps)));
        }
    }
    Ok(None)
}
fn lua_format(fmt: &str, args: &[LVal], interp: &mut Interp) -> LR<String> {
    let chars: Vec<char> = fmt.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut arg_idx = 0;
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        i += 1;
        if chars.get(i) == Some(&'%') {
            out.push('%');
            i += 1;
            continue;
        }
        let mut flags = String::new();
        while matches!(chars.get(i), Some('-') | Some('+') | Some(' ') | Some('#') | Some('0')) {
            flags.push(chars[i]);
            i += 1;
        }
        let mut width = String::new();
        while chars.get(i).map(|c| c.is_ascii_digit()).unwrap_or(false) {
            width.push(chars[i]);
            i += 1;
        }
        let mut precision: Option<usize> = None;
        if chars.get(i) == Some(&'.') {
            i += 1;
            let mut p = String::new();
            while chars.get(i).map(|c| c.is_ascii_digit()).unwrap_or(false) {
                p.push(chars[i]);
                i += 1;
            }
            precision = p.parse().ok();
        }
        let Some(&spec) = chars.get(i) else {
            return Err(lua_err("runtime_error", "invalid format string"));
        };
        i += 1;
        let arg = args.get(arg_idx).cloned().unwrap_or(LVal::Nil);
        arg_idx += 1;
        // 幅・精度に上限を付けないと %999999999d で巨大確保（DoS）になる
        let width_n: usize = width.parse::<usize>().unwrap_or(0).min(10_000);
        let precision: Option<usize> = precision.map(|p| p.min(10_000));
        let pad = |text: String, zero_ok: bool| -> String {
            if text.chars().count() >= width_n { return text; }
            let fill = width_n - text.chars().count();
            if flags.contains('-') {
                format!("{text}{}", " ".repeat(fill))
            } else if zero_ok && flags.contains('0') {
                if let Some(rest) = text.strip_prefix('-') {
                    format!("-{}{rest}", "0".repeat(fill))
                } else {
                    format!("{}{text}", "0".repeat(fill))
                }
            } else {
                format!("{}{text}", " ".repeat(fill))
            }
        };
        let piece = match spec {
            'd' | 'i' => {
                let n = lua_to_number(&arg).unwrap_or(0.0) as i64;
                let sign = if n < 0 { "-" } else if flags.contains('+') { "+" } else if flags.contains(' ') { " " } else { "" };
                let digits = match precision {
                    Some(p) => format!("{:0>width$}", n.unsigned_abs(), width = p),
                    None => n.unsigned_abs().to_string(),
                };
                pad(format!("{sign}{digits}"), precision.is_none())
            }
            'u' => pad(format!("{}", lua_to_number(&arg).unwrap_or(0.0) as u64), true),
            'x' => pad(format!("{:x}", lua_to_number(&arg).unwrap_or(0.0) as i64), true),
            'X' => pad(format!("{:X}", lua_to_number(&arg).unwrap_or(0.0) as i64), true),
            'o' => pad(format!("{:o}", lua_to_number(&arg).unwrap_or(0.0) as i64), true),
            'f' | 'F' => {
                let n = lua_to_number(&arg).unwrap_or(0.0);
                pad(format!("{:.*}", precision.unwrap_or(6), n), true)
            }
            'e' | 'E' => {
                let n = lua_to_number(&arg).unwrap_or(0.0);
                let s = format!("{:.*e}", precision.unwrap_or(6), n);
                pad(if spec == 'E' { s.to_uppercase() } else { s }, true)
            }
            'g' | 'G' => {
                let n = lua_to_number(&arg).unwrap_or(0.0);
                let s = lua_num_str(n);
                pad(if spec == 'G' { s.to_uppercase() } else { s }, true)
            }
            's' => {
                let s = interp.tostring_value(&arg)?;
                let s = match precision {
                    Some(p) => s.chars().take(p).collect(),
                    None => s,
                };
                pad(s, false)
            }
            'q' => {
                let s = interp.tostring_value(&arg)?;
                pad(format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")
                    .replace('\n', "\\n")), false)
            }
            'c' => {
                let n = lua_to_number(&arg).unwrap_or(0.0) as u32;
                pad(char::from_u32(n).unwrap_or('\0').to_string(), false)
            }
            _ => return Err(lua_err("runtime_error", format!("invalid format specifier %{spec}"))),
        };
        out.push_str(&piece);
    }
    Ok(out)
}

/* ---------------- builtins ---------------- */
fn arg_str_lua(args: &[LVal], i: usize) -> LR<String> {
    match args.get(i) {
        Some(LVal::Str(s)) => Ok(s.clone()),
        Some(LVal::Num(n)) => Ok(lua_num_str(*n)),
        _ => Err(lua_err("runtime_error", format!("string expected for argument {}", i + 1))),
    }
}
fn arg_num_lua(args: &[LVal], i: usize) -> LR<f64> {
    args.get(i).and_then(lua_to_number)
        .ok_or_else(|| lua_err("runtime_error", format!("number expected for argument {}", i + 1)))
}
fn substr_chars(s: &str, start: i64, end: i64) -> String {
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len() as i64;
    let from = if start < 0 { (len + start + 1).max(1) } else { start.max(1) };
    let to = if end < 0 { len + end + 1 } else { end.min(len) };
    if from > to || from > len { return String::new(); }
    chars[(from - 1) as usize..to as usize].iter().collect()
}
impl Interp {
    fn install_globals(&mut self) {
        let mut table_of = |pairs: Vec<(&str, LVal)>| -> LVal {
            let table = Rc::new(RefCell::new(LTable::new()));
            for (k, v) in pairs {
                let _ = table.borrow_mut().set(&LVal::Str(k.to_string()), v);
            }
            LVal::Table(table)
        };
        let string_lib = table_of([
            "len", "sub", "upper", "lower", "rep", "reverse", "format", "byte",
            "char", "find", "match", "gmatch", "gsub",
        ].iter().map(|n| (*n, LFunc::builtin(string_lib_id(n).unwrap()))).collect());
        let table_lib = table_of([
            ("concat", LFunc::builtin("table.concat")),
            ("insert", LFunc::builtin("table.insert")),
            ("remove", LFunc::builtin("table.remove")),
            ("sort", LFunc::builtin("table.sort")),
            ("pack", LFunc::builtin("table.pack")),
            ("unpack", LFunc::builtin("table.unpack")),
            ("maxn", LFunc::builtin("table.maxn")),
        ].into_iter().collect());
        let math_lib = {
            let mut pairs: Vec<(&str, LVal)> = [
                "floor", "ceil", "abs", "sqrt", "sin", "cos", "tan", "asin", "acos",
                "atan", "exp", "log", "log10", "sinh", "cosh", "tanh", "deg", "rad",
                "max", "min", "fmod", "modf", "pow", "random", "randomseed",
            ].iter().map(|n| {
                let id: &'static str = match *n {
                    "floor" => "math.floor", "ceil" => "math.ceil", "abs" => "math.abs",
                    "sqrt" => "math.sqrt", "sin" => "math.sin", "cos" => "math.cos",
                    "tan" => "math.tan", "asin" => "math.asin", "acos" => "math.acos",
                    "atan" => "math.atan", "exp" => "math.exp", "log" => "math.log",
                    "log10" => "math.log10", "sinh" => "math.sinh", "cosh" => "math.cosh",
                    "tanh" => "math.tanh", "deg" => "math.deg", "rad" => "math.rad",
                    "max" => "math.max", "min" => "math.min", "fmod" => "math.fmod",
                    "modf" => "math.modf", "pow" => "math.pow",
                    "random" => "math.random", _ => "math.randomseed",
                };
                (*n, LFunc::builtin(id))
            }).collect();
            pairs.push(("pi", LVal::Num(std::f64::consts::PI)));
            pairs.push(("huge", LVal::Num(f64::INFINITY)));
            table_of(pairs)
        };
        let os_lib = table_of([
            ("time", LFunc::builtin("os.time")),
            ("clock", LFunc::builtin("os.clock")),
            ("difftime", LFunc::builtin("os.difftime")),
            ("date", LFunc::builtin("os.date")),
        ].into_iter().collect());
        let mw_text = table_of([
            ("trim", LFunc::builtin("mw.text.trim")),
            ("split", LFunc::builtin("mw.text.split")),
            ("encode", LFunc::builtin("mw.text.encode")),
            ("decode", LFunc::builtin("mw.text.decode")),
            ("nowiki", LFunc::builtin("mw.text.nowiki")),
        ].into_iter().collect());
        let mw_ustring = table_of([
            ("len", LFunc::builtin("mw.ustring.len")),
            ("sub", LFunc::builtin("mw.ustring.sub")),
            ("upper", LFunc::builtin("mw.ustring.upper")),
            ("lower", LFunc::builtin("mw.ustring.lower")),
            ("format", LFunc::builtin("mw.ustring.format")),
            ("rep", LFunc::builtin("mw.ustring.rep")),
        ].into_iter().collect());
        let mw_lib = table_of([
            ("text", mw_text), ("ustring", mw_ustring),
            ("log", LFunc::builtin("mw.log")),
            ("logObject", LFunc::builtin("mw.logObject")),
            ("dumpObject", LFunc::builtin("mw.dumpObject")),
            ("getCurrentFrame", LFunc::builtin("mw.getCurrentFrame")),
        ].into_iter().collect());
        let mut g = self.globals.borrow_mut();
        for (name, id) in [
            ("tostring", "tostring"), ("tonumber", "tonumber"), ("type", "type"),
            ("error", "error"), ("assert", "assert"), ("pcall", "pcall"),
            ("select", "select"), ("print", "print"), ("next", "next"),
            ("pairs", "pairs"), ("ipairs", "ipairs"), ("rawget", "rawget"),
            ("rawset", "rawset"), ("rawequal", "rawequal"),
            ("setmetatable", "setmetatable"), ("getmetatable", "getmetatable"),
            ("require", "require"), ("unpack", "table.unpack"),
        ] {
            g.vars.insert(name.to_string(), LFunc::builtin(id));
        }
        g.vars.insert("_VERSION".to_string(), LVal::Str("Lua 5.1".to_string()));
        g.vars.insert("string".to_string(), string_lib);
        g.vars.insert("table".to_string(), table_lib);
        g.vars.insert("math".to_string(), math_lib);
        g.vars.insert("os".to_string(), os_lib);
        g.vars.insert("mw".to_string(), mw_lib);
    }
    fn frame_table(&self) -> LVal {
        let table = Rc::new(RefCell::new(LTable::new()));
        {
            let mut t = table.borrow_mut();
            let _ = t.set(&LVal::Str("args".into()), LVal::Table(self.frame_args.clone()));
            let _ = t.set(&LVal::Str("getParent".into()), LFunc::builtin("frame.getParent"));
            let _ = t.set(&LVal::Str("getTitle".into()), LFunc::builtin("frame.getTitle"));
            let _ = t.set(&LVal::Str("newChild".into()), LFunc::builtin("frame.newChild"));
            let _ = t.set(&LVal::Str("expandTemplate".into()), LFunc::builtin("frame.unsupported"));
            let _ = t.set(&LVal::Str("callParserFunction".into()), LFunc::builtin("frame.unsupported"));
            let _ = t.set(&LVal::Str("preprocess".into()), LFunc::builtin("frame.unsupported"));
            let _ = t.set(&LVal::Str("extensionTag".into()), LFunc::builtin("frame.unsupported"));
        }
        LVal::Table(table)
    }
    fn next_rand(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.rand_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rand_state = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn call_builtin(&mut self, id: &str, upvalues: &[LVal], args: Vec<LVal>) -> LR<Vec<LVal>> {
        self.tick()?;
        let one = |v: LVal| -> LR<Vec<LVal>> { Ok(vec![v]) };
        match id {
            "tostring" => {
                let v = args.first().cloned().unwrap_or(LVal::Nil);
                one(LVal::Str(self.tostring_value(&v)?))
            }
            "tonumber" => {
                let base = args.get(1).and_then(lua_to_number).map(|n| n as u32);
                match (args.first(), base) {
                    (Some(LVal::Str(s)), Some(b)) if (2..=36).contains(&b) => {
                        one(i64::from_str_radix(s.trim(), b)
                            .map(|v| LVal::Num(v as f64)).unwrap_or(LVal::Nil))
                    }
                    (Some(v), _) => one(lua_to_number(v).map(LVal::Num).unwrap_or(LVal::Nil)),
                    _ => one(LVal::Nil),
                }
            }
            "type" => one(LVal::Str(lua_type_name(
                args.first().unwrap_or(&LVal::Nil)).to_string())),
            "error" => {
                let msg = match args.first() {
                    Some(v) => self.tostring_value(v)?,
                    None => "error".to_string(),
                };
                Err(lua_err("runtime_error", msg))
            }
            "assert" => {
                if lua_truthy(args.first().unwrap_or(&LVal::Nil)) {
                    Ok(args)
                } else {
                    let msg = match args.get(1) {
                        Some(v) => self.tostring_value(v)?,
                        None => "assertion failed!".to_string(),
                    };
                    Err(lua_err("runtime_error", msg))
                }
            }
            "pcall" => {
                let Some(func) = args.first().cloned() else {
                    return Ok(vec![LVal::Bool(false), LVal::Str("pcall: function expected".into())]);
                };
                match self.call_value(&func, args[1..].to_vec()) {
                    Ok(values) => {
                        let mut out = vec![LVal::Bool(true)];
                        out.extend(values);
                        Ok(out)
                    }
                    Err(e) if ["step_limit", "time_limit", "depth_limit"].contains(&e.code) => Err(e),
                    Err(e) => Ok(vec![LVal::Bool(false), LVal::Str(e.msg)]),
                }
            }
            "select" => {
                match args.first() {
                    Some(LVal::Str(s)) if s == "#" => {
                        one(LVal::Num(args.len().saturating_sub(1) as f64))
                    }
                    Some(v) => {
                        let n = lua_to_number(v).unwrap_or(1.0) as i64;
                        let rest = &args[1..];
                        let start = if n < 0 {
                            (rest.len() as i64 + n).max(0) as usize
                        } else { (n.max(1) - 1) as usize };
                        Ok(rest.iter().skip(start).cloned().collect())
                    }
                    None => Ok(Vec::new()),
                }
            }
            "print" => {
                if self.prints.len() < 100 {
                    let parts: Vec<String> = args.iter()
                        .map(|v| self.tostring_value(v)).collect::<LR<Vec<_>>>()?;
                    self.prints.push(parts.join("\t").chars().take(1000).collect());
                }
                Ok(Vec::new())
            }
            "require" => Err(lua_err("runtime_error",
                "require is not available in the Musepedia Lua subset")),
            "next" => {
                let Some(LVal::Table(t)) = args.first() else {
                    return Err(lua_err("runtime_error", "next: table expected"));
                };
                let key = args.get(1).cloned().unwrap_or(LVal::Nil);
                let table = t.borrow();
                if matches!(key, LVal::Nil) {
                    return match table.order.first() {
                        Some(k) => {
                            let kv = key_to_val(k);
                            Ok(vec![kv.clone(), table.get(&kv)])
                        }
                        None => one(LVal::Nil),
                    };
                }
                let Some(lk) = LTable::key_of(&key) else { return one(LVal::Nil) };
                match table.order.iter().position(|k| k == &lk) {
                    Some(pos) => match table.order.get(pos + 1) {
                        Some(k) => {
                            let kv = key_to_val(k);
                            Ok(vec![kv.clone(), table.get(&kv)])
                        }
                        None => one(LVal::Nil),
                    },
                    None => Err(lua_err("runtime_error", "invalid key to 'next'")),
                }
            }
            "pairs" => {
                let v = args.first().cloned().unwrap_or(LVal::Nil);
                let meta = self.meta_field(&v, "__pairs");
                if matches!(meta, LVal::Func(_)) {
                    return self.call_value(&meta, vec![v]);
                }
                Ok(vec![LFunc::builtin("next"), v, LVal::Nil])
            }
            "ipairs" => {
                let v = args.first().cloned().unwrap_or(LVal::Nil);
                Ok(vec![LFunc::builtin("ipairs_iter"), v, LVal::Num(0.0)])
            }
            "ipairs_iter" => {
                let Some(LVal::Table(t)) = args.first() else { return one(LVal::Nil) };
                let i = lua_to_number(args.get(1).unwrap_or(&LVal::Nil)).unwrap_or(0.0) as i64 + 1;
                let value = t.borrow().get(&LVal::Num(i as f64));
                if matches!(value, LVal::Nil) { one(LVal::Nil) }
                else { Ok(vec![LVal::Num(i as f64), value]) }
            }
            "rawget" => {
                match (args.first(), args.get(1)) {
                    (Some(LVal::Table(t)), Some(k)) => one(t.borrow().get(k)),
                    _ => Err(lua_err("runtime_error", "rawget: table expected")),
                }
            }
            "rawset" => {
                match (args.first(), args.get(1), args.get(2)) {
                    (Some(LVal::Table(t)), Some(k), Some(v)) => {
                        t.borrow_mut().set(k, v.clone())?;
                        one(LVal::Table(t.clone()))
                    }
                    _ => Err(lua_err("runtime_error", "rawset: table expected")),
                }
            }
            "rawequal" => one(LVal::Bool(lua_equals(
                args.first().unwrap_or(&LVal::Nil), args.get(1).unwrap_or(&LVal::Nil)))),
            "setmetatable" => {
                match (args.first(), args.get(1)) {
                    (Some(LVal::Table(t)), Some(LVal::Table(mt))) => {
                        t.borrow_mut().metatable = Some(mt.clone());
                        one(LVal::Table(t.clone()))
                    }
                    (Some(LVal::Table(t)), Some(LVal::Nil)) => {
                        t.borrow_mut().metatable = None;
                        one(LVal::Table(t.clone()))
                    }
                    _ => Err(lua_err("runtime_error", "setmetatable: table expected")),
                }
            }
            "getmetatable" => {
                match args.first().and_then(|v| self.metatable_of(v)) {
                    Some(mt) => one(LVal::Table(mt)),
                    None => one(LVal::Nil),
                }
            }
            "string.len" => one(LVal::Num(arg_str_lua(&args, 0)?.len() as f64)),
            "string.sub" | "mw.ustring.sub" => {
                let s = arg_str_lua(&args, 0)?;
                let start = arg_num_lua(&args, 1)? as i64;
                let end = args.get(2).and_then(lua_to_number).map(|n| n as i64).unwrap_or(-1);
                one(LVal::Str(substr_chars(&s, start, end)))
            }
            "string.upper" | "mw.ustring.upper" => {
                one(LVal::Str(arg_str_lua(&args, 0)?.to_uppercase()))
            }
            "string.lower" | "mw.ustring.lower" => {
                one(LVal::Str(arg_str_lua(&args, 0)?.to_lowercase()))
            }
            "string.rep" | "mw.ustring.rep" => {
                let s = arg_str_lua(&args, 0)?;
                let n = arg_num_lua(&args, 1)? as i64;
                let sep = args.get(2).map(|_| arg_str_lua(&args, 2)).transpose()?
                    .unwrap_or_default();
                if n <= 0 { return one(LVal::Str(String::new())); }
                if (s.chars().count() + sep.chars().count()) * n as usize > 50_000 {
                    return Err(lua_err("string_limit", "string size limit exceeded"));
                }
                one(LVal::Str(vec![s; n as usize].join(&sep)))
            }
            "string.reverse" => {
                one(LVal::Str(arg_str_lua(&args, 0)?.chars().rev().collect()))
            }
            "string.format" | "mw.ustring.format" => {
                let fmt = arg_str_lua(&args, 0)?;
                let out = lua_format(&fmt, &args[1..], self)?;
                self.check_string(&out)?;
                one(LVal::Str(out))
            }
            "string.byte" => {
                let s = arg_str_lua(&args, 0)?;
                let bytes = s.as_bytes();
                let start = args.get(1).and_then(lua_to_number).unwrap_or(1.0) as i64;
                let end = args.get(2).and_then(lua_to_number).unwrap_or(start as f64) as i64;
                let len = bytes.len() as i64;
                let from = if start < 0 { len + start + 1 } else { start }.max(1);
                let to = if end < 0 { len + end + 1 } else { end }.min(len);
                if from > to { return Ok(Vec::new()); }
                Ok((from..=to).map(|i| LVal::Num(bytes[(i - 1) as usize] as f64)).collect())
            }
            "string.char" => {
                let mut out = String::new();
                for a in &args {
                    let n = lua_to_number(a).unwrap_or(0.0) as u32;
                    out.push(char::from_u32(n).unwrap_or('\0'));
                }
                one(LVal::Str(out))
            }
            "string.find" => {
                let text = arg_str_lua(&args, 0)?;
                let pattern = arg_str_lua(&args, 1)?;
                let init = args.get(2).and_then(lua_to_number).unwrap_or(1.0) as i64;
                let plain = lua_truthy(args.get(3).unwrap_or(&LVal::Nil));
                let chars_len = text.chars().count() as i64;
                let start = if init < 0 { (chars_len + init).max(0) } else { (init - 1).max(0) } as usize;
                if plain {
                    let hay: String = text.chars().skip(start).collect();
                    return match hay.find(&pattern) {
                        Some(at) => {
                            let s = start + hay[..at].chars().count();
                            let e = s + pattern.chars().count();
                            Ok(vec![LVal::Num((s + 1) as f64), LVal::Num(e as f64)])
                        }
                        None => one(LVal::Nil),
                    };
                }
                match lua_pattern_find(&text, &pattern, start)? {
                    Some((s, e, caps)) => {
                        let mut out = vec![LVal::Num((s + 1) as f64), LVal::Num(e as f64)];
                        out.extend(caps.into_iter().map(LVal::Str));
                        Ok(out)
                    }
                    None => one(LVal::Nil),
                }
            }
            "string.match" => {
                let text = arg_str_lua(&args, 0)?;
                let pattern = arg_str_lua(&args, 1)?;
                let init = args.get(2).and_then(lua_to_number).unwrap_or(1.0) as i64;
                let chars_len = text.chars().count() as i64;
                let start = if init < 0 { (chars_len + init).max(0) } else { (init - 1).max(0) } as usize;
                match lua_pattern_find(&text, &pattern, start)? {
                    Some((s, e, caps)) => {
                        if caps.is_empty() {
                            one(LVal::Str(text.chars().skip(s).take(e - s).collect()))
                        } else {
                            Ok(caps.into_iter().map(LVal::Str).collect())
                        }
                    }
                    None => one(LVal::Nil),
                }
            }
            "string.gmatch" => {
                let text = arg_str_lua(&args, 0)?;
                let pattern = arg_str_lua(&args, 1)?;
                let state = Rc::new(RefCell::new(LTable::new()));
                {
                    let mut t = state.borrow_mut();
                    let _ = t.set(&LVal::Str("text".into()), LVal::Str(text));
                    let _ = t.set(&LVal::Str("pattern".into()), LVal::Str(pattern));
                    let _ = t.set(&LVal::Str("pos".into()), LVal::Num(0.0));
                }
                one(LFunc::builtin_up("string.gmatch_iter", vec![LVal::Table(state)]))
            }
            "string.gmatch_iter" => {
                let Some(LVal::Table(state)) = upvalues.first() else { return one(LVal::Nil) };
                let (text, pattern, pos) = {
                    let t = state.borrow();
                    let text = match t.get(&LVal::Str("text".into())) {
                        LVal::Str(s) => s, _ => String::new(),
                    };
                    let pattern = match t.get(&LVal::Str("pattern".into())) {
                        LVal::Str(s) => s, _ => String::new(),
                    };
                    let pos = match t.get(&LVal::Str("pos".into())) {
                        LVal::Num(n) => n as usize, _ => 0,
                    };
                    (text, pattern, pos)
                };
                if pos > text.chars().count() { return one(LVal::Nil); }
                match lua_pattern_find(&text, &pattern, pos)? {
                    Some((s, e, caps)) => {
                        let next = if e == s { e + 1 } else { e };
                        state.borrow_mut().set(&LVal::Str("pos".into()),
                            LVal::Num(next as f64))?;
                        if caps.is_empty() {
                            one(LVal::Str(text.chars().skip(s).take(e - s).collect()))
                        } else {
                            Ok(caps.into_iter().map(LVal::Str).collect())
                        }
                    }
                    None => one(LVal::Nil),
                }
            }
            "string.gsub" => {
                let text = arg_str_lua(&args, 0)?;
                let pattern = arg_str_lua(&args, 1)?;
                let repl = args.get(2).cloned().unwrap_or(LVal::Str(String::new()));
                let limit = args.get(3).and_then(lua_to_number).map(|n| n as usize);
                let chars: Vec<char> = text.chars().collect();
                let mut out = String::new();
                let mut pos = 0usize;
                let mut count = 0usize;
                while pos <= chars.len() {
                    if limit.map(|l| count >= l).unwrap_or(false) { break; }
                    let rest: String = chars[pos..].iter().collect();
                    match lua_pattern_find(&rest, &pattern, 0)? {
                        Some((s, e, caps)) => {
                            out.extend(&chars[pos..pos + s]);
                            let whole: String = chars[pos + s..pos + e].iter().collect();
                            let replacement = match &repl {
                                LVal::Str(template) => {
                                    let mut r = String::new();
                                    let tchars: Vec<char> = template.chars().collect();
                                    let mut i = 0;
                                    while i < tchars.len() {
                                        if tchars[i] == '%' && i + 1 < tchars.len() {
                                            let d = tchars[i + 1];
                                            if d == '%' { r.push('%'); }
                                            else if d == '0' { r.push_str(&whole); }
                                            else if d.is_ascii_digit() {
                                                let idx = d as usize - '1' as usize;
                                                if let Some(cap) = caps.get(idx) {
                                                    r.push_str(cap);
                                                }
                                            } else {
                                                r.push(d);
                                            }
                                            i += 2;
                                        } else {
                                            r.push(tchars[i]);
                                            i += 1;
                                        }
                                    }
                                    r
                                }
                                LVal::Table(t) => {
                                    let key = caps.first().cloned().unwrap_or_else(|| whole.clone());
                                    match t.borrow().get(&LVal::Str(key)) {
                                        LVal::Nil | LVal::Bool(false) => whole.clone(),
                                        v => self.tostring_value(&v)?,
                                    }
                                }
                                LVal::Func(_) => {
                                    let call_args: Vec<LVal> = if caps.is_empty() {
                                        vec![LVal::Str(whole.clone())]
                                    } else {
                                        caps.iter().cloned().map(LVal::Str).collect()
                                    };
                                    let outv = self.call_value(&repl, call_args)?;
                                    match outv.into_iter().next() {
                                        Some(LVal::Nil) | Some(LVal::Bool(false)) | None => whole.clone(),
                                        Some(v) => self.tostring_value(&v)?,
                                    }
                                }
                                _ => whole.clone(),
                            };
                            out.push_str(&replacement);
                            count += 1;
                            if e == s {
                                if pos + e < chars.len() {
                                    out.push(chars[pos + e]);
                                }
                                pos += e + 1;
                            } else {
                                pos += e;
                            }
                        }
                        None => break,
                    }
                    self.tick()?;
                }
                out.extend(&chars[pos.min(chars.len())..]);
                self.check_string(&out)?;
                Ok(vec![LVal::Str(out), LVal::Num(count as f64)])
            }
            "table.concat" => {
                let Some(LVal::Table(t)) = args.first() else {
                    return Err(lua_err("runtime_error", "table.concat: table expected"));
                };
                let sep = args.get(1).map(|_| arg_str_lua(&args, 1)).transpose()?
                    .unwrap_or_default();
                let table = t.borrow();
                let from = args.get(2).and_then(lua_to_number).unwrap_or(1.0) as i64;
                let to = args.get(3).and_then(lua_to_number)
                    .map(|n| n as i64).unwrap_or_else(|| table.len_border());
                let mut parts = Vec::new();
                for i in from..=to {
                    match table.get(&LVal::Num(i as f64)) {
                        LVal::Str(s) => parts.push(s),
                        LVal::Num(n) => parts.push(lua_num_str(n)),
                        _ => return Err(lua_err("runtime_error",
                            "table.concat: string/number expected in table")),
                    }
                }
                let out = parts.join(&sep);
                self.check_string(&out)?;
                one(LVal::Str(out))
            }
            "table.insert" => {
                let Some(LVal::Table(t)) = args.first() else {
                    return Err(lua_err("runtime_error", "table.insert: table expected"));
                };
                let (pos, value) = if args.len() >= 3 {
                    (lua_to_number(&args[1]).unwrap_or(1.0) as i64, args[2].clone())
                } else {
                    (t.borrow().len_border() + 1, args.get(1).cloned().unwrap_or(LVal::Nil))
                };
                let mut table = t.borrow_mut();
                let n = table.len_border();
                for i in (pos..=n).rev() {
                    let v = table.get(&LVal::Num(i as f64));
                    table.set(&LVal::Num((i + 1) as f64), v)?;
                }
                table.set(&LVal::Num(pos as f64), value)?;
                Ok(Vec::new())
            }
            "table.remove" => {
                let Some(LVal::Table(t)) = args.first() else {
                    return Err(lua_err("runtime_error", "table.remove: table expected"));
                };
                let mut table = t.borrow_mut();
                let n = table.len_border();
                let pos = args.get(1).and_then(lua_to_number).map(|v| v as i64).unwrap_or(n);
                if pos < 1 || pos > n { return one(LVal::Nil); }
                let removed = table.get(&LVal::Num(pos as f64));
                for i in pos..n {
                    let v = table.get(&LVal::Num((i + 1) as f64));
                    table.set(&LVal::Num(i as f64), v)?;
                }
                table.set(&LVal::Num(n as f64), LVal::Nil)?;
                one(removed)
            }
            "table.sort" => {
                let Some(LVal::Table(t)) = args.first() else {
                    return Err(lua_err("runtime_error", "table.sort: table expected"));
                };
                let comparator = args.get(1).cloned();
                let mut values: Vec<LVal> = {
                    let table = t.borrow();
                    (1..=table.len_border())
                        .map(|i| table.get(&LVal::Num(i as f64))).collect()
                };
                // insertion sort with Lua comparator semantics
                for i in 1..values.len() {
                    let mut j = i;
                    while j > 0 {
                        self.tick()?;
                        let less = match &comparator {
                            Some(func) => {
                                let out = self.call_value(func,
                                    vec![values[j].clone(), values[j - 1].clone()])?;
                                lua_truthy(out.first().unwrap_or(&LVal::Nil))
                            }
                            None => lua_less(&values[j], &values[j - 1])?,
                        };
                        if less {
                            values.swap(j, j - 1);
                            j -= 1;
                        } else { break; }
                    }
                }
                let mut table = t.borrow_mut();
                for (i, v) in values.into_iter().enumerate() {
                    table.set(&LVal::Num((i + 1) as f64), v)?;
                }
                Ok(Vec::new())
            }
            "table.pack" => {
                let table = Rc::new(RefCell::new(array_table(args.clone())));
                table.borrow_mut().set(&LVal::Str("n".into()),
                    LVal::Num(args.len() as f64))?;
                one(LVal::Table(table))
            }
            "table.unpack" => {
                let Some(LVal::Table(t)) = args.first() else {
                    return Err(lua_err("runtime_error", "unpack: table expected"));
                };
                let table = t.borrow();
                let from = args.get(1).and_then(lua_to_number).unwrap_or(1.0) as i64;
                let to = args.get(2).and_then(lua_to_number)
                    .map(|n| n as i64).unwrap_or_else(|| table.len_border());
                if to - from > 10_000 {
                    return Err(lua_err("table_limit", "too many results to unpack"));
                }
                Ok((from..=to).map(|i| table.get(&LVal::Num(i as f64))).collect())
            }
            "table.maxn" => {
                let Some(LVal::Table(t)) = args.first() else {
                    return Err(lua_err("runtime_error", "table.maxn: table expected"));
                };
                let table = t.borrow();
                let mut max = 0.0f64;
                for key in &table.order {
                    if let LKey::Num(bits) = key {
                        let n = f64::from_bits(*bits);
                        if n > max { max = n; }
                    }
                }
                one(LVal::Num(max))
            }
            _ if id.starts_with("math.") => self.call_math(id, &args),
            "os.time" => {
                match args.first() {
                    Some(LVal::Table(t)) => {
                        let table = t.borrow();
                        let get = |k: &str, default: i64| -> i64 {
                            match table.get(&LVal::Str(k.into())) {
                                LVal::Num(n) => n as i64,
                                _ => default,
                            }
                        };
                        let (y, mo, d) = (get("year", 1970), get("month", 1), get("day", 1));
                        let (h, mi, s) = (get("hour", 12), get("min", 0), get("sec", 0));
                        let days = days_from_civil(y, mo as u32, d as u32);
                        one(LVal::Num((days * 86_400 + h * 3600 + mi * 60 + s
                            - 9 * 3600) as f64))
                    }
                    _ => one(LVal::Num(Utc::now().timestamp() as f64)),
                }
            }
            "os.clock" => one(LVal::Num(self.started.elapsed().as_secs_f64())),
            "os.difftime" => {
                let a = arg_num_lua(&args, 0)?;
                let b = args.get(1).and_then(lua_to_number).unwrap_or(0.0);
                one(LVal::Num(a - b))
            }
            "os.date" => {
                let fmt = args.first().map(|_| arg_str_lua(&args, 0)).transpose()?
                    .unwrap_or_else(|| "%c".to_string());
                let ts = args.get(1).and_then(lua_to_number)
                    .map(|n| n as i64).unwrap_or_else(|| Utc::now().timestamp());
                let (utc, fmt) = match fmt.strip_prefix('!') {
                    Some(rest) => (true, rest.to_string()),
                    None => (false, fmt),
                };
                let dt = DateTime::from_timestamp(ts, 0).unwrap_or_else(Utc::now);
                let shifted = if utc { dt } else { dt + chrono::Duration::hours(9) };
                let (y, mo, d, h, mi, s, wd) = jst_parts(shifted - chrono::Duration::hours(9));
                if fmt == "*t" {
                    let table = Rc::new(RefCell::new(LTable::new()));
                    let mut t = table.borrow_mut();
                    for (k, v) in [("year", y as i64), ("month", mo as i64), ("day", d as i64),
                        ("hour", h as i64), ("min", mi as i64), ("sec", s as i64),
                        ("wday", wd as i64 + 1)] {
                        let _ = t.set(&LVal::Str(k.into()), LVal::Num(v as f64));
                    }
                    let _ = t.set(&LVal::Str("isdst".into()), LVal::Bool(false));
                    drop(t);
                    return one(LVal::Table(table));
                }
                let days = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
                let months = ["January", "February", "March", "April", "May", "June", "July",
                    "August", "September", "October", "November", "December"];
                let out = fmt
                    .replace("%Y", &format!("{y:04}")).replace("%y", &format!("{:02}", y % 100))
                    .replace("%m", &format!("{mo:02}")).replace("%d", &format!("{d:02}"))
                    .replace("%e", &format!("{d:2}")).replace("%H", &format!("{h:02}"))
                    .replace("%M", &format!("{mi:02}")).replace("%S", &format!("{s:02}"))
                    .replace("%A", days[wd]).replace("%a", &days[wd][..3])
                    .replace("%B", months[(mo - 1) as usize])
                    .replace("%b", &months[(mo - 1) as usize][..3])
                    .replace("%p", if h < 12 { "AM" } else { "PM" })
                    .replace("%I", &format!("{:02}", if h % 12 == 0 { 12 } else { h % 12 }))
                    .replace("%c", &format!("{} {} {d} {h:02}:{mi:02}:{s:02} {y}",
                        &days[wd][..3], &months[(mo - 1) as usize][..3]))
                    .replace("%%", "%");
                one(LVal::Str(out))
            }
            "mw.text.trim" => one(LVal::Str(arg_str_lua(&args, 0)?.trim().to_string())),
            "mw.text.split" => {
                let text = arg_str_lua(&args, 0)?;
                let pattern = arg_str_lua(&args, 1)?;
                let plain = lua_truthy(args.get(2).unwrap_or(&LVal::Nil));
                let mut parts: Vec<LVal> = Vec::new();
                if plain || pattern.is_empty() {
                    if pattern.is_empty() {
                        parts = text.chars().map(|c| LVal::Str(c.to_string())).collect();
                    } else {
                        parts = text.split(&pattern).map(|p| LVal::Str(p.to_string())).collect();
                    }
                } else {
                    let chars: Vec<char> = text.chars().collect();
                    let mut pos = 0usize;
                    loop {
                        let rest: String = chars[pos..].iter().collect();
                        match lua_pattern_find(&rest, &pattern, 0)? {
                            Some((s, e, _)) => {
                                parts.push(LVal::Str(chars[pos..pos + s].iter().collect()));
                                pos += if e == s { e + 1 } else { e };
                                if pos > chars.len() { break; }
                            }
                            None => {
                                parts.push(LVal::Str(chars[pos..].iter().collect()));
                                break;
                            }
                        }
                        self.tick()?;
                    }
                }
                one(LVal::Table(Rc::new(RefCell::new(array_table(parts)))))
            }
            "mw.text.encode" => {
                let text = arg_str_lua(&args, 0)?;
                one(LVal::Str(text.replace('&', "&amp;").replace('<', "&lt;")
                    .replace('>', "&gt;").replace('"', "&quot;")))
            }
            "mw.text.decode" => {
                let text = arg_str_lua(&args, 0)?;
                one(LVal::Str(xml_unescape(&text)))
            }
            "mw.text.nowiki" => {
                let text = arg_str_lua(&args, 0)?;
                one(LVal::Str(text.replace('[', "&#91;").replace(']', "&#93;")
                    .replace('{', "&#123;").replace('}', "&#125;")
                    .replace('<', "&lt;").replace('>', "&gt;")))
            }
            "mw.ustring.len" => one(LVal::Num(arg_str_lua(&args, 0)?.chars().count() as f64)),
            "mw.log" => Ok(Vec::new()),
            "mw.logObject" => Ok(args.into_iter().take(1).collect()),
            "mw.dumpObject" => {
                let v = args.first().cloned().unwrap_or(LVal::Nil);
                one(LVal::Str(self.dump_value(&v, 0)))
            }
            "mw.getCurrentFrame" => one(self.frame_table()),
            "frame.getParent" => {
                match &self.parent_args {
                    Some(parent) => {
                        let saved = self.frame_args.clone();
                        self.frame_args = parent.clone();
                        let frame = self.frame_table();
                        self.frame_args = saved;
                        one(frame)
                    }
                    None => one(LVal::Nil),
                }
            }
            "frame.getTitle" => one(LVal::Str(self.title.clone())),
            "frame.newChild" => one(self.frame_table()),
            "frame.unsupported" => Err(lua_err("runtime_error",
                "frame:expandTemplate/callParserFunction/preprocess/extensionTag are not supported in the Musepedia Lua subset")),
            _ => Err(lua_err("runtime_error", format!("unknown builtin {id}"))),
        }
    }
    fn call_math(&mut self, id: &str, args: &[LVal]) -> LR<Vec<LVal>> {
        let one = |v: LVal| -> LR<Vec<LVal>> { Ok(vec![v]) };
        let x = || arg_num_lua(args, 0);
        match id {
            "math.floor" => one(LVal::Num(x()?.floor())),
            "math.ceil" => one(LVal::Num(x()?.ceil())),
            "math.abs" => one(LVal::Num(x()?.abs())),
            "math.sqrt" => one(LVal::Num(x()?.sqrt())),
            "math.sin" => one(LVal::Num(x()?.sin())),
            "math.cos" => one(LVal::Num(x()?.cos())),
            "math.tan" => one(LVal::Num(x()?.tan())),
            "math.asin" => one(LVal::Num(x()?.asin())),
            "math.acos" => one(LVal::Num(x()?.acos())),
            "math.atan" => {
                let y = x()?;
                match args.get(1).and_then(lua_to_number) {
                    Some(xv) => one(LVal::Num(y.atan2(xv))),
                    None => one(LVal::Num(y.atan())),
                }
            }
            "math.exp" => one(LVal::Num(x()?.exp())),
            "math.log" => {
                let v = x()?;
                match args.get(1).and_then(lua_to_number) {
                    Some(base) => one(LVal::Num(v.log(base))),
                    None => one(LVal::Num(v.ln())),
                }
            }
            "math.log10" => one(LVal::Num(x()?.log10())),
            "math.sinh" => one(LVal::Num(x()?.sinh())),
            "math.cosh" => one(LVal::Num(x()?.cosh())),
            "math.tanh" => one(LVal::Num(x()?.tanh())),
            "math.deg" => one(LVal::Num(x()?.to_degrees())),
            "math.rad" => one(LVal::Num(x()?.to_radians())),
            "math.max" => {
                let mut best = f64::NEG_INFINITY;
                for a in args { best = best.max(lua_to_number(a).unwrap_or(f64::NAN)); }
                one(LVal::Num(best))
            }
            "math.min" => {
                let mut best = f64::INFINITY;
                for a in args { best = best.min(lua_to_number(a).unwrap_or(f64::NAN)); }
                one(LVal::Num(best))
            }
            "math.fmod" => {
                let (a, b) = (x()?, arg_num_lua(args, 1)?);
                one(LVal::Num(a - (a / b).trunc() * b))
            }
            "math.modf" => {
                let v = x()?;
                Ok(vec![LVal::Num(v.trunc()), LVal::Num(v.fract())])
            }
            "math.pow" => one(LVal::Num(x()?.powf(arg_num_lua(args, 1)?))),
            "math.random" => {
                let r = self.next_rand();
                match args.len() {
                    0 => one(LVal::Num((r >> 11) as f64 / (1u64 << 53) as f64)),
                    1 => {
                        let n = arg_num_lua(args, 0)? as i64;
                        if n < 1 { return Err(lua_err("runtime_error", "interval is empty")); }
                        one(LVal::Num((r % n as u64) as f64 + 1.0))
                    }
                    _ => {
                        let lo = arg_num_lua(args, 0)? as i64;
                        let hi = arg_num_lua(args, 1)? as i64;
                        if hi < lo { return Err(lua_err("runtime_error", "interval is empty")); }
                        one(LVal::Num(lo as f64 + (r % (hi - lo + 1) as u64) as f64))
                    }
                }
            }
            "math.randomseed" => {
                self.rand_state = (arg_num_lua(args, 0)? as u64) | 1;
                Ok(Vec::new())
            }
            _ => Err(lua_err("runtime_error", format!("unknown builtin {id}"))),
        }
    }
    fn dump_value(&mut self, v: &LVal, depth: usize) -> String {
        match v {
            LVal::Table(t) if depth < 3 => {
                let table = t.borrow();
                let mut parts = Vec::new();
                for key in &table.order {
                    let kv = key_to_val(key);
                    let value = table.get(&kv);
                    parts.push(format!("[{}] = {}",
                        self.dump_value(&kv, depth + 1),
                        self.dump_value(&value, depth + 1)));
                }
                format!("{{ {} }}", parts.join(", "))
            }
            LVal::Str(s) => format!("\"{s}\""),
            other => lua_tostring_plain(other),
        }
    }
}
fn key_to_val(key: &LKey) -> LVal {
    match key {
        LKey::Str(s) => LVal::Str(s.clone()),
        LKey::Num(bits) => LVal::Num(f64::from_bits(*bits)),
        LKey::Bool(b) => LVal::Bool(*b),
    }
}
fn lua_less(a: &LVal, b: &LVal) -> LR<bool> {
    match (a, b) {
        (LVal::Num(x), LVal::Num(y)) => Ok(x < y),
        (LVal::Str(x), LVal::Str(y)) => Ok(x < y),
        _ => Err(lua_err("runtime_error", format!(
            "attempt to compare {} with {}", lua_type_name(a), lua_type_name(b)))),
    }
}
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    // Howard Hinnant's algorithm
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/* ---------------- module execution ---------------- */
fn json_to_lua(value: &Value) -> LVal {
    match value {
        Value::Null => LVal::Nil,
        Value::Bool(b) => LVal::Bool(*b),
        Value::Number(n) => LVal::Num(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => LVal::Str(s.clone()),
        Value::Array(items) => LVal::Table(Rc::new(RefCell::new(
            array_table(items.iter().map(json_to_lua).collect())))),
        Value::Object(map) => {
            let table = Rc::new(RefCell::new(LTable::new()));
            for (k, v) in map {
                let _ = table.borrow_mut().set(&LVal::Str(k.clone()), json_to_lua(v));
            }
            LVal::Table(table)
        }
    }
}
fn args_table(positional: &[Value], named: &Map<String, Value>) -> Rc<RefCell<LTable>> {
    let table = Rc::new(RefCell::new(LTable::new()));
    {
        let mut t = table.borrow_mut();
        for (i, v) in positional.iter().enumerate() {
            let _ = t.set(&LVal::Num((i + 1) as f64), json_to_lua(v));
        }
        for (k, v) in named {
            let _ = t.set(&LVal::Str(k.clone()), json_to_lua(v));
        }
    }
    table
}
struct LuaRunResult {
    value: LVal,
    steps: u64,
    interp: Interp,
}
fn run_lua_module(source: &str, title: &str, language: &str,
    frame_args: Rc<RefCell<LTable>>, parent_args: Option<Rc<RefCell<LTable>>>)
    -> Result<LuaRunResult, LuaErr>
{
    let stmts = lua_parse(source)?;
    let mut interp = Interp::new(title, language);
    interp.frame_args = frame_args;
    interp.parent_args = parent_args;
    let env = env_child(&interp.globals);
    let flow = interp.exec_block(&stmts, &env)?;
    let value = match flow {
        Flow::Return(values) => values.into_iter().next().unwrap_or(LVal::Nil),
        _ => LVal::Nil,
    };
    let steps = interp.steps;
    Ok(LuaRunResult { value, steps, interp })
}
fn lua_module_functions(source: &str) -> (Vec<String>, Option<String>) {
    let empty = Rc::new(RefCell::new(LTable::new()));
    match run_lua_module(source, "", "ja", empty, None) {
        Ok(result) => {
            let mut names: Vec<String> = Vec::new();
            if let LVal::Table(t) = &result.value {
                let table = t.borrow();
                for key in &table.order {
                    if let LKey::Str(name) = key {
                        if matches!(table.get(&LVal::Str(name.clone())), LVal::Func(_)) {
                            names.push(name.clone());
                        }
                    }
                }
            }
            names.sort();
            (names, None)
        }
        Err(e) => (Vec::new(), Some(format!("[{}] {}", e.code, e.msg))),
    }
}
async fn find_module_art(app: &Shared, raw_name: &str, language: Option<&str>) -> R<Art> {
    let name = module_name_of_title(raw_name).unwrap_or_else(|| raw_name.to_string())
        .replace('_', " ");
    let arts = load_arts(app).await?;
    let candidates: Vec<&Art> = arts.iter()
        .filter(|a| module_name_of_title(&a.title).is_some() || a.page_type == "module")
        .filter(|a| module_name_of_title(&a.title)
            .map(|n| n.eq_ignore_ascii_case(&name)).unwrap_or(false)
            || a.slug.eq_ignore_ascii_case(raw_name)
            || a.title.eq_ignore_ascii_case(raw_name))
        .collect();
    let art = candidates.iter()
        .find(|a| language.map(|l| a.language == l).unwrap_or(false))
        .or_else(|| candidates.iter().find(|a| a.language == "ja"))
        .or_else(|| candidates.first())
        .ok_or_else(|| Err::not_found(format!(
            "モジュール「{name}」が見つかりません（モジュール:{name} 記事を作成してください）")))?;
    Ok((*art).clone())
}
async fn act_invoke_module(app: &Shared, args: &Value) -> R<Value> {
    let module_name = arg_str(args, "module").or_else(|| arg_str(args, "module_name"))
        .or_else(|| arg_str(args, "name"))
        .ok_or_else(|| Err::bad("module が必要です"))?;
    let func_name = arg_str(args, "function").or_else(|| arg_str(args, "func"))
        .ok_or_else(|| Err::bad("function が必要です"))?;
    let language = opt_language(args)?;
    let art = find_module_art(app, &module_name, language.as_deref()).await?;
    if art.body_hidden {
        return Err(Err::forbidden(format!(
            "モジュール「{}」の最新版は非表示のため実行できません", art.title)));
    }
    let title = arg_str(args, "title").unwrap_or_else(|| art.title.clone());
    let (positional, named): (Vec<Value>, Map<String, Value>) =
        match args.get("args") {
            Some(Value::Array(items)) => (items.clone(), Map::new()),
            Some(Value::Object(map)) => (Vec::new(), map.clone()),
            _ => (Vec::new(), Map::new()),
        };
    let named = match args.get("named_args").and_then(|v| v.as_object()) {
        Some(extra) => {
            let mut merged = named;
            for (k, v) in extra { merged.insert(k.clone(), v.clone()); }
            merged
        }
        None => named,
    };
    let parent = match args.get("parent_args") {
        Some(Value::Array(items)) => Some(args_table(items, &Map::new())),
        Some(Value::Object(map)) => Some(args_table(&[], map)),
        _ => None,
    };
    let frame_args = args_table(&positional, &named);
    let run = run_lua_module(&art.body, &title, &art.language, frame_args, parent)
        .map_err(|e| Err::bad(format!("[{}] {}", e.code, e.msg)))?;
    let LuaRunResult { value, steps: _, mut interp } = run;
    let func = match &value {
        LVal::Table(t) => {
            let f = t.borrow().get(&LVal::Str(func_name.clone()));
            if matches!(f, LVal::Nil) {
                env_get(&interp.globals, &func_name).unwrap_or(LVal::Nil)
            } else { f }
        }
        LVal::Func(_) if func_name == "main" || func_name == "_main" => value.clone(),
        _ => env_get(&interp.globals, &func_name).unwrap_or(LVal::Nil),
    };
    if !matches!(func, LVal::Func(_)) {
        return Err(Err::bad(format!(
            "[function_not_found] モジュール「{}」に関数「{func_name}」がありません", art.title)));
    }
    let frame = interp.frame_table();
    let out = interp.call_value(&func, vec![frame])
        .map_err(|e| Err::bad(format!("[{}] {}", e.code, e.msg)))?;
    let result = out.into_iter().next().unwrap_or(LVal::Nil);
    let result_json = match &result {
        LVal::Nil => Value::Null,
        LVal::Bool(b) => json!(b),
        LVal::Num(n) => json!(n),
        LVal::Str(s) => {
            if s.chars().count() > 20_000 {
                return Err(Err::bad("[output_limit] 出力が20000文字を超えました"));
            }
            json!(s)
        }
        LVal::Table(_) => {
            let meta = interp.meta_field(&result, "__tostring");
            if matches!(meta, LVal::Func(_)) {
                let text = interp.tostring_value(&result)
                    .map_err(|e| Err::bad(format!("[{}] {}", e.code, e.msg)))?;
                if text.chars().count() > 20_000 {
                    return Err(Err::bad("[output_limit] 出力が20000文字を超えました"));
                }
                json!(text)
            } else {
                return Err(Err::bad(
                    "[bad_return] モジュール関数の戻り値は文字列・数値・真偽値・nil、または __tostring 付きテーブルでなければなりません"));
            }
        }
        LVal::Func(_) => {
            return Err(Err::bad(
                "[bad_return] モジュール関数の戻り値は文字列・数値・真偽値・nil、または __tostring 付きテーブルでなければなりません"));
        }
    };
    Ok(json!({
        "module": module_name_of_title(&art.title).unwrap_or_else(|| art.title.clone()),
        "title": art.title, "slug": art.slug, "language": art.language,
        "function": func_name, "result": result_json, "steps": interp.steps,
    }))
}
