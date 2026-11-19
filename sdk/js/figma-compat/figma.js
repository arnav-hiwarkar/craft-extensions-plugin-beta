export const MIXED = Symbol("figma.mixed");

const PARENTS = new Set(["DOCUMENT", "PAGE", "FRAME", "GROUP", "COMPONENT", "COMPONENT_SET", "INSTANCE", "SECTION", "BOOLEAN_OPERATION"]);
const GEOMETRY = new Set(["RECTANGLE", "ELLIPSE", "POLYGON", "STAR", "LINE", "VECTOR", "TEXT", "FRAME", "COMPONENT", "COMPONENT_SET", "INSTANCE", "BOOLEAN_OPERATION", "SECTION"]);
const CORNERS = new Set(["RECTANGLE", "FRAME", "COMPONENT", "COMPONENT_SET", "INSTANCE"]);
const PASS_THROUGH = new Set(["GROUP", "BOOLEAN_OPERATION"]);
const EVENTS = new Set(["run", "selectionchange", "currentpagechange", "close"]);
const UNSUPPORTED_EVENTS = ["documentchange", "drop", "nodechange", "stylechange", "textreview", "timeradjust", "timerdone", "timerpause", "timerresume", "timerstart", "timerstop"];
const QUIET_TICKS = 64;
const STORAGE_KEY = "figma.clientStorage";
const GREY = Object.freeze({ r: 217 / 255, g: 217 / 255, b: 217 / 255 });
const WHITE = Object.freeze({ r: 1, g: 1, b: 1 });
const BLACK = Object.freeze({ r: 0, g: 0, b: 0 });
const CRAFT_GRADIENTS = { GRADIENT_LINEAR: "linearGradient", GRADIENT_RADIAL: "radialGradient", GRADIENT_ANGULAR: "angularGradient", GRADIENT_DIAMOND: "diamondGradient" };
const FIGMA_GRADIENTS = Object.fromEntries(Object.entries(CRAFT_GRADIENTS).map(([figma, craft]) => [craft, figma]));

export class FigmaUnsupportedError extends Error {
  constructor(api, why) {
    super(`${api} is not supported in FigCraft${why ? `: ${why}` : ""}`);
    this.name = "FigmaUnsupportedError";
    this.call = api;
  }
}

const unsupported = (api, why) => new FigmaUnsupportedError(api, why);

const UNSUPPORTED = {
  figma: [
    "activeUsers", "base64ToImage", "codegen", "combineAsVariants", "createBooleanOperation", "createCodeBlock", "createComponentFromNode",
    "createConnector", "createEffectStyle", "createGridStyle", "createImage", "createImageAsync", "createLinkPreviewAsync", "createNodeFromJSXAsync",
    "createNodeFromSvg", "createShapeWithText", "createSlice", "createSticky", "createTable", "createTextStyle", "createVector", "createVideoAsync",
    "currentUser", "exclude", "fileKey", "flatten", "getFileThumbnailNode", "getLocalEffectStyles", "getLocalEffectStylesAsync", "getLocalGridStyles",
    "getLocalGridStylesAsync", "getLocalTextStyles", "getLocalTextStylesAsync", "getSelectionColors", "hasMissingFont", "importComponentByKeyAsync",
    "importComponentSetByKeyAsync", "importStyleByKeyAsync", "intersect", "listAvailableFontsAsync", "openExternal", "parameters", "payments",
    "saveVersionHistoryAsync", "setFileThumbnailNodeAsync", "skipInvisibleInstanceChildren", "subtract", "teamLibrary", "textreview", "timer",
    "ungroup", "union", "variables",
  ],
  "figma.ui": ["getPosition", "reposition"],
  "figma.viewport": ["slidesView"],
  node: [
    "absoluteRenderBounds", "absoluteTransform", "blendMode", "constraints", "effectStyleId", "effects", "exportSettings", "getPluginData",
    "getPluginDataKeys", "getRangeFontName", "getRangeFontSize", "getSharedPluginData", "getSharedPluginDataKeys", "isMask", "layoutMode",
    "reactions", "relativeTransform", "setPluginData", "setRangeFontName", "setRangeFontSize", "setRangeFills", "setSharedPluginData",
    "strokeStyleId", "textStyleId",
  ],
};

const UNSUPPORTED_SETS = Object.fromEntries(Object.entries(UNSUPPORTED).map(([path, names]) => [path, new Set(names)]));

const host = () => {
  const craft = globalThis.craft;
  if (!craft) throw new Error("figma-compat runs inside the Craft plugin worker, which provides craft");
  return craft;
};

const request = (op, args) => (op.startsWith("run:") ? host().app.run(op.slice(4), args) : host().call(op, args));

const surface = (path, table, has, session, self) =>
  new Proxy(Object.create(null), {
    get(_, key) {
      if (typeof key === "symbol" || key === "then" || key === "toJSON") return undefined;
      const entry = table[key];
      if (entry && has(entry)) {
        if (entry.call) return (...args) => entry.call(session, self, ...args);
        if (entry.get) return entry.get(session, self);
        throw unsupported(`reading ${path}.${key}`);
      }
      if (entry) return undefined;
      throw unsupported(`${path}.${key}`, UNSUPPORTED_SETS[path]?.has(key) ? undefined : "it is not part of the Figma plugin API FigCraft knows");
    },
    set(_, key, value) {
      const entry = typeof key === "string" ? table[key] : undefined;
      if (!entry?.set || !has(entry)) throw unsupported(`setting ${path}.${String(key)}`);
      entry.set(session, self, value);
      return true;
    },
    has(_, key) {
      return typeof key === "string" && key in table && has(table[key]);
    },
    deleteProperty(_, key) {
      throw unsupported(`deleting ${path}.${String(key)}`);
    },
  });

const failed = (op, error) => {
  const label = op.startsWith("run:") ? op.slice(4) : op;
  return Object.assign(new Error(`${label}: ${error && error.message ? error.message : String(error)}`), { code: error && error.code });
};

const alive = (s) => {
  if (s.closed) throw new Error("the plugin has closed: figma.closePlugin() was called");
  if (s.failure) throw s.failure;
};

const push = (s, run, extra = {}) => {
  alive(s);
  const entry = { run, ...extra };
  const promise = new Promise((resolve, reject) => {
    entry.resolve = resolve;
    entry.reject = reject;
  });
  promise.catch(() => {});
  s.queue.push(entry);
  if (!s.flushing) s.flushing = flush(s);
  return promise;
};

const call = (s, op, args, extra) => push(s, () => request(op, typeof args === "function" ? args() : args), { ...extra, op });

async function flush(s) {
  await null;
  while (s.queue.length) {
    const entry = s.queue.shift();
    if (s.failure) {
      entry.reject(s.failure);
      continue;
    }
    if (entry.started) entry.started();
    try {
      entry.resolve(await entry.run());
    } catch (error) {
      const failure = error instanceof FigmaUnsupportedError ? error : failed(entry.op ?? "figma", error);
      if (!entry.soft) s.failure ??= failure;
      entry.reject(failure);
    }
  }
  s.flushing = null;
}

