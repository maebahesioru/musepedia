// 安全な Lua サブセット実行エンジン（Scribunto の {{#invoke:...}} 相当）。
//
// モジュール記事（モジュール:/Module:）の本文を Lua 風書式として解釈する:
//   local p = {}
//   function p.hello(frame) return "x" .. frame.args[1] end
//   return p
//
// eval / Function は一切使わず、自前の字句解析・構文解析・木走査インタプリタで
// 実行する。サンドボックス: io/os.execute/require/loadstring/_G 等は提供せず、
// 組み込みは文字列・表・数学・mw.text 等の読み取り専用サブセットのみ。
// ステップ数・実行時間・出力長・文字列長・表サイズ・呼び出し深さに上限を課し、
// 無限ループや巨大文字列生成でサーバーを止められないようにする。

export interface LuaLimits {
  maxSteps?: number;
  maxTimeMs?: number;
  maxOutputLength?: number;
  maxStringLength?: number;
  maxTableSize?: number;
  maxCallDepth?: number;
  maxSourceLength?: number;
}

export interface InvokeOptions extends LuaLimits {
  /** frame.args の位置引数（1 始まり）。 */
  args?: (string | number | boolean)[];
  /** frame.args の名前付き引数。 */
  namedArgs?: Record<string, string | number | boolean>;
  /** frame:getParent().args（テンプレート経由呼び出しの親引数）。 */
  parentArgs?: (string | number | boolean)[];
  parentNamedArgs?: Record<string, string | number | boolean>;
  /** frame:getTitle() 相当（呼び出し元ページ名）。 */
  title?: string;
}

export interface InvokeResult {
  result: string;
  steps: number;
}

export class LuaSubsetError extends Error {
  readonly code: string;
  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}

/* ---------------- 値の表現 ---------------- */

type LuaValue = null | boolean | number | string | LuaTable | LuaFunction;

class LuaTable {
  readonly map = new Map<string | number | boolean, LuaValue>();
  metatable: LuaTable | null = null;
}

type LuaFunction =
  | {
      kind: "lua";
      params: string[];
      vararg: boolean;
      body: Stmt[];
      env: Env;
      line: number;
    }
  | {
      kind: "builtin";
      name: string;
      fn: (interp: Interp, args: LuaValue[]) => LuaValue[];
    };

interface Env {
  vars: Map<string, LuaValue>;
  parent: Env | null;
}

const isTable = (v: LuaValue | undefined): v is LuaTable => v instanceof LuaTable;
const isFunction = (v: LuaValue | undefined): v is LuaFunction =>
  typeof v === "object" && v !== null && !(v instanceof LuaTable);

function typeName(v: LuaValue): string {
  if (v === null) return "nil";
  if (isTable(v)) return "table";
  if (isFunction(v)) return "function";
  return typeof v; // boolean | number | string
}

const truthy = (v: LuaValue): boolean => v !== null && v !== false;

function numToLuaString(n: number): string {
  if (Number.isNaN(n)) return "nan";
  if (n === Infinity) return "inf";
  if (n === -Infinity) return "-inf";
  if (Number.isInteger(n) && Math.abs(n) < 1e15) return String(n);
  // Lua 5.1 の %.14g 相当
  let s = n.toPrecision(14);
  if (s.includes("e") || s.includes("E")) {
    s = s.replace(/\.?0+(e[+-]?\d+)$/i, "$1");
  } else if (s.includes(".")) {
    s = s.replace(/0+$/, "").replace(/\.$/, "");
  }
  return s;
}

/* ---------------- 字句解析 ---------------- */

interface Token {
  type: "name" | "number" | "string" | "op" | "eof";
  value: string;
  line: number;
}

const KEYWORDS = new Set([
  "and", "break", "do", "else", "elseif", "end", "false", "for",
  "function", "goto", "if", "in", "local", "nil", "not", "or",
  "repeat", "return", "then", "true", "until", "while",
]);

function tokenize(src: string): Token[] {
  const tokens: Token[] = [];
  let i = 0;
  let line = 1;
  const err = (msg: string) => new LuaSubsetError("syntax", `モジュール構文エラー（${line}行目）: ${msg}`);
  const longBracket = (pos: number): { level: number; start: number } | null => {
    if (src[pos] !== "[") return null;
    let j = pos + 1;
    while (src[j] === "=") j++;
    if (src[j] === "[") return { level: j - pos - 1, start: j + 1 };
    return null;
  };
  while (i < src.length) {
    const ch = src[i] ?? "";
    if (ch === "\n") { line++; i++; continue; }
    if (ch === " " || ch === "\t" || ch === "\r" || ch === "\f" || ch === "\v") { i++; continue; }
    // コメント
    if (ch === "-" && src[i + 1] === "-") {
      const lb = longBracket(i + 2);
      if (lb) {
        const close = `]${"=".repeat(lb.level)}]`;
        const end = src.indexOf(close, lb.start);
        if (end < 0) throw err("長括弧コメントが閉じていません");
        line += src.slice(i, end + close.length).split("\n").length - 1;
        i = end + close.length;
      } else {
        while (i < src.length && src[i] !== "\n") i++;
      }
      continue;
    }
    // 長括弧文字列 [[...]]
    if (ch === "[") {
      const lb = longBracket(i);
      if (lb) {
        const close = `]${"=".repeat(lb.level)}]`;
        const end = src.indexOf(close, lb.start);
        if (end < 0) throw err("長括弧文字列が閉じていません");
        let text = src.slice(lb.start, end);
        if (text.startsWith("\n")) text = text.slice(1);
        tokens.push({ type: "string", value: text, line });
        line += src.slice(i, end + close.length).split("\n").length - 1;
        i = end + close.length;
        continue;
      }
    }
    // 文字列
    if (ch === '"' || ch === "'") {
      const quote = ch;
      let j = i + 1;
      let out = "";
      while (j < src.length && src[j] !== quote) {
        const c = src[j] ?? "";
        if (c === "\n") throw err("文字列が閉じていません");
        if (c === "\\") {
          const e = src[j + 1] ?? "";
          const simple: Record<string, string> = {
            n: "\n", t: "\t", r: "\r", a: "\x07", b: "\b", f: "\f", v: "\v",
            "\\": "\\", '"': '"', "'": "'",
          };
          if (e in simple) { out += simple[e]; j += 2; }
          else if (e === "\n") { out += "\n"; line++; j += 2; }
          else if (e === "x") {
            const hex = src.slice(j + 2, j + 4);
            if (!/^[0-9a-fA-F]{2}$/.test(hex)) throw err("\\x エスケープが不正です");
            out += String.fromCharCode(parseInt(hex, 16)); j += 4;
          } else if (e === "u" && src[j + 2] === "{") {
            const close = src.indexOf("}", j + 3);
            if (close < 0) throw err("\\u エスケープが不正です");
            out += String.fromCodePoint(parseInt(src.slice(j + 3, close), 16) || 0);
            j = close + 1;
          } else if (/[0-9]/.test(e)) {
            let k = j + 1;
            let digits = "";
            while (k < src.length && digits.length < 3 && /[0-9]/.test(src[k] ?? "")) digits += src[k++];
            out += String.fromCharCode(Number(digits) % 256);
            j = k;
          } else if (e === "z") {
            j += 2;
            while (j < src.length && /\s/.test(src[j] ?? "")) { if (src[j] === "\n") line++; j++; }
          } else throw err(`不明なエスケープ \\${e}`);
        } else { out += c; j++; }
      }
      if (j >= src.length) throw err("文字列が閉じていません");
      tokens.push({ type: "string", value: out, line });
      i = j + 1;
      continue;
    }
    // 数値
    if (/[0-9]/.test(ch) || (ch === "." && /[0-9]/.test(src[i + 1] ?? ""))) {
      const m = /^(0[xX][0-9a-fA-F]+|\d+\.?\d*(?:[eE][+-]?\d+)?|\.\d+(?:[eE][+-]?\d+)?)/.exec(src.slice(i));
      if (!m) throw err("数値が不正です");
      tokens.push({ type: "number", value: m[0], line });
      i += m[0].length;
      continue;
    }
    // 名前・キーワード
    if (/[A-Za-z_]/.test(ch) || ch.charCodeAt(0) >= 128) {
      let j = i;
      while (j < src.length && /[A-Za-z0-9_]/.test(src[j] ?? "")) j++;
      if (j === i) throw err(`予期しない文字「${ch}」`);
      tokens.push({ type: "name", value: src.slice(i, j), line });
      i = j;
      continue;
    }
    // 演算子・記号
    const three = src.slice(i, i + 3);
    const two = src.slice(i, i + 2);
    if (three === "...") { tokens.push({ type: "op", value: "...", line }); i += 3; continue; }
    if (["..", "==", "~=", "<=", ">=", "//", "<<", ">>", "::"].includes(two)) {
      tokens.push({ type: "op", value: two, line }); i += 2; continue;
    }
    if ("+-*/%^#=<>(){}[];:,.|&~".includes(ch)) {
      tokens.push({ type: "op", value: ch, line }); i++; continue;
    }
    throw err(`予期しない文字「${ch}」`);
  }
  tokens.push({ type: "eof", value: "", line });
  return tokens;
}

/* ---------------- 構文解析 ---------------- */

interface Expr {
  t: string;
  line: number;
  value?: string | number | boolean | null;
  name?: string;
  op?: string;
  obj?: Expr;
  key?: Expr;
  fn?: Expr;
  args?: Expr[];
  left?: Expr;
  right?: Expr;
  params?: string[];
  vararg?: boolean;
  body?: Stmt[];
  fields?: { key: Expr | null; value: Expr }[];
  method?: string;
}

