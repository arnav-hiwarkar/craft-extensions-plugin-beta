const ENTITIES = { lt: "<", gt: ">", amp: "&", quot: '"', apos: "'" };

const unescapeText = (text) =>
  text.replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (whole, name) => {
    if (name[0] === "#") return String.fromCodePoint(name[1] === "x" || name[1] === "X" ? parseInt(name.slice(2), 16) : parseInt(name.slice(1), 10));
    return ENTITIES[name] ?? whole;
  });

const escapeText = (text) => String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const escapeAttribute = (text) => escapeText(text).replace(/"/g, "&quot;");

const element = (name) => ({ kind: "element", name, attributes: [], children: [], parent: null });
const textNode = (text) => ({ kind: "text", text, parent: null });

function parse(source) {
  const text = String(source);
  const root = element("");
  const stack = [root];
  let at = 0;
  const fail = (why) => {
    throw new SyntaxError(`XML: ${why} at offset ${at}`);
  };
  const append = (node) => {
    node.parent = stack[stack.length - 1];
    node.parent.children.push(node);
  };
  while (at < text.length) {
    if (text.startsWith("<!--", at)) {
      const end = text.indexOf("-->", at);
      if (end < 0) fail("unclosed comment");
      at = end + 3;
    } else if (text.startsWith("<![CDATA[", at)) {
      const end = text.indexOf("]]>", at);
      if (end < 0) fail("unclosed CDATA");
      append(textNode(text.slice(at + 9, end)));
      at = end + 3;
    } else if (text.startsWith("<?", at) || text.startsWith("<!", at)) {
      const end = text.indexOf(">", at);
      if (end < 0) fail("unclosed declaration");
      at = end + 1;
    } else if (text.startsWith("</", at)) {
      const end = text.indexOf(">", at);
      if (end < 0) fail("unclosed end tag");
      const name = text.slice(at + 2, end).trim();
      const open = stack.pop();
      if (stack.length === 0 || open.name !== name) fail(`</${name}> does not close <${open.name}>`);
      at = end + 1;
    } else if (text[at] === "<") {
      const tag = /^<([^\s/>]+)((?:\s+[^\s=/>]+\s*=\s*(?:"[^"]*"|'[^']*'))*)\s*(\/?)>/.exec(text.slice(at));
      if (!tag) fail("malformed start tag");
      const node = element(tag[1]);
      for (const pair of tag[2].matchAll(/([^\s=]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) {
        node.attributes.push({ name: pair[1], value: unescapeText(pair[2] ?? pair[3]) });
      }
      append(node);
      if (!tag[3]) stack.push(node);
      at += tag[0].length;
    } else {
      const end = text.indexOf("<", at);
      const raw = text.slice(at, end < 0 ? text.length : end);
      if (raw.trim()) append(textNode(unescapeText(raw.trim())));
      at = end < 0 ? text.length : end;
    }
  }
  if (stack.length !== 1) fail(`<${stack[stack.length - 1].name}> is not closed`);
  const elements = root.children.filter((node) => node.kind === "element");
  if (elements.length !== 1) fail("a document needs exactly one root element");
  elements[0].parent = null;
  return elements[0];
}

const serialize = (node) => {
  if (node.kind === "text") return escapeText(node.text);
  if (node.kind === "attribute") return escapeAttribute(node.value);
  const attributes = node.attributes.map((a) => ` ${a.name}="${escapeAttribute(a.value)}"`).join("");
  if (node.children.length === 0) return `<${node.name}${attributes}/>`;
  return `<${node.name}${attributes}>${node.children.map(serialize).join("")}</${node.name}>`;
};

const textOf = (node) => (node.kind === "text" ? node.text : node.kind === "attribute" ? node.value : node.children.map(textOf).join(""));
const simple = (node) => node.kind !== "element" || node.children.every((child) => child.kind === "text");
const matches = (name) => (node) => node.kind === "element" && (name === undefined || name === "*" || node.name === name);

const PASS = new Set(["then", "toJSON", "constructor"]);

const wrap = (target) =>
  new Proxy(target, {
    get(object, key, receiver) {
      if (typeof key === "symbol" || key in object || PASS.has(key)) return Reflect.get(object, key, receiver);
      if (/^\d+$/.test(key)) return object.item(Number(key));
      if (key.startsWith("@")) return object.attribute(key.slice(1));
      return object.child(key);
    },
  });

const list = (nodes) => wrap(new XMLList(nodes));
const one = (node) => wrap(new XML(node));

export function XML(source) {
  if (!(this instanceof XML)) return new XML(source);
  if (source instanceof XML) this.node = source.node;
  else if (source && typeof source === "object" && source.kind) this.node = source;
  else this.node = parse(source ?? "");
  return wrap(this);
}

const nodesOf = (value) => {
  if (value instanceof XMLList) return value.nodes;
  if (value instanceof XML) return [value.node];
  return [textNode(String(value))];
};

Object.assign(XML.prototype, {
  name() {
    return this.node.name ?? "";
  },
  localName() {
    return String(this.node.name ?? "").replace(/^.*:/, "");
  },
  nodeKind() {
    return this.node.kind;
  },
  attribute(name) {
    const found = this.node.kind === "element" ? this.node.attributes.filter((a) => name === "*" || a.name === name) : [];
    return list(found.map((a) => ({ kind: "attribute", name: a.name, value: a.value, parent: this.node })));
  },
  attributes() {
    return this.attribute("*");
  },
  child(name) {
    if (typeof name === "number") return list(this.node.kind === "element" ? this.node.children.slice(name, name + 1) : []);
    return list(this.node.kind === "element" ? this.node.children.filter(matches(name)) : []);
  },
  children() {
    return list(this.node.kind === "element" ? this.node.children : []);
  },
  elements(name) {
    return this.child(name ?? "*");
  },
  descendants(name) {
    const found = [];
    const visit = (node) => {
      for (const child of node.children ?? []) {
        if (matches(name)(child)) found.push(child);
        visit(child);
      }
    };
    visit(this.node);
    return list(found);
  },
  text() {
    return list(this.node.kind === "element" ? this.node.children.filter((n) => n.kind === "text") : []);
  },
  parent() {
    return this.node.parent ? one(this.node.parent) : undefined;
  },
  length() {
    return 1;
  },
  item(index) {
    return index === 0 ? one(this.node) : undefined;
  },
  hasSimpleContent() {
    return simple(this.node);
  },
  hasComplexContent() {
    return !simple(this.node);
  },
  appendChild(child) {
    for (const node of nodesOf(typeof child === "string" ? (child.trim().startsWith("<") ? new XML(child) : child) : child)) {
      node.parent = this.node;
      this.node.children.push(node);
    }
    return wrap(this);
  },
  setAttribute(name, value) {
    const found = this.node.attributes.find((a) => a.name === name);
    if (found) found.value = String(value);
    else this.node.attributes.push({ name, value: String(value) });
    return wrap(this);
  },
  copy() {
    return new XML(serialize(this.node));
  },
  toXMLString() {
    return serialize(this.node);
  },
  toString() {
    return simple(this.node) ? textOf(this.node) : serialize(this.node);
  },
  valueOf() {
    return this.toString();
  },
});

export function XMLList(nodes) {
  if (!(this instanceof XMLList)) return list(nodesOf(nodes ?? ""));
  this.nodes = Array.isArray(nodes) ? nodes : [];
}

const each = (name) =>
  function (...args) {
    return list(this.nodes.flatMap((node) => new XML(node)[name](...args).nodes));
  };

Object.assign(XMLList.prototype, {
  length() {
    return this.nodes.length;
  },
  item(index) {
    return this.nodes[index] === undefined ? undefined : one(this.nodes[index]);
  },
  child: each("child"),
  children: each("children"),
  elements: each("elements"),
  attribute: each("attribute"),
  descendants: each("descendants"),
  text: each("text"),
  name() {
    return this.nodes.length === 1 ? this.nodes[0].name : undefined;
  },
  hasSimpleContent() {
    return this.nodes.length === 0 || (this.nodes.length === 1 && simple(this.nodes[0]));
  },
  toXMLString() {
    return this.nodes.map(serialize).join("\n");
  },
  toString() {
    return this.hasSimpleContent() ? this.nodes.map(textOf).join("") : this.toXMLString();
  },
  valueOf() {
    return this.toString();
  },
});
