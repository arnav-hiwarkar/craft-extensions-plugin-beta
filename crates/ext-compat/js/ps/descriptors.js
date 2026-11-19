export class UnsupportedError extends Error {
  constructor(what, why = "is not supported") {
    super(`${what} ${why} in PhotoCraft's Photoshop DOM`);
    this.name = "UnsupportedError";
  }
}

const number = (value, what) => {
  const n = value !== null && typeof value === "object" ? value._value : value;
  if (typeof n !== "number" || !Number.isFinite(n)) throw new TypeError(`${what} must be a number`);
  return n;
};

const optional = (value, convert) => (value === undefined || value === null ? undefined : convert(value));

const percent = (value) => number(value, "opacity") / 100;

const clean = (args) => Object.fromEntries(Object.entries(args).filter(([, value]) => value !== undefined));

export const settable = (target, key) => {
  for (let at = target; at !== null; at = Object.getPrototypeOf(at)) {
    const found = Object.getOwnPropertyDescriptor(at, key);
    if (found) return found.writable === true || typeof found.set === "function";
  }
  return false;
};

const CLOSING = { no: { save: "discard" }, ask: { save: "ask" } };

const targetEnum = (ref) => ref === undefined || (ref._enum === "ordinal" && ref._value === "targetEnum");

const layerOf = (ref, find) => {
  if (targetEnum(ref)) return {};
  if (typeof ref._id === "number") return { layer: ref._id };
  if (typeof ref._name === "string") return { layer: find("layer", ref) };
  throw new UnsupportedError(`a layer reference by ${Object.keys(ref).join(", ")}`);
};

const needLayer = (ref, find, what) => {
  const layer = layerOf(ref, find);
  if (layer.layer === undefined) throw new UnsupportedError(`${what} without a layer`);
  return layer;
};

const channelOf = (ref) => {
  if (typeof ref?._name === "string") return ref._name;
  if (typeof ref?._index === "number") return ref._index - 1;
  throw new UnsupportedError("a channel reference without a name or index");
};

const rectangle = ([x, y, width, height]) => ({ _obj: "rectangle", top: y, left: x, bottom: y + height, right: x + width });

const selectionTo = (to) => {
  if (to && to._enum === "ordinal" && to._value === "allEnum") return ["select.all", {}];
  if (to && to._enum === "ordinal" && to._value === "none") return ["select.deselect", {}];
  if (to && to._obj === "rectangle") {
    const [left, top, right, bottom] = ["left", "top", "right", "bottom"].map((key) => number(to[key], `rectangle ${key}`));
    return ["select.rect", { x: left, y: top, width: right - left, height: bottom - top }];
  }
  throw new UnsupportedError("setting the selection to this value");
};

const closing = {
  ids: ["file.close"],
  plan: (d, ref) => {
    if (!targetEnum(ref)) throw new UnsupportedError("closing a document that is not the active one");
    const saving = d.saving === undefined ? "ask" : d.saving._value;
    if (saving === "yes") throw new UnsupportedError("saving a document while closing it");
    if (!Object.hasOwn(CLOSING, saving)) throw new UnsupportedError(`closing a document with saving ${saving}`);
    return ["file.close", CLOSING[saving]];
  },
};