interface Stmt {
  t: string;
  line: number;
  names?: string[];
  exprs?: Expr[];
  targets?: Expr[];
  cond?: Expr;
  thenBody?: Stmt[];
  elseBody?: Stmt[];
  arms?: { cond: Expr; body: Stmt[] }[];
  body?: Stmt[];
  varName?: string;
  varNames?: string[];
  from?: Expr;
  to?: Expr;
  step?: Expr;
  func?: Expr;
  target?: Expr;
}

const BIN_PREC: Record<string, { prec: number; right?: boolean }> = {
  or: { prec: 1 }, and: { prec: 2 },
  "<": { prec: 3 }, ">": { prec: 3 }, "<=": { prec: 3 }, ">=": { prec: 3 },
  "~=": { prec: 3 }, "==": { prec: 3 },
  "|": { prec: 4 }, "~": { prec: 5 }, "&": { prec: 6 },
  "<<": { prec: 7 }, ">>": { prec: 7 },
  "..": { prec: 8, right: true },
  "+": { prec: 9 }, "-": { prec: 9 },
  "*": { prec: 10 }, "/": { prec: 10 }, "//": { prec: 10 }, "%": { prec: 10 },
  "^": { prec: 12, right: true },
};

class Parser {
  private pos = 0;
  constructor(private tokens: Token[]) {}
  private peek(): Token { return this.tokens[this.pos] ?? { type: "eof", value: "", line: 0 }; }
  private next(): Token { return this.tokens[this.pos++] ?? { type: "eof", value: "", line: 0 }; }
  private err(msg: string): LuaSubsetError {
    return new LuaSubsetError("syntax", `モジュール構文エラー（${this.peek().line}行目）: ${msg}（「${this.peek().value || "EOF"}」付近）`);
  }
  private is(value: string): boolean {
    const tk = this.peek();
    return (tk.type === "op" || tk.type === "name") && tk.value === value;
  }
  private accept(value: string): boolean {
    if (this.is(value)) { this.pos++; return true; }
    return false;
  }
  private expect(value: string): void {
    if (!this.accept(value)) throw this.err(`「${value}」が必要です`);
  }
  private expectName(): string {
    const tk = this.next();
    if (tk.type !== "name" || KEYWORDS.has(tk.value)) {
      throw new LuaSubsetError("syntax", `モジュール構文エラー（${tk.line}行目）: 名前が必要です（「${tk.value}」）`);
    }
    return tk.value;
  }

  parseChunk(): Stmt[] {
    const body = this.parseBlock(new Set());
    if (this.peek().type !== "eof") throw this.err("予期しないトークンです");
    return body;
  }

  private parseBlock(stops: Set<string>): Stmt[] {
    const stmts: Stmt[] = [];
    for (;;) {
      const tk = this.peek();
      if (tk.type === "eof" || stops.has(tk.value)) break;
      if (this.is("return")) {
        this.next();
        const line = tk.line;
        let exprs: Expr[] = [];
        const nx = this.peek();
        if (nx.type !== "eof" && !stops.has(nx.value) && nx.value !== ";") {
          exprs = this.parseExprList();
        }
        this.accept(";");
        stmts.push({ t: "return", line, exprs });
        break;
      }
      const stmt = this.parseStmt();
      if (stmt) stmts.push(stmt);
    }
    return stmts;
  }

  private parseStmt(): Stmt | null {
    const tk = this.peek();
    const line = tk.line;
    if (this.accept(";")) return null;
    if (this.accept("do")) {
      const body = this.parseBlock(new Set(["end"]));
      this.expect("end");
      return { t: "do", line, body };
    }
    if (this.accept("while")) {
      const cond = this.parseExpr();
      this.expect("do");
      const body = this.parseBlock(new Set(["end"]));
      this.expect("end");
      return { t: "while", line, cond, body };
    }
    if (this.accept("repeat")) {
      const body = this.parseBlock(new Set(["until"]));
      this.expect("until");
      const cond = this.parseExpr();
      return { t: "repeat", line, cond, body };
    }
    if (this.accept("if")) {
      const arms: { cond: Expr; body: Stmt[] }[] = [];
      const cond = this.parseExpr();
      this.expect("then");
      arms.push({ cond, body: this.parseBlock(new Set(["elseif", "else", "end"])) });
      while (this.accept("elseif")) {
        const c = this.parseExpr();
        this.expect("then");
        arms.push({ cond: c, body: this.parseBlock(new Set(["elseif", "else", "end"])) });
      }
      let elseBody: Stmt[] | undefined;
      if (this.accept("else")) elseBody = this.parseBlock(new Set(["end"]));
      this.expect("end");
      return { t: "if", line, arms, elseBody };
    }
    if (this.accept("for")) {
      const first = this.expectName();
      if (this.accept("=")) {
        const from = this.parseExpr();
        this.expect(",");
        const to = this.parseExpr();
        let step: Expr | undefined;
        if (this.accept(",")) step = this.parseExpr();
        this.expect("do");
        const body = this.parseBlock(new Set(["end"]));
        this.expect("end");
        return { t: "fornum", line, varName: first, from, to, step, body };
      }
      const names = [first];
      while (this.accept(",")) names.push(this.expectName());
      this.expect("in");
      const exprs = this.parseExprList();
      this.expect("do");
      const body = this.parseBlock(new Set(["end"]));
      this.expect("end");
      return { t: "forgen", line, varNames: names, exprs, body };
    }
    if (this.accept("break")) return { t: "break", line };
    if (this.accept("local")) {
      if (this.accept("function")) {
        const name = this.expectName();
        const func = this.parseFuncBody(line, false);
        return { t: "localfunc", line, varName: name, func };
      }
      const names = [this.expectName()];
      while (this.accept(",")) names.push(this.expectName());
      let exprs: Expr[] = [];
      if (this.accept("=")) exprs = this.parseExprList();
      return { t: "local", line, names, exprs };
    }
    if (this.accept("function")) {
      // function a.b.c:m(...) end
      let target: Expr = { t: "name", line, name: this.expectName() };
      let method: string | undefined;
      for (;;) {
        if (this.accept(".")) {
          target = { t: "index", line, obj: target, key: { t: "string", line, value: this.expectName() } };
        } else if (this.accept(":")) {
          method = this.expectName();
          target = { t: "index", line, obj: target, key: { t: "string", line, value: method } };
          break;
        } else break;
      }
      const func = this.parseFuncBody(line, method !== undefined);
      return { t: "funcdef", line, target, func };
    }
    // 代入または関数呼び出し文
    const first = this.parseSuffixedExpr();
    if (this.is("=") || this.is(",")) {
      const targets = [first];
      while (this.accept(",")) targets.push(this.parseSuffixedExpr());
      this.expect("=");
      const exprs = this.parseExprList();
      for (const tg of targets) {
        if (tg.t !== "name" && tg.t !== "index") throw this.err("代入先が不正です");
      }
      return { t: "assign", line, targets, exprs };
    }
    if (first.t === "call" || first.t === "methodcall") {
      return { t: "callstmt", line, exprs: [first] };
    }
    throw this.err("文として解釈できません（代入か関数呼び出しが必要です）");
  }

  private parseFuncBody(line: number, isMethod: boolean): Expr {
    this.expect("(");
    const params: string[] = isMethod ? ["self"] : [];
    let vararg = false;
    if (!this.is(")")) {
      for (;;) {
        if (this.accept("...")) { vararg = true; break; }
        params.push(this.expectName());
        if (!this.accept(",")) break;
      }
    }
    this.expect(")");
    const body = this.parseBlock(new Set(["end"]));
    this.expect("end");
    return { t: "function", line, params, vararg, body };
  }

  private parseExprList(): Expr[] {
    const list = [this.parseExpr()];
    while (this.accept(",")) list.push(this.parseExpr());
    return list;
  }

  parseExpr(minPrec = 0): Expr {
    const tk = this.peek();
    let left: Expr;
    if (this.is("not") || this.is("-") || this.is("#") || this.is("~")) {
      const op = this.next().value;
      const operand = this.parseExpr(11);
      left = { t: "unop", line: tk.line, op, obj: operand };
    } else {
      left = this.parseSimpleExpr();
    }
    for (;;) {
      const opTk = this.peek();
      const op = opTk.value;
      const info = BIN_PREC[op];
      if (!info || info.prec <= minPrec) break;
      if (opTk.type !== "op" && op !== "and" && op !== "or") break;
      this.next();
      const right = this.parseExpr(info.right ? info.prec - 1 : info.prec);
      left = { t: "binop", line: opTk.line, op, left, right };
    }
    return left;
  }

  private parseSimpleExpr(): Expr {
    const tk = this.peek();
    const line = tk.line;
    if (this.accept("nil")) return { t: "nil", line, value: null };
    if (this.accept("true")) return { t: "bool", line, value: true };
    if (this.accept("false")) return { t: "bool", line, value: false };
    if (tk.type === "number") {
      this.next();
      const n = /^0[xX]/.test(tk.value) ? parseInt(tk.value, 16) : Number(tk.value);
      return { t: "number", line, value: n };
    }
    if (tk.type === "string") {
      this.next();
      return { t: "string", line, value: tk.value };
    }
    if (this.accept("...")) return { t: "vararg", line };
    if (this.accept("function")) return this.parseFuncBody(line, false);
    if (this.is("{")) return this.parseTable();
    return this.parseSuffixedExpr();
  }

  private parseTable(): Expr {
    const line = this.peek().line;
    this.expect("{");
    const fields: { key: Expr | null; value: Expr }[] = [];
    while (!this.is("}")) {
      if (this.accept("[")) {
        const key = this.parseExpr();
        this.expect("]");
        this.expect("=");
        fields.push({ key, value: this.parseExpr() });
      } else if (
        this.peek().type === "name" && !KEYWORDS.has(this.peek().value) &&
        (this.tokens[this.pos + 1]?.value === "=")
      ) {
        const name = this.next().value;
        this.expect("=");
        fields.push({ key: { t: "string", line, value: name }, value: this.parseExpr() });
      } else {
        fields.push({ key: null, value: this.parseExpr() });
      }
      if (!this.accept(",") && !this.accept(";")) break;
    }
    this.expect("}");
    return { t: "table", line, fields };
  }

