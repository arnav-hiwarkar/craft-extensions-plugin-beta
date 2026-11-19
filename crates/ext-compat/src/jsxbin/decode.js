const SIGNATURE = /^\uFEFF?\s*@JSXBIN@/;
const HEADER = /^\uFEFF?\s*@JSXBIN@ES@([^@]*)@/;
const VERSION = "2.0";
const MAX_DEPTH = 512;
const IDENTIFIER = /^[\p{ID_Start}$_][\p{ID_Continue}$‌‍]*$/u;
const BINARY = new Set(["+", "-", "*", "/", "%", "<<", ">>", ">>>", "<", ">", "<=", ">=", "==", "!=", "===", "!==", "&", "|", "^", "in", "instanceof"]);
const LOGICAL = new Set(["&&", "||"]);
const ASSIGN = new Set(["=", "+=", "-=", "*=", "/=", "%=", "<<=", ">>=", ">>>=", "&=", "|=", "^="]);
const UNARY = new Set(["!", "-", "+", "~", "typeof", "void", "delete"]);
const UPDATE = new Set(["++", "--"]);
const FLAGS = /^[gimsuy]*$/;
const LINED = new Set("BDGHJKLMOabcdefgh");

export class JsxbinError extends Error {
  constructor(message) {
    super(message);
    this.name = "JsxbinError";
  }
}

export const isJsxbin = (text) => SIGNATURE.test(String(text));

const named = new Map();
const isName = (name) => {
  if (!named.has(name)) {
    let ok = IDENTIFIER.test(name);
    if (ok) {
      try {
        Function(`var ${name};`);
      } catch {
        ok = false;
      }
    }
    named.set(name, ok);
  }
  return named.get(name);
};

const literal = (value) => {
  if (typeof value === "string") return JSON.stringify(value);
  if (typeof value === "boolean" || value === null) return String(value);
  if (value === undefined) return "undefined";
  if (Number.isNaN(value)) return "(0 / 0)";
  if (Object.is(value, -0)) return "(-0)";
  if (!Number.isFinite(value)) return value > 0 ? "(1 / 0)" : "(-1 / 0)";
  return value < 0 ? `(${value})` : String(value);
};

