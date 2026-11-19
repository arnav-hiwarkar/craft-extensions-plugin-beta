const doc = { nodes: new Map(), pages: [], current: null, selection: [], next: 100, styles: [], data: {}, calls: [], notes: [], subscribed: [], listeners: [] };
doc.view = { cx: 0, cy: 0, zoom: 1, vw: 1000, vh: 800 };
const TYPES = { rectangle: "RECTANGLE", ellipse: "ELLIPSE", polygon: "POLYGON", star: "STAR", line: "LINE", text: "TEXT", frame: "FRAME", section: "SECTION", component: "COMPONENT" };
const KEYS = new Set(["name", "visible", "locked", "opacity", "x", "y", "width", "height", "rotation", "fills", "strokes", "strokeWeight", "cornerRadius", "characters", "fontSize", "fontFamily", "fontStyle"]);
const PASS = new Set(["GROUP", "BOOLEAN_OPERATION"]);
const fail = (code, message) => Promise.reject(Object.assign(new Error(message), { code }));
const ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const base64 = (text) => {
  const bytes = [...text].map((c) => c.charCodeAt(0));
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i] << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
    out += ALPHABET[(n >> 18) & 63] + ALPHABET[(n >> 12) & 63] + (i + 1 < bytes.length ? ALPHABET[(n >> 6) & 63] : "=") + (i + 2 < bytes.length ? ALPHABET[n & 63] : "=");
  }
  return out;
};

const add = (fields, parent, at) => {
  const node = { id: doc.next++, name: "", x: 0, y: 0, width: 0, height: 0, ...fields, parent, children: [] };
  doc.nodes.set(node.id, node);
  if (parent) parent.children.splice(at ?? parent.children.length, 0, node);
  return node;
};
const node = (id) => doc.nodes.get(Number(id));
const frameOf = (n) => {
  let p = n.parent;
  while (p && PASS.has(p.type)) p = p.parent;
  return p && p.type !== "PAGE" ? p : null;
};
const abs = (n) => {
  const f = frameOf(n);
  const o = f ? abs(f) : { x: 0, y: 0 };
  return { x: o.x + n.x, y: o.y + n.y };
};
const paint = (p) => {
  if (typeof p === "string") return { type: "solid", color: p.toLowerCase() };
  if (p.type !== "solid") return p;
  const out = { type: "solid", color: String(p.color).toLowerCase() };
  if (p.opacity !== undefined && p.opacity < 1) out.opacity = p.opacity;
  if (p.visible === false) out.visible = false;
  return out;
};
const apply = (n, props) => {
  for (const [key, value] of Object.entries(props ?? {})) {
    if (!KEYS.has(key)) throw Object.assign(new Error(`node.set: unknown key ${key}`), { code: -1 });
    n[key] = key === "fills" || key === "strokes" ? value.map(paint) : value;
  }
};
const json = (n, depth) => {
  const o = { id: n.id, name: n.name, type: n.type };
  if (n.type !== "PAGE") {
    Object.assign(o, { x: n.x, y: n.y, width: n.width, height: n.height });
    if (n.visible === false) o.visible = false;
    if (n.opacity !== undefined && n.opacity < 1) o.opacity = n.opacity;
    if (n.fills && n.fills.length) o.fills = n.fills;
    if (n.strokes && n.strokes.length) Object.assign(o, { strokes: n.strokes, strokeWeight: n.strokeWeight ?? 1 });
    if (n.cornerRadius) o.cornerRadius = n.cornerRadius;
  }
  if (n.type === "TEXT") Object.assign(o, { characters: n.characters ?? "", fontFamily: n.fontFamily ?? "Inter", fontStyle: n.fontStyle ?? "Regular", fontSize: n.fontSize ?? 12 });
  if (n.mainComponent) o.mainComponent = n.mainComponent;
  if (n.children.length) {
    if (depth > 0) o.children = n.children.map((c) => json(c, depth - 1));
    else o.childCount = n.children.length;
  }
  return o;
};
const copy = (n, parent, at, map, type) => {
  const { id, parent: _, children, ...fields } = n;
  const twin = add(type ? { ...fields, type, mainComponent: n.id } : fields, parent, at);
  map[id] = twin.id;
  children.forEach((c) => copy(c, twin, undefined, map));
  return twin;
};
const detach = (n) => n.parent.children.splice(n.parent.children.indexOf(n), 1);
const hexToColor = (hex) => ({ r: parseInt(hex.slice(1, 3), 16) / 255, g: parseInt(hex.slice(3, 5), 16) / 255, b: parseInt(hex.slice(5, 7), 16) / 255, a: 1 });
const listed = (style) => ({ id: style.id, name: style.name, description: style.description, type: "paint", paints: style.paints.map((p) => ({ type: "solid", color: hexToColor(p.color), opacity: p.opacity ?? 1, visible: true, blend: "normal" })) });
const targets = (args) => (args.ids ?? doc.selection).map((id) => node(id) ?? (() => { throw Object.assign(new Error(`no layer ${id}`), { code: -2 }); })());