async function drain(s) {
  for (let quiet = 0; quiet < QUIET_TICKS; ) {
    if (s.flushing) {
      await s.flushing;
      quiet = 0;
      continue;
    }
    await null;
    quiet++;
  }
  if (s.failure) throw s.failure;
}

const record = (s, fields, parent) => {
  const rec = {
    id: null,
    type: "FRAME",
    name: "",
    parent,
    children: null,
    count: 0,
    removed: false,
    unsent: false,
    x: 0,
    y: 0,
    width: 0,
    height: 0,
    rotation: 0,
    visible: true,
    locked: false,
    opacity: 1,
    fills: [],
    strokes: [],
    strokeWeight: 1,
    cornerRadius: 0,
    characters: "",
    fontSize: 12,
    fontName: Object.freeze({ family: "Inter", style: "Regular" }),
    selection: [],
    mainComponent: null,
    fillStyleId: undefined,
    ...fields,
  };
  if (rec.id === null) {
    rec.temp = `pending:${++s.temps}`;
    s.records.set(rec.temp, rec);
  } else {
    s.records.set(String(rec.id), rec);
  }
  return rec;
};

const keyOf = (rec) => (rec.id === null ? rec.temp : String(rec.id));

const assign = (s, rec, id) => {
  rec.id = id;
  s.records.set(String(id), rec);
};

const idOf = (rec) => {
  if (rec.id === null) throw new Error(`${rec.type} ${rec.temp} was never created`);
  return rec.id;
};

const channel = (value) => Math.round(Math.min(1, Math.max(0, Number(value))) * 255).toString(16).padStart(2, "0");

const hex = (color, alpha) => `#${channel(color.r)}${channel(color.g)}${channel(color.b)}${alpha === undefined || alpha >= 1 ? "" : channel(alpha)}`;

const parseColor = (value, label) => {
  if (value && typeof value === "object" && ["r", "g", "b"].every((k) => typeof value[k] === "number")) {
    return { r: value.r, g: value.g, b: value.b, a: typeof value.a === "number" ? value.a : 1 };
  }
  const text = typeof value === "string" ? value.trim() : "";
  const short = /^#?([0-9a-f])([0-9a-f])([0-9a-f])$/i.exec(text);
  const long = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})?$/i.exec(text);
  const parts = short ? short.slice(1, 4).map((d) => d + d) : long ? long.slice(1, 5) : null;
  if (!parts) throw unsupported(`${label} with ${JSON.stringify(value)}`, "colours are {r, g, b} objects or hex strings");
  const [r, g, b, a] = parts.map((p) => (p === undefined ? 1 : parseInt(p, 16) / 255));
  return { r, g, b, a };
};

const freeze = (value) => {
  if (value && typeof value === "object" && !Object.isFrozen(value)) {
    Object.values(value).forEach(freeze);
    Object.freeze(value);
  }
  return value;
};

const paintIn = (paint) => {
  if (paint.type === "solid") {
    const color = parseColor(paint.color, "a FigCraft paint");
    return freeze({
      type: "SOLID",
      visible: paint.visible !== false,
      opacity: (paint.opacity ?? 1) * color.a,
      blendMode: typeof paint.blend === "string" ? paint.blend.replace(/([a-z])([A-Z])/g, "$1_$2").toUpperCase() : "NORMAL",
      color: { r: color.r, g: color.g, b: color.b },
    });
  }
  const type = FIGMA_GRADIENTS[paint.type] ?? (paint.type === "image" ? "IMAGE" : paint.type === "pattern" ? "PATTERN" : String(paint.type).toUpperCase());
  return freeze({ type, visible: paint.visible !== false, opacity: paint.opacity ?? 1, blendMode: "NORMAL", craftPaint: paint });
};

const paintsIn = (paints) => freeze(Array.isArray(paints) ? paints.map(paintIn) : []);

const paintOut = (paint, label) => {
  if (!paint || typeof paint !== "object") throw new TypeError(`${label}: a paint is an object, got ${String(paint)}`);
  if (paint.craftPaint) return paint.craftPaint;
  const common = { opacity: paint.opacity ?? 1, visible: paint.visible !== false };
  if (paint.type === "SOLID") return { type: "solid", color: hex(parseColor(paint.color, label)), ...common };
  if (CRAFT_GRADIENTS[paint.type]) {
    const stops = (paint.gradientStops ?? []).map((stop) => hex(stop.color, stop.color.a));
    return { type: CRAFT_GRADIENTS[paint.type], stops, ...common };
  }
  throw unsupported(`${label} with a ${paint.type} paint`);
};

const paintsOut = (paints, label) => {
  if (paints === MIXED) throw new TypeError(`${label}: figma.mixed cannot be set`);
  if (!Array.isArray(paints)) throw new TypeError(`${label} takes an array of paints`);
  return paints.map((paint) => paintOut(paint, label));
};

const finite = (value, label) => {
  const number = Number(value);
  if (typeof value !== "number" || !Number.isFinite(number)) throw new TypeError(`${label} takes a finite number, got ${String(value)}`);
  return number;
};

const fromCraft = (s, json, parent) => {
  const count = json.childCount ?? (Array.isArray(json.children) ? json.children.length : 0);
  const rec = record(
    s,
    {
      id: json.id,
      type: String(json.type),
      name: json.name ?? "",
      x: json.x ?? 0,
      y: json.y ?? 0,
      width: json.width ?? 0,
      height: json.height ?? 0,
      rotation: json.rotation ?? 0,
      visible: json.visible !== false,
      locked: json.locked === true,
      opacity: json.opacity ?? 1,
      fills: paintsIn(json.fills),
      strokes: paintsIn(json.strokes),
      strokeWeight: json.strokeWeight ?? 1,
      cornerRadius: typeof json.cornerRadius === "number" ? json.cornerRadius : Array.isArray(json.cornerRadius) ? MIXED : 0,
      characters: json.characters ?? "",
      fontSize: json.fontSize ?? 12,
      fontName: Object.freeze({ family: json.fontFamily ?? "Inter", style: json.fontStyle ?? "Regular" }),
      mainComponent: typeof json.mainComponent === "number" || typeof json.mainComponent === "string" ? json.mainComponent : null,
      count,
    },
    parent,
  );
  if (Array.isArray(json.children)) rec.children = json.children.map((child) => fromCraft(s, child, rec));
  else if (count === 0 && PARENTS.has(rec.type)) rec.children = [];
  return rec;
};

async function load(s, rec) {
  const json = await request("run:node.get", { id: rec.id });
  rec.children = (json.children ?? []).map((child) => fromCraft(s, child, rec));
  await Promise.all(rec.children.filter((child) => child.children === null && child.count > 0).map((child) => load(s, child)));
}