function reader(body, path) {
  let at = 0;
  let depth = 0;
  const symbols = new Map();
  const fail = (what) => {
    throw new JsxbinError(`${path}: ${what} at offset ${at}`);
  };
  const peek = () => body[at];
  const next = () => {
    if (at >= body.length) fail("the jsxbin data ends early");
    return body[at++];
  };
  const digit = (c) => {
    if (c >= "A" && c <= "Z") return c.charCodeAt(0) - 65;
    if (c >= "a" && c <= "f") return c.charCodeAt(0) - 71;
    return fail(`"${c}" is not a jsxbin digit`);
  };
  const byte = () => {
    const c = next();
    if (c >= "A" && c <= "Z") return c.charCodeAt(0) - 65;
    if (c >= "g" && c <= "n") return (c.charCodeAt(0) - 103) * 32 + digit(next());
    return fail(`"${c}" is not a jsxbin byte`);
  };
  const bytes = (count) => Array.from({ length: count }, byte);
  const number = () => {
    const negative = peek() === "y";
    if (negative) at++;
    const width = peek() === "4" ? 4 : peek() === "2" ? 2 : 1;
    if (width > 1) at++;
    const value = bytes(width).reduce((sum, b, i) => sum + b * 256 ** i, 0);
    return negative ? -value : value;
  };
  const real = () => {
    if (peek() !== "8") return number();
    at++;
    const view = new DataView(new ArrayBuffer(8));
    bytes(8).forEach((b, i) => view.setUint8(i, b));
    return view.getFloat64(0, true);
  };
  const flag = () => {
    const c = next();
    if (c === "y") return true;
    if (c === "n") return false;
    return fail(`"${c}" is not a jsxbin flag`);
  };
  const count = () => {
    const n = number();
    if (n < 0 || n > body.length - at) fail(`the count ${n} does not fit the data`);
    return n;
  };
  const text = () => {
    const n = count();
    return Array.from({ length: n }, () => String.fromCharCode(number() & 0xffff)).join("");
  };
  const symbol = () => {
    if (peek() === "z") {
      at++;
      const name = text();
      symbols.set(number(), name);
      return name;
    }
    const id = number();
    if (!symbols.has(id)) fail(`symbol ${id} is used before it is defined`);
    return symbols.get(id);
  };
  const name = () => {
    const value = symbol();
    if (!isName(value)) fail(`${JSON.stringify(value)} is not an identifier`);
    return value;
  };
  const operator = (allowed) => {
    const value = symbol();
    if (!allowed.has(value)) fail(`${JSON.stringify(value)} is not an operator here`);
    return value;
  };
  const list = (item) => Array.from({ length: count() }, item);

  const node = () => {
    const marker = next();
    const decoder = NODES[marker];
    if (!decoder) return fail(`the jsxbin node "${marker}" is not one this decoder knows`);
    if (++depth > MAX_DEPTH) fail(`the script nests deeper than ${MAX_DEPTH} nodes`);
    if (LINED.has(marker)) number();
    const result = decoder();
    depth--;
    return result;
  };
  const absent = () => peek() === "n" && (at++, true);
  const expr = () => {
    const [kind, code] = node();
    if (kind !== "expr") fail("a statement stands where an expression belongs");
    return code;
  };
  const maybeExpr = () => (absent() ? null : expr());
  const statement = (code) => (/^(?:\{|function\b)/.test(code) ? `(${code});` : `${code};`);
  const stmt = () => {
    const [kind, code] = node();
    return kind === "stmt" ? code : statement(code);
  };
  const block = () => {
    if (next() !== "B") fail("a statement list belongs here");
    number();
    return `{\n${list(stmt).join("\n")}\n}`;
  };
  const func = (head) => `function ${head}(${list(name).join(", ")}) ${block()}`;

  const NODES = {
    A: () => {
      const items = list(() => (absent() ? "" : expr()));
      return ["expr", `[${items.join(", ")}${items.length && items[items.length - 1] === "" ? "," : ""}]`];
    },
    B: () => ["stmt", `{\n${list(stmt).join("\n")}\n}`],
    C: () => {
      const op = operator(BINARY);
      return ["expr", `(${expr()} ${op} ${expr()})`];
    },
    D: () =>
      [
        "var",
        `var ${list(() => {
          const declared = name();
          return absent() ? declared : `${declared} = ${expr()}`;
        }).join(", ")}`,
      ],
    E: () => {
      const callee = expr();
      const args = list(expr).join(", ");
      return ["expr", flag() ? `(new (${callee})(${args}))` : `(${callee})(${args})`];
    },
    F: () => {
      const type = next();
      if (type === "e") return ["expr", literal(text())];
      if (type === "d") return ["expr", literal(real())];
      if (type === "b") return ["expr", literal(flag())];
      if (type === "a") return ["expr", "null"];
      if (type === "c") return ["expr", "undefined"];
      return fail(`the constant type "${type}" is not one this decoder knows`);
    },
    G: () => {
      const [kind, left] = node();
      if (kind === "stmt") fail("a for-in loop needs a variable or a target");
      return ["stmt", `for (${left} in ${expr()}) ${stmt()}`];
    },
    H: () => {
      const body = stmt();
      return ["stmt", `do ${body} while (${expr()});`];
    },
    I: () => ["expr", `(${list(expr).join(", ")})`],
    J: () => ["stmt", statement(expr())],
    K: () => ["stmt", flag() ? `break ${name()};` : "break;"],
    L: () => {
      let init = "";
      if (!absent()) {
        const [kind, code] = node();
        if (kind === "stmt") fail("a for loop starts with a variable or an expression");
        init = code;
      }
      const test = maybeExpr() ?? "";
      const update = maybeExpr() ?? "";
      return ["stmt", `for (${init}; ${test}; ${update}) ${stmt()}`];
    },
    M: () => ["stmt", func(name())],
    N: () => ["expr", `(${func(flag() ? name() : "")})`],
    O: () => {
      const test = expr();
      const consequent = stmt();
      return ["stmt", absent() ? `if (${test}) ${consequent}` : `if (${test}) ${consequent} else ${stmt()}`];
    },
    P: () => {
      const op = operator(UNARY);
      return ["expr", `(${op}${/^[a-z]/.test(op) ? " " : ""}${expr()})`];
    },
    Q: () => {
      const op = operator(UPDATE);
      const prefix = flag();
      const target = expr();
      return ["expr", prefix ? `(${op}${target})` : `(${target}${op})`];
    },
    R: () => {
      const object = expr();
      return ["expr", `${object}[${expr()}]`];
    },
    S: () => {
      const op = operator(ASSIGN);
      const target = expr();
      return ["expr", `(${target} ${op} ${expr()})`];
    },
    T: () => {
      const op = operator(LOGICAL);
      return ["expr", `(${expr()} ${op} ${expr()})`];
    },
    U: () => ["expr", `(${expr()} ? ${expr()} : ${expr()})`],
    V: () => ["expr", name()],
    W: () => ["expr", `{${list(() => `${JSON.stringify(text())}: ${expr()}`).join(", ")}}`],
    X: () => {
      const object = expr();
      const property = symbol();
      return ["expr", isName(property) ? `${object}.${property}` : `${object}[${JSON.stringify(property)}]`];
    },
    Y: () => ["expr", "this"],
    Z: () => {
      const pattern = text();
      const flags = text();
      if (!FLAGS.test(flags)) fail(`${JSON.stringify(flags)} are not regular expression flags`);
      return ["expr", `(new RegExp(${JSON.stringify(pattern)}, ${JSON.stringify(flags)}))`];
    },
    a: () => ["stmt", flag() ? `continue ${name()};` : "continue;"],
    b: () => ["stmt", absent() ? "return;" : `return ${expr()};`],
    c: () => {
      const discriminant = expr();
      const cases = list(() => `${flag() ? "default" : `case ${expr()}`}:\n${list(stmt).join("\n")}`);
      return ["stmt", `switch (${discriminant}) {\n${cases.join("\n")}\n}`];
    },
    d: () => ["stmt", `throw ${expr()};`],
    e: () => {
      const body = block();
      const handler = flag() ? ` catch (${name()}) ${block()}` : "";
      const finalizer = flag() ? ` finally ${block()}` : "";
      if (!handler && !finalizer) fail("a try statement needs a catch or a finally block");
      return ["stmt", `try ${body}${handler}${finalizer}`];
    },
    f: () => {
      const test = expr();
      return ["stmt", `while (${test}) ${stmt()}`];
    },
    g: () => {
      const label = name();
      return ["stmt", `${label}: ${stmt()}`];
    },
    h: () => ["stmt", ";"],
  };

  const program = () => {
    if (next() !== "B") fail("a jsxbin script starts with a statement list");
    number();
    const statements = list(stmt);
    if (at !== body.length) fail("data follows the end of the script");
    return statements.join("\n");
  };
  return { program };
}

export function decode(source, path) {
  const text = String(source);
  const header = HEADER.exec(text);
  if (!header) throw new JsxbinError(`${path} has a jsxbin header this decoder does not know`);
  if (header[1] !== VERSION) throw new JsxbinError(`${path} is jsxbin version ${header[1]}, and this decoder reads version ${VERSION}`);
  return reader(text.slice(header[0].length).replace(/\s+/g, ""), path).program();
}