  private parseSuffixedExpr(): Expr {
    const line = this.peek().line;
    let expr: Expr;
    if (this.accept("(")) {
      expr = { t: "paren", line, obj: this.parseExpr() };
      this.expect(")");
    } else {
      expr = { t: "name", line, name: this.expectName() };
    }
    for (;;) {
      const tkLine = this.peek().line;
      if (this.accept(".")) {
        expr = { t: "index", line: tkLine, obj: expr, key: { t: "string", line: tkLine, value: this.expectName() } };
      } else if (this.accept("[")) {
        const key = this.parseExpr();
        this.expect("]");
        expr = { t: "index", line: tkLine, obj: expr, key };
      } else if (this.accept(":")) {
        const method = this.expectName();
        const args = this.parseCallArgs();
        expr = { t: "methodcall", line: tkLine, obj: expr, method, args };
      } else if (this.is("(") || this.peek().type === "string" || this.is("{")) {
        const args = this.parseCallArgs();
        expr = { t: "call", line: tkLine, fn: expr, args };
      } else break;
    }
    return expr;
  }

  private parseCallArgs(): Expr[] {
    const tk = this.peek();
    if (tk.type === "string") {
      this.next();
      return [{ t: "string", line: tk.line, value: tk.value }];
    }
    if (this.is("{")) return [this.parseTable()];
    this.expect("(");
    if (this.accept(")")) return [];
    const args = this.parseExprList();
    this.expect(")");
    return args;
  }
}

/* ---------------- インタプリタ ---------------- */

class ReturnSignal {
  constructor(readonly values: LuaValue[]) {}
}
class BreakSignal {}

interface ResolvedLimits {
  maxSteps: number;
  maxTimeMs: number;
  maxOutputLength: number;
  maxStringLength: number;
  maxTableSize: number;
  maxCallDepth: number;
  maxSourceLength: number;
}

const DEFAULT_LIMITS: ResolvedLimits = {
  maxSteps: 100_000,
  maxTimeMs: 500,
  maxOutputLength: 20_000,
  maxStringLength: 50_000,
  maxTableSize: 10_000,
  maxCallDepth: 50,
  maxSourceLength: 30_000,
};

function resolveLimits(opts?: LuaLimits): ResolvedLimits {
  const clamp = (v: number | undefined, def: number, max: number) =>
    v === undefined || !Number.isFinite(v) ? def : Math.max(1, Math.min(max, Math.floor(v)));
  return {
    maxSteps: clamp(opts?.maxSteps, DEFAULT_LIMITS.maxSteps, 1_000_000),
    maxTimeMs: clamp(opts?.maxTimeMs, DEFAULT_LIMITS.maxTimeMs, 5_000),
    maxOutputLength: clamp(opts?.maxOutputLength, DEFAULT_LIMITS.maxOutputLength, 100_000),
    maxStringLength: clamp(opts?.maxStringLength, DEFAULT_LIMITS.maxStringLength, 200_000),
    maxTableSize: clamp(opts?.maxTableSize, DEFAULT_LIMITS.maxTableSize, 50_000),
    maxCallDepth: clamp(opts?.maxCallDepth, DEFAULT_LIMITS.maxCallDepth, 200),
    maxSourceLength: clamp(opts?.maxSourceLength, DEFAULT_LIMITS.maxSourceLength, 100_000),
  };
}

class Interp {
  steps = 0;
  private depth = 0;
  private startedAt = Date.now();
  readonly globals = new Map<string, LuaValue>();
  readonly printed: string[] = [];
  currentFrame: LuaTable | null = null;

  constructor(readonly limits: ResolvedLimits) {
    installBuiltins(this);
  }

  tick(line: number): void {
    this.steps++;
    if (this.steps > this.limits.maxSteps) {
      throw new LuaSubsetError("step_limit", `モジュール実行ステップ上限（${this.limits.maxSteps}）を超えました（${line}行目付近）。無限ループの可能性があります`);
    }
    if ((this.steps & 1023) === 0 && Date.now() - this.startedAt > this.limits.maxTimeMs) {
      throw new LuaSubsetError("time_limit", `モジュール実行時間上限（${this.limits.maxTimeMs}ms）を超えました`);
    }
  }

  checkString(s: string, line: number): string {
    if (s.length > this.limits.maxStringLength) {
      throw new LuaSubsetError("string_limit", `モジュールが生成した文字列が上限（${this.limits.maxStringLength}文字）を超えました（${line}行目付近）`);
    }
    return s;
  }

  runtimeErr(line: number, msg: string): LuaSubsetError {
    return new LuaSubsetError("runtime", `モジュール実行エラー（${line}行目）: ${msg}`);
  }

  lookup(env: Env, name: string): LuaValue {
    for (let e: Env | null = env; e; e = e.parent) {
      if (e.vars.has(name)) return e.vars.get(name) ?? null;
    }
    return this.globals.get(name) ?? null;
  }

  assignName(env: Env, name: string, value: LuaValue): void {
    for (let e: Env | null = env; e; e = e.parent) {
      if (e.vars.has(name)) { e.vars.set(name, value); return; }
    }
    this.globals.set(name, value);
  }

  tableGet(table: LuaTable, key: LuaValue, line: number): LuaValue {
    const k = this.normalizeKey(key, line, true);
    if (k === null) return null;
    const v = table.map.get(k);
    if (v !== undefined && v !== null) return v;
    const mt = table.metatable;
    if (mt) {
      const index = mt.map.get("__index");
      if (isTable(index)) return this.tableGet(index, key, line);
      if (isFunction(index)) return this.callValue(index, [table, key], line)[0] ?? null;
    }
    return null;
  }

  tableSet(table: LuaTable, key: LuaValue, value: LuaValue, line: number): void {
    const k = this.normalizeKey(key, line, false);
    if (k === null) return;
    if (value === null) { table.map.delete(k); return; }
    if (!table.map.has(k) && table.map.size >= this.limits.maxTableSize) {
      throw new LuaSubsetError("table_limit", `モジュールの表サイズ上限（${this.limits.maxTableSize}件）を超えました（${line}行目付近）`);
    }
    table.map.set(k, value);
  }

  private normalizeKey(key: LuaValue, line: number, forGet: boolean): string | number | boolean | null {
    if (key === null) {
      if (forGet) return null;
      throw this.runtimeErr(line, "表のキーに nil は使えません");
    }
    if (typeof key === "number") {
      if (Number.isNaN(key)) throw this.runtimeErr(line, "表のキーに NaN は使えません");
      return key;
    }
    if (typeof key === "string" || typeof key === "boolean") return key;
    // 表・関数は同一性キーとして文字列化できないため未対応（明示エラー）
    throw this.runtimeErr(line, `表のキーに ${typeName(key)} は使えません（Musepedia Luaサブセット）`);
  }

  indexValue(obj: LuaValue, key: LuaValue, line: number): LuaValue {
    if (isTable(obj)) return this.tableGet(obj, key, line);
    if (typeof obj === "string") {
      const lib = this.globals.get("string");
      if (isTable(lib) && typeof key === "string") return lib.map.get(key) ?? null;
      return null;
    }
    throw this.runtimeErr(line, `${typeName(obj)} 値にインデックス参照はできません`);
  }

  toNumber(v: LuaValue, line: number, what = "算術演算"): number {
    if (typeof v === "number") return v;
    if (typeof v === "string") {
      const n = Number(v.trim());
      if (v.trim() !== "" && !Number.isNaN(n)) return n;
      const hex = /^0[xX][0-9a-fA-F]+$/.exec(v.trim());
      if (hex) return parseInt(v.trim(), 16);
    }
    throw this.runtimeErr(line, `${what}に ${typeName(v)} 値は使えません`);
  }

  toLuaString(v: LuaValue, line: number): string {
    if (typeof v === "string") return v;
    if (typeof v === "number") return numToLuaString(v);
    if (isTable(v) && v.metatable) {
      const ts = v.metatable.map.get("__tostring");
      if (isFunction(ts)) {
        const r = this.callValue(ts, [v], line)[0] ?? null;
        if (typeof r === "string") return r;
      }
    }
    throw this.runtimeErr(line, `${typeName(v)} 値を文字列に連結できません`);
  }

  callValue(fn: LuaValue, args: LuaValue[], line: number): LuaValue[] {
    this.tick(line);
    if (isTable(fn)) {
      const call = fn.metatable?.map.get("__call");
      if (isFunction(call)) return this.callValue(call, [fn, ...args], line);
      throw this.runtimeErr(line, "表値は呼び出せません（__call がありません）");
    }
    if (!isFunction(fn)) {
      throw this.runtimeErr(line, `${typeName(fn)} 値は呼び出せません`);
    }
    if (fn.kind === "builtin") return fn.fn(this, args);
    if (this.depth >= this.limits.maxCallDepth) {
      throw new LuaSubsetError("depth_limit", `モジュールの関数呼び出し深さ上限（${this.limits.maxCallDepth}）を超えました。再帰が深すぎます`);
    }
    this.depth++;
    try {
      const env: Env = { vars: new Map(), parent: fn.env };
      fn.params.forEach((p, idx) => env.vars.set(p, args[idx] ?? null));
      const varargs = fn.vararg ? args.slice(fn.params.length) : [];
      try {
        this.execBlock(fn.body, env, varargs);
      } catch (e) {
        if (e instanceof ReturnSignal) return e.values;
        throw e;
      }
      return [];
    } finally {
      this.depth--;
    }
  }

