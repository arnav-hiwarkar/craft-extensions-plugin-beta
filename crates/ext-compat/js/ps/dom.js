import { UnitValue } from "craft:extendscript/units";
import { plan, UnsupportedError } from "craft:ps/descriptors";
import {
  ActionDescriptor,
  ActionList,
  ActionReference,
  DescValueType,
  ReferenceFormType,
  charIDToTypeID,
  eventJSON,
  stringIDToTypeID,
  typeIDToCharID,
  typeIDToStringID,
} from "craft:ps/action";

const INTEGER = /^(?:0|[1-9]\d*)$/;
const ITEM = Symbol("ps.item");

const enumeration = (type, names) => Object.freeze(Object.fromEntries(names.map((name) => [name, `${type}.${name}`])));

export const SaveOptions = enumeration("SaveOptions", ["DONOTSAVECHANGES", "SAVECHANGES", "PROMPTTOSAVECHANGES"]);
export const DialogModes = enumeration("DialogModes", ["ALL", "ERROR", "NO"]);
export const LayerKind = enumeration("LayerKind", ["NORMAL", "TEXT", "SMARTOBJECT", "SOLIDFILL", "GRADIENTFILL", "PATTERNFILL"]);
export const ChannelType = enumeration("ChannelType", ["COMPONENT", "MASKEDAREA", "SELECTEDAREA", "SPOTCOLOR"]);
export const SelectionType = enumeration("SelectionType", ["REPLACE", "EXTEND", "DIMINISH", "INTERSECT"]);

const KINDS = { pixel: LayerKind.NORMAL, text: LayerKind.TEXT, smart: LayerKind.SMARTOBJECT, fill: LayerKind.SOLIDFILL, gradient: LayerKind.GRADIENTFILL, pattern: LayerKind.PATTERNFILL };

const settable = (target, key) => {
  for (let at = target; at !== null; at = Object.getPrototypeOf(at)) {
    const found = Object.getOwnPropertyDescriptor(at, key);
    if (found) return found.writable === true || typeof found.set === "function";
  }
  return false;
};

const guard = (object) =>
  new Proxy(object, {
    get(target, key) {
      if (typeof key === "symbol" || key in target || key === "then" || key === "toJSON") {
        const value = Reflect.get(target, key, target);
        return typeof value === "function" ? value.bind(target) : value;
      }
      if (ITEM in target && INTEGER.test(key)) return target[ITEM](Number(key));
      throw new UnsupportedError(`${target.typename}.${key}`);
    },
    set(target, key, value) {
      if (typeof key === "symbol" || settable(target, key)) return Reflect.set(target, key, value, target);
      throw new UnsupportedError(`${target.typename}.${key}`, key in target ? "cannot be set" : "is not supported");
    },
  });

const pixels = (value, what) => {
  const n = value instanceof UnitValue ? value.as("px") : Number(value);
  if (!Number.isFinite(n)) throw new TypeError(`${what} must be a number of pixels`);
  return n;
};

const px = (n) => new UnitValue(n, "px");

