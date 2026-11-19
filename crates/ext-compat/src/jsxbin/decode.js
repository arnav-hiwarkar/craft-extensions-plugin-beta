const SIGNATURE = /^﻿?\s*@JSXBIN@/;
const HEADER = /^﻿?\s*@JSXBIN@ES@([^@]*)@/;
const VERSIONS = new Set(["1.0", "2.0"]);
const MAX_DEPTH = 512;
const SLOT = 0x10000000;
const SLOTS = { 2: "param", 4: "local", 6: "const" };
const SCRIPT = 1;
const PROPERTY = /^[\p{ID_Start}$_][\p{ID_Continue}$‌‍]*$/u;
const BINARY = new Set(["+", "-", "*", "/", "%", "<<", ">>", ">>>", "<", ">", "<=", ">=", "==", "!=", "===", "!==", "&", "|", "^", "in", "instanceof"]);
const LOGICAL = new Set(["&&", "||"]);
const UNARY = new Set(["!", "-", "+", "~", "typeof", "void"]);
const WORD_UNARY = new Set(["delete", "typeof", "void"]);
const FLAGS = /^[gimsuy]*$/;

export class JsxbinError extends Error {
  constructor(message) {
    super(message);
    this.name = "JsxbinError";
  }
}

export const isJsxbin = (text) => SIGNATURE.test(String(text));