async function adopt(s, rec) {
  const json = await request("run:node.get", { id: rec.id });
  const loaded = json.children ?? [];
  (rec.children ?? []).forEach((child, at) => {
    if (loaded[at]) assign(s, child, loaded[at].id);
  });
  await Promise.all((rec.children ?? []).filter((child) => child.id !== null && child.children && child.children.length).map((child) => adopt(s, child)));
}

const craftProps = (rec) => {
  const props = {};
  if (GEOMETRY.has(rec.type)) {
    props.fills = rec.fills.map((paint) => paintOut(paint, "fills"));
    props.strokes = rec.strokes.map((paint) => paintOut(paint, "strokes"));
    if (rec.strokes.length) props.strokeWeight = rec.strokeWeight;
  }
  if (rec.opacity !== 1) props.opacity = rec.opacity;
  if (!rec.visible) props.visible = false;
  if (rec.locked) props.locked = true;
  if (rec.rotation) props.rotation = rec.rotation;
  if (CORNERS.has(rec.type) && typeof rec.cornerRadius === "number" && rec.cornerRadius > 0) props.cornerRadius = rec.cornerRadius;
  if (rec.type === "TEXT") {
    props.fontSize = rec.fontSize;
    props.fontFamily = rec.fontName.family;
    props.fontStyle = rec.fontName.style;
  }
  return props;
};

const live = (s, rec, label) => {
  alive(s);
  if (rec.removed) throw new Error(`${label}: the node ${keyOf(rec)} has been removed`);
};

const write = (s, rec, label, props, force = false) => {
  live(s, rec, label);
  if (rec.unsent && !force) return;
  const last = s.queue.at(-1);
  if (last && last.target === rec && last.props) {
    Object.assign(last.props, props);
    return;
  }
  const merged = { ...props };
  call(s, "run:node.set", () => ({ ids: [idOf(rec)], props: merged }), { target: rec, props: merged });
};

const restoreSelection = (s) => call(s, "run:select.set", () => ({ ids: s.current.selection.filter((rec) => !rec.removed).map(idOf) }));

const container = (rec) => {
  let parent = rec.parent;
  while (parent && PASS_THROUGH.has(parent.type)) parent = parent.parent;
  return parent && parent.type !== "PAGE" && parent.type !== "DOCUMENT" ? parent : null;
};

const absolute = (rec) => {
  const frame = container(rec);
  const origin = frame ? absolute(frame) : { x: 0, y: 0 };
  return { x: origin.x + rec.x, y: origin.y + rec.y };
};

const childrenOf = (rec, label) => {
  if (rec.children === null) {
    throw new Error(`${label}: the children of ${rec.type} ${rec.name} are not loaded; label await ${rec.type === "PAGE" ? "page.loadAsync()" : "figma.loadAllPagesAsync()"} first`);
  }
  return rec.children;
};

const walk = (rec, visit, label) => {
  for (const child of childrenOf(rec, label)) {
    visit(child);
    if (PARENTS.has(child.type)) walk(child, visit, label);
  }
};

const pageOf = (rec) => {
  let at = rec;
  while (at && at.type !== "PAGE") at = at.parent;
  return at;
};

const within = (rec, ancestor) => {
  for (let at = rec; at; at = at.parent) if (at === ancestor) return true;
  return false;
};

const recOf = (s, node, label) => {
  const rec = s.nodes.get(node);
  if (!rec) throw new TypeError(`${label} takes FigCraft nodes, got ${String(node)}`);
  return rec;
};

const nodeOf = (s, rec) => {
  if (!rec) return null;
  let proxy = s.proxies.get(rec);
  if (!proxy) {
    proxy = surface("node", NODE, (entry) => !entry.on || entry.on(rec.type), s, rec);
    s.proxies.set(rec, proxy);
    s.nodes.set(proxy, rec);
  }
  return proxy;
};

const styleOf = (s, rec) => {
  if (!rec) return null;
  let proxy = s.proxies.get(rec);
  if (!proxy) {
    proxy = surface("style", STYLE, () => true, s, rec);
    s.proxies.set(rec, proxy);
  }
  return proxy;
};

const detach = (rec) => {
  const siblings = rec.parent && rec.parent.children;
  if (siblings) {
    const at = siblings.indexOf(rec);
    if (at >= 0) siblings.splice(at, 1);
  }
};

const copy = (s, rec, parent) => {
  const twin = record(s, { ...rec, id: null, parent, children: null, selection: [], unsent: false }, parent);
  twin.children = rec.children && rec.children.map((child) => copy(s, child, twin));
  return twin;
};

const pair = (s, original, twin, map) => {
  const id = map[String(original.id)];
  if (id !== undefined) assign(s, twin, id);
  (original.children ?? []).forEach((child, at) => twin.children && twin.children[at] && pair(s, child, twin.children[at], map));
};

const insert = (s, parent, child, index, label) => {
  live(s, parent, label);
  live(s, child, label);
  if (!PARENTS.has(parent.type) || parent.type === "DOCUMENT") throw new TypeError(`${label}: a ${parent.type} cannot hold layers`);
  if (child.type === "PAGE" || child.type === "DOCUMENT") throw new TypeError(`${label}: a ${child.type} cannot be moved into a layer`);
  if (within(parent, child)) throw new Error(`${label}: a node cannot be moved into itself or its own children`);
  const children = childrenOf(parent, label);
  const at = index === undefined ? undefined : Math.trunc(finite(index, label));
  if (at !== undefined && (at < 0 || at > children.length)) throw new RangeError(`${label}: index ${at} is outside 0..${children.length}`);
  detach(child);
  child.parent = parent;
  const finalAt = at === undefined ? children.length : Math.min(at, children.length);
  children.splice(finalAt, 0, child);
  call(s, "run:node.reparent", () => ({ ids: [idOf(child)], parent: idOf(parent), ...(at === undefined ? {} : { index: finalAt }) }));
  write(s, child, label, { x: child.x, y: child.y }, true);
};

const size = (s, rec, label, width, height) => {
  const w = finite(width, label);
  const h = finite(height, label);
  if (w < 0.01 || (h < 0.01 && rec.type !== "LINE") || h < 0) throw new RangeError(`${label}: width and height must be at least 0.01`);
  rec.width = w;
  rec.height = h;
  write(s, rec, label, { width: w, height: h });
};

const utf8 = (text) => {
  const bytes = [];
  for (const char of String(text)) {
    const code = char.codePointAt(0);
    if (code < 0x80) bytes.push(code);
    else if (code < 0x800) bytes.push(0xc0 | (code >> 6), 0x80 | (code & 63));
    else if (code < 0x10000) bytes.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 63), 0x80 | (code & 63));
    else bytes.push(0xf0 | (code >> 18), 0x80 | ((code >> 12) & 63), 0x80 | ((code >> 6) & 63), 0x80 | (code & 63));
  }
  return new Uint8Array(bytes);
};

const ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