export function dom(io) {
  const call = (op, args) => {
    const reply = io.step(op, args);
    if (reply.ok) return reply.value;
    const error = new Error(`${op === "app.run" ? args.id : op}: ${reply.value && reply.value.message !== undefined ? reply.value.message : "failed"}`);
    error.code = reply.value ? reply.value.code : undefined;
    throw error;
  };

  const find = (kind, ref) => {
    if (kind === "layer") {
      const hit = call("layer.list", {}).find((layer) => layer.name === ref._name);
      if (!hit) throw new Error(`no layer is named ${ref._name}`);
      return hit.id;
    }
    const index = call("documents.list", {}).findIndex((doc) => doc.id === ref._id);
    if (index < 0) throw new Error(`no open document has the id ${ref._id}`);
    return index;
  };

  const perform = (descriptor) => {
    const step = plan(descriptor, find);
    return step.answer(call(step.op, step.args));
  };

  const layerRef = (id) => [{ _ref: "layer", _id: id }];

  const range = (what, index, count) => {
    if (index < 0 || index >= count) throw new RangeError(`${what} index ${index} is out of range 0..${count - 1}`);
  };

  const collection = (typename, list, make, extra = {}) =>
    guard({
        typename,
        get length() {
          return list().length;
        },
        [ITEM](index) {
          const items = list();
          range(typename, index, items.length);
          return make(items[index]);
        },
        getByName(name) {
          const hit = list().find((item) => item.name === name);
          if (!hit) throw new Error(`${typename}: no item is named ${name}`);
          return make(hit);
        },
        ...extra,
      });

  class Layer {
    #id;

    constructor(id) {
      this.#id = id;
    }

    #read() {
      return call("layer.get", { layer: this.#id });
    }

    get typename() {
      return this.#read().kind === "group" ? "LayerSet" : "ArtLayer";
    }

    get id() {
      return this.#id;
    }

    get name() {
      return this.#read().name;
    }

    set name(value) {
      perform({ _obj: "set", _target: layerRef(this.#id), to: { _obj: "layer", name: String(value) } });
    }

    get visible() {
      return this.#read().visible;
    }

    set visible(value) {
      perform({ _obj: value ? "show" : "hide", _target: layerRef(this.#id) });
    }

    get opacity() {
      return this.#read().opacity;
    }

    set opacity(value) {
      perform({ _obj: "set", _target: layerRef(this.#id), to: { _obj: "layer", opacity: { _unit: "percentUnit", _value: Number(value) } } });
    }

    get kind() {
      const kind = this.#read().kind;
      if (kind === "group") throw new UnsupportedError("LayerSet.kind");
      return KINDS[kind] ?? LayerKind.NORMAL;
    }

    get bounds() {
      const box = this.#read().bounds ?? [0, 0, 0, 0];
      return [px(box[0]), px(box[1]), px(box[0] + box[2]), px(box[1] + box[3])];
    }

    get layers() {
      return layers((layer) => layer.parent === this.#id);
    }

    remove() {
      perform({ _obj: "delete", _target: layerRef(this.#id) });
    }

    duplicate() {
      return wrap(perform({ _obj: "duplicate", _target: layerRef(this.#id) }).layerID);
    }

    translate(dx = 0, dy = 0) {
      perform({ _obj: "move", _target: layerRef(this.#id), to: { _obj: "offset", horizontal: { _unit: "pixelsUnit", _value: pixels(dx, "dx") }, vertical: { _unit: "pixelsUnit", _value: pixels(dy, "dy") } } });
    }

    #onThis(descriptor) {
      perform({ _obj: "select", _target: layerRef(this.#id) });
      perform(descriptor);
    }

    applyGaussianBlur(radius) {
      this.#onThis({ _obj: "gaussianBlur", radius: { _unit: "pixelsUnit", _value: Number(radius) } });
    }

    invert() {
      this.#onThis({ _obj: "invert" });
    }
  }

  const wrap = (id) => guard(new Layer(id));

  const layers = (keep) =>
    collection(
      "Layers",
      () => call("layer.list", {}).filter(keep),
      (layer) => wrap(layer.id),
      {
        add() {
          return wrap(perform({ _obj: "make", _target: [{ _ref: "layer" }] }).layerID);
        },
      },
    );

  class Selection {
    get typename() {
      return "Selection";
    }

    get bounds() {
      const state = call("selection.get", {});
      if (!state.has_selection || !state.bounds) throw new Error("the document has no pixel selection");
      const [x, y, width, height] = state.bounds;
      return [px(x), px(y), px(x + width), px(y + height)];
    }

    selectAll() {
      perform({ _obj: "set", _target: [{ _ref: "channel", _property: "selection" }], to: { _enum: "ordinal", _value: "allEnum" } });
    }

    deselect() {
      perform({ _obj: "set", _target: [{ _ref: "channel", _property: "selection" }], to: { _enum: "ordinal", _value: "none" } });
    }

    invert() {
      perform({ _obj: "inverse" });
    }

    select(region, type = SelectionType.REPLACE) {
      if (type !== SelectionType.REPLACE) throw new UnsupportedError(`Selection.select with ${type}`);
      const points = Array.from(region, (point) => [pixels(point[0], "x"), pixels(point[1], "y")]);
      const xs = [...new Set(points.map(([x]) => x))];
      const ys = [...new Set(points.map(([, y]) => y))];
      if (points.length !== 4 || xs.length !== 2 || ys.length !== 2) throw new UnsupportedError("Selection.select with a region that is not an axis-aligned rectangle");
      const [left, right] = xs.sort((a, b) => a - b);
      const [top, bottom] = ys.sort((a, b) => a - b);
      perform({ _obj: "set", _target: [{ _ref: "channel", _property: "selection" }], to: { _obj: "rectangle", top, left, bottom, right } });
    }
  }

  const CHANNEL_TYPES = { color: ChannelType.COMPONENT, alpha: ChannelType.MASKEDAREA, spot: ChannelType.SPOTCOLOR };

  const channel = (entry) =>
    guard({
      typename: "Channel",
      name: entry.name,
      kind: CHANNEL_TYPES[entry.kind] ?? ChannelType.MASKEDAREA,
      remove() {
        perform({ _obj: "delete", _target: [{ _ref: "channel", _name: entry.name }] });
      },
    });

  const historyState = (entry) => guard({ typename: "HistoryState", name: entry.name, snapshot: false });

  const history = () => call("history.list", {});

  class Document {
    #id;

    constructor(id) {
      this.#id = id;
    }

    #listed() {
      const hit = call("documents.list", {}).find((doc) => doc.id === this.#id);
      if (!hit) throw new Error(`the document ${this.#id} is closed`);
      return hit;
    }

    #active() {
      const info = call("document.info", {});
      if (info.id !== this.#id) throw new UnsupportedError("reading the layers, channels, selection or history of a document that is not active");
      return info;
    }

    get typename() {
      return "Document";
    }

    get id() {
      return this.#id;
    }

    get name() {
      return this.#listed().name;
    }

    get width() {
      return px(this.#listed().width);
    }

    get height() {
      return px(this.#listed().height);
    }

    get resolution() {
      return this.#active().resolution;
    }

    get layers() {
      this.#active();
      return layers((layer) => layer.parent === null);
    }

    get artLayers() {
      this.#active();
      return layers((layer) => layer.parent === null && layer.kind !== "group");
    }

    get layerSets() {
      this.#active();
      return layers((layer) => layer.parent === null && layer.kind === "group");
    }

    get activeLayer() {
      this.#active();
      return wrap(call("layer.get", {}).id);
    }

    set activeLayer(layer) {
      this.#active();
      perform({ _obj: "select", _target: layerRef(layer.id) });
    }

    get selection() {
      this.#active();
      return guard(new Selection());
    }

    get channels() {
      this.#active();
      return collection("Channels", () => call("channels.list", {}), channel, {
        add() {
          perform({ _obj: "make", _target: [{ _ref: "channel" }], new: { _obj: "channel" } });
          const all = call("channels.list", {});
          return channel(all[all.length - 1]);
        },
      });
    }

    get historyStates() {
      this.#active();
      return collection(
        "HistoryStates",
        () => history().entries.map((name) => ({ name })),
        historyState,
      );
    }

    get activeHistoryState() {
      this.#active();
      const { entries, current } = history();
      return historyState({ name: entries[Math.max(current - 1, 0)] });
    }

    set activeHistoryState(_) {
      throw new UnsupportedError("Document.activeHistoryState", "cannot be set: plugins cannot step through PhotoCraft's history");
    }

    close(saving = SaveOptions.PROMPTTOSAVECHANGES) {
      if (call("document.info", {}).id !== this.#id) perform({ _obj: "select", _target: [{ _ref: "document", _id: this.#id }] });
      perform({ _obj: "close", saving: { _enum: "yesNo", _value: saving === SaveOptions.DONOTSAVECHANGES ? "no" : "yes" } });
    }

    flatten() {
      this.#active();
      perform({ _obj: "flattenImage" });
    }

    mergeVisibleLayers() {
      this.#active();
      perform({ _obj: "mergeVisible" });
    }
  }

  const document = (id) => guard(new Document(id));

  const documents = collection("Documents", () => call("documents.list", {}), (doc) => document(doc.id), {
    add(width, height, resolution, name) {
      perform({
        _obj: "make",
        _target: [{ _ref: "document" }],
        new: {
          _obj: "document",
          name: name === undefined ? undefined : String(name),
          width: width === undefined ? undefined : { _unit: "pixelsUnit", _value: pixels(width, "width") },
          height: height === undefined ? undefined : { _unit: "pixelsUnit", _value: pixels(height, "height") },
          resolution: resolution === undefined ? undefined : { _unit: "densityUnit", _value: Number(resolution) },
        },
      });
      return document(call("document.info", {}).id);
    },
  });

  const executeAction = (event, descriptor) => ActionDescriptor.fromJSON(perform(eventJSON(event, descriptor)));
  const executeActionGet = (reference) => ActionDescriptor.fromJSON(perform({ _obj: "get", _target: reference.toJSON() }));
  const ids = { charIDToTypeID, stringIDToTypeID, typeIDToStringID, typeIDToCharID };

  const app = guard({
      typename: "Application",
      name: "Adobe Photoshop",
      version: "25.0.0",
      displayDialogs: DialogModes.NO,
      documents,
      get activeDocument() {
        return document(call("document.info", {}).id);
      },
      set activeDocument(doc) {
        perform({ _obj: "select", _target: [{ _ref: "document", _id: doc.id }] });
      },
      executeAction,
      executeActionGet,
      ...ids,
    });

  return {
    app,
    executeAction,
    executeActionGet,
    ...ids,
    ActionDescriptor,
    ActionReference,
    ActionList,
    DescValueType,
    ReferenceFormType,
    DialogModes,
    SaveOptions,
    LayerKind,
    ChannelType,
    SelectionType,
  };
}
