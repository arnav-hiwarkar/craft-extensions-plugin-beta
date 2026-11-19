import { plan, settable, UnsupportedError } from "craft:ps/descriptors";

const host = () => globalThis.craft;

const FORMATS = { 8: ["rgba8", Uint8Array], 16: ["rgba16", Uint16Array], 32: ["rgba32f", Float32Array] };

const PASSIVE = new Set(["then", "toJSON"]);

const guard = (what, object) =>
  new Proxy(object, {
    get(target, key) {
      if (typeof key === "symbol" || key in target || PASSIVE.has(key)) {
        const value = Reflect.get(target, key, target);
        return typeof value === "function" ? value.bind(target) : value;
      }
      throw new UnsupportedError(`${what}.${key}`);
    },
    set(target, key, value) {
      if (typeof key === "symbol" || settable(target, key)) return Reflect.set(target, key, value, target);
      throw new UnsupportedError(`${what}.${key}`, key in target ? "cannot be set" : "is not supported");
    },
  });

const state = { snapshot: { documents: [], info: null, layers: [] }, modal: 0, queue: [] };

const failure = (op, error) => Object.assign(new Error(`${op}: ${error && error.message !== undefined ? error.message : String(error)}`), { code: error ? error.code : undefined });

const ask = (op, args) =>
  host()
    .call(op, args)
    .catch((error) => {
      throw failure(op, error);
    });

export async function refresh() {
  const documents = await ask("documents.list", {});
  const active = documents.find((doc) => doc.active);
  const [info, layers] = active ? await Promise.all([ask("document.info", {}), ask("layer.list", {})]) : [null, []];
  state.snapshot = { documents, info, layers };
  return state.snapshot;
}

const find = (kind, ref) => {
  const { documents, layers } = state.snapshot;
  if (kind === "layer") {
    const hit = layers.find((layer) => layer.name === ref._name);
    if (!hit) throw new Error(`no layer is named ${ref._name}`);
    return hit.id;
  }
  const index = documents.findIndex((doc) => doc.id === ref._id);
  if (index < 0) throw new Error(`no open document has the id ${ref._id}`);
  return index;
};

const needModal = (what) => {
  if (state.modal === 0) throw new Error(`${what} changes the document, so it must run inside core.executeAsModal`);
};

const play = async (descriptors) => {
  const steps = descriptors.map((descriptor) => plan(descriptor, find));
  if (steps.some((step) => step.op === "app.run")) needModal("batchPlay");
  const results = steps.length === 1 ? [await ask(steps[0].op, steps[0].args)] : await ask("app.batch", { steps: steps.map(({ op, args }) => ({ op, args })) });
  const answers = steps.map((step, index) => step.answer(results[index]));
  if (steps.some((step) => step.op === "app.run")) await refresh();
  return answers;
};

const flush = async () => {
  if (state.queue.length === 0) return;
  const queued = state.queue.splice(0);
  await play(queued);
};

export async function batchPlay(descriptors, options = {}) {
  if (!Array.isArray(descriptors)) throw new TypeError("batchPlay takes an array of action descriptors");
  if (options.synchronousExecution) throw new UnsupportedError("batchPlay with synchronousExecution");
  await flush();
  return play(descriptors);
}

const enqueue = (what, descriptor) => {
  needModal(what);
  state.queue.push(descriptor);
};

const run = async (what, descriptors) => {
  needModal(what);
  await flush();
  return play(descriptors);
};

const layerRef = (id) => [{ _ref: "layer", _id: id }];

class Layer {
  #id;

  constructor(id) {
    this.#id = id;
  }

  #entry() {
    const hit = state.snapshot.layers.find((layer) => layer.id === this.#id);
    if (!hit) throw new Error(`the layer ${this.#id} no longer exists`);
    return hit;
  }

  #patch(fields) {
    Object.assign(this.#entry(), fields);
  }

  get id() {
    return this.#id;
  }

  get typename() {
    return "Layer";
  }

  get name() {
    return this.#entry().name;
  }