export const base64Encode = (data) => {
  const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i] << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
    out += ALPHABET[(n >> 18) & 63] + ALPHABET[(n >> 12) & 63];
    out += i + 1 < bytes.length ? ALPHABET[(n >> 6) & 63] : "=";
    out += i + 2 < bytes.length ? ALPHABET[n & 63] : "=";
  }
  return out;
};

export const base64Decode = (text) => {
  const clean = String(text).replace(/[\s=]/g, "");
  if (/[^A-Za-z0-9+/]/.test(clean)) throw new TypeError("base64Decode: the text is not base64");
  const bytes = new Uint8Array(Math.floor((clean.length * 3) / 4));
  let bits = 0;
  let value = 0;
  let at = 0;
  for (const char of clean) {
    value = (value << 6) | ALPHABET.indexOf(char);
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      bytes[at++] = (value >> bits) & 255;
    }
  }
  return bytes;
};

const exportNode = (s, rec, settings = {}) => {
  live(s, rec, "exportAsync");
  const format = settings.format ?? "PNG";
  if (format === "SVG" || format === "SVG_STRING") {
    return call(s, "export.svg", () => ({ ids: [idOf(rec)] }), { soft: true }).then((reply) => (format === "SVG" ? utf8(reply.svg) : reply.svg));
  }
  if (!["PNG", "JPG", "PDF"].includes(format)) throw unsupported(`exportAsync({ format: "${format}" })`);
  const constraint = settings.constraint ?? { type: "SCALE", value: 1 };
  const sizing = { SCALE: { scale: constraint.value }, WIDTH: { size: { by: "width", value: constraint.value } }, HEIGHT: { size: { by: "height", value: constraint.value } } }[constraint.type];
  if (!sizing) throw unsupported(`exportAsync({ constraint: { type: "${constraint.type}" } })`);
  return call(s, "run:file.export", () => ({ ids: [idOf(rec)], format: format.toLowerCase(), ...sizing }), { soft: true }).then((reply) => base64Decode(reply.data));
};

const find = (s, rec, test, label, one, deep) => {
  const found = [];
  const visit = (child) => {
    if (one && found.length) return;
    if (!test || test(nodeOf(s, child))) found.push(child);
  };
  if (deep) walk(rec, visit, label);
  else childrenOf(rec, label).forEach(visit);
  return one ? nodeOf(s, found[0] ?? null) : found.map((child) => nodeOf(s, child));
};

const isScene = (type) => type !== "DOCUMENT" && type !== "PAGE";
const isParent = (type) => PARENTS.has(type);
const isGeometry = (type) => GEOMETRY.has(type);
const isText = (type) => type === "TEXT";
const isPage = (type) => type === "PAGE";

const prop = (on, key, check, toCraft = (value) => ({ [key]: value })) => ({
  on,
  get: (_, rec) => rec[key],
  set(s, rec, value) {
    const checked = check(value, `node.${key}`);
    live(s, rec, `node.${key}`);
    rec[key] = checked;
    write(s, rec, `node.${key}`, toCraft(checked));
  },
});

