const CONTAINERS = new Set(["group", "panel", "tabbedpanel", "tab"]);
const LISTS = new Set(["dropdownlist", "listbox", "treeview"]);
const CONTROLS = new Set([
  ...CONTAINERS,
  ...LISTS,
  "statictext",
  "edittext",
  "button",
  "iconbutton",
  "checkbox",
  "radiobutton",
  "slider",
  "scrollbar",
  "progressbar",
  "image",
  "flashplayer",
]);
const KINDS = { dialog: "modal", palette: "palette", window: "floating" };
const CLOSE = "close";

export function parseResource(text) {
  const source = String(text);
  let at = 0;
  const fail = (why) => {
    throw new SyntaxError(`ScriptUI resource: ${why} at offset ${at}`);
  };
  const space = () => {
    while (at < source.length && /\s/.test(source[at])) at++;
  };
  const peek = () => {
    space();
    return source[at];
  };
  const expect = (char) => {
    if (peek() !== char) fail(`expected ${char}`);
    at++;
  };
  const word = () => {
    space();
    const match = /^[A-Za-z_$][\w$]*/.exec(source.slice(at));
    if (!match) fail("expected a name");
    at += match[0].length;
    return match[0];
  };
  const string = () => {
    const quote = source[at++];
    let out = "";
    while (at < source.length && source[at] !== quote) {
      if (source[at] === "\\") {
        const next = source[++at];
        out += { n: "\n", t: "\t", r: "\r" }[next] ?? next;
      } else out += source[at];
      at++;
    }
    if (source[at] !== quote) fail("unclosed string");
    at++;
    return out;
  };
  const members = () => {
    const props = {};
    const children = [];
    expect("{");
    while (peek() !== "}") {
      const name = peek() === '"' || peek() === "'" ? string() : word();
      expect(":");
      const value = valueOf();
      if (value && value.resource) children.push({ name, spec: value });
      else props[name] = value;
      if (peek() === ",") at++;
    }
    expect("}");
    return { props, children };
  };
  const valueOf = () => {
    const next = peek();
    if (next === '"' || next === "'") return string();
    if (next === "[") {
      at++;
      const items = [];
      while (peek() !== "]") {
        items.push(valueOf());
        if (peek() === ",") at++;
      }
      at++;
      return items;
    }
    if (next === "{") return members().props;
    const number = /^[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?/i.exec(source.slice(at));
    if (number) {
      at += number[0].length;
      return Number(number[0]);
    }
    const name = word();
    if (name === "true") return true;
    if (name === "false") return false;
    if (name === "undefined" || name === "null") return undefined;
    if (peek() === "{") return { resource: true, type: name.toLowerCase(), ...members() };
    return name;
  };
  const type = word().toLowerCase();
  const root = peek() === "{" ? { resource: true, type, ...members() } : fail("expected {");
  space();
  if (at !== source.length) fail("unexpected text after the resource");
  return root;
}

const graphics = () => ({
  font: {},
  foregroundColor: null,
  backgroundColor: null,
  PenType: { SOLID_COLOR: 0, THEME_COLOR: 1 },
  BrushType: { SOLID_COLOR: 0, THEME_COLOR: 1 },
  newPen: (type, color, width) => ({ type, color, lineWidth: width }),
  newBrush: (type, color) => ({ type, color }),
  newFont: (name, style, size) => ({ name, style, size }),
  measureString: (text) => [String(text).length * 7, 14],
});

export function scriptui(io, prefix = "script") {
  const windows = [];
  let surfaces = 0;

  const fire = (control, name) => {
    const handler = control[`on${name[0].toUpperCase()}${name.slice(1)}`];
    if (typeof handler === "function") handler.call(control);
    for (const listener of control.listeners[name] ?? []) listener.call(control, { type: name, target: control });
    return typeof handler === "function" || (control.listeners[name] ?? []).length > 0;
  };

  const guarded = (run) => {
    try {
      run();
    } catch (error) {
      if (io.halted()) throw error;
      io.report(error);
    }
  };

  class ListItem {
    constructor(list, text, type) {
      this.parent = list;
      this.type = type;
      this.text = text === undefined ? "" : String(text);
      this.id = `${list.id}.${list.counter++}`;
      this.items = [];
      this.expanded = false;
      this.checked = false;
      this.image = null;
    }
    get index() {
      return this.parent.items.indexOf(this);
    }
    get selected() {
      return this.parent.chosen.includes(this);
    }
    set selected(on) {
      const others = this.parent.chosen.filter((item) => item !== this);
      this.parent.chosen = on ? (this.parent.multi ? [...others, this] : [this]) : others;
    }
    toString() {
      return this.text;
    }
  }

  class Control {
    constructor(root, parent, type, properties) {
      this.root = root ?? this;
      this.parent = parent;
      this.type = type;
      this.id = root ? `${root.id}.${root.counter++}` : `${prefix}-${++surfaces}`;
      this.counter = 1;
      this.children = [];
      this.listeners = {};
      this.properties = properties ?? {};
      this.text = "";
      this.helpTip = "";
      this.enabled = true;
      this.visible = true;
      this.active = false;
      this.graphics = graphics();
      this.layout = { layout() {}, resize() {} };
      this.alignment = undefined;
      this.alignChildren = undefined;
      this.orientation = type === "group" ? "row" : "column";
      this.margins = 0;
      this.spacing = 0;
      this.preferredSize = [-1, -1];
      this.size = undefined;
      this.bounds = undefined;
      this.location = undefined;
      this.minimumSize = undefined;
      this.maximumSize = undefined;
      if (properties && properties.name) this.name = properties.name;
      if (LISTS.has(type)) {
        this.items = [];
        this.chosen = [];
        this.multi = !!(properties && properties.multiselect);
        Object.defineProperty(this, "selection", {
          get: () => (this.multi ? (this.chosen.length ? [...this.chosen] : null) : (this.chosen[0] ?? null)),
          set: (value) => {
            const pick = (v) => (typeof v === "number" ? this.items[v] : v);
            const list = value === null || value === undefined ? [] : Array.isArray(value) ? value.map(pick) : [pick(value)];
            this.chosen = list.filter((item) => item instanceof ListItem && item.parent === this);
          },
          enumerable: true,
        });
      }
      if (type === "tabbedpanel") {
        let current = null;
        Object.defineProperty(this, "selection", {
          get: () => current ?? this.children.find((child) => child.type === "tab") ?? null,
          set: (tab) => {
            current = tab;
          },
          enumerable: true,
        });
      }
    }
    get window() {
      return this.root;
    }
    add(type, bounds, ...rest) {
      if (/\{/.test(String(type))) return this.build(parseResource(type));
      const kind = String(type).toLowerCase();
      if (kind === "item" || kind === "node" || kind === "separator") {
        if (!LISTS.has(this.type)) throw new Error(`a ${this.type} cannot hold list items`);
        const item = new ListItem(this, rest[0], kind);
        this.items.push(item);
        return item;
      }
      if (!CONTAINERS.has(this.type) && !this.surface) throw new Error(`a ${this.type} cannot hold controls`);
      if (!CONTROLS.has(kind)) throw new Error(`ScriptUI cannot add a control of type ${type}`);
      const props = rest.find((arg) => arg && typeof arg === "object" && !Array.isArray(arg) && !(arg instanceof ListItem));
      const control = kind === "panel" ? new Panel(this.root, this, kind, props) : new Control(this.root, this, kind, props);
      if (bounds) control.bounds = bounds;
      if (kind === "slider" || kind === "scrollbar") {
        control.value = Number(rest[0] ?? 0);
        control.minvalue = Number(rest[1] ?? 0);
        control.maxvalue = Number(rest[2] ?? 100);
      } else if (kind === "progressbar") {
        control.value = Number(rest[0] ?? 0);
        control.minvalue = 0;
        control.maxvalue = Number(rest[1] ?? 100);
      } else if (LISTS.has(kind)) {
        const items = Array.isArray(rest[0]) ? rest[0] : (props && props.items) || [];
        for (const text of items) control.add(text === "-" ? "separator" : "item", undefined, text);
      } else if (kind === "checkbox" || kind === "radiobutton") {
        control.text = rest[0] === undefined ? "" : String(rest[0]);
        control.value = false;
      } else {
        control.text = typeof rest[0] === "string" || typeof rest[0] === "number" ? String(rest[0]) : "";
      }
      this.children.push(control);
      if (control.name) this[control.name] = control;
      return control;
    }
    build(spec, name) {
      const control = this.add(spec.type, undefined, spec.props.text, spec.props.properties);
      for (const [key, value] of Object.entries(spec.props)) {
        if (key !== "properties" && !(key === "items" && LISTS.has(control.type))) control[key] = value;
      }
      if (name) this[name] = control;
      for (const child of spec.children) control.build(child.spec, child.name);
      return control;
    }
    remove(what) {
      const target = typeof what === "number" ? (this.items ?? this.children)[what] : what;
      for (const list of [this.children, this.items ?? []]) {
        const at = list.indexOf(target);
        if (at >= 0) list.splice(at, 1);
      }
      if (this.chosen) this.chosen = this.chosen.filter((item) => item !== target);
    }
    removeAll() {
      if (this.items) {
        this.items = [];
        this.chosen = [];
      } else this.children = [];
    }
    find(text) {
      return (this.items ?? []).find((item) => item.text === text) ?? null;
    }
    addEventListener(name, listener) {
      (this.listeners[name] ??= []).push(listener);
    }
    removeEventListener(name, listener) {
      this.listeners[name] = (this.listeners[name] ?? []).filter((l) => l !== listener);
    }
    notify(name) {
      const event = name ? String(name).replace(/^on/, "").replace(/^./, (c) => c.toLowerCase()) : this.type === "button" ? "click" : "change";
      fire(this, event);
    }
    dispatchEvent(event) {
      fire(this, event.type);
      return true;
    }
    hide() {
      this.visible = false;
      if (this.surface && this.surface.open) this.close(0);
    }
    show() {
      if (!this.surface) {
        this.visible = true;
        return undefined;
      }
      const surface = this.surface;
      if (!surface.open) {
        guarded(() => fire(this, "show"));
        surface.open = true;
        surface.rev += 1;
        const tree = treeOf(this);
        surface.sent = JSON.stringify(tree);
        const reply = io.step("ui.show", { surface: specOf(this), rev: surface.rev, tree });
        if (!reply.ok) {
          surface.open = false;
          throw new Error(reply.value && reply.value.message ? reply.value.message : "the window could not be shown");
        }
      }
      if (surface.kind !== "modal") return undefined;
      while (surface.open) {
        dispatch(io.next());
      }
      return surface.result;
    }
    close(result) {
      const surface = this.surface;
      if (!surface || !surface.open) return;
      surface.open = false;
      surface.result = result === undefined ? 1 : result;
      io.step("ui.close", { surface: this.id });
      guarded(() => fire(this, "close"));
    }
    center() {}
    toString() {
      return `[object ${this.type}]`;
    }
  }

  class Panel extends Control {}

  class Window extends Control {
    constructor(type, title, bounds, properties) {
      const resource = /\{/.test(String(type)) ? parseResource(type) : null;
      const kind = KINDS[resource ? resource.type : String(type).toLowerCase()];
      if (!kind) throw new Error(`ScriptUI cannot make a window of type ${resource ? resource.type : type}`);
      super(null, null, "window", properties);
      this.surface = { kind, open: false, rev: 0, sent: "", result: undefined };
      this.text = title === undefined ? "" : String(title);
      if (bounds) this.bounds = bounds;
      this.defaultElement = null;
      this.cancelElement = null;
      windows.push(this);
      if (resource) {
        for (const [key, value] of Object.entries(resource.props)) if (key !== "properties") this[key] = value;
        for (const child of resource.children) this.build(child.spec, child.name);
      }
    }
    static alert(message, title) {
      const box = new Window("dialog", title ?? "Alert");
      box.add("statictext", undefined, String(message), { multiline: true });
      box.add("button", undefined, "OK", { name: "ok" });
      box.show();
    }
    static confirm(message, noAsDefault, title) {
      const box = new Window("dialog", title ?? "Confirm");
      box.add("statictext", undefined, String(message), { multiline: true });
      const row = box.add("group");
      row.add("button", undefined, "No", { name: "cancel" });
      row.add("button", undefined, "Yes", { name: "ok" });
      return box.show() === 1;
    }
    static prompt(message, preset, title) {
      const box = new Window("dialog", title ?? "Prompt");
      box.add("statictext", undefined, String(message));
      const field = box.add("edittext", undefined, preset === undefined ? "" : String(preset));
      const row = box.add("group");
      row.add("button", undefined, "Cancel", { name: "cancel" });
      row.add("button", undefined, "OK", { name: "ok" });
      return box.show() === 1 ? field.text : null;
    }
  }

  const dockOf = (title) => {
    const dock = new Panel(null, null, "window", {});
    dock.surface = { kind: "dock", open: false, rev: 0, sent: "", result: undefined };
    dock.text = String(title ?? "Script");
    windows.push(dock);
    return dock;
  };

  const specOf = (root) => {
    const title = root.text || "Script";
    if (root.surface.kind === "dock") return { surface: "dock", key: root.id, title };
    return { surface: "window", key: root.id, title, kind: root.surface.kind };
  };

  const labelOf = (control, fallback) => String(control.text || control.helpTip || control.name || fallback);
  const extras = (control, node) => {
    if (control.helpTip) node.hint = String(control.helpTip);
    if (!control.enabled) node.disabled = true;
    return node;
  };
  const stack = (control) => ({ type: control.orientation === "row" ? "row" : "column", children: childrenOf(control) });

  const childrenOf = (control) => {
    const nodes = [];
    const shown = control.children.filter((child) => child.visible);
    for (let i = 0; i < shown.length; i++) {
      if (shown[i].type !== "radiobutton") {
        nodes.push(...nodeOf(shown[i]));
        continue;
      }
      const group = [];
      while (i < shown.length && shown[i].type === "radiobutton") group.push(shown[i++]);
      i--;
      const selected = Math.max(0, group.findIndex((radio) => radio.value));
      const node = { type: "radio", id: group[0].id, label: control.text || group[0].helpTip || "Choice", options: group.map((radio) => labelOf(radio, "Option")), selected };
      if (control.orientation === "row") node.horizontal = true;
      nodes.push(extras(group[0], node));
    }
    return nodes;
  };

  const nodeOf = (control) => {
    switch (control.type) {
      case "group":
        return [stack(control)];
      case "panel":
        return control.text ? [{ type: "group", label: control.text, children: [stack(control)] }] : [stack(control)];
      case "tabbedpanel": {
        const tabs = control.children.filter((child) => child.type === "tab");
        const node = { type: "tabs", id: control.id, tabs: tabs.map((tab) => ({ id: tab.id, label: labelOf(tab, "Tab"), children: [stack(tab)] })) };
        if (control.selection) node.selected = control.selection.id;
        return [node];
      }
      case "tab":
        return [stack(control)];
      case "statictext":
        return control.text ? [{ type: "label", text: String(control.text) }] : [];
      case "edittext": {
        const multiline = !!control.properties.multiline;
        const node = { type: multiline ? "text-area" : "text-input", id: control.id, label: labelOf({ helpTip: control.helpTip, name: control.name }, "Text"), value: String(control.text) };
        if (control.properties.readonly) node.disabled = true;
        return [extras(control, node)];
      }
      case "button":
      case "iconbutton": {
        const node = { type: "button", id: control.id, label: labelOf(control, "Button") };
        if (control.root.defaultElement === control || control.name === "ok") node.variant = "primary";
        return [extras(control, node)];
      }
      case "checkbox":
        return [extras(control, { type: "checkbox", id: control.id, label: labelOf(control, "Option"), value: !!control.value })];
      case "slider":
      case "scrollbar":
        return [extras(control, { type: "slider", id: control.id, label: labelOf(control, "Value"), value: Number(control.value), min: Number(control.minvalue), max: Number(control.maxvalue) })];
      case "progressbar": {
        const span = Number(control.maxvalue) - Number(control.minvalue ?? 0);
        const value = span > 0 ? Math.max(0, Math.min(1, (Number(control.value) - Number(control.minvalue ?? 0)) / span)) : 0;
        return [{ type: "progress", value }];
      }
      case "dropdownlist": {
        const items = control.items.filter((item) => item.type !== "separator");
        const selected = Math.max(0, items.indexOf(control.chosen[0]));
        return [extras(control, { type: "select", id: control.id, label: labelOf(control, "Choice"), options: items.map((item) => item.text), selected })];
      }
      case "listbox":
      case "treeview": {
        const node = { type: "list", id: control.id, label: labelOf(control, "List"), items: control.items.filter((item) => item.type !== "separator").map((item) => ({ key: item.id, label: item.text || " " })), selection: control.multi ? "multi" : "single" };
        if (control.chosen.length) node.selected = control.chosen.map((item) => item.id);
        return [extras(control, node)];
      }
      default:
        return [];
    }
  };

  const treeOf = (root) => ({ type: root.orientation === "row" ? "row" : "column", children: childrenOf(root) });

  const find = (control, id) => {
    if (control.id === id) return control;
    for (const child of control.children) {
      const found = find(child, id);
      if (found) return found;
    }
    return null;
  };

  const press = (control) => {
    if (fire(control, "click")) return;
    const root = control.root;
    const text = String(control.text).toLowerCase();
    if (root.defaultElement === control || control.name === "ok" || text === "ok") root.close(1);
    else if (root.cancelElement === control || control.name === "cancel" || text === "cancel") root.close(2);
  };

  const apply = (control, value) => {
    switch (control.type) {
      case "button":
      case "iconbutton":
        return press(control);
      case "checkbox":
        control.value = !!value;
        return fire(control, "click");
      case "radiobutton": {
        const radios = control.parent.children.filter((child) => child.visible);
        const start = radios.indexOf(control);
        let end = start;
        while (end < radios.length && radios[end].type === "radiobutton") end++;
        const group = radios.slice(start, end);
        const chosen = group[Number(value)];
        if (!chosen) return;
        for (const radio of group) radio.value = radio === chosen;
        return fire(chosen, "click");
      }
      case "slider":
      case "scrollbar":
        control.value = Number(value);
        fire(control, "changing");
        return fire(control, "change");
      case "edittext":
        control.text = String(value);
        fire(control, "changing");
        return fire(control, "change");
      case "dropdownlist":
        control.selection = control.items.filter((item) => item.type !== "separator")[Number(value)] ?? null;
        return fire(control, "change");
      case "listbox":
      case "treeview":
        control.chosen = (Array.isArray(value) ? value : [value]).map((key) => control.items.find((item) => item.id === key)).filter(Boolean);
        return fire(control, "change");
      case "tabbedpanel":
        control.selection = control.children.find((tab) => tab.id === value) ?? control.selection;
        return fire(control, "change");
      default:
        return undefined;
    }
  };

  const sync = () => {
    for (const root of windows) {
      if (!root.surface.open) continue;
      const tree = treeOf(root);
      const sent = JSON.stringify(tree);
      if (sent === root.surface.sent) continue;
      root.surface.rev += 1;
      root.surface.sent = sent;
      io.step("ui.update", { surface: root.id, rev: root.surface.rev, tree });
    }
  };

  const dispatch = (event) => {
    const root = windows.find((w) => w.id === (event && event.surface));
    if (!root || !root.surface.open || event.rev !== root.surface.rev) return;
    if (event.widget === root.id && event.value && event.value.activate === CLOSE) {
      guarded(() => {
        if (typeof root.onClose === "function" && root.onClose() === false) return;
        root.close(2);
      });
    } else {
      const control = find(root, event.widget);
      if (control && control.enabled) guarded(() => apply(control, event.value));
    }
    sync();
  };

  const ScriptUI = {
    version: "6.2.2",
    frameworkName: "Craft",
    coreVersion: "6.2.2",
    compatibility: {},
    environment: { keyboardState: { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, keyName: "" } },
    FontStyle: { REGULAR: 0, BOLD: 1, ITALIC: 2, BOLDITALIC: 3 },
    Alignment: { LEFT: "left", RIGHT: "right", CENTER: "center", TOP: "top", BOTTOM: "bottom", FILL: "fill" },
    newFont: (name, style, size) => ({ name, style, size }),
    newImage: (...states) => ({ states }),
    events: { createEvent: (type) => ({ type, initEvent(t) { this.type = t; } }) },
  };

  return {
    Window,
    Panel,
    ScriptUI,
    dock: dockOf,
    dispatch,
    sync,
    finish() {
      for (const root of windows) {
        if (root.surface.kind === "dock" && !root.surface.open && root.children.length > 0) root.show();
      }
      sync();
    },
    open: () => windows.filter((root) => root.surface.open).map((root) => root.id),
  };
}