  set name(value) {
    enqueue("Layer.name", { _obj: "set", _target: layerRef(this.#id), to: { _obj: "layer", name: String(value) } });
    this.#patch({ name: String(value) });
  }

  get visible() {
    return this.#entry().visible;
  }

  set visible(value) {
    enqueue("Layer.visible", { _obj: value ? "show" : "hide", _target: layerRef(this.#id) });
    this.#patch({ visible: Boolean(value) });
  }

  get opacity() {
    return this.#entry().opacity;
  }

  set opacity(value) {
    enqueue("Layer.opacity", { _obj: "set", _target: layerRef(this.#id), to: { _obj: "layer", opacity: { _unit: "percentUnit", _value: Number(value) } } });
    this.#patch({ opacity: Number(value) });
  }

  get kind() {
    return this.#entry().kind;
  }

  get bounds() {
    const [left, top, width, height] = this.#entry().bounds ?? [0, 0, 0, 0];
    return { left, top, right: left + width, bottom: top + height, width, height };
  }

  get parent() {
    const parent = this.#entry().parent;
    return parent === null ? null : layer(parent);
  }

  get layers() {
    return state.snapshot.layers.filter((entry) => entry.parent === this.#id).map((entry) => layer(entry.id));
  }

  async delete() {
    await run("Layer.delete", [{ _obj: "delete", _target: layerRef(this.#id) }]);
  }

  async duplicate() {
    const [made] = await run("Layer.duplicate", [{ _obj: "duplicate", _target: layerRef(this.#id) }]);
    return layer(made.layerID);
  }

  async translate(horizontal, vertical) {
    await run("Layer.translate", [{ _obj: "move", _target: layerRef(this.#id), to: { _obj: "offset", horizontal: { _unit: "pixelsUnit", _value: Number(horizontal) }, vertical: { _unit: "pixelsUnit", _value: Number(vertical) } } }]);
  }

  async applyGaussianBlur(radius) {
    await run("Layer.applyGaussianBlur", [{ _obj: "select", _target: layerRef(this.#id) }, { _obj: "gaussianBlur", radius: { _unit: "pixelsUnit", _value: Number(radius) } }]);
  }
}

const layer = (id) => guard("Layer", new Layer(id));

const selection = guard("Selection", {
  selectAll: () => run("Selection.selectAll", [{ _obj: "set", _target: [{ _ref: "channel", _property: "selection" }], to: { _enum: "ordinal", _value: "allEnum" } }]),
  deselect: () => run("Selection.deselect", [{ _obj: "set", _target: [{ _ref: "channel", _property: "selection" }], to: { _enum: "ordinal", _value: "none" } }]),
  inverse: () => run("Selection.inverse", [{ _obj: "inverse" }]),
  selectRectangle: ({ top, left, bottom, right }) =>
    run("Selection.selectRectangle", [{ _obj: "set", _target: [{ _ref: "channel", _property: "selection" }], to: { _obj: "rectangle", top, left, bottom, right } }]),
});

class Document {
  #id;

  constructor(id) {
    this.#id = id;
  }

  #listed() {
    const hit = state.snapshot.documents.find((doc) => doc.id === this.#id);
    if (!hit) throw new Error(`the document ${this.#id} is closed`);
    return hit;
  }

  #active(what) {
    const info = state.snapshot.info;
    if (!info || info.id !== this.#id) throw new UnsupportedError(`Document.${what} of a document that is not active`);
    return info;
  }

  get id() {
    return this.#id;
  }

  get typename() {
    return "Document";
  }

  get title() {
    return this.#listed().name;
  }

  get name() {
    return this.#listed().name;
  }

  get width() {
    return this.#listed().width;
  }

  get height() {
    return this.#listed().height;
  }

  get resolution() {
    return this.#active("resolution").resolution;
  }

  get layers() {
    this.#active("layers");
    return state.snapshot.layers.filter((entry) => entry.parent === null).map((entry) => layer(entry.id));
  }

  get activeLayers() {
    const info = this.#active("activeLayers");
    return info.active_layer === null || info.active_layer === undefined ? [] : [layer(info.active_layer)];
  }

  get selection() {
    this.#active("selection");
    return selection;
  }

  async createLayer(options = {}) {
    this.#active("createLayer");
    const using = { _obj: "layer", name: options.name, opacity: options.opacity === undefined ? undefined : { _unit: "percentUnit", _value: Number(options.opacity) } };
    const [made] = await run("Document.createLayer", [{ _obj: "make", _target: [{ _ref: "layer" }], using }]);
    return layer(made.layerID);
  }

  async flatten() {
    this.#active("flatten");
    await run("Document.flatten", [{ _obj: "flattenImage" }]);
  }

  async closeWithoutSaving() {
    const steps = state.snapshot.info && state.snapshot.info.id === this.#id ? [] : [{ _obj: "select", _target: [{ _ref: "document", _id: this.#id }] }];
    await run("Document.closeWithoutSaving", [...steps, { _obj: "close", saving: { _enum: "yesNo", _value: "no" } }]);
  }
}

const document = (id) => guard("Document", new Document(id));

export const app = guard("app", {
  get documents() {
    return state.snapshot.documents.map((doc) => document(doc.id));
  },
  get activeDocument() {
    return state.snapshot.info ? document(state.snapshot.info.id) : null;
  },
  async createDocument(options = {}) {
    const fields = { _obj: "document", name: options.name, width: options.width, height: options.height, resolution: options.resolution };
    await run("app.createDocument", [{ _obj: "make", _target: [{ _ref: "document" }], new: fields }]);
    return app.activeDocument;
  },
});

export const core = guard("core", {
  async executeAsModal(target, options = {}) {
    if (typeof target !== "function") throw new TypeError("executeAsModal takes a function");
    state.modal++;
    try {
      await refresh();
      const context = {
        isCancelled: false,
        reportProgress: () => {},
        hostControl: { suspendHistory: async () => 1, resumeHistory: async () => {}, registerAutoCloseDocument: async () => {}, unregisterAutoCloseDocument: async () => {} },
      };
      const value = await target(context, options.descriptor);
      await flush();
      return value;
    } finally {
      state.queue.length = 0;
      state.modal--;
    }
  },
});

export const action = guard("action", { batchPlay });

const boundsOf = (source, info) => {
  if (!source) return { left: 0, top: 0, right: info.width, bottom: info.height };
  const right = source.right ?? source.left + source.width;
  const bottom = source.bottom ?? source.top + source.height;
  return { left: source.left, top: source.top, right, bottom };
};

const LEASED = Symbol("uxp.leased");

const leasedImage = (lease, view, componentSize) => {
  const [, Typed] = FORMATS[componentSize];
  const per = Typed.BYTES_PER_ELEMENT * 4;
  if (view.stride !== view.width * per) throw new UnsupportedError("a leased image with padded rows");
  return guard("PhotoshopImageData", {
    [LEASED]: { lease, view },
    width: view.width,
    height: view.height,
    colorSpace: "RGB",
    colorProfile: "",
    hasAlpha: true,
    components: 4,
    componentSize,
    pixelFormat: "RGBA",
    isChunky: true,
    type: "image/uncompressed",
    getData: async () => new Typed(view.buffer, 0, view.width * view.height * 4),
    dispose: () => {},
  });
};

export const imaging = guard("imaging", {
  async getPixels(options = {}) {
    if (!state.snapshot.info) await refresh();
    const info = state.snapshot.info;
    if (!info) throw new Error("imaging.getPixels needs an open document");
    if (options.documentID !== undefined && options.documentID !== info.id) throw new UnsupportedError("imaging.getPixels of a document that is not active");
    if (options.targetSize) throw new UnsupportedError("imaging.getPixels with targetSize");
    const componentSize = options.componentSize ?? 8;
    if (!(componentSize in FORMATS)) throw new RangeError(`componentSize must be 8, 16 or 32, not ${componentSize}`);
    const bounds = boundsOf(options.sourceBounds, info);
    const region = {
      target: options.layerID === undefined ? "composite" : String(options.layerID),
      x: bounds.left,
      y: bounds.top,
      width: bounds.right - bounds.left,
      height: bounds.bottom - bounds.top,
      format: FORMATS[componentSize][0],
    };
    const reply = await ask("pixels.read", region);
    if (!reply || typeof reply.lease !== "number") throw new Error("pixels.read did not lend a buffer");
    return { imageData: leasedImage(reply.lease, host().lease(reply.lease), componentSize), sourceBounds: bounds, level: 0 };
  },
  async putPixels(options = {}) {
    needModal("imaging.putPixels");
    const leased = options.imageData && options.imageData[LEASED];
    if (!leased) throw new UnsupportedError("imaging.putPixels with image data that was not read through imaging.getPixels");
    const at = options.targetBounds ?? { left: 0, top: 0 };
    await flush();
    await ask("pixels.write", {
      target: options.layerID === undefined ? "active" : String(options.layerID),
      x: at.left,
      y: at.top,
      width: leased.view.width,
      height: leased.view.height,
      format: FORMATS[options.imageData.componentSize][0],
      lease: leased.lease,
    });
  },
});

export const constants = Object.freeze({
  SaveOptions: Object.freeze({ DONOTSAVECHANGES: "doNotSaveChanges", SAVECHANGES: "saveChanges" }),
});
