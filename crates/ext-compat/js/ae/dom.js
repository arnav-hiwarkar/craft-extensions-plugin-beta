const STATE = Symbol("ae.state");
const INDEX = Symbol("ae.index");
const CHILD = Symbol("ae.child");
const TOKEN = Symbol("ae.token");
export const CLOSE = Symbol.for("craft.ae.close");
const INTEGER = /^(?:0|[1-9]\d*)$/;

export class UnsupportedError extends Error {
  constructor(member, why = "is not supported") {
    super(`${member} ${why} in EffectCraft's After Effects DOM`);
    this.name = "UnsupportedError";
  }
}

const settable = (target, key) => {
  const own = Object.getOwnPropertyDescriptor(target, key);
  if (own) return own.writable === true;
  for (let proto = Object.getPrototypeOf(target); proto !== null; proto = Object.getPrototypeOf(proto)) {
    const found = Object.getOwnPropertyDescriptor(proto, key);
    if (found) return typeof found.set === "function";
  }
  return false;
};

const guard = (object) =>
  new Proxy(object, {
    get(target, key, receiver) {
      if (typeof key === "symbol" || key in target) return Reflect.get(target, key, receiver);
      if (INDEX in target && INTEGER.test(key)) return target[INDEX].call(receiver, Number(key));
      const child = CHILD in target ? target[CHILD].call(receiver, key) : null;
      if (child) return child;
      throw new UnsupportedError(`${target.constructor.name}.${key}`);
    },
    set(target, key, value, receiver) {
      if (typeof key === "symbol" || settable(target, key)) return Reflect.set(target, key, value, receiver);
      throw new UnsupportedError(`${target.constructor.name}.${key}`, key in target ? "cannot be set" : "is not supported");
    },
  });

const outOfRange = (what, index, count) => new RangeError(`${what} index ${index} is out of range 1..${count}`);

const camel = (text) => {
  const words = String(text).split(/[^A-Za-z0-9]+/).filter(Boolean);
  return words.map((word, i) => (i === 0 ? word.charAt(0).toLowerCase() : word.charAt(0).toUpperCase()) + word.slice(1)).join("");
};

class Pending {
  constructor(step, path) {
    this.step = step;
    this.path = path;
    this.state = "queued";
    this.value = undefined;
  }
}

const pointer = (value, path) => path.split("/").slice(1).reduce((at, key) => (at === null || at === undefined ? undefined : at[key]), value);

function host(io) {
  const queue = [];
  const waiting = [];
  const cache = new Map();
  const items = new Map();
  const layers = new Map();
  let depth = 0;
  let reshaped = false;

  const call = (op, args) => {
    const reply = io.step(op, args);
    if (reply.ok) return reply.value;
    const error = new Error(`${op === "app.run" ? args.id : op}: ${reply.value && reply.value.message !== undefined ? reply.value.message : "failed"}`);
    error.code = reply.value ? reply.value.code : undefined;
    throw error;
  };

  const flush = () => {
    if (queue.length === 0) return;
    const steps = queue.splice(0);
    const settling = waiting.splice(0);
    reshaped = false;
    cache.clear();
    try {
      const results = call("app.batch", { steps });
      for (const pending of settling) {
        pending.value = pointer(results[pending.step], pending.path);
        pending.state = "done";
      }
    } catch (error) {
      for (const pending of settling) pending.state = "failed";
      throw error;
    }
  };

  const id = (value) => {
    if (!(value instanceof Pending)) return value;
    if (value.state === "queued") flush();
    if (value.state !== "done") throw new Error("this object was made in an undo group whose edits failed");
    return value.value;
  };

  const fill = (value, grouped) => {
    if (value instanceof Pending) return grouped && value.state === "queued" ? { $step: value.step, path: value.path } : id(value);
    if (Array.isArray(value)) return value.map((entry) => fill(entry, grouped));
    if (value !== null && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([key, entry]) => [key, fill(entry, grouped)]));
    return value;
  };

  const self = {
    id,
    edit(command, args, how = {}) {
      if (depth > 0) {
        queue.push({ op: "app.run", args: { id: command, args: fill(args, true) } });
        if (how.reshapes !== false) reshaped = true;
        if (how.result === undefined) return null;
        const pending = new Pending(queue.length - 1, how.result);
        waiting.push(pending);
        return pending;
      }
      const value = call("app.run", { id: command, args: fill(args, false) });
      cache.clear();
      return how.result === undefined ? value : pointer(value, how.result);
    },
    read(command, args, shape = false) {
      if (queue.length > 0 && (!shape || reshaped)) flush();
      const filled = fill(args, false);
      const key = JSON.stringify([command, filled]);
      if (!cache.has(key)) cache.set(key, call("app.run", { id: command, args: filled }));
      return cache.get(key);
    },
    begin() {
      depth++;
    },
    end() {
      if (depth === 0) return;
      depth--;
      if (depth === 0) flush();
    },
    close() {
      depth = 0;
      flush();
    },
    summary(shape = true) {
      return self.read("project.summary", {}, shape);
    },
    item(ref, Kind) {
      if (ref instanceof Pending && ref.state === "queued") return make(Kind, { h: self, id: ref });
      const known = id(ref);
      if (!items.has(known)) {
        const info = self.summary().items.find((entry) => entry.id === known);
        if (!info && !Kind) throw new Error(`project item ${known} no longer exists`);
        items.set(known, make(Kind ?? itemKind(info.type), { h: self, id: known }));
      }
      return items.get(known);
    },
    layer(comp, ref, Kind) {
      if (ref instanceof Pending && ref.state === "queued") return make(Kind, { h: self, comp, id: ref });
      const known = id(ref);
      const key = `${comp.id}:${known}`;
      if (!layers.has(key)) {
        const entry = comp[STATE].info(true).layers.find((layer) => layer.id === known);
        if (!entry && !Kind) throw new Error(`layer ${known} no longer exists`);
        layers.set(key, make(Kind ?? layerKind(entry.type), { h: self, comp, id: known }));
      }
      return layers.get(key);
    },
  };
  return self;
}