const NODE = {
  id: { get: (_, rec) => keyOf(rec) },
  type: { get: (_, rec) => rec.type },
  name: prop(undefined, "name", (value) => String(value)),
  parent: { get: (s, rec) => nodeOf(s, rec.parent) },
  removed: { get: (_, rec) => rec.removed },
  toString: { call: (_, rec) => `[object ${rec.type}Node ${keyOf(rec)}]` },
  remove: {
    call(s, rec) {
      live(s, rec, "node.remove");
      if (!isScene(rec.type)) throw unsupported(`removing a ${rec.type}`);
      detach(rec);
      rec.removed = true;
      for (const page of s.root.children) page.selection = page.selection.filter((picked) => !within(picked, rec));
      call(s, "run:edit.delete", () => ({ ids: [idOf(rec)] }));
    },
  },
  children: { on: isParent, get: (s, rec) => Object.freeze(childrenOf(rec, "node.children").map((child) => nodeOf(s, child))) },
  appendChild: { on: (type) => isParent(type) && type !== "DOCUMENT", call: (s, rec, child) => insert(s, rec, recOf(s, child, "appendChild"), undefined, "appendChild") },
  insertChild: {
    on: (type) => isParent(type) && type !== "DOCUMENT",
    call: (s, rec, index, child) => insert(s, rec, recOf(s, child, "insertChild"), index, "insertChild"),
  },
  findAll: { on: isParent, call: (s, rec, test) => find(s, rec, test, "findAll", false, true) },
  findOne: { on: isParent, call: (s, rec, test) => find(s, rec, test, "findOne", true, true) },
  findChildren: { on: isParent, call: (s, rec, test) => find(s, rec, test, "findChildren", false, false) },
  findChild: { on: isParent, call: (s, rec, test) => find(s, rec, test, "findChild", true, false) },
  findAllWithCriteria: {
    on: isParent,
    call(s, rec, criteria = {}) {
      const types = criteria.types ? new Set(criteria.types) : null;
      return find(s, rec, (node) => !types || types.has(node.type), "findAllWithCriteria", false, true);
    },
  },
  visible: prop(isScene, "visible", (value) => Boolean(value)),
  locked: prop(isScene, "locked", (value) => Boolean(value)),
  opacity: prop(isScene, "opacity", (value, label) => {
    const opacity = finite(value, label);
    if (opacity < 0 || opacity > 1) throw new RangeError(`${label} is between 0 and 1`);
    return opacity;
  }),
  x: prop(isScene, "x", finite),
  y: prop(isScene, "y", finite),
  rotation: prop(isScene, "rotation", finite),
  width: { on: isScene, get: (_, rec) => rec.width },
  height: { on: isScene, get: (_, rec) => rec.height },
  resize: { on: isScene, call: (s, rec, width, height) => size(s, rec, "resize", width, height) },
  resizeWithoutConstraints: { on: isScene, call: (s, rec, width, height) => size(s, rec, "resizeWithoutConstraints", width, height) },
  absoluteBoundingBox: {
    on: isScene,
    get: (_, rec) => {
      const at = absolute(rec);
      return Object.freeze({ x: at.x, y: at.y, width: rec.width, height: rec.height });
    },
  },
  clone: {
    on: isScene,
    call(s, rec) {
      live(s, rec, "clone");
      const twin = copy(s, rec, rec.parent);
      const siblings = childrenOf(rec.parent, "clone");
      siblings.splice(siblings.indexOf(rec) + 1, 0, twin);
      push(
        s,
        async () => {
          const reply = await request("run:edit.duplicate", { ids: [idOf(rec)], dx: 0, dy: 0, map: true });
          assign(s, twin, reply.ids[0]);
          pair(s, rec, twin, reply.map ?? {});
          return reply;
        },
        { op: "run:edit.duplicate" },
      );
      restoreSelection(s);
      return nodeOf(s, twin);
    },
  },
  exportAsync: { on: isScene, call: (s, rec, settings) => exportNode(s, rec, settings) },
  fills: {
    on: isGeometry,
    get: (_, rec) => rec.fills,
    set(s, rec, value) {
      const craft = paintsOut(value, "node.fills");
      live(s, rec, "node.fills");
      rec.fills = freeze(structured(value));
      rec.fillStyleId = "";
      write(s, rec, "node.fills", { fills: craft });
    },
  },
  strokes: {
    on: isGeometry,
    get: (_, rec) => rec.strokes,
    set(s, rec, value) {
      const craft = paintsOut(value, "node.strokes");
      live(s, rec, "node.strokes");
      rec.strokes = freeze(structured(value));
      write(s, rec, "node.strokes", { strokes: craft, strokeWeight: rec.strokeWeight });
    },
  },
  strokeWeight: prop(isGeometry, "strokeWeight", (value, label) => {
    const weight = finite(value, label);
    if (weight < 0) throw new RangeError(`${label} cannot be negative`);
    return weight;
  }),
  fillStyleId: {
    on: isGeometry,
    get(_, rec) {
      if (rec.fillStyleId === undefined) throw unsupported("reading node.fillStyleId of a layer this plugin did not style");
      return rec.fillStyleId;
    },
    set(s, rec, value) {
      live(s, rec, "node.fillStyleId");
      const style = s.styles.find((candidate) => String(candidate.id ?? candidate.temp) === String(value) && !candidate.removed);
      if (!style) throw new Error(`node.fillStyleId: no paint style ${String(value)}`);
      rec.fillStyleId = String(value);
      rec.fills = style.paints;
      call(s, "run:style.apply", () => ({ ids: [idOf(rec)], style: idOf(style), target: "fill" }));
    },
  },
  cornerRadius: prop(
    (type) => CORNERS.has(type),
    "cornerRadius",
    (value, label) => {
      const radius = finite(value, label);
      if (radius < 0) throw new RangeError(`${label} cannot be negative`);
      return radius;
    },
  ),
  characters: prop(isText, "characters", (value) => String(value)),
  fontSize: prop(isText, "fontSize", (value, label) => {
    const size = finite(value, label);
    if (size < 1) throw new RangeError(`${label} is at least 1`);
    return size;
  }),
  fontName: prop(
    isText,
    "fontName",
    (value, label) => {
      if (value === MIXED || !value || typeof value.family !== "string" || typeof value.style !== "string") throw new TypeError(`${label} takes {family, style}`);
      return Object.freeze({ family: value.family, style: value.style });
    },
    (font) => ({ fontFamily: font.family, fontStyle: font.style }),
  ),
  createInstance: {
    on: (type) => type === "COMPONENT",
    call(s, rec) {
      live(s, rec, "createInstance");
      const page = s.current;
      const instance = copy(s, rec, page);
      instance.type = "INSTANCE";
      instance.x = 0;
      instance.y = 0;
      instance.mainComponent = rec;
      childrenOf(page, "createInstance").push(instance);
      push(
        s,
        async () => {
          const reply = await request("run:instance.create", { component: idOf(rec), x: 0, y: 0, parent: idOf(page) });
          assign(s, instance, reply.id);
          await adopt(s, instance);
          return reply;
        },
        { op: "run:instance.create" },
      );
      return nodeOf(s, instance);
    },
  },
  mainComponent: {
    on: (type) => type === "INSTANCE",
    get: (s, rec) => {
      const main = rec.mainComponent;
      return nodeOf(s, main && typeof main === "object" ? main : (s.records.get(String(main)) ?? null));
    },
  },
  selection: {
    on: isPage,
    get: (s, rec) => Object.freeze(rec.selection.filter((picked) => !picked.removed).map((picked) => nodeOf(s, picked))),
    set(s, rec, nodes) {
      alive(s);
      if (!Array.isArray(nodes)) throw new TypeError("page.selection takes an array of nodes");
      const picked = nodes.map((node) => recOf(s, node, "page.selection"));
      const stray = picked.find((p) => pageOf(p) !== rec || p.removed);
      if (stray) throw new Error(`page.selection: ${keyOf(stray)} is not a layer on ${rec.name}`);
      rec.selection = [...new Set(picked)];
      if (rec === s.current) restoreSelection(s);
    },
  },
  loadAsync: { on: isPage, call: (s, rec) => loadPage(s, rec).then(() => undefined) },
};

const STYLE = {
  id: { get: (_, rec) => (rec.id === null ? rec.temp : String(rec.id)) },
  type: { get: () => "PAINT" },
  name: {
    get: (_, rec) => rec.name,
    set(s, rec, value) {
      alive(s);
      rec.name = String(value);
      if (!rec.unsent) call(s, "run:style.update", () => ({ style: idOf(rec), name: rec.name }));
    },
  },
  description: {
    get: (_, rec) => rec.description,
    set(s, rec, value) {
      alive(s);
      rec.description = String(value);
      if (!rec.unsent) call(s, "run:style.update", () => ({ style: idOf(rec), description: rec.description }));
    },
  },
  paints: {
    get: (_, rec) => rec.paints,
    set(s, rec, value) {
      const craft = paintsOut(value, "style.paints");
      alive(s);
      rec.paints = freeze(structured(value));
      if (!rec.unsent) call(s, "run:style.update", () => ({ style: idOf(rec), value: craft }));
    },
  },
  remove: {
    call(s, rec) {
      alive(s);
      rec.removed = true;
      call(s, "run:style.delete", () => ({ style: idOf(rec) }));
    },
  },
};

const structured = (value) => JSON.parse(JSON.stringify(value));

async function loadPage(s, page) {
  if (page.children !== null) return;
  await push(s, () => load(s, page), { soft: true, op: "run:node.get" });
}

const switchPage = (s, page, label) => {
  alive(s);
  if (page.children === null) throw new Error(`${label}: ${page.name} is not loaded; use await figma.setCurrentPageAsync(page)`);
  if (page === s.current) return;
  s.current = page;
  call(s, "run:page.select", () => ({ id: idOf(page) }));
  if (page.selection.length) restoreSelection(s);
};

const create = (s, type, craftType, fields) => {
  alive(s);
  const page = s.current;
  const rec = record(s, { type, width: 100, height: 100, unsent: true, ...fields }, page);
  childrenOf(page, `create ${type}`).push(rec);
  if (PARENTS.has(type)) rec.children = [];
  push(
    s,
    async () => {
      const args = { type: craftType, x: rec.x, y: rec.y, parent: idOf(page), name: rec.name, select: false, props: craftProps(rec) };
      if (type === "TEXT") args.text = rec.characters;
      else Object.assign(args, { width: rec.width, height: rec.height });
      const reply = await request("run:node.create", args);
      assign(s, rec, reply.id);
      return reply;
    },
    { op: "run:node.create", started: () => (rec.unsent = false) },
  );
  return nodeOf(s, rec);
};

const solid = (color) => freeze([{ type: "SOLID", visible: true, opacity: 1, blendMode: "NORMAL", color: { ...color } }]);