const run = {
  "page.list": () => doc.pages.map((p) => ({ id: p.id, name: p.name, current: p === doc.current, children: p.children.length, divider: false })),
  "page.select": ({ id }) => {
    doc.current = node(id);
    doc.selection = [];
    return { ok: true };
  },
  "page.add": ({ name }) => {
    const page = add({ type: "PAGE", name }, null);
    doc.pages.push(page);
    doc.current = page;
    return { id: page.id };
  },
  "node.get": ({ id }) => {
    const n = node(id);
    if (!n) throw Object.assign(new Error(`no layer ${id}`), { code: -2 });
    return json(n, 1);
  },
  "node.create": ({ type, x, y, width, height, parent, name, text, props, select }) => {
    const n = add({ type: TYPES[type], name, x, y, width: width ?? 0, height: height ?? 0, characters: text }, node(parent));
    apply(n, props);
    if (select !== false) doc.selection = [n.id];
    return { id: n.id };
  },
  "node.set": (args) => {
    for (const n of targets(args)) apply(n, args.props);
    return { ok: true };
  },
  "edit.delete": (args) => {
    for (const n of targets(args)) {
      detach(n);
      doc.nodes.delete(n.id);
    }
    doc.selection = [];
    return { ok: true };
  },
  "node.reparent": (args) => {
    const parent = node(args.parent);
    for (const n of targets(args)) {
      const was = abs(n);
      detach(n);
      parent.children.splice(args.index ?? parent.children.length, 0, n);
      n.parent = parent;
      const f = frameOf(n);
      const o = f ? abs(f) : { x: 0, y: 0 };
      n.x = was.x - o.x;
      n.y = was.y - o.y;
    }
    return { ok: true };
  },
  "edit.duplicate": (args) => {
    const map = {};
    const ids = targets(args).map((n) => copy(n, n.parent, n.parent.children.indexOf(n) + 1, map).id);
    doc.selection = ids;
    return args.map ? { ids, map } : { ids };
  },
  "select.set": ({ ids }) => {
    doc.selection = ids.map(Number);
    return { ok: true };
  },
  "object.group": (args) => {
    const nodes = targets(args);
    const parent = nodes[0].parent;
    const at = Math.max(...nodes.map((n) => parent.children.indexOf(n))) - nodes.length + 1;
    const left = Math.min(...nodes.map((n) => n.x));
    const top = Math.min(...nodes.map((n) => n.y));
    const width = Math.max(...nodes.map((n) => n.x + n.width)) - left;
    const height = Math.max(...nodes.map((n) => n.y + n.height)) - top;
    nodes.forEach(detach);
    const group = add({ type: "GROUP", name: args.name ?? "Group", x: left, y: top, width, height }, parent, at);
    nodes.forEach((n) => {
      n.parent = group;
      group.children.push(n);
    });
    doc.selection = [group.id];
    return { id: group.id };
  },
  "style.list": ({ type }) => doc.styles.filter(() => !type || type === "paint").map(listed),
  "style.create": ({ type, name, value, description }) => {
    if (type !== "paint" || !name) throw Object.assign(new Error("style.create needs a paint type and a name"), { code: -1 });
    const style = { id: `S:${doc.styles.length + 1}`, name, description: description ?? "", paints: value.map(paint) };
    doc.styles.push(style);
    return { id: style.id };
  },
  "style.update": ({ style, name, value, description }) => {
    const found = doc.styles.find((s) => s.id === style);
    if (name !== undefined) found.name = name;
    if (description !== undefined) found.description = description;
    if (value !== undefined) found.paints = value.map(paint);
    return { ok: true };
  },
  "style.apply": (args) => {
    const style = doc.styles.find((s) => s.id === args.style);
    if (!style || args.target !== "fill") throw Object.assign(new Error(`style.apply: no fill style ${args.style}`), { code: -1 });
    for (const n of targets(args)) {
      n.fills = style.paints;
      n.fillStyle = style.id;
    }
    return { ok: true };
  },
  "instance.create": ({ component, x, y, parent }) => {
    const twin = copy(node(component), node(parent), undefined, {}, "INSTANCE");
    Object.assign(twin, { x: x ?? 0, y: y ?? 0 });
    return { id: twin.id };
  },
  "file.export": ({ ids, format, scale }) => ({ data: base64(`${format}:${ids.join(",")}@${scale}`) }),
};