const make = (Kind, state) => new Kind(TOKEN, state);

class Base {
  constructor(token, state) {
    if (token !== TOKEN) throw new UnsupportedError(`new ${new.target.name}()`);
    this[STATE] = state;
    return guard(this);
  }

  toString() {
    return `[object ${this.constructor.name}]`;
  }
}

class Application extends Base {
  get project() {
    const state = this[STATE];
    state.project ??= make(Project, { h: state.h });
    return state.project;
  }

  get version() {
    return "24.0x00";
  }

  get buildName() {
    return "EffectCraft";
  }

  get isWatchFolder() {
    return false;
  }

  get isRenderEngine() {
    return false;
  }

  beginUndoGroup() {
    this[STATE].h.begin();
  }

  endUndoGroup() {
    this[STATE].h.end();
  }

  [CLOSE]() {
    this[STATE].h.close();
  }
}

class Project extends Base {
  get items() {
    return make(ItemCollection, { h: this[STATE].h, folder: undefined });
  }

  get numItems() {
    return this[STATE].h.summary().items.length;
  }

  item(index) {
    return this.items[INDEX](index);
  }

  get activeItem() {
    const { h } = this[STATE];
    const active = h.summary(false).activeComp;
    return active === null || active === undefined ? null : h.item(active);
  }

  get rootFolder() {
    return make(FolderItem, { h: this[STATE].h, id: null });
  }

  get renderQueue() {
    return make(RenderQueue, { h: this[STATE].h });
  }
}

class ItemCollection extends Base {
  list() {
    const { h, folder } = this[STATE];
    const all = h.summary().items;
    if (folder === undefined) return all;
    const parent = h.id(folder);
    return all.filter((entry) => (entry.parent ?? null) === parent);
  }

  get length() {
    return this.list().length;
  }

  [INDEX](index) {
    const list = this.list();
    if (!(index >= 1 && index <= list.length)) throw outOfRange("ItemCollection", index, list.length);
    return this[STATE].h.item(list[index - 1].id);
  }

  place(ref, Kind) {
    const { h, folder } = this[STATE];
    if (folder !== undefined && folder !== null) h.edit("project.move", { items: [ref], folder });
    return h.item(ref, Kind);
  }

  addComp(name, width, height, pixelAspect, duration, frameRate) {
    const ref = this[STATE].h.edit(
      "comp.new",
      { name: String(name), width: Math.round(Number(width)), height: Math.round(Number(height)), pixelAspect: Number(pixelAspect), duration: Number(duration), frameRate: Number(frameRate), open: false },
      { result: "/comp" },
    );
    return this.place(ref, CompItem);
  }