  execBlock(stmts: Stmt[], env: Env, varargs: LuaValue[]): void {
    for (const stmt of stmts) this.execStmt(stmt, env, varargs);
  }

  private evalList(exprs: Expr[], env: Env, varargs: LuaValue[]): LuaValue[] {
    const out: LuaValue[] = [];
    exprs.forEach((expr, idx) => {
      if (idx === exprs.length - 1) out.push(...this.evalMulti(expr, env, varargs));
      else out.push(this.evalExpr(expr, env, varargs));
    });
    return out;
  }

  private evalMulti(expr: Expr, env: Env, varargs: LuaValue[]): LuaValue[] {
    if (expr.t === "call" || expr.t === "methodcall") return this.evalCallMulti(expr, env, varargs);
    if (expr.t === "vararg") return [...varargs];
    return [this.evalExpr(expr, env, varargs)];
  }

  private evalCallMulti(expr: Expr, env: Env, varargs: LuaValue[]): LuaValue[] {
    if (expr.t === "methodcall") {
      const obj = this.evalExpr(expr.obj as Expr, env, varargs);
      const fn = this.indexValue(obj, expr.method ?? "", expr.line);
      const args = [obj, ...this.evalList(expr.args ?? [], env, varargs)];
      return this.callValue(fn, args, expr.line);
    }
    const fn = this.evalExpr(expr.fn as Expr, env, varargs);
    const args = this.evalList(expr.args ?? [], env, varargs);
    return this.callValue(fn, args, expr.line);
  }

  evalExpr(expr: Expr, env: Env, varargs: LuaValue[]): LuaValue {
    this.tick(expr.line);
    switch (expr.t) {
      case "nil": return null;
      case "bool": return expr.value === true;
      case "number": return typeof expr.value === "number" ? expr.value : 0;
      case "string": return typeof expr.value === "string" ? expr.value : "";
      case "vararg": return varargs[0] ?? null;
      case "paren": return this.evalExpr(expr.obj as Expr, env, varargs);
      case "name": return this.lookup(env, expr.name ?? "");
      case "index": {
        const obj = this.evalExpr(expr.obj as Expr, env, varargs);
        const key = this.evalExpr(expr.key as Expr, env, varargs);
        return this.indexValue(obj, key, expr.line);
      }
      case "call":
      case "methodcall":
        return this.evalCallMulti(expr, env, varargs)[0] ?? null;
      case "function":
        return {
          kind: "lua",
          params: expr.params ?? [],
          vararg: expr.vararg === true,
          body: expr.body ?? [],
          env,
          line: expr.line,
        };
      case "table": {
        const table = new LuaTable();
        let seq = 1;
        const fields = expr.fields ?? [];
        fields.forEach((field, idx) => {
          if (field.key === null) {
            if (idx === fields.length - 1) {
              for (const v of this.evalMulti(field.value, env, varargs)) {
                this.tableSet(table, seq++, v, expr.line);
              }
            } else {
              this.tableSet(table, seq++, this.evalExpr(field.value, env, varargs), expr.line);
            }
          } else {
            const key = this.evalExpr(field.key, env, varargs);
            this.tableSet(table, key, this.evalExpr(field.value, env, varargs), expr.line);
          }
        });
        return table;
      }
      case "unop": {
        const v = this.evalExpr(expr.obj as Expr, env, varargs);
        if (expr.op === "not") return !truthy(v);
        if (expr.op === "-") return -this.toNumber(v, expr.line);
        if (expr.op === "~") return ~Math.trunc(this.toNumber(v, expr.line, "ビット演算"));
        if (expr.op === "#") {
          if (typeof v === "string") return new TextEncoder().encode(v).length;
          if (isTable(v)) {
            let n = 0;
            while (v.map.has(n + 1) && v.map.get(n + 1) !== null) n++;
            return n;
          }
          throw this.runtimeErr(expr.line, `${typeName(v)} 値の長さは取得できません`);
        }
        throw this.runtimeErr(expr.line, `未対応の単項演算子 ${expr.op}`);
      }
      case "binop": return this.evalBinop(expr, env, varargs);
      default:
        throw this.runtimeErr(expr.line, `未対応の式です: ${expr.t}`);
    }
  }

  private evalBinop(expr: Expr, env: Env, varargs: LuaValue[]): LuaValue {
    const op = expr.op ?? "";
    if (op === "and") {
      const left = this.evalExpr(expr.left as Expr, env, varargs);
      return truthy(left) ? this.evalExpr(expr.right as Expr, env, varargs) : left;
    }
    if (op === "or") {
      const left = this.evalExpr(expr.left as Expr, env, varargs);
      return truthy(left) ? left : this.evalExpr(expr.right as Expr, env, varargs);
    }
    const left = this.evalExpr(expr.left as Expr, env, varargs);
    const right = this.evalExpr(expr.right as Expr, env, varargs);
    switch (op) {
      case "==": return left === right;
      case "~=": return left !== right;
      case "<": case ">": case "<=": case ">=": {
        if (typeof left === "number" && typeof right === "number") {
          return op === "<" ? left < right : op === ">" ? left > right : op === "<=" ? left <= right : left >= right;
        }
        if (typeof left === "string" && typeof right === "string") {
          return op === "<" ? left < right : op === ">" ? left > right : op === "<=" ? left <= right : left >= right;
        }
        throw this.runtimeErr(expr.line, `${typeName(left)} と ${typeName(right)} は比較できません`);
      }
      case "..": {
        const s = this.toLuaString(left, expr.line) + this.toLuaString(right, expr.line);
        return this.checkString(s, expr.line);
      }
      case "+": return this.toNumber(left, expr.line) + this.toNumber(right, expr.line);
      case "-": return this.toNumber(left, expr.line) - this.toNumber(right, expr.line);
      case "*": return this.toNumber(left, expr.line) * this.toNumber(right, expr.line);
      case "/": return this.toNumber(left, expr.line) / this.toNumber(right, expr.line);
      case "//": return Math.floor(this.toNumber(left, expr.line) / this.toNumber(right, expr.line));
      case "%": {
        const a = this.toNumber(left, expr.line);
        const b = this.toNumber(right, expr.line);
        return a - Math.floor(a / b) * b;
      }
      case "^": return Math.pow(this.toNumber(left, expr.line), this.toNumber(right, expr.line));
      case "&": return Math.trunc(this.toNumber(left, expr.line, "ビット演算")) & Math.trunc(this.toNumber(right, expr.line, "ビット演算"));
      case "|": return Math.trunc(this.toNumber(left, expr.line, "ビット演算")) | Math.trunc(this.toNumber(right, expr.line, "ビット演算"));
      case "~": return Math.trunc(this.toNumber(left, expr.line, "ビット演算")) ^ Math.trunc(this.toNumber(right, expr.line, "ビット演算"));
      case "<<": return Math.trunc(this.toNumber(left, expr.line, "ビット演算")) << Math.trunc(this.toNumber(right, expr.line, "ビット演算"));
      case ">>": return Math.trunc(this.toNumber(left, expr.line, "ビット演算")) >> Math.trunc(this.toNumber(right, expr.line, "ビット演算"));
      default:
        throw this.runtimeErr(expr.line, `未対応の演算子 ${op}`);
    }
  }

  execStmt(stmt: Stmt, env: Env, varargs: LuaValue[]): void {
    this.tick(stmt.line);
    switch (stmt.t) {
      case "do":
        this.execBlock(stmt.body ?? [], { vars: new Map(), parent: env }, varargs);
        return;
      case "local": {
        const values = this.evalList(stmt.exprs ?? [], env, varargs);
        (stmt.names ?? []).forEach((name, idx) => env.vars.set(name, values[idx] ?? null));
        return;
      }
      case "localfunc": {
        const fn = this.evalExpr(stmt.func as Expr, env, varargs);
        env.vars.set(stmt.varName ?? "", fn);
        return;
      }
      case "funcdef": {
        const fn = this.evalExpr(stmt.func as Expr, env, varargs);
        this.assignTarget(stmt.target as Expr, fn, env, varargs);
        return;
      }
      case "assign": {
        const values = this.evalList(stmt.exprs ?? [], env, varargs);
        (stmt.targets ?? []).forEach((target, idx) => {
          this.assignTarget(target, values[idx] ?? null, env, varargs);
        });
        return;
      }
      case "callstmt":
        if (stmt.exprs?.[0]) this.evalExpr(stmt.exprs[0], env, varargs);
        return;
      case "return":
        throw new ReturnSignal(this.evalList(stmt.exprs ?? [], env, varargs));
      case "break":
        throw new BreakSignal();
      case "if": {
        for (const arm of stmt.arms ?? []) {
          if (truthy(this.evalExpr(arm.cond, env, varargs))) {
            this.execBlock(arm.body, { vars: new Map(), parent: env }, varargs);
            return;
          }
        }
        if (stmt.elseBody) this.execBlock(stmt.elseBody, { vars: new Map(), parent: env }, varargs);
        return;
      }
      case "while": {
        while (truthy(this.evalExpr(stmt.cond as Expr, env, varargs))) {
          this.tick(stmt.line);
          try {
            this.execBlock(stmt.body ?? [], { vars: new Map(), parent: env }, varargs);
          } catch (e) {
            if (e instanceof BreakSignal) break;
            throw e;
          }
        }
        return;
      }
      case "repeat": {
        for (;;) {
          this.tick(stmt.line);
          const scope: Env = { vars: new Map(), parent: env };
          try {
            this.execBlock(stmt.body ?? [], scope, varargs);
          } catch (e) {
            if (e instanceof BreakSignal) break;
            throw e;
          }
          if (truthy(this.evalExpr(stmt.cond as Expr, scope, varargs))) break;
        }
        return;
      }
      case "fornum": {
        const from = this.toNumber(this.evalExpr(stmt.from as Expr, env, varargs), stmt.line, "for の初期値");
        const to = this.toNumber(this.evalExpr(stmt.to as Expr, env, varargs), stmt.line, "for の上限");
        const step = stmt.step ? this.toNumber(this.evalExpr(stmt.step, env, varargs), stmt.line, "for の増分") : 1;
        if (step === 0) throw this.runtimeErr(stmt.line, "for の増分に 0 は使えません");
        for (let i = from; step > 0 ? i <= to : i >= to; i += step) {
          this.tick(stmt.line);
          const scope: Env = { vars: new Map([[stmt.varName ?? "", i]]), parent: env };
          try {
            this.execBlock(stmt.body ?? [], scope, varargs);
          } catch (e) {
            if (e instanceof BreakSignal) break;
            throw e;
          }
        }
        return;
      }
      case "forgen": {
        const values = this.evalList(stmt.exprs ?? [], env, varargs);
        const iterFn = values[0] ?? null;
        let state: LuaValue = values[1] ?? null;
        let control: LuaValue = values[2] ?? null;
        for (;;) {
          this.tick(stmt.line);
          const results = this.callValue(iterFn, [state, control], stmt.line);
          const first = results[0] ?? null;
          if (first === null) break;
          control = first;
          const scope: Env = { vars: new Map(), parent: env };
          (stmt.varNames ?? []).forEach((name, idx) => scope.vars.set(name, results[idx] ?? null));
          try {
            this.execBlock(stmt.body ?? [], scope, varargs);
          } catch (e) {
            if (e instanceof BreakSignal) break;
            throw e;
          }
          void state;
        }
        return;
      }
      default:
        throw this.runtimeErr(stmt.line, `未対応の文です: ${stmt.t}`);
    }
  }