const shape = (type, craftType, name, extra = {}) => ({ call: (s) => create(s, type, craftType, { name, fills: solid(GREY), ...extra }) });

const listen = (s, type, handler, once) => {
  if (!EVENTS.has(type)) throw unsupported(`figma.on("${type}")`);
  if (typeof handler !== "function") throw new TypeError(`figma.on("${type}") needs a function`);
  s.listeners.push({ type, handler, once });
};

const emit = (s, type, payload) => {
  for (const listener of [...s.listeners]) {
    if (listener.type !== type) continue;
    if (listener.once) s.listeners.splice(s.listeners.indexOf(listener), 1);
    listener.handler(payload);
  }
};

const ensureUi = (s, label) => {
  if (s.ui.html === null) throw new Error(`${label} needs figma.showUI() first`);
  return s.ui;
};

const showWindow = (s) => {
  const ui = s.ui;
  call(s, "ui.show", { surface: { surface: "window", key: s.spec.ui, title: ui.title, size: [ui.width, ui.height] } });
};

const UI = {
  postMessage: {
    call(s, _, message) {
      alive(s);
      ensureUi(s, "figma.ui.postMessage").outbox.push(message === undefined ? null : structured(message));
    },
  },
  onmessage: {
    get: (s) => s.ui.onmessage,
    set(s, _, handler) {
      if (handler !== null && handler !== undefined && typeof handler !== "function") throw new TypeError("figma.ui.onmessage takes a function");
      s.ui.onmessage = handler ?? undefined;
    },
  },
  on: { call: (s, _, type, handler) => uiListen(s, type, handler, false) },
  once: { call: (s, _, type, handler) => uiListen(s, type, handler, true) },
  off: {
    call(s, _, type, handler) {
      s.ui.listeners = s.ui.listeners.filter((listener) => listener.handler !== handler);
    },
  },
  show: {
    call(s) {
      ensureUi(s, "figma.ui.show").visible = true;
      showWindow(s);
    },
  },
  hide: {
    call(s) {
      ensureUi(s, "figma.ui.hide").visible = false;
      call(s, "ui.close", { surface: s.spec.ui });
    },
  },
  resize: {
    call(s, _, width, height) {
      const ui = ensureUi(s, "figma.ui.resize");
      ui.width = finite(width, "figma.ui.resize");
      ui.height = finite(height, "figma.ui.resize");
      if (ui.visible) showWindow(s);
    },
  },
  close: {
    call(s) {
      if (s.ui.html === null) return;
      s.ui.html = null;
      s.ui.outbox = [];
      call(s, "ui.close", { surface: s.spec.ui });
    },
  },
};

const uiListen = (s, type, handler, once) => {
  const ui = s.ui;
  if (type !== "message") throw unsupported(`figma.ui.on("${type}")`);
  if (typeof handler !== "function") throw new TypeError("figma.ui.on needs a function");
  ui.listeners.push({ handler, once });
};

const fit = (s, nodes) => {
  const recs = nodes.map((node) => recOf(s, node, "figma.viewport.scrollAndZoomIntoView"));
  if (!recs.length) return;
  const boxes = recs.map((rec) => ({ ...absolute(rec), width: rec.width, height: rec.height }));
  const left = Math.min(...boxes.map((b) => b.x));
  const top = Math.min(...boxes.map((b) => b.y));
  const right = Math.max(...boxes.map((b) => b.x + b.width));
  const bottom = Math.max(...boxes.map((b) => b.y + b.height));
  const view = s.view;
  view.cx = (left + right) / 2;
  view.cy = (top + bottom) / 2;
  if (view.vw > 0 && view.vh > 0 && right > left && bottom > top) view.zoom = Math.min(view.vw / (right - left), view.vh / (bottom - top));
  call(s, "viewport.set", { cx: view.cx, cy: view.cy, zoom: view.zoom });
};

const VIEWPORT = {
  center: {
    get: (s) => Object.freeze({ x: s.view.cx, y: s.view.cy }),
    set(s, _, center) {
      s.view.cx = finite(center && center.x, "figma.viewport.center.x");
      s.view.cy = finite(center && center.y, "figma.viewport.center.y");
      call(s, "viewport.set", { cx: s.view.cx, cy: s.view.cy });
    },
  },
  zoom: {
    get: (s) => s.view.zoom,
    set(s, _, zoom) {
      s.view.zoom = finite(zoom, "figma.viewport.zoom");
      call(s, "viewport.set", { zoom: s.view.zoom });
    },
  },
  bounds: {
    get: (s) => {
      const { cx, cy, zoom, vw, vh } = s.view;
      return Object.freeze({ x: cx - vw / zoom / 2, y: cy - vh / zoom / 2, width: vw / zoom, height: vh / zoom });
    },
  },
  scrollAndZoomIntoView: { call: (s, _, nodes) => fit(s, Array.isArray(nodes) ? nodes : []) },
};

const storage = (s, change) =>
  push(
    s,
    async () => {
      const stored = (await request("project.data.get", { key: STORAGE_KEY })) ?? {};
      const result = change(stored);
      if (result.write) await request("project.data.set", { key: STORAGE_KEY, value: result.write });
      return result.value;
    },
    { soft: true, op: "project.data" },
  );

const storageKey = (key, label) => {
  if (typeof key !== "string") throw new TypeError(`${label} takes a string key`);
  return key;
};

const CLIENT_STORAGE = {
  getAsync: { call: (s, _, key) => storage(s, (stored) => ({ value: Object.hasOwn(stored, storageKey(key, "getAsync")) ? stored[key] : undefined })) },
  setAsync: {
    call: (s, _, key, value) => storage(s, (stored) => ({ value: undefined, write: { ...stored, [storageKey(key, "setAsync")]: structured(value ?? null) } })),
  },
  deleteAsync: {
    call: (s, _, key) =>
      storage(s, (stored) => {
        const rest = { ...stored };
        delete rest[storageKey(key, "deleteAsync")];
        return { value: undefined, write: rest };
      }),
  },
  keysAsync: { call: (s) => storage(s, (stored) => ({ value: Object.keys(stored) })) },
};

const UTIL = {
  rgb: {
    call: (_, __, color) => {
      const { r, g, b } = parseColor(color, "figma.util.rgb");
      return { r, g, b };
    },
  },
  rgba: { call: (_, __, color) => parseColor(color, "figma.util.rgba") },
  solidPaint: {
    call(_, __, color, overrides = {}) {
      const { r, g, b, a } = parseColor(color, "figma.util.solidPaint");
      return { type: "SOLID", color: { r, g, b }, opacity: a, visible: true, blendMode: "NORMAL", ...overrides };
    },
  },
};

const paintStyle = (s, json) =>
  record(s, { id: json.id, type: "PAINT_STYLE", name: json.name ?? "", description: json.description ?? "", paints: paintsIn(json.paints) }, null);