  addFolder(name) {
    return this.place(this[STATE].h.edit("project.newFolder", { name: String(name) }, { result: "/folder" }), FolderItem);
  }
}

const itemKind = (type) => (type === "Composition" ? CompItem : type === "Folder" ? FolderItem : FootageItem);

class Item extends Base {
  get id() {
    return this[STATE].h.id(this[STATE].id);
  }

  info(shape = false) {
    const { h } = this[STATE];
    const known = this.id;
    const found = h.summary(shape).items.find((entry) => entry.id === known);
    if (!found) throw new Error(`project item ${known} no longer exists`);
    return found;
  }

  get name() {
    return this.info().name;
  }

  set name(value) {
    this[STATE].h.edit("project.rename", { item: this[STATE].id, name: String(value) });
  }

  get typeName() {
    const type = this.info(true).type;
    return type === "Composition" || type === "Folder" ? type : "Footage";
  }

  get parentFolder() {
    const parent = this.info(true).parent;
    return parent === null || parent === undefined ? make(FolderItem, { h: this[STATE].h, id: null }) : this[STATE].h.item(parent, FolderItem);
  }

  remove() {
    this[STATE].h.edit("project.delete", { items: [this[STATE].id] });
  }
}

class FolderItem extends Item {
  get id() {
    return this[STATE].id === null ? 0 : super.id;
  }

  get name() {
    return this[STATE].id === null ? "Root" : super.name;
  }

  get items() {
    return make(ItemCollection, { h: this[STATE].h, folder: this[STATE].id });
  }

  get numItems() {
    return this.items.length;
  }

  item(index) {
    return this.items[INDEX](index);
  }
}

class AVItem extends Item {
  get width() {
    return this.info().size[0];
  }

  get height() {
    return this.info().size[1];
  }

  get duration() {
    return this.info().duration ?? 0;
  }
}

class FootageItem extends AVItem {}

class CompItem extends AVItem {
  constructor(token, state) {
    const comp = super(token, state);
    state.info = (shape = false) => state.h.read("comp.info", { comp: state.id }, shape);
    return comp;
  }

  get width() {
    return this[STATE].info().width;
  }

  get height() {
    return this[STATE].info().height;
  }

  get duration() {
    return this[STATE].info().duration;
  }

  get frameRate() {
    return this[STATE].info().frameRate;
  }

  get frameDuration() {
    return 1 / this.frameRate;
  }

  get bgColor() {
    return this[STATE].info().background;
  }

  get workAreaStart() {
    return this[STATE].info().workArea[0];
  }

  set workAreaStart(value) {
    const [start, end] = this[STATE].info().workArea;
    this[STATE].h.edit("comp.workArea", { comp: this[STATE].id, start: Number(value), end: Number(value) + end - start }, { reshapes: false });
  }

  get workAreaDuration() {
    const [start, end] = this[STATE].info().workArea;
    return end - start;
  }

  set workAreaDuration(value) {
    const start = this[STATE].info().workArea[0];
    this[STATE].h.edit("comp.workArea", { comp: this[STATE].id, start, end: start + Number(value) }, { reshapes: false });
  }

  get numLayers() {
    return this[STATE].info(true).layers.length;
  }

  get layers() {
    return make(LayerCollection, { h: this[STATE].h, comp: this });
  }

  layer(key) {
    if (typeof key === "number") return this.layers[INDEX](key);
    const found = this[STATE].info(true).layers.find((entry) => entry.name === String(key));
    return found ? this[STATE].h.layer(this, found.id) : null;
  }

  get markerProperty() {
    return make(MarkerProperty, { h: this[STATE].h, comp: this, layer: null });
  }
}

const layerKind = (type) => ({ Text: TextLayer, Shape: ShapeLayer, Camera: CameraLayer, Light: LightLayer })[type] ?? AVLayer;

class LayerCollection extends Base {
  get length() {
    return this[STATE].comp.numLayers;
  }

  [INDEX](index) {
    const { h, comp } = this[STATE];
    const list = comp[STATE].info(true).layers;
    if (!(index >= 1 && index <= list.length)) throw outOfRange("LayerCollection", index, list.length);
    return h.layer(comp, list[index - 1].id);
  }

  created(command, args, Kind, duration) {
    const { h, comp } = this[STATE];
    const ref = h.edit(command, { comp: comp[STATE].id, ...args }, { result: "/layer" });
    if (duration !== undefined && duration !== null) h.edit("layer.timing", { comp: comp[STATE].id, layers: [ref], out: Number(duration) });
    return h.layer(comp, ref, Kind);
  }