const names = new Map();
const isName = (name) => {
  if (!names.has(name)) {
    let ok = PROPERTY.test(name);
    if (ok) {
      try {
        Function(`var ${name};`);
      } catch {
        ok = false;
      }
    }
    names.set(name, ok);
  }
  return names.get(name);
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

const expression = (code) => ({ kind: "expr", code });
const statement = (code) => ({ kind: "stmt", code });
const asStatement = (node) => (node.kind === "stmt" ? node.code : /^(?:\{|function\b)/.test(node.code) ? `(${node.code});` : `${node.code};`);

function reader(body, path, version) {
  let at = 0;
  let depth = 0;
  let hidden = 0;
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
  const integer = () => {
    const negative = peek() === "y";
    if (negative) at++;
    const width = peek() === "4" ? 4 : peek() === "2" ? 2 : 1;
    if (width > 1) at++;
    const value = bytes(width).reduce((sum, b, i) => sum + b * 256 ** i, 0);
    return negative ? -value : value;
  };
  const number = () => {
    if (peek() !== "8") return integer();
    at++;
    const view = new DataView(new ArrayBuffer(8));
    bytes(8).forEach((b, i) => view.setUint8(i, b));
    return view.getFloat64(0, true);
  };
  const size = () => Math.abs(integer());
  const count = () => {
    const n = size();
    if (n > body.length - at) fail(`the count ${n} does not fit the data`);
    return n;
  };
  const flag = () => {
    const c = next();
    if (c === "t") return true;
    if (c === "f") return false;
    return fail(`"${c}" is not a jsxbin flag`);
  };
  const text = () => {
    const n = count();
    let out = "";
    for (let i = 0; i < n; i++) {
      const code = integer();
      if (code < 0 || code > 0x10ffff) fail(`${code} is not a character`);
      out += String.fromCodePoint(code);
    }
    return out;
  };
  const id = () => {
    if (peek() === "z") {
      at++;
      const name = text();
      symbols.set(size(), name);
      return name;
    }
    const key = size();
    if (!symbols.has(key)) fail(`symbol ${key} is used before it is defined`);
    return symbols.get(key);
  };
  const name = () => {
    const value = id();
    if (!isName(value)) fail(`${JSON.stringify(value)} is not an identifier`);
    return value;
  };
  const operator = (allowed) => {
    const value = id();
    if (!allowed.has(value)) fail(`${JSON.stringify(value)} is not an operator here`);
    return value;
  };
  const reference = () => {
    const value = id();
    if (version !== "1.0") flag();
    return value;
  };
  const value = (type) => {
    if (type === "a") return undefined;
    if (type === "b") return null;
    if (type === "c") return flag();
    if (type === "d") return number();
    if (type === "e") return text();
    return fail(`the value type "${type}" is not one this decoder knows`);
  };
  const variant = () => {
    if (peek() === "n") return at++, null;
    return literal(value(next()));
  };
  const times = (each) => Array.from({ length: count() }, each);
  const fresh = () => `$jsxbin${++hidden}`;

  const node = () => {
    const marker = next();
    if (marker === "n") return null;
    const decoder = NODES[marker];
    if (!decoder) return fail(`the jsxbin node "${marker}" is not one this decoder knows`);
    if (++depth > MAX_DEPTH) fail(`the script nests deeper than ${MAX_DEPTH} nodes`);
    const result = decoder();
    result.marker = marker;
    depth--;
    return result;
  };
  const required = (what) => node() ?? fail(`${what} is missing`);
  const expr = () => {
    const result = required("an expression");
    if (result.kind !== "expr" || result.code === null) fail("a statement stands where an expression belongs");
    return result.code;
  };
  const operand = (child, constant) => {
    if (child && constant !== null) fail("an operand is both a node and a constant");
    if (child && (child.kind !== "expr" || child.code === null)) fail("a statement stands where an expression belongs");
    return child ? child.code : constant;
  };
  const stmt = (child) => (child ? asStatement(child) : ";");
  const line = () => {
    size();
    const child = node();
    const labels = times(name);
    return { child, prefix: labels.map((label) => `${label}: `).join("") };
  };
  const args = (child) => {
    if (child === null) return [];
    if (child.marker !== "R" || child.sequence) fail("an argument list belongs here");
    return child.items.map((item) => operand(item, null) ?? "");
  };
  const compound = (target, assigned, constant, shorthand) => {
    if (!shorthand) return `(${target} = ${operand(assigned, constant)})`;
    if (assigned?.marker !== "C" || !assigned.partial || constant !== null) fail("a compound assignment needs a one-sided operation");
    return `(${target} ${assigned.op}= ${assigned.partial})`;
  };
  const inner = (child) => (child?.marker === "b" && !child.prefix ? child.body : child ? [stmt(child)] : []);
  const block = (child) => `{\n${inner(child).join("\n")}\n}`;
  const signature = () => {
    const slots = times(() => {
      const slot = name();
      const place = size();
      const kind = SLOTS[Math.floor(place / SLOT)];
      if (!kind) fail(`${JSON.stringify(slot)} has a slot kind this decoder does not know`);
      return { slot, kind, index: place % SLOT };
    });
    const declared = size();
    size();
    size();
    const title = id();
    const role = integer();
    size();
    const params = slots.filter((slot) => slot.kind === "param").sort((a, b) => a.index - b.index);
    if (params.length !== declared || params.some((param, i) => param.index !== i)) fail("the function's parameters do not match its parameter count");
    const locals = slots.filter((slot) => slot.kind === "local").sort((a, b) => a.index - b.index);
    return { title, role, params: params.map((param) => param.slot), locals: locals.map((local) => local.slot) };
  };
  const func = () => {
    const { child } = line();
    const { title, role, params, locals } = signature();
    if (role !== SCRIPT && title !== "" && !isName(title)) fail(`${JSON.stringify(title)} is not an identifier`);
    const hoisted = role === SCRIPT ? [...params, ...locals] : locals;
    const body = inner(child);
    return { title, role, params, body: hoisted.length ? [`var ${hoisted.join(", ")};`, ...body] : body };
  };
  const catches = (handlers, finalizer) => {
    if (handlers.length === 0) return finalizer;
    const [first] = handlers;
    const chain = (index, bound) => {
      if (index === handlers.length) return `throw ${bound};`;
      const { param, test, body } = handlers[index];
      const bind = param === bound ? "" : `let ${param} = ${bound};\n`;
      if (test === null) return `${bind}${body}`;
      return `${bind}if (${test}) ${body} else {\n${chain(index + 1, param)}\n}`;
    };
    const handler = handlers.length === 1 && first.test === null ? first.body : `{\n${chain(0, first.param)}\n}`;
    return ` catch (${first.param}) ${handler}${finalizer}`;
  };

  const NODES = {
    A: () => {
      const child = node();
      return expression(`[${args(child).join(", ")}${child?.items.at(-1) === null ? "," : ""}]`);
    },
    B: () => {
      const target = expr();
      const assigned = node();
      const constant = variant();
      return expression(compound(target, assigned, constant, flag()));
    },
    C: () => {
      const op = operator(BINARY);
      const left = node();
      const right = node();
      const sides = [operand(left, variant()), operand(right, variant())];
      if (sides[0] === null && sides[1] === null) fail("an operation has no operands");
      if (sides.includes(null)) return { kind: "expr", code: null, op, partial: sides[0] ?? sides[1] };
      return expression(`(${sides[0]} ${op} ${sides[1]})`);
    },
    D: () => {
      const { prefix } = line();
      const label = id();
      if (label !== "" && !isName(label)) fail(`${JSON.stringify(label)} is not a label`);
      const word = flag() ? "break" : "continue";
      return statement(`${prefix}${word}${label ? ` ${label}` : ""};`);
    },
    E: () => {
      const callee = required("a callee");
      if (callee.kind !== "expr") fail("a statement stands where a callee belongs");
      const list = args(node());
      const plain = ["V", "j", "X", "Q", "e"].includes(callee.marker) ? callee.code : `(${callee.code})`;
      return expression(flag() ? `(new ${plain}(${list.join(", ")}))` : `${plain}(${list.join(", ")})`);
    },
    F: () => expression(literal(value(next()))),
    G: () => {
      const declared = name();
      size();
      const assigned = operand(node(), variant());
      flag();
      flag();
      const declaration = `const ${declared} = ${assigned ?? "undefined"}`;
      return { kind: "stmt", code: `${declaration};`, declaration };
    },
    H: () => statement(`${line().prefix}debugger;`),
    I: () => {
      const { child, prefix } = line();
      return statement(`${prefix}do ${stmt(child)} while (${expr()});`);
    },
    J: () => {
      const { prefix } = line();
      const child = required("an expression");
      if (!child.declaration && (child.kind !== "expr" || child.code === null)) fail("an expression statement needs an expression");
      return statement(`${prefix}${asStatement(child)}`);
    },
    K: () => {
      const { child, prefix } = line();
      const [init, test, update] = [node(), node(), node()];
      const head = init?.kind === "stmt" && init.declaration ? init.declaration : (operand(init, null) ?? "");
      return statement(`${prefix}for (${head}; ${operand(test, null) ?? ""}; ${operand(update, null) ?? ""}) ${stmt(child)}`);
    },
    L: () => {
      const { child, prefix } = line();
      const target = required("a loop variable");
      const object = expr();
      size();
      if (id() !== "") fail("a for-in loop carries a name this decoder does not know");
      const each = version !== "1.0" && flag();
      const head = `${target.marker === "V" ? "var " : ""}${target.code}`;
      if (!each) return statement(`${prefix}for (${head} in ${object}) ${stmt(child)}`);
      const [source, key] = [fresh(), fresh()];
      return statement(`{\nconst ${source} = ${object};\n${prefix}for (const ${key} in ${source}) {\n${head} = ${source}[${key}];\n${stmt(child)}\n}\n}`);
    },
    M: () => {
      const fn = func();
      const code = `function ${fn.title}(${fn.params.join(", ")}) {\n${fn.body.join("\n")}\n}`;
      return { kind: fn.title ? "stmt" : "expr", code, fn };
    },
    N: () => {
      line();
      const fn = required("a function");
      if (fn.marker !== "M" || fn.fn.role === SCRIPT) fail("a function expression needs a function");
      return expression(`(${fn.code})`);
    },
    O: () => {
      const { child, prefix } = line();
      const test = expr();
      const otherwise = node();
      return statement(`${prefix}if (${test}) ${stmt(child)}${otherwise ? ` else ${stmt(otherwise)}` : ""}`);
    },
    P: () => {
      const target = expr();
      const step = integer();
      if (step !== 1 && step !== -1) fail(`${step} is not an increment`);
      const op = step === 1 ? "++" : "--";
      return expression(flag() ? `(${target}${op})` : `(${op}${target})`);
    },
    Q: () => {
      reference();
      const object = expr();
      return expression(`${object}[${expr()}]`);
    },
    R: () => {
      const items = times(() => node());
      const sequence = flag();
      if (!sequence) return { kind: "expr", code: null, items, sequence };
      if (items.some((item) => item?.declaration?.startsWith("var ")) && items.every((item) => item?.marker === "V" || item?.declaration?.startsWith("var "))) {
        const declaration = `var ${items.map((item) => (item.marker === "V" ? item.code : item.declaration.slice(4))).join(", ")}`;
        return { kind: "stmt", code: `${declaration};`, declaration, items, sequence };
      }
      return expression(`(${items.map((item) => operand(item, null) ?? fail("a comma expression has an empty part")).join(", ")})`);
    },
    S: () => {
      const target = name();
      size();
      const assigned = node();
      const constant = variant();
      const shorthand = flag();
      const declaration = flag();
      const code = compound(target, assigned, constant, shorthand);
      if (!declaration) return expression(code);
      const declared = `var ${code.slice(1, -1)}`;
      return { kind: "stmt", code: `${declared};`, declaration: declared };
    },
    T: () => {
      const target = name();
      size();
      const step = number();
      if (step !== 1 && step !== -1) fail(`${step} is not an increment`);
      const op = step === 1 ? "++" : "--";
      return expression(flag() ? `(${target}${op})` : `(${op}${target})`);
    },
    U: () => {
      const op = operator(LOGICAL);
      const [left, right] = [node(), node()];
      return expression(`(${operand(left, variant()) ?? fail("a logical operation has no left side")} ${op} ${operand(right, variant()) ?? fail("a logical operation has no right side")})`);
    },
    V: () => {
      const value = reference();
      size();
      if (!isName(value)) fail(`${JSON.stringify(value)} is not an identifier`);
      return expression(value);
    },
    W: () => {
      id();
      const props = times(() => `${JSON.stringify(id())}: ${expr()}`);
      return expression(`({${props.join(", ")}})`);
    },
    X: () => {
      const property = reference();
      const object = expr();
      if (!PROPERTY.test(property)) return expression(`${object}[${JSON.stringify(property)}]`);
      return expression(/^[\d.]/.test(object) ? `(${object}).${property}` : `${object}.${property}`);
    },
    Y: () => {
      const pattern = text();
      const flags = text();
      if (!FLAGS.test(flags)) fail(`${JSON.stringify(flags)} are not regular expression flags`);
      return expression(`(new RegExp(${JSON.stringify(pattern)}, ${JSON.stringify(flags)}))`);
    },
    Z: () => {
      const { prefix } = line();
      const child = node();
      return statement(`${prefix}return${child ? ` ${operand(child, null)}` : ""};`);
    },
    a: () => {
      const { child, prefix } = line();
      const target = required("a loop variable");
      if (target.marker !== "V" && target.marker !== "j") fail("a counting loop needs a variable");
      const start = number();
      const limit = expr();
      const step = number();
      size();
      const op = operator(BINARY);
      const v = target.code;
      return statement(`${prefix}for (${target.marker === "V" ? "var " : ""}${v} = ${literal(start)}; ${v} ${op} ${limit}; ${v} += ${literal(step)}) ${stmt(child)}`);
    },
    b: () => {
      const { child, prefix } = line();
      if (child) fail("a statement list carries a statement this decoder does not know");
      const body = [...times(() => stmt(node())), ...times(() => stmt(node()))];
      return { kind: "stmt", code: `${prefix}{\n${body.join("\n")}\n}`, body, prefix };
    },
    c: () => {
      const { prefix } = line();
      const test = expr();
      const heads = times(() => {
        const child = node();
        if (child?.marker !== "R" || child.sequence) fail("a switch case needs a case list");
        return child.items.map((item) => (item === null ? "default:" : `case ${operand(item, null)}:`)).join("\n");
      });
      const bodies = times(() => inner(node()).join("\n"));
      if (bodies.length > heads.length) fail("a switch has more bodies than cases");
      const cases = heads.map((head, i) => `${head}\n${bodies[i] ?? ""}`);
      return statement(`${prefix}switch (${test}) {\n${cases.join("\n")}\n}`);
    },
    d: () => expression(`(${expr()} ? ${expr()} : ${expr()})`),
    e: () => {
      if (reference() !== "this") fail("a this expression names something else");
      return expression("this");
    },
    f: () => {
      const { prefix } = line();
      return statement(`${prefix}throw ${expr()};`);
    },
    g: () => {
      const { child, prefix } = line();
      const handlers = count();
      const last = node();
      const finalizer = last ? ` finally ${block(last)}` : "";
      const list = Array.from({ length: handlers }, () => {
        const param = name();
        const test = node();
        return { param, test: test ? operand(test, null) : null, body: block(node()) };
      });
      if (!list.length && !finalizer) fail("a try statement needs a catch or a finally block");
      return statement(`${prefix}try ${block(child)}${catches(list, finalizer)}`);
    },
    h: () => {
      const op = operator(UNARY);
      return expression(`(${op}${WORD_UNARY.has(op) ? " " : ""}${expr()})`);
    },
    i: () => {
      const op = operator(WORD_UNARY);
      return expression(`(${op} ${expr()})`);
    },
    j: () => {
      const value = id();
      if (version !== "1.0") flag();
      if (!isName(value)) fail(`${JSON.stringify(value)} is not an identifier`);
      return expression(value);
    },
    l: () => {
      const { child, prefix } = line();
      return statement(`${prefix}while (${expr()}) ${stmt(child)}`);
    },
    m: () => {
      const { child, prefix } = line();
      return statement(`${prefix}with (${expr()}) ${stmt(child)}`);
    },
  };
  for (const marker of "kopqr") NODES[marker] = () => fail("the script uses E4X XML syntax, which this runtime does not run");

  const program = () => {
    const root = required("the script");
    if (root.marker !== "M" || root.fn.role !== SCRIPT) fail("a jsxbin script starts with its script function");
    if (at !== body.length) fail("data follows the end of the script");
    return root.fn.body.join("\n");
  };
  return { program };
}

export function decode(source, path) {
  const text = String(source);
  const header = HEADER.exec(text);
  if (!header) throw new JsxbinError(`${path} has a jsxbin header this decoder does not know`);
  if (!VERSIONS.has(header[1])) throw new JsxbinError(`${path} is jsxbin version ${header[1]}, and this decoder reads versions 1.0 and 2.0`);
  const packed = text.slice(header[0].length).replace(/[\s\\]+/g, "");
  const stray = packed.search(/0(?![A-Za-f])/);
  if (stray >= 0) throw new JsxbinError(`${path}: "0" at offset ${stray} does not start a jsxbin run of zeros`);
  return reader(packed.replace(/0([A-Za-f])/g, (_, c) => "A".repeat(c.charCodeAt(0) - 0x3f)), path, header[1]).program();
}