const FIGMA = {
  apiVersion: { get: () => "1.0.0" },
  editorType: { get: () => "figma" },
  mode: { get: () => "default" },
  pluginId: { get: (s) => s.spec.id },
  command: { get: (s) => s.command },
  mixed: { get: () => MIXED },
  root: { get: (s) => nodeOf(s, s.root) },
  currentPage: {
    get: (s) => nodeOf(s, s.current),
    set: (s, _, page) => switchPage(s, recOf(s, page, "figma.currentPage"), "figma.currentPage"),
  },
  setCurrentPageAsync: {
    call: async (s, _, page) => {
      const rec = recOf(s, page, "figma.setCurrentPageAsync");
      await loadPage(s, rec);
      switchPage(s, rec, "figma.setCurrentPageAsync");
    },
  },
  loadAllPagesAsync: { call: (s) => Promise.all(s.root.children.map((page) => loadPage(s, page))).then(() => undefined) },
  getNodeById: {
    call: (s, _, id) => {
      const rec = s.records.get(String(id));
      return rec && !rec.removed && rec.type !== "PAINT_STYLE" ? nodeOf(s, rec) : null;
    },
  },
  getNodeByIdAsync: {
    call: async (s, _, id) => {
      const known = s.records.get(String(id));
      if (!known) await Promise.all(s.root.children.map((page) => loadPage(s, page)));
      const rec = s.records.get(String(id));
      return rec && !rec.removed && rec.type !== "PAINT_STYLE" ? nodeOf(s, rec) : null;
    },
  },
  createRectangle: shape("RECTANGLE", "rectangle", "Rectangle"),
  createEllipse: shape("ELLIPSE", "ellipse", "Ellipse"),
  createPolygon: shape("POLYGON", "polygon", "Polygon"),
  createStar: shape("STAR", "star", "Star"),
  createLine: { call: (s) => create(s, "LINE", "line", { name: "Line", height: 0, fills: freeze([]), strokes: solid(BLACK) }) },
  createFrame: { call: (s) => create(s, "FRAME", "frame", { name: "Frame", fills: solid(WHITE) }) },
  createComponent: { call: (s) => create(s, "COMPONENT", "component", { name: "Component", fills: solid(WHITE) }) },
  createSection: { call: (s) => create(s, "SECTION", "section", { name: "Section", fills: solid(WHITE) }) },
  createText: { call: (s) => create(s, "TEXT", "text", { name: "Text", width: 0, height: 0, fills: solid(BLACK) }) },
  createPage: {
    call(s) {
      alive(s);
      const page = record(s, { type: "PAGE", name: `Page ${s.root.children.length + 1}`, children: [] }, s.root);
      s.root.children.push(page);
      push(
        s,
        async () => {
          const reply = await request("run:page.add", { name: page.name });
          assign(s, page, reply.id);
          await request("run:page.select", { id: idOf(s.current) });
          return reply;
        },
        { op: "run:page.add" },
      );
      return nodeOf(s, page);
    },
  },
  group: {
    call(s, _, nodes, parent, index) {
      alive(s);
      if (!Array.isArray(nodes) || !nodes.length) throw new TypeError("figma.group takes a non-empty array of nodes");
      const recs = nodes.map((node) => recOf(s, node, "figma.group"));
      const into = recOf(s, parent, "figma.group");
      if (recs.some((rec) => rec.parent !== into)) throw unsupported("figma.group of nodes from another parent", "move them into the parent first");
      const children = childrenOf(into, "figma.group");
      const ordered = [...recs].sort((a, b) => children.indexOf(a) - children.indexOf(b));
      const left = Math.min(...ordered.map((r) => r.x));
      const top = Math.min(...ordered.map((r) => r.y));
      const group = record(
        s,
        {
          type: "GROUP",
          name: "Group",
          x: left,
          y: top,
          width: Math.max(...ordered.map((r) => r.x + r.width)) - left,
          height: Math.max(...ordered.map((r) => r.y + r.height)) - top,
          children: ordered,
        },
        into,
      );
      const at = index === undefined ? children.indexOf(ordered.at(-1)) : Math.trunc(finite(index, "figma.group"));
      ordered.forEach(detach);
      ordered.forEach((rec) => (rec.parent = group));
      children.splice(Math.min(Math.max(at - ordered.length + 1, 0), children.length), 0, group);
      push(
        s,
        async () => {
          const reply = await request("run:object.group", { ids: ordered.map(idOf), name: group.name });
          assign(s, group, reply.id);
          return reply;
        },
        { op: "run:object.group" },
      );
      restoreSelection(s);
      return nodeOf(s, group);
    },
  },
  notify: {
    call(s, _, message, options = {}) {
      const text = String(message);
      call(s, "ui.notify", { message: options && options.error ? `Error: ${text}` : text });
      return Object.freeze({ cancel: () => {} });
    },
  },
  closePlugin: {
    call(s, _, message) {
      if (s.closed) return;
      if (message !== undefined) call(s, "ui.notify", { message: String(message) });
      if (s.ui.html !== null) call(s, "ui.close", { surface: s.spec.ui });
      emit(s, "close", undefined);
      s.closed = true;
      s.closeMessage = message === undefined ? null : String(message);
    },
  },
  showUI: {
    call(s, _, html, options = {}) {
      alive(s);
      if (!s.spec.ui) throw unsupported("figma.showUI", "the converted package has no UI window");
      Object.assign(s.ui, {
        html: String(html),
        visible: options.visible !== false,
        width: options.width ?? 300,
        height: options.height ?? 200,
        title: options.title ?? s.spec.name,
        outbox: [],
      });
      showWindow(s);
    },
  },
  ui: { get: (s) => surface("figma.ui", UI, () => true, s, null) },
  viewport: { get: (s) => surface("figma.viewport", VIEWPORT, () => true, s, null) },
  clientStorage: { get: (s) => surface("figma.clientStorage", CLIENT_STORAGE, () => true, s, null) },
  util: { get: (s) => surface("figma.util", UTIL, () => true, s, null) },
  on: { call: (s, _, type, handler) => listen(s, type, handler, false) },
  once: { call: (s, _, type, handler) => listen(s, type, handler, true) },
  off: {
    call(s, _, type, handler) {
      s.listeners = s.listeners.filter((listener) => listener.type !== type || listener.handler !== handler);
    },
  },
  loadFontAsync: {
    call(_, __, font) {
      if (!font || typeof font.family !== "string" || typeof font.style !== "string") return Promise.reject(new TypeError("figma.loadFontAsync takes {family, style}"));
      return Promise.resolve();
    },
  },
  getLocalPaintStyles: { call: (s) => s.styles.filter((style) => !style.removed).map((style) => styleOf(s, style)) },
  getLocalPaintStylesAsync: { call: async (s) => s.styles.filter((style) => !style.removed).map((style) => styleOf(s, style)) },
  getStyleById: { call: (s, _, id) => styleOf(s, s.styles.find((style) => !style.removed && String(style.id ?? style.temp) === String(id)) ?? null) },
  getStyleByIdAsync: { call: async (s, _, id) => styleOf(s, s.styles.find((style) => !style.removed && String(style.id ?? style.temp) === String(id)) ?? null) },
  createPaintStyle: {
    call(s) {
      alive(s);
      const style = record(s, { type: "PAINT_STYLE", name: "", description: "", paints: freeze([]), unsent: true }, null);
      s.styles.push(style);
      push(
        s,
        async () => {
          const args = { type: "paint", name: style.name || "Style", value: style.paints.map((paint) => paintOut(paint, "style.paints")) };
          if (style.description) args.description = style.description;
          const reply = await request("run:style.create", args);
          assign(s, style, reply.id);
          return reply;
        },
        { op: "run:style.create", started: () => (style.unsent = false) },
      );
      return styleOf(s, style);
    },
  },
  base64Encode: { call: (_, __, data) => base64Encode(data) },
  base64Decode: { call: (_, __, text) => base64Decode(text) },
};