  addSolid(color, name, width, height, pixelAspect, duration) {
    const args = { color: [Number(color[0]), Number(color[1]), Number(color[2])] };
    if (name !== undefined) args.name = String(name);
    if (width !== undefined) args.width = Math.round(Number(width));
    if (height !== undefined) args.height = Math.round(Number(height));
    if (pixelAspect !== undefined) args.pixelAspect = Number(pixelAspect);
    return this.created("layer.newSolid", args, AVLayer, duration);
  }

  addNull(duration) {
    return this.created("layer.newNull", {}, AVLayer, duration);
  }

  addText(text) {
    return this.created("layer.newText", { text: text === undefined ? "" : String(text) }, TextLayer);
  }

  add(item, duration) {
    if (!(item instanceof AVItem)) throw new TypeError("LayerCollection.add needs a CompItem or FootageItem");
    return this.created("layer.addItem", { item: item[STATE].id, time: 0 }, AVLayer, duration);
  }
}

const locate = (tree, path) => {
  if (tree.path === path) return tree;
  for (const child of tree.children ?? []) {
    const found = locate(child, path);
    if (found) return found;
  }
  return null;
};

class Layer extends Base {
  args(extra) {
    return { comp: this[STATE].comp[STATE].id, layer: this[STATE].id, ...extra };
  }

  many(extra) {
    return { comp: this[STATE].comp[STATE].id, layers: [this[STATE].id], ...extra };
  }

  entry(shape = false) {
    const { h, comp } = this[STATE];
    const known = h.id(this[STATE].id);
    const found = comp[STATE].info(shape).layers.find((layer) => layer.id === known);
    if (!found) throw new Error(`layer ${known} no longer exists`);
    return found;
  }

  tree(shape) {
    return this[STATE].h.read("layer.tree", this.args(), shape).properties;
  }

  get id() {
    return this[STATE].h.id(this[STATE].id);
  }

  get index() {
    return this.entry(true).index;
  }

  get name() {
    return this.entry().name;
  }

  set name(value) {
    this[STATE].h.edit("layer.rename", this.args({ name: String(value) }));
  }

  get inPoint() {
    return this.entry().in;
  }

  set inPoint(value) {
    this[STATE].h.edit("layer.timing", this.many({ in: Number(value) }), { reshapes: false });
  }

  get outPoint() {
    return this.entry().out;
  }

  set outPoint(value) {
    this[STATE].h.edit("layer.timing", this.many({ out: Number(value) }), { reshapes: false });
  }

  get startTime() {
    return this.entry().start;
  }

  set startTime(value) {
    this[STATE].h.edit("layer.timing", this.many({ start: Number(value) }), { reshapes: false });
  }

  get parent() {
    const parent = this.entry(true).parent;
    return parent === null || parent === undefined ? null : this[STATE].h.layer(this[STATE].comp, parent);
  }

  set parent(layer) {
    if (layer !== null && !(layer instanceof Layer)) throw new TypeError("Layer.parent must be a layer or null");
    this[STATE].h.edit("layer.setParent", this.many({ parent: layer === null ? null : layer[STATE].id }));
  }

  get containingComp() {
    return this[STATE].comp;
  }

  get nullLayer() {
    return this.entry(true).type === "Null";
  }

  get marker() {
    return make(MarkerProperty, { h: this[STATE].h, comp: this[STATE].comp, layer: this });
  }

  get numProperties() {
    return this.root().numProperties;
  }

  root() {
    return make(PropertyGroup, { h: this[STATE].h, layer: this, path: "" });
  }

  property(key) {
    return this.root().property(key);
  }

  [CHILD](key) {
    return this.root()[CHILD](key);
  }

  moveToBeginning() {
    this[STATE].h.edit("layer.arrange", this.many({ to: "front" }));
  }

  moveToEnd() {
    this[STATE].h.edit("layer.arrange", this.many({ to: "back" }));
  }

  remove() {
    this[STATE].h.edit("edit.clear", this.many());
  }

  compTime(layerTime) {
    const entry = this.entry();
    return entry.start + (layerTime * (entry.stretch ?? 100)) / 100;
  }
}

class AVLayer extends Layer {}
class TextLayer extends AVLayer {}
class ShapeLayer extends AVLayer {}
class CameraLayer extends Layer {}
class LightLayer extends Layer {}