  private assignTarget(target: Expr, value: LuaValue, env: Env, varargs: LuaValue[]): void {
    if (target.t === "name") {
      this.assignName(env, target.name ?? "", value);
      return;
    }
    if (target.t === "index") {
      const obj = this.evalExpr(target.obj as Expr, env, varargs);
      const key = this.evalExpr(target.key as Expr, env, varargs);
      if (!isTable(obj)) {
        throw this.runtimeErr(target.line, `${typeName(obj)} 値へは代入できません`);
      }
      this.tableSet(obj, key, value, target.line);
      return;
    }
    throw this.runtimeErr(target.line, "代入先が不正です");
  }
}

/* ---------------- 組み込み（サンドボックス） ---------------- */

function builtin(name: string, fn: (interp: Interp, args: LuaValue[]) => LuaValue[]): LuaFunction {
  return { kind: "builtin", name, fn };
}

function libTable(entries: Record<string, LuaValue>): LuaTable {
  const t = new LuaTable();
  for (const [k, v] of Object.entries(entries)) t.map.set(k, v);
  return t;
}

function argString(_interp: Interp, v: LuaValue, fname: string): string {
  if (typeof v === "string") return v;
  if (typeof v === "number") return numToLuaString(v);
  throw new LuaSubsetError("runtime", `${fname}: 文字列が必要です（${typeName(v)} が渡されました）`);
}
function argNumber(interp: Interp, v: LuaValue, fname: string): number {
  return interp.toNumber(v, 0, fname);
}
function argTable(v: LuaValue, fname: string): LuaTable {
  if (isTable(v)) return v;
  throw new LuaSubsetError("runtime", `${fname}: 表が必要です（${typeName(v)} が渡されました）`);
}

/** Lua パターンのサブセットを JS RegExp へ変換する（%a %d 等のクラス・捕捉・量指定子）。 */
function luaPatternToRegExp(pattern: string, fname: string): RegExp {
  const classes: Record<string, string> = {
    a: "A-Za-z", c: "\\x00-\\x1f\\x7f", d: "0-9", l: "a-z", p: "!-/:-@\\[-`{-~",
    s: "\\s", u: "A-Z", w: "A-Za-z0-9", x: "0-9A-Fa-f",
  };
  let out = "";
  let i = 0;
  const classChar = (c: string): string => {
    const lower = c.toLowerCase();
    const body = classes[lower];
    if (body === undefined) return c.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return c === lower ? `[${body}]` : `[^${body}]`;
  };
  while (i < pattern.length) {
    const c = pattern[i] ?? "";
    if (c === "%") {
      const n = pattern[i + 1] ?? "";
      if (n === "") throw new LuaSubsetError("runtime", `${fname}: パターン末尾の % が不正です`);
      if (/[0-9]/.test(n)) out += `\\${n}`;
      else if (n === "b" || n === "f") throw new LuaSubsetError("runtime", `${fname}: %${n} パターンは未対応です（Musepedia Luaサブセット）`);
      else out += classChar(n);
      i += 2;
    } else if (c === "[") {
      let j = i + 1;
      let cls = "[";
      if (pattern[j] === "^") { cls += "^"; j++; }
      if (pattern[j] === "]") { cls += "\\]"; j++; }
      while (j < pattern.length && pattern[j] !== "]") {
        if (pattern[j] === "%" && pattern[j + 1]) {
          const n = pattern[j + 1] ?? "";
          const body = classes[n.toLowerCase()];
          if (body !== undefined && n === n.toLowerCase()) cls += body;
          else cls += (pattern[j + 1] ?? "").replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
          j += 2;
        } else {
          cls += pattern[j] === "\\" ? "\\\\" : pattern[j];
          j++;
        }
      }
      if (j >= pattern.length) throw new LuaSubsetError("runtime", `${fname}: 文字クラス [ が閉じていません`);
      out += cls + "]";
      i = j + 1;
    } else if (c === "-") {
      // Lua の - は最短一致量指定子（直前要素に付く場合）。JS の *? に変換。
      out += "*?";
      i++;
    } else if (".*+?()^$".includes(c)) {
      out += c;
      i++;
    } else {
      out += c.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      i++;
    }
  }
  try {
    return new RegExp(out, "g");
  } catch {
    throw new LuaSubsetError("runtime", `${fname}: パターンが不正です: ${pattern}`);
  }
}

function luaSub(s: string, iArg: number, jArg?: number): string {
  const chars = [...s];
  const len = chars.length;
  let i = Math.trunc(iArg);
  let j = jArg === undefined ? -1 : Math.trunc(jArg);
  if (i < 0) i = len + i + 1;
  if (j < 0) j = len + j + 1;
  i = Math.max(1, i);
  j = Math.min(len, j);
  if (i > j) return "";
  return chars.slice(i - 1, j).join("");
}