const call = {
  "document.info": () => ({ name: "Corpus", uid: 1 }),
  "selection.get": () => ({ ids: doc.selection }),
  "viewport.get": () => doc.view,
  "viewport.set": (args) => {
    Object.assign(doc.view, args);
    return null;
  },
  "export.svg": ({ ids }) => ({ svg: `<svg data-layers="${ids.join(",")}"/>` }),
  "ui.notify": ({ message }) => {
    doc.notes.push(message);
    return null;
  },
  "events.subscribe": ({ names }) => {
    if (!names.every((name) => name === "selection.changed" || name === "document.changed")) throw Object.assign(new Error(`no event named ${names}`), { code: -1 });
    doc.subscribed = [...names];
    return null;
  },
  "events.unsubscribe": () => {
    doc.subscribed = [];
    return null;
  },
  "project.data.get": ({ key }) => doc.data[key] ?? null,
  "project.data.set": ({ key, value }) => {
    doc.data[key] = value;
    return null;
  },
};

const serve = (table, op, args) => {
  doc.calls.push(table === run ? `app.run ${op}` : op);
  const handler = table[op];
  if (!handler) return fail(-3, `${op} is not served by FigCraft`);
  try {
    return Promise.resolve(JSON.parse(JSON.stringify(handler(args ?? {}) ?? null)));
  } catch (error) {
    return fail(error.code ?? -7, error.message);
  }
};

globalThis.craft = Object.freeze({
  call: (op, args) => serve(call, op, args),
  app: Object.freeze({ run: (id, args) => serve(run, id, args) }),
  on: (name, handler) => {
    doc.listeners.push({ name, handler });
    return () => {};
  },
  log: () => {},
});

globalThis.seed = (pages, selected) => {
  for (const page of pages) {
    const p = add({ type: "PAGE", name: page.name }, null);
    doc.pages.push(p);
    if (page.current) doc.current = p;
    const build = (spec, parent) => {
      const { children = [], ...fields } = spec;
      const n = add({ ...fields, fills: (fields.fills ?? []).map(paint) }, parent);
      children.forEach((c) => build(c, n));
    };
    (page.children ?? []).forEach((c) => build(c, p));
  }
  doc.current = doc.current ?? doc.pages[0];
  doc.selection = selected.map((name) => [...doc.nodes.values()].find((n) => n.name === name).id);
};

const tree = (n) => {
  const o = { name: n.name, type: n.type, x: n.x, y: n.y, width: n.width, height: n.height };
  if (n.fills && n.fills.length) o.fills = n.fills.map((p) => (p.type === "solid" ? p.color : p.type));
  if (n.cornerRadius) o.cornerRadius = n.cornerRadius;
  if (n.fillStyle) o.fillStyle = n.fillStyle;
  if (n.type === "TEXT") Object.assign(o, { characters: n.characters, font: `${n.fontFamily} ${n.fontStyle} ${n.fontSize}` });
  if (n.children.length) o.children = n.children.map(tree);
  return o;
};

globalThis.figcraft = () => ({
  page: doc.current.name,
  layers: doc.current.children.map(tree),
  selection: doc.selection.map((id) => node(id).name),
  view: doc.view,
  notes: doc.notes,
  subscribed: doc.subscribed,
  styles: doc.styles.map((s) => ({ id: s.id, name: s.name, paints: s.paints.map((p) => p.color) })),
  data: doc.data,
});
globalThis.calls = () => doc.calls.splice(0);

globalThis.focus = (page, names) => {
  doc.current = doc.pages.find((p) => p.name === page);
  doc.selection = names.map((name) => [...doc.nodes.values()].find((n) => n.name === name).id);
  const frame = { events: doc.subscribed.includes("selection.changed") ? [{ name: "selection.changed", payload: { document: 1, ids: doc.selection, page: doc.current.id } }] : [] };
  globalThis.result = undefined;
  Promise.all(doc.listeners.filter((l) => l.name === "events").map((l) => l.handler(frame))).then(
    (ok) => (globalThis.result = { ok }),
    (e) => (globalThis.result = { error: `${e.name}: ${e.message}` }),
  );
};