class PropertyBase extends Base {
  node(shape = true) {
    const { layer, path } = this[STATE];
    const found = locate(layer.tree(shape), path);
    if (!found) throw new Error(`property ${path} no longer exists on layer ${layer.id}`);
    return found;
  }

  get name() {
    return this.node().name;
  }

  get matchName() {
    return this.node().match;
  }

  get parentProperty() {
    const { h, layer, path } = this[STATE];
    const cut = path.lastIndexOf("/");
    return cut < 0 ? layer : make(PropertyGroup, { h, layer, path: path.slice(0, cut) });
  }

  args(extra) {
    return this[STATE].layer.args({ path: this[STATE].path, ...extra });
  }
}

class PropertyGroup extends PropertyBase {
  get numProperties() {
    return (this.node().children ?? []).length;
  }

  wrap(child) {
    const Kind = Array.isArray(child.children) ? PropertyGroup : Property;
    return make(Kind, { h: this[STATE].h, layer: this[STATE].layer, path: child.path });
  }

  property(key) {
    const children = this.node().children ?? [];
    if (typeof key === "number") {
      if (!(key >= 1 && key <= children.length)) throw outOfRange("PropertyGroup", key, children.length);
      return this.wrap(children[key - 1]);
    }
    const found = children.find((child) => child.name === String(key) || child.match === String(key));
    return found ? this.wrap(found) : null;
  }

  [CHILD](key) {
    const found = (this.node().children ?? []).find((child) => camel(child.name) === key);
    return found ? this.wrap(found) : null;
  }
}

class Property extends PropertyBase {
  get value() {
    const read = this[STATE].h.read("prop.get", this.args());
    return read.evaluated ?? read.value;
  }

  valueAtTime(time, preExpression) {
    const read = this[STATE].h.read("prop.get", this.args({ time: Number(time) }));
    return preExpression ? read.value : (read.evaluated ?? read.value);
  }

  setValue(value) {
    this[STATE].h.edit("prop.set", this.args({ value }), { reshapes: false });
  }

  setValueAtTime(time, value) {
    this[STATE].h.edit("prop.addKey", this.args({ time: Number(time), timeBase: "comp", value }), { reshapes: false });
  }

  keys() {
    return this.node(false).keys ?? [];
  }

  key(index) {
    const keys = this.keys();
    if (!(index >= 1 && index <= keys.length)) throw outOfRange("keyframe", index, keys.length);
    return keys[index - 1];
  }

  get numKeys() {
    return this.keys().length;
  }

  keyTime(index) {
    return this[STATE].layer.compTime(this.key(index).time);
  }

  keyValue(index) {
    return this.key(index).value;
  }

  addKey(time) {
    const at = Number(time);
    this[STATE].h.edit("prop.addKey", this.args({ time: at, timeBase: "comp" }), { reshapes: false });
    const layer = this[STATE].layer;
    return this.keys().findIndex((key) => Math.abs(layer.compTime(key.time) - at) < 1e-6) + 1;
  }

  removeKey(index) {
    this.key(index);
    const { h, layer } = this[STATE];
    h.edit("keys.delete", { comp: layer[STATE].comp[STATE].id, __keys: [{ layer: layer[STATE].id, prop: this.node().uid, index: index - 1 }] }, { reshapes: false });
  }

  get isTimeVarying() {
    return this.numKeys > 0 || this.expression !== "";
  }

  get canSetExpression() {
    return true;
  }

  get expression() {
    return this.node(false).expression ?? "";
  }

  set expression(text) {
    this[STATE].h.edit("prop.setExpression", this.args({ expression: String(text) }), { reshapes: false });
  }

  get expressionEnabled() {
    return this.expression !== "";
  }

  set expressionEnabled(value) {
    this[STATE].h.edit("prop.setExpression", this.args({ enabled: Boolean(value) }), { reshapes: false });
  }
}

export class MarkerValue {
  constructor(comment, chapter, url, frameTarget, cuePointName) {
    this.comment = comment === undefined ? "" : String(comment);
    this.duration = 0;
    this.chapter = chapter === undefined ? "" : String(chapter);
    this.url = url === undefined ? "" : String(url);
    this.frameTarget = frameTarget === undefined ? "" : String(frameTarget);
    this.cuePointName = cuePointName === undefined ? "" : String(cuePointName);
    return guard(this);
  }