async function open(spec, command) {
  const s = {
    spec,
    command,
    queue: [],
    flushing: null,
    failure: null,
    closed: false,
    closeMessage: null,
    records: new Map(),
    proxies: new WeakMap(),
    nodes: new WeakMap(),
    temps: 0,
    listeners: [],
    ui: { html: null, visible: false, width: 300, height: 200, title: spec.name, outbox: [], listeners: [], onmessage: undefined },
    styles: [],
    view: { cx: 0, cy: 0, zoom: 1, vw: 0, vh: 0 },
  };
  const [info, pages, picked, view, styles] = await Promise.all([
    request("document.info", {}),
    request("run:page.list", {}),
    request("selection.get", {}),
    request("viewport.get", {}),
    request("run:style.list", { type: "paint" }),
  ]);
  s.root = { id: null, temp: "0:0", type: "DOCUMENT", name: info.name ?? "Untitled", parent: null, removed: false, selection: [] };
  s.root.children = pages.filter((page) => !page.divider).map((page) => record(s, { id: page.id, type: "PAGE", name: page.name, children: null }, s.root));
  s.current = s.root.children[pages.filter((page) => !page.divider).findIndex((page) => page.current)] ?? s.root.children[0];
  if (!s.current) throw new Error("the document has no page");
  await load(s, s.current);
  s.current.selection = (picked.ids ?? []).map((id) => s.records.get(String(id))).filter((rec) => rec && pageOf(rec) === s.current);
  Object.assign(s.view, { cx: view.cx ?? 0, cy: view.cy ?? 0, zoom: view.zoom ?? 1, vw: view.vw ?? 0, vh: view.vh ?? 0 });
  s.styles = styles.filter((style) => style.type === "paint").map((style) => paintStyle(s, style));
  s.figma = surface("figma", FIGMA, () => true, s, null);
  return s;
}

const settled = async (state, s) => {
  try {
    await drain(s);
  } catch (error) {
    if (state.session === s) state.session = null;
    throw error;
  }
  if (s.closed && state.session === s) state.session = null;
  return { closed: s.closed, message: s.closeMessage };
};

const deliver = async (s, message) => {
  const ui = s.ui;
  const handlers = [...(ui.onmessage ? [ui.onmessage] : []), ...ui.listeners.map((listener) => listener.handler)];
  ui.listeners = ui.listeners.filter((listener) => !listener.once);
  for (const handler of handlers) await handler(message, { origin: "craft-web://" + s.spec.id });
};

export function plugin(spec) {
  const state = { session: null };
  craftOn("app", (event) => appEvent(state, event));
  return Object.freeze({
    command: (name) => async () => {
      const previous = state.session;
      if (previous && !previous.closed) {
        state.session = null;
        if (previous.ui.html !== null) await request("ui.close", { surface: spec.ui }).catch(() => null);
      }
      const s = await open(spec, name);
      state.session = s;
      const globals = { figma: s.figma, __html__: spec.html, __uiFiles__: spec.uiFiles };
      for (const [key, value] of Object.entries(globals)) Object.defineProperty(globalThis, key, { value, configurable: true, writable: true });
      try {
        Function("figma", "__html__", "__uiFiles__", spec.code)(s.figma, spec.html, spec.uiFiles);
        emit(s, "run", { command: name, parameters: undefined });
      } catch (error) {
        state.session = null;
        throw error;
      }
      return settled(state, s);
    },
    ui: async (payload) => {
      const s = state.session;
      if (!s || s.ui.html === null) return { closed: true, messages: [] };
      const ui = s.ui;
      const take = () => ui.outbox.splice(0);
      switch (payload && payload.figma) {
        case "open":
          return { html: ui.html, messages: take() };
        case "poll":
          return { messages: take() };
        case "message": {
          await deliver(s, payload.pluginMessage);
          const done = await settled(state, s);
          return { messages: take(), closed: done.closed };
        }
        default:
          throw new TypeError(`the figma UI bridge does not know the message ${JSON.stringify(payload)}`);
      }
    },
  });
}

const craftOn = (name, handler) => {
  const craft = globalThis.craft;
  if (craft && typeof craft.on === "function") craft.on(name, handler);
};

async function appEvent(state, event) {
  const s = state.session;
  const kind = event && (event.type ?? event.name);
  if (!s || s.closed || (kind !== "selection.changed" && kind !== "page.changed")) return;
  if (kind === "selection.changed") {
    const picked = await request("selection.get", {});
    s.current.selection = (picked.ids ?? []).map((id) => s.records.get(String(id))).filter((rec) => rec && pageOf(rec) === s.current);
    emit(s, "selectionchange", undefined);
  } else {
    const pages = await request("run:page.list", {});
    const current = pages.find((page) => page.current);
    const rec = current && s.records.get(String(current.id));
    if (rec && rec !== s.current) {
      await loadPage(s, rec);
      s.current = rec;
      emit(s, "currentpagechange", undefined);
    }
  }
  await settled(state, s);
}

export function coverage() {
  const rows = [];
  const add = (path, table) => {
    for (const [name, entry] of Object.entries(table)) {
      const how = entry.call ? "method" : entry.set && entry.get ? "property" : entry.set ? "write-only property" : "read-only property";
      rows.push({ api: `${path}.${name}`, status: "covered", kind: how });
    }
    for (const name of UNSUPPORTED[path] ?? []) rows.push({ api: `${path}.${name}`, status: "unsupported", kind: "named FigmaUnsupportedError" });
  };
  add("figma", FIGMA);
  add("figma.ui", UI);
  add("figma.viewport", VIEWPORT);
  add("figma.clientStorage", CLIENT_STORAGE);
  add("figma.util", UTIL);
  add("node", NODE);
  add("style", STYLE);
  for (const event of UNSUPPORTED_EVENTS) rows.push({ api: `figma.on("${event}")`, status: "unsupported", kind: "named FigmaUnsupportedError" });
  return rows;
}