const edits = {
  "make layer": { ids: ["layer.new.layer"], plan: (d) => ["layer.new.layer", clean({ name: d.using?.name, opacity: optional(d.using?.opacity, percent) })] },
  "make document": {
    ids: ["file.new"],
    plan: (d) => {
      const n = d.new ?? {};
      return ["file.new", clean({ name: n.name, width: optional(n.width, (v) => number(v, "width")), height: optional(n.height, (v) => number(v, "height")), resolution: optional(n.resolution, (v) => number(v, "resolution")) })];
    },
  },
  "make channel": { ids: ["channel.new"], plan: (d) => ["channel.new", clean({ name: (d.new ?? d.using)?.name })] },
  "delete layer": { ids: ["layer.delete"], plan: (_, ref, find) => ["layer.delete", layerOf(ref, find)] },
  "delete channel": { ids: ["channel.delete"], plan: (_, ref) => ["channel.delete", { channel: channelOf(ref) }] },
  "duplicate layer": { ids: ["layer.duplicate"], plan: (d, ref, find) => ["layer.duplicate", clean({ ...layerOf(ref, find), name: d.name })] },
  "select layer": { ids: ["layer.select"], plan: (_, ref, find) => ["layer.select", needLayer(ref, find, "selecting")] },
  "select document": { ids: ["document.activate"], plan: (_, ref, find) => ["document.activate", { document: find("document", ref) }] },
  "set layer": {
    ids: ["layer.setProps"],
    plan: (d, ref, find) => {
      const to = d.to ?? {};
      return ["layer.setProps", clean({ ...layerOf(ref, find), name: to.name, visible: to.visible, opacity: optional(to.opacity, percent) })];
    },
  },
  "set channel": {
    ids: ["select.all", "select.deselect", "select.rect"],
    plan: (d, ref) => {
      if (ref._property !== "selection") throw new UnsupportedError(`setting the channel property ${ref._property}`);
      return selectionTo(d.to);
    },
  },
  "hide layer": { ids: ["layer.hideLayers"], plan: (_, ref, find) => ["layer.hideLayers", layerOf(ref, find)] },
  "show layer": { ids: ["layer.showLayers"], plan: (_, ref, find) => ["layer.showLayers", layerOf(ref, find)] },
  "move layer": {
    ids: ["layer.translate"],
    plan: (d, ref, find) => {
      const to = d.to ?? {};
      return ["layer.translate", { ...layerOf(ref, find), dx: number(to.horizontal ?? 0, "horizontal offset"), dy: number(to.vertical ?? 0, "vertical offset") }];
    },
  },
  close: closing,
  "close document": closing,
  gaussianBlur: { ids: ["filter.blur.gaussianBlur"], plan: (d) => ["filter.blur.gaussianBlur", { radius: number(d.radius, "radius") }] },
  invert: { ids: ["image.adjustments.invert"], plan: () => ["image.adjustments.invert", {}] },
  inverse: { ids: ["select.inverse"], plan: () => ["select.inverse", {}] },
  flattenImage: { ids: ["layer.flattenImage"], plan: () => ["layer.flattenImage", {}] },
  mergeVisible: { ids: ["layer.mergeVisible"], plan: () => ["layer.mergeVisible", {}] },
};

const layerAnswer = (layer) =>
  clean({
    name: layer.name,
    layerID: layer.id,
    visible: layer.visible,
    opacity: { _unit: "percentUnit", _value: layer.opacity },
    layerKind: layer.kind,
    bounds: layer.bounds ? rectangle(layer.bounds) : undefined,
  });

const documentAnswer = (info) => ({
  title: info.name,
  documentID: info.id,
  width: { _unit: "pixelsUnit", _value: info.width },
  height: { _unit: "pixelsUnit", _value: info.height },
  resolution: { _unit: "densityUnit", _value: info.resolution },
  numberOfLayers: info.layer_count,
  depth: info.depth,
});

const reads = {
  "get layer": { op: "layer.get", args: (ref, find) => layerOf(ref, find), answer: layerAnswer },
  "get document": {
    op: "document.info",
    args: (ref) => {
      if (!targetEnum(ref) && typeof ref._id !== "number") throw new UnsupportedError("getting a document by name or index");
      return {};
    },
    answer: documentAnswer,
    check: (ref, info) => {
      if (typeof ref?._id === "number" && ref._id !== info.id) throw new UnsupportedError("getting a document that is not the active one");
    },
  },
};

export const commands = [...new Set(Object.values(edits).flatMap((entry) => entry.ids))].sort();

const refsOf = (descriptor) => {
  const target = descriptor._target ?? descriptor.null;
  return target === undefined ? [] : Array.isArray(target) ? target : [target];
};

export function plan(descriptor, find) {
  if (!descriptor || typeof descriptor._obj !== "string") throw new TypeError("an action descriptor needs an _obj event");
  const refs = refsOf(descriptor);
  const property = refs[0] && !("_ref" in refs[0]) && "_property" in refs[0] ? refs.shift()._property : undefined;
  const ref = refs[0];
  const key = ref === undefined ? descriptor._obj : `${descriptor._obj} ${ref._ref}`;
  const edit = edits[key];
  if (edit) {
    const [id, args] = edit.plan(descriptor, ref, find);
    return { op: "app.run", args: { id, args }, answer: (value) => (value && typeof value.layer === "number" ? { layerID: value.layer } : {}) };
  }
  const read = reads[key];
  if (read) {
    return {
      op: read.op,
      args: read.args(ref, find),
      answer: (value) => {
        if (read.check) read.check(ref, value);
        const whole = read.answer(value);
        if (property === undefined) return whole;
        if (!(property in whole)) throw new UnsupportedError(`the ${ref._ref} property ${property}`);
        return { [property]: whole[property] };
      },
    };
  }
  throw new UnsupportedError(`the action ${key}`);
}