function formatLua(interp: Interp, fmt: string, args: LuaValue[]): string {
  let argIdx = 0;
  const out = fmt.replace(/%([-+ #0]*)(\d*)(?:\.(\d+))?([diouxXeEfgGcsq%])/g,
    (_m, flags: string, widthS: string, precS: string, conv: string) => {
      if (conv === "%") return "%";
      const v = args[argIdx++] ?? null;
      const width = widthS ? Number(widthS) : 0;
      const prec = precS !== undefined && precS !== "" ? Number(precS) : undefined;
      let text: string;
      if (conv === "s") {
        text = typeof v === "string" ? v : typeof v === "number" ? numToLuaString(v)
          : v === null ? "nil" : typeof v === "boolean" ? String(v) : typeName(v);
        if (prec !== undefined) text = text.slice(0, prec);
      } else if (conv === "q") {
        const s = argString(interp, v, "string.format");
        text = `"${s.replace(/\\/g, "\\\\").replace(/"/g, '\\"').replace(/\n/g, "\\\n")}"`;
      } else if (conv === "c") {
        text = String.fromCharCode(Math.trunc(argNumber(interp, v, "string.format")) % 256);
      } else {
        const n = argNumber(interp, v, "string.format");
        if (conv === "d" || conv === "i") text = String(Math.trunc(n));
        else if (conv === "u") text = String(Math.trunc(n) >>> 0);
        else if (conv === "o") text = Math.trunc(n).toString(8);
        else if (conv === "x") text = Math.trunc(n).toString(16);
        else if (conv === "X") text = Math.trunc(n).toString(16).toUpperCase();
        else if (conv === "f") text = n.toFixed(prec ?? 6);
        else if (conv === "e") text = n.toExponential(prec ?? 6);
        else if (conv === "E") text = n.toExponential(prec ?? 6).toUpperCase();
        else text = prec !== undefined ? String(Number(n.toPrecision(prec))) : numToLuaString(n);
        if ((flags.includes("+") || flags.includes(" ")) && !text.startsWith("-") && conv !== "o" && conv !== "x" && conv !== "X" && conv !== "u") {
          text = (flags.includes("+") ? "+" : " ") + text;
        }
      }
      if (text.length < width) {
        const padChar = flags.includes("0") && !flags.includes("-") && conv !== "s" && conv !== "c" ? "0" : " ";
        const pad = padChar.repeat(width - text.length);
        if (flags.includes("-")) text = text + " ".repeat(width - text.length);
        else if (padChar === "0" && /^[+-]/.test(text)) text = text[0] + pad + text.slice(1);
        else text = pad + text;
      }
      return text;
    });
  return interp.checkString(out, 0);
}

function installBuiltins(interp: Interp): void {
  const g = interp.globals;
  const set = (name: string, v: LuaValue) => g.set(name, v);

  set("_VERSION", "Lua 5.1");
  set("tostring", builtin("tostring", (it, args) => {
    const v = args[0] ?? null;
    if (v === null) return ["nil"];
    if (typeof v === "boolean") return [String(v)];
    if (typeof v === "number") return [numToLuaString(v)];
    if (typeof v === "string") return [v];
    if (isTable(v) && v.metatable) {
      const ts = v.metatable.map.get("__tostring");
      if (isFunction(ts)) {
        const r = it.callValue(ts, [v], 0)[0] ?? null;
        if (typeof r === "string") return [r];
      }
    }
    return [typeName(v)];
  }));
  set("tonumber", builtin("tonumber", (_it, args) => {
    const v = args[0] ?? null;
    const base = args[1];
    if (typeof v === "number") return [v];
    if (typeof v === "string") {
      const s = v.trim();
      if (typeof base === "number") {
        const n = parseInt(s, Math.trunc(base));
        return [Number.isNaN(n) ? null : n];
      }
      if (/^0[xX][0-9a-fA-F]+$/.test(s)) return [parseInt(s, 16)];
      const n = Number(s);
      return [s !== "" && !Number.isNaN(n) ? n : null];
    }
    return [null];
  }));
  set("type", builtin("type", (_it, args) => [typeName(args[0] ?? null)]));
  set("error", builtin("error", (_it, args) => {
    const v = args[0] ?? null;
    const msg = typeof v === "string" ? v : v === null ? "" : numToLuaString(typeof v === "number" ? v : 0);
    throw new LuaSubsetError("lua_error", msg || "モジュールが error() を呼びました");
  }));
  set("assert", builtin("assert", (_it, args) => {
    if (!truthy(args[0] ?? null)) {
      const msg = typeof args[1] === "string" ? args[1] : "assertion failed!";
      throw new LuaSubsetError("lua_error", msg);
    }
    return args;
  }));
  set("pcall", builtin("pcall", (it, args) => {
    const fn = args[0] ?? null;
    try {
      return [true, ...it.callValue(fn, args.slice(1), 0)];
    } catch (e) {
      if (e instanceof LuaSubsetError && (e.code === "step_limit" || e.code === "time_limit" || e.code === "depth_limit")) throw e;
      return [false, e instanceof Error ? e.message : String(e)];
    }
  }));
  set("select", builtin("select", (_it, args) => {
    const first = args[0] ?? null;
    if (first === "#") return [args.length - 1];
    const n = typeof first === "number" ? Math.trunc(first) : 1;
    const idx = n > 0 ? n : args.length + n;
    return args.slice(Math.max(1, idx));
  }));
  set("print", builtin("print", (it, args) => {
    const parts = args.map((a) => {
      const r = it.callValue(it.globals.get("tostring") ?? null, [a], 0)[0];
      return typeof r === "string" ? r : "";
    });
    if (it.printed.length < 100) it.printed.push(parts.join("\t").slice(0, 1000));
    return [];
  }));
  const nextFn = builtin("next", (_it, args) => {
    const t = argTable(args[0] ?? null, "next");
    const keys = [...t.map.keys()];
    const cur = args[1] ?? null;
    const idx = cur === null ? 0 : keys.findIndex((k) => k === cur) + 1;
    if (idx < 0 || idx >= keys.length) return [null];
    const k = keys[idx] as string | number | boolean;
    return [k, t.map.get(k) ?? null];
  });
  set("next", nextFn);
  set("pairs", builtin("pairs", (it, args) => {
    const t = argTable(args[0] ?? null, "pairs");
    const mtPairs = t.metatable?.map.get("__pairs");
    if (isFunction(mtPairs)) return it.callValue(mtPairs, [t], 0);
    return [nextFn, t, null];
  }));
  set("ipairs", builtin("ipairs", (_it, args) => {
    const t = argTable(args[0] ?? null, "ipairs");
    const iter = builtin("ipairs-iter", (_i2, a2) => {
      const idx = (typeof a2[1] === "number" ? a2[1] : 0) + 1;
      const v = t.map.get(idx);
      return v === undefined || v === null ? [null] : [idx, v];
    });
    return [iter, t, 0];
  }));
  set("rawget", builtin("rawget", (_it, args) => {
    const t = argTable(args[0] ?? null, "rawget");
    const k = args[1] ?? null;
    if (typeof k !== "string" && typeof k !== "number" && typeof k !== "boolean") return [null];
    return [t.map.get(k) ?? null];
  }));
  set("rawset", builtin("rawset", (it, args) => {
    const t = argTable(args[0] ?? null, "rawset");
    it.tableSet(t, args[1] ?? null, args[2] ?? null, 0);
    return [t];
  }));
  set("rawequal", builtin("rawequal", (_it, args) => [(args[0] ?? null) === (args[1] ?? null)]));
  set("setmetatable", builtin("setmetatable", (_it, args) => {
    const t = argTable(args[0] ?? null, "setmetatable");
    const mt = args[1] ?? null;
    t.metatable = isTable(mt) ? mt : null;
    return [t];
  }));
  set("getmetatable", builtin("getmetatable", (_it, args) => {
    const v = args[0] ?? null;
    return [isTable(v) ? v.metatable : null];
  }));
  set("require", builtin("require", (_it, args) => {
    throw new LuaSubsetError("runtime", `require(${typeof args[0] === "string" ? args[0] : ""}) は使えません（Musepedia Luaサブセットは単一モジュールのみ）`);
  }));

  /* string ライブラリ */
  const stringLib = libTable({
    len: builtin("string.len", (_it, args) => [new TextEncoder().encode(argString(interp, args[0] ?? null, "string.len")).length]),
    sub: builtin("string.sub", (_it, args) => [
      luaSub(argString(interp, args[0] ?? null, "string.sub"),
        argNumber(interp, args[1] ?? null, "string.sub"),
        args[2] === undefined || args[2] === null ? undefined : argNumber(interp, args[2], "string.sub")),
    ]),
    upper: builtin("string.upper", (_it, args) => [argString(interp, args[0] ?? null, "string.upper").toUpperCase()]),
    lower: builtin("string.lower", (_it, args) => [argString(interp, args[0] ?? null, "string.lower").toLowerCase()]),
    rep: builtin("string.rep", (it, args) => {
      const s = argString(interp, args[0] ?? null, "string.rep");
      const n = Math.trunc(argNumber(interp, args[1] ?? null, "string.rep"));
      const sep = typeof args[2] === "string" ? args[2] : "";
      if (n <= 0) return [""];
      if (s.length * n + sep.length * (n - 1) > it.limits.maxStringLength) {
        throw new LuaSubsetError("string_limit", `string.rep の結果が文字列上限（${it.limits.maxStringLength}文字）を超えます`);
      }
      return [Array.from({ length: n }, () => s).join(sep)];
    }),
    reverse: builtin("string.reverse", (_it, args) => [[...argString(interp, args[0] ?? null, "string.reverse")].reverse().join("")]),
    format: builtin("string.format", (it, args) => [formatLua(it, argString(interp, args[0] ?? null, "string.format"), args.slice(1))]),
    byte: builtin("string.byte", (_it, args) => {
      const s = argString(interp, args[0] ?? null, "string.byte");
      const bytes = new TextEncoder().encode(s);
      const i = args[1] === undefined || args[1] === null ? 1 : Math.trunc(argNumber(interp, args[1], "string.byte"));
      const j = args[2] === undefined || args[2] === null ? i : Math.trunc(argNumber(interp, args[2], "string.byte"));
      const out: LuaValue[] = [];
      for (let k = i; k <= j && k <= bytes.length; k++) out.push(bytes[k - 1] ?? null);
      return out.length > 0 ? out : [null];
    }),
    char: builtin("string.char", (_it, args) => [
      args.map((a) => String.fromCharCode(Math.trunc(argNumber(interp, a, "string.char")) % 256)).join(""),
    ]),
    find: builtin("string.find", (_it, args) => {
      const s = argString(interp, args[0] ?? null, "string.find");
      const pat = argString(interp, args[1] ?? null, "string.find");
      const init = args[2] === undefined || args[2] === null ? 1 : Math.trunc(argNumber(interp, args[2], "string.find"));
      const start = init > 0 ? init - 1 : Math.max(0, s.length + init);
      if (truthy(args[3] ?? null)) {
        const idx = s.indexOf(pat, start);
        return idx < 0 ? [null] : [idx + 1, idx + pat.length];
      }
      const re = luaPatternToRegExp(pat, "string.find");
      re.lastIndex = start;
      const m = re.exec(s);
      if (!m) return [null];
      return [m.index + 1, m.index + m[0].length, ...m.slice(1).map((c) => c ?? null)];
    }),
    match: builtin("string.match", (_it, args) => {
      const s = argString(interp, args[0] ?? null, "string.match");
      const pat = argString(interp, args[1] ?? null, "string.match");
      const init = args[2] === undefined || args[2] === null ? 1 : Math.trunc(argNumber(interp, args[2], "string.match"));
      const re = luaPatternToRegExp(pat, "string.match");
      re.lastIndex = init > 0 ? init - 1 : Math.max(0, s.length + init);
      const m = re.exec(s);
      if (!m) return [null];
      return m.length > 1 ? m.slice(1).map((c) => c ?? null) : [m[0]];
    }),
    gmatch: builtin("string.gmatch", (_it, args) => {
      const s = argString(interp, args[0] ?? null, "string.gmatch");
      const pat = argString(interp, args[1] ?? null, "string.gmatch");
      const re = luaPatternToRegExp(pat, "string.gmatch");
      let done = false;
      return [builtin("gmatch-iter", () => {
        if (done) return [null];
        const m = re.exec(s);
        if (!m) { done = true; return [null]; }
        if (m[0] === "") re.lastIndex++;
        return m.length > 1 ? m.slice(1).map((c) => c ?? null) : [m[0]];
      })];
    }),
    gsub: builtin("string.gsub", (it, args) => {
      const s = argString(interp, args[0] ?? null, "string.gsub");
      const pat = argString(interp, args[1] ?? null, "string.gsub");
      const repl = args[2] ?? null;
      const limit = args[3] === undefined || args[3] === null ? Infinity : Math.trunc(argNumber(interp, args[3], "string.gsub"));
      const re = luaPatternToRegExp(pat, "string.gsub");
      let count = 0;
      const out = s.replace(re, (whole: string, ...rest: unknown[]) => {
        if (count >= limit) return whole;
        count++;
        const captures = rest.slice(0, -2).map((c) => (typeof c === "string" ? c : null));
        if (typeof repl === "string" || typeof repl === "number") {
          return String(repl).replace(/%([0-9%])/g, (_m, d: string) => {
            if (d === "%") return "%";
            if (d === "0") return whole;
            return captures[Number(d) - 1] ?? whole;
          });
        }
        if (isFunction(repl)) {
          const callArgs: LuaValue[] = captures.length > 0 ? captures : [whole];
          const r = it.callValue(repl, callArgs, 0)[0] ?? null;
          return typeof r === "string" ? r : typeof r === "number" ? numToLuaString(r) : whole;
        }
        if (isTable(repl)) {
          const key = captures[0] ?? whole;
          const r = repl.map.get(key) ?? null;
          return typeof r === "string" ? r : typeof r === "number" ? numToLuaString(r) : whole;
        }
        throw new LuaSubsetError("runtime", "string.gsub: 置換には文字列・関数・表が必要です");
      });
      return [it.checkString(out, 0), count];
    }),
  });
  set("string", stringLib);

  /* table ライブラリ */
  const seqLen = (t: LuaTable): number => {
    let n = 0;
    while (t.map.has(n + 1) && t.map.get(n + 1) !== null) n++;
    return n;
  };
  const tableLib = libTable({
    concat: builtin("table.concat", (it, args) => {
      const t = argTable(args[0] ?? null, "table.concat");
      const sep = typeof args[1] === "string" ? args[1] : "";
      const i = args[2] === undefined || args[2] === null ? 1 : Math.trunc(argNumber(interp, args[2], "table.concat"));
      const j = args[3] === undefined || args[3] === null ? seqLen(t) : Math.trunc(argNumber(interp, args[3], "table.concat"));
      const parts: string[] = [];
      for (let k = i; k <= j; k++) {
        const v = t.map.get(k) ?? null;
        if (typeof v !== "string" && typeof v !== "number") {
          throw new LuaSubsetError("runtime", `table.concat: ${k} 番目の要素が文字列・数値ではありません`);
        }
        parts.push(typeof v === "string" ? v : numToLuaString(v));
      }
      return [it.checkString(parts.join(sep), 0)];
    }),
    insert: builtin("table.insert", (it, args) => {
      const t = argTable(args[0] ?? null, "table.insert");
      const len = seqLen(t);
      if (args.length >= 3) {
        const pos = Math.trunc(argNumber(interp, args[1] ?? null, "table.insert"));
        for (let k = len; k >= pos; k--) it.tableSet(t, k + 1, t.map.get(k) ?? null, 0);
        it.tableSet(t, pos, args[2] ?? null, 0);
      } else {
        it.tableSet(t, len + 1, args[1] ?? null, 0);
      }
      return [];
    }),
    remove: builtin("table.remove", (it, args) => {
      const t = argTable(args[0] ?? null, "table.remove");
      const len = seqLen(t);
      const pos = args[1] === undefined || args[1] === null ? len : Math.trunc(argNumber(interp, args[1], "table.remove"));
      const removed = t.map.get(pos) ?? null;
      for (let k = pos; k < len; k++) it.tableSet(t, k, t.map.get(k + 1) ?? null, 0);
      it.tableSet(t, len, null, 0);
      return [removed];
    }),
    sort: builtin("table.sort", (it, args) => {
      const t = argTable(args[0] ?? null, "table.sort");
      const cmp = args[1] ?? null;
      const len = seqLen(t);
      const arr: LuaValue[] = [];
      for (let k = 1; k <= len; k++) arr.push(t.map.get(k) ?? null);
      arr.sort((a, b) => {
        it.tick(0);
        if (isFunction(cmp)) return truthy(it.callValue(cmp, [a, b], 0)[0] ?? null) ? -1 : 1;
        if (typeof a === "number" && typeof b === "number") return a - b;
        if (typeof a === "string" && typeof b === "string") return a < b ? -1 : a > b ? 1 : 0;
        throw new LuaSubsetError("runtime", "table.sort: 比較できない要素があります（比較関数を指定してください）");
      });
      arr.forEach((v, idx) => it.tableSet(t, idx + 1, v, 0));
      return [];
    }),
    pack: builtin("table.pack", (it, args) => {
      const t = new LuaTable();
      args.forEach((v, idx) => it.tableSet(t, idx + 1, v, 0));
      it.tableSet(t, "n", args.length, 0);
      return [t];
    }),
    unpack: builtin("table.unpack", (_it, args) => {
      const t = argTable(args[0] ?? null, "table.unpack");
      const i = args[1] === undefined || args[1] === null ? 1 : Math.trunc(argNumber(interp, args[1], "table.unpack"));
      const j = args[2] === undefined || args[2] === null ? seqLen(t) : Math.trunc(argNumber(interp, args[2], "table.unpack"));
      if (j - i > 1000) throw new LuaSubsetError("runtime", "table.unpack: 要素数が多すぎます（1000件まで）");
      const out: LuaValue[] = [];
      for (let k = i; k <= j; k++) out.push(t.map.get(k) ?? null);
      return out;
    }),
    maxn: builtin("table.maxn", (_it, args) => {
      const t = argTable(args[0] ?? null, "table.maxn");
      let max = 0;
      for (const k of t.map.keys()) if (typeof k === "number" && k > max) max = k;
      return [max];
    }),
  });
  set("table", tableLib);
  set("unpack", tableLib.map.get("unpack") ?? null);

  /* math ライブラリ */
  const mathFn = (name: string, f: (n: number) => number) =>
    builtin(`math.${name}`, (_it, args) => [f(argNumber(interp, args[0] ?? null, `math.${name}`))]);
  const mathLib = libTable({
    floor: mathFn("floor", Math.floor),
    ceil: mathFn("ceil", Math.ceil),
    abs: mathFn("abs", Math.abs),
    sqrt: mathFn("sqrt", Math.sqrt),
    sin: mathFn("sin", Math.sin),
    cos: mathFn("cos", Math.cos),
    tan: mathFn("tan", Math.tan),
    asin: mathFn("asin", Math.asin),
    acos: mathFn("acos", Math.acos),
    exp: mathFn("exp", Math.exp),
    log: builtin("math.log", (_it, args) => {
      const n = argNumber(interp, args[0] ?? null, "math.log");
      const base = args[1];
      return [typeof base === "number" ? Math.log(n) / Math.log(base) : Math.log(n)];
    }),
    atan: builtin("math.atan", (_it, args) => {
      const y = argNumber(interp, args[0] ?? null, "math.atan");
      return [typeof args[1] === "number" ? Math.atan2(y, args[1]) : Math.atan(y)];
    }),
    atan2: builtin("math.atan2", (_it, args) => [
      Math.atan2(argNumber(interp, args[0] ?? null, "math.atan2"), argNumber(interp, args[1] ?? null, "math.atan2")),
    ]),
    pow: builtin("math.pow", (_it, args) => [
      Math.pow(argNumber(interp, args[0] ?? null, "math.pow"), argNumber(interp, args[1] ?? null, "math.pow")),
    ]),
    fmod: builtin("math.fmod", (_it, args) => {
      const a = argNumber(interp, args[0] ?? null, "math.fmod");
      const b = argNumber(interp, args[1] ?? null, "math.fmod");
      return [a - Math.trunc(a / b) * b];
    }),
    modf: builtin("math.modf", (_it, args) => {
      const n = argNumber(interp, args[0] ?? null, "math.modf");
      return [Math.trunc(n), n - Math.trunc(n)];
    }),
    max: builtin("math.max", (_it, args) => [Math.max(...args.map((a) => argNumber(interp, a, "math.max")))]),
    min: builtin("math.min", (_it, args) => [Math.min(...args.map((a) => argNumber(interp, a, "math.min")))]),
    deg: mathFn("deg", (n) => (n * 180) / Math.PI),
    rad: mathFn("rad", (n) => (n * Math.PI) / 180),
    random: builtin("math.random", (_it, args) => {
      if (args.length === 0 || args[0] === null || args[0] === undefined) return [Math.random()];
      const hi = Math.trunc(argNumber(interp, args[args.length - 1] ?? null, "math.random"));
      const lo = args.length >= 2 ? Math.trunc(argNumber(interp, args[0] ?? null, "math.random")) : 1;
      return [lo + Math.floor(Math.random() * (hi - lo + 1))];
    }),
    randomseed: builtin("math.randomseed", () => []),
    pi: Math.PI,
    huge: Infinity,
  });
  set("math", mathLib);

  /* os は読み取り専用サブセットのみ（execute/exit/getenv は提供しない） */
  set("os", libTable({
    time: builtin("os.time", () => [Math.floor(Date.now() / 1000)]),
    clock: builtin("os.clock", () => [Date.now() / 1000]),
    difftime: builtin("os.difftime", (_it, args) => [
      argNumber(interp, args[0] ?? null, "os.difftime") - argNumber(interp, args[1] ?? null, "os.difftime"),
    ]),
    date: builtin("os.date", (_it, args) => {
      const fmt = typeof args[0] === "string" ? args[0] : "%c";
      const t = typeof args[1] === "number" ? new Date(args[1] * 1000) : new Date();
      if (fmt === "*t" || fmt === "!*t") {
        return [libTable({
          year: t.getFullYear(), month: t.getMonth() + 1, day: t.getDate(),
          hour: t.getHours(), min: t.getMinutes(), sec: t.getSeconds(),
          wday: t.getDay() + 1, yday: 0, isdst: false,
        })];
      }
      const pad = (n: number) => String(n).padStart(2, "0");
      return [fmt
        .replace(/%Y/g, String(t.getFullYear()))
        .replace(/%m/g, pad(t.getMonth() + 1))
        .replace(/%d/g, pad(t.getDate()))
        .replace(/%H/g, pad(t.getHours()))
        .replace(/%M/g, pad(t.getMinutes()))
        .replace(/%S/g, pad(t.getSeconds()))
        .replace(/%c/g, t.toISOString())
        .replace(/%%/g, "%")];
    }),
  }));

  /* mw ライブラリ（Scribunto 相当の読み取り専用サブセット） */
  const ustring = libTable({
    len: builtin("mw.ustring.len", (_it, args) => [[...argString(interp, args[0] ?? null, "mw.ustring.len")].length]),
    sub: builtin("mw.ustring.sub", (_it, args) => [
      luaSub(argString(interp, args[0] ?? null, "mw.ustring.sub"),
        argNumber(interp, args[1] ?? null, "mw.ustring.sub"),
        args[2] === undefined || args[2] === null ? undefined : argNumber(interp, args[2], "mw.ustring.sub")),
    ]),
    upper: builtin("mw.ustring.upper", (_it, args) => [argString(interp, args[0] ?? null, "mw.ustring.upper").toUpperCase()]),
    lower: builtin("mw.ustring.lower", (_it, args) => [argString(interp, args[0] ?? null, "mw.ustring.lower").toLowerCase()]),
    format: builtin("mw.ustring.format", (it, args) => [formatLua(it, argString(interp, args[0] ?? null, "mw.ustring.format"), args.slice(1))]),
    rep: stringLib.map.get("rep") ?? null,
  });
  const mwText = libTable({
    trim: builtin("mw.text.trim", (_it, args) => [argString(interp, args[0] ?? null, "mw.text.trim").trim()]),
    split: builtin("mw.text.split", (it, args) => {
      const s = argString(interp, args[0] ?? null, "mw.text.split");
      const sep = argString(interp, args[1] ?? null, "mw.text.split");
      const plain = truthy(args[2] ?? null);
      const parts = plain || sep === "" ? s.split(sep) : s.split(luaPatternToRegExp(sep, "mw.text.split"));
      const t = new LuaTable();
      parts.slice(0, it.limits.maxTableSize).forEach((p, idx) => it.tableSet(t, idx + 1, p, 0));
      return [t];
    }),
    encode: builtin("mw.text.encode", (_it, args) => [
      argString(interp, args[0] ?? null, "mw.text.encode")
        .replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;"),
    ]),
    decode: builtin("mw.text.decode", (_it, args) => [
      argString(interp, args[0] ?? null, "mw.text.decode")
        .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&amp;/g, "&"),
    ]),
    nowiki: builtin("mw.text.nowiki", (_it, args) => [
      argString(interp, args[0] ?? null, "mw.text.nowiki").replace(/([[\]{}|])/g, "&#$1;"),
    ]),
  });
  set("mw", libTable({
    text: mwText,
    ustring,
    log: builtin("mw.log", () => []),
    logObject: builtin("mw.logObject", () => []),
    dumpObject: builtin("mw.dumpObject", (_it, args) => [dumpValue(args[0] ?? null, 0)]),
    getCurrentFrame: builtin("mw.getCurrentFrame", (it) => [it.currentFrame ?? null]),
  }));
}

function dumpValue(v: LuaValue, depth: number): string {
  if (v === null) return "nil";
  if (typeof v === "string") return `"${v}"`;
  if (typeof v === "number") return numToLuaString(v);
  if (typeof v === "boolean") return String(v);
  if (isFunction(v)) return "function";
  if (depth > 3) return "{...}";
  const parts: string[] = [];
  for (const [k, val] of v.map) {
    if (parts.length >= 50) { parts.push("..."); break; }
    parts.push(`[${typeof k === "string" ? `"${k}"` : String(k)}] = ${dumpValue(val, depth + 1)}`);
  }
  return `{ ${parts.join(", ")} }`;
}

/* ---------------- 公開API ---------------- */

function makeArgsTable(
  interp: Interp,
  positional: (string | number | boolean)[] | undefined,
  named: Record<string, string | number | boolean> | undefined,
): LuaTable {
  const t = new LuaTable();
  (positional ?? []).slice(0, 100).forEach((v, idx) => interp.tableSet(t, idx + 1, v, 0));
  for (const [k, v] of Object.entries(named ?? {}).slice(0, 100)) {
    const numKey = /^[1-9]\d*$/.test(k) ? Number(k) : k;
    interp.tableSet(t, numKey, v, 0);
  }
  return t;
}

function makeFrame(interp: Interp, opts: InvokeOptions, isParent: boolean): LuaTable {
  const frame = new LuaTable();
  const argsTable = isParent
    ? makeArgsTable(interp, opts.parentArgs, opts.parentNamedArgs)
    : makeArgsTable(interp, opts.args, opts.namedArgs);
  frame.map.set("args", argsTable);
  frame.map.set("getParent", builtin("frame:getParent", () => [
    isParent ? null : makeFrame(interp, opts, true),
  ]));
  frame.map.set("getTitle", builtin("frame:getTitle", () => [opts.title ?? ""]));
  frame.map.set("expandTemplate", builtin("frame:expandTemplate", () => {
    throw new LuaSubsetError("runtime", "frame:expandTemplate はサーバー側では使えません（テンプレート展開はクライアント側）");
  }));
  frame.map.set("callParserFunction", builtin("frame:callParserFunction", () => {
    throw new LuaSubsetError("runtime", "frame:callParserFunction はサーバー側では使えません");
  }));
  frame.map.set("preprocess", builtin("frame:preprocess", () => {
    throw new LuaSubsetError("runtime", "frame:preprocess はサーバー側では使えません");
  }));
  frame.map.set("extensionTag", builtin("frame:extensionTag", () => {
    throw new LuaSubsetError("runtime", "frame:extensionTag はサーバー側では使えません");
  }));
  frame.map.set("newChild", builtin("frame:newChild", () => [frame]));
  return frame;
}

function loadModuleTable(source: string, opts: InvokeOptions): { interp: Interp; moduleTable: LuaTable | null; returned: LuaValue } {
  const limits = resolveLimits(opts);
  if (source.length > limits.maxSourceLength) {
    throw new LuaSubsetError("source_limit", `モジュール本文が上限（${limits.maxSourceLength}文字）を超えています`);
  }
  const interp = new Interp(limits);
  const frame = makeFrame(interp, opts, false);
  interp.currentFrame = frame;
  const stmts = new Parser(tokenize(source)).parseChunk();
  const env: Env = { vars: new Map(), parent: null };
  let returned: LuaValue = null;
  try {
    interp.execBlock(stmts, env, []);
  } catch (e) {
    if (e instanceof ReturnSignal) returned = e.values[0] ?? null;
    else throw e;
  }
  return { interp, moduleTable: isTable(returned) ? returned : null, returned };
}

/**
 * モジュール本文を実行し、指定関数を frame 付きで呼んで文字列結果を返す。
 * 書式: `local p = {} function p.hello(frame) return ... end return p`
 * 戻り値が表でない場合は、グローバルに定義された同名関数も探す。
 */
export function invokeLuaModule(
  source: string,
  functionName: string,
  opts: InvokeOptions = {},
): InvokeResult {
  const name = functionName.trim();
  if (!name || name.length > 100) {
    throw new LuaSubsetError("bad_function", "関数名が必要です（100文字以内）");
  }
  const { interp, moduleTable, returned } = loadModuleTable(source, opts);
  let fn: LuaValue = null;
  if (moduleTable) fn = interp.tableGet(moduleTable, name, 0);
  if (!isFunction(fn) && isFunction(returned) && (name === "main" || name === "_main")) fn = returned;
  if (!isFunction(fn)) fn = interp.globals.get(name) ?? null;
  if (!isFunction(fn)) {
    const available = moduleTable
      ? [...moduleTable.map.entries()].filter(([, v]) => isFunction(v)).map(([k]) => String(k))
      : [];
    throw new LuaSubsetError(
      "no_such_function",
      `モジュールに関数「${name}」がありません${available.length > 0 ? `（利用可能: ${available.join(", ")}）` : "（モジュールは関数表を return してください）"}`,
    );
  }
  const frame = interp.currentFrame ?? makeFrame(interp, opts, false);
  const results = interp.callValue(fn, [frame], 0);
  const value = results[0] ?? null;
  let result: string;
  if (value === null) result = "";
  else if (typeof value === "string") result = value;
  else if (typeof value === "number") result = numToLuaString(value);
  else if (typeof value === "boolean") result = String(value);
  else if (isTable(value) && value.metatable?.map.get("__tostring")) {
    result = interp.toLuaString(value, 0);
  } else {
    throw new LuaSubsetError("bad_return", `モジュール関数は文字列（または数値）を返してください（${typeName(value)} が返されました）`);
  }
  if (result.length > interp.limits.maxOutputLength) {
    throw new LuaSubsetError("output_limit", `モジュールの出力が上限（${interp.limits.maxOutputLength}文字）を超えました`);
  }
  return { result, steps: interp.steps };
}

/** モジュールが公開する関数名一覧（本文をサンドボックス実行して表を調べる）。 */
export function listLuaModuleFunctions(
  source: string,
  opts: LuaLimits = {},
): { functions: string[]; error: string | null } {
  try {
    const { moduleTable } = loadModuleTable(source, opts);
    if (!moduleTable) return { functions: [], error: "モジュールは関数表を return していません" };
    const functions = [...moduleTable.map.entries()]
      .filter(([, v]) => isFunction(v))
      .map(([k]) => String(k))
      .sort();
    return { functions, error: null };
  } catch (e) {
    return { functions: [], error: e instanceof Error ? e.message : String(e) };
  }
}