  toString() {
    return "[object MarkerValue]";
  }
}

class MarkerProperty extends Base {
  args(extra) {
    const { comp, layer } = this[STATE];
    return { comp: comp[STATE].id, ...(layer ? { layer: layer[STATE].id } : {}), ...extra };
  }

  list() {
    return this[STATE].h.read("markers.list", this.args());
  }

  get name() {
    return "Marker";
  }

  get matchName() {
    return "ADBE Marker";
  }

  get numKeys() {
    return this.list().length;
  }

  at(index) {
    const list = this.list();
    if (!(index >= 1 && index <= list.length)) throw outOfRange("marker", index, list.length);
    return list[index - 1];
  }

  keyTime(index) {
    return this.at(index).time;
  }

  keyValue(index) {
    const marker = this.at(index);
    const value = new MarkerValue(marker.comment, marker.chapter, marker.url, marker.frameTarget, marker.cuePointName);
    value.duration = marker.duration ?? 0;
    return value;
  }

  setValueAtTime(time, value) {
    if (!(value instanceof MarkerValue)) throw new TypeError("setValueAtTime needs a MarkerValue");
    const at = Number(time);
    const existing = this.list().findIndex((marker) => Math.abs(marker.time - at) < 1e-6);
    const where = existing >= 0 ? { index: existing } : { new: true };
    this[STATE].h.edit(
      "markers.set",
      this.args({ time: at, duration: Number(value.duration), comment: value.comment, chapter: value.chapter, url: value.url, frameTarget: value.frameTarget, ...where }),
      { reshapes: false },
    );
  }

  removeKey(index) {
    this.at(index);
    this[STATE].h.edit("markers.delete", this.args({ index: index - 1 }), { reshapes: false });
  }
}

class RenderQueue extends Base {
  list() {
    return this[STATE].h.read("renderQueue.list", {}).items;
  }

  get numItems() {
    return this.list().length;
  }

  get items() {
    return make(RenderQueueItemCollection, { h: this[STATE].h, queue: this });
  }

  item(index) {
    return this.items[INDEX](index);
  }

  get rendering() {
    return Boolean(this[STATE].h.read("renderQueue.list", {}).rendering);
  }

  render() {
    this[STATE].h.edit("renderQueue.render", { wait: true }, { reshapes: false });
  }

  stopRendering() {
    this[STATE].h.edit("renderQueue.stop", {}, { reshapes: false });
  }
}

class RenderQueueItemCollection extends Base {
  get length() {
    return this[STATE].queue.numItems;
  }

  [INDEX](index) {
    const list = this[STATE].queue.list();
    if (!(index >= 1 && index <= list.length)) throw outOfRange("RenderQueue", index, list.length);
    return make(RenderQueueItem, { h: this[STATE].h, id: list[index - 1].id });
  }

  add(comp) {
    if (!(comp instanceof CompItem)) throw new TypeError("RenderQueue.items.add needs a CompItem");
    const { h, queue } = this[STATE];
    const before = new Set(queue.list().map((entry) => entry.id));
    h.edit("renderQueue.add", { comp: comp[STATE].id });
    const added = queue.list().find((entry) => !before.has(entry.id));
    if (!added) throw new Error("renderQueue.add did not add an item");
    return make(RenderQueueItem, { h, id: added.id });
  }
}

class RenderQueueItem extends Base {
  info() {
    const known = this[STATE].id;
    const found = this[STATE].h.read("renderQueue.list", {}).items.find((entry) => entry.id === known);
    if (!found) throw new Error(`render queue item ${known} no longer exists`);
    return found;
  }

  get comp() {
    return this[STATE].h.item(this.info().comp);
  }

  get render() {
    return this.info().render;
  }

  set render(value) {
    this[STATE].h.edit("renderQueue.setRender", { item: this[STATE].id, render: Boolean(value) }, { reshapes: false });
  }

  remove() {
    this[STATE].h.edit("renderQueue.remove", { item: this[STATE].id });
  }
}

export function dom(io) {
  return {
    app: make(Application, { h: host(io) }),
    Item,
    AVItem,
    CompItem,
    FootageItem,
    FolderItem,
    Layer,
    AVLayer,
    TextLayer,
    ShapeLayer,
    CameraLayer,
    LightLayer,
    PropertyBase,
    PropertyGroup,
    Property,
    MarkerValue,
    UnsupportedError,
  };
}
