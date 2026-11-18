const host = () => {
  const craft = globalThis.craft;
  if (!craft || typeof craft.call !== "function") {
    throw new Error("@craft/plugin runs inside the Craft plugin worker, which provides globalThis.craft");
  }
  return craft;
};

export class Step {
  #index;
  constructor(index) {
    this.#index = index;
  }
  get index() {
    return this.#index;
  }
  value() {
    return { $step: this.#index };
  }
  at(path) {
    return { $step: this.#index, path: String(path) };
  }
}

const plain = (value) => {
  if (value instanceof Step) return value.value();
  if (Array.isArray(value)) return value.map(plain);
  if (value !== null && typeof value === "object" && Object.getPrototypeOf(value) === Object.prototype) {
    return Object.fromEntries(Object.entries(value).map(([key, inner]) => [key, plain(inner)]));
  }
  return value;
};

export const call = (op, args) => host().call(String(op), args === undefined ? null : plain(args));

export const log = (level, ...parts) => host().log(level, ...parts);

export const lease = (id) => host().lease(id);

export class Batch {
  #steps = [];
  run(id, args) {
    return this.op("app.run", { id: String(id), args: args === undefined ? null : args });
  }
  op(op, args) {
    this.#steps.push({ op: String(op), args: args === undefined ? null : plain(args) });
    return new Step(this.#steps.length - 1);
  }
  get steps() {
    return this.#steps.map((step) => ({ ...step }));
  }
  commit() {
    return call("app.batch", { steps: this.#steps });
  }
}

export const app = Object.freeze({
  run: (id, args) => call("app.run", args === undefined || args === null ? { id: String(id) } : { id: String(id), args }),
  batch: () => new Batch(),
  commands: () => call("app.commands"),
  describe: (id) => call("app.describe", { id: String(id) }),
});

const names = (list) => ({ names: [...list].map(String) });

export const events = Object.freeze({
  subscribe: (list) => call("events.subscribe", names(list)).then(() => undefined),
  unsubscribe: (list) => call("events.unsubscribe", names(list)).then(() => undefined),
  async on(name, handler) {
    const local = host().on(String(name), handler);
    await events.subscribe([name]);
    return () => {
      local();
      return events.unsubscribe([name]);
    };
  },
});

export const verdict = Object.freeze({
  continue: () => ({ continue: true }),
  rewrite: (args) => ({ rewrite: plain(args) }),
  cancel: (reason) => ({ cancel: String(reason) }),
});

export const hooks = Object.freeze({
  async on(name, handler) {
    const hook = String(name);
    const local = host().on("hook", async (fired) => {
      if (!fired || fired.hook !== hook) return;
      const answer = await handler(fired.payload);
      await call("hooks.answer", { call: fired.call, verdict: answer === undefined ? verdict.continue() : answer });
    });
    await call("hooks.register", { hook });
    return () => {
      local();
      return call("hooks.unregister", { hook });
    };
  },
});

const node = (type, fields) => ({ type, ...fields });

export const ui = Object.freeze({
  dock: (key, title, options = {}) => ({ surface: "dock", key, title, ...options }),
  window: (key, title, options = {}) => ({ surface: "window", key, title, ...options }),
  overlay: (key, target) => ({ surface: "overlay", key, target }),
  tool: (key, label, icon, options = {}) => ({ surface: "tool", key, label, icon, ...options }),
  show: (surface, rev, tree) => call("ui.show", { surface, rev, tree }),
  update: (key, rev, tree) => call("ui.update", { surface: key, rev, tree }),
  close: (key) => call("ui.close", { surface: key }),
  column: (children) => node("column", { children }),
  row: (children) => node("row", { children }),
  label: (text) => node("label", { text: String(text) }),
  button: (id, label) => node("button", { id, label }),
  curveEditor: (id, label, points) => node("curve-editor", { id, label, points }),
  gradientEditor: (id, label, stops) => node("gradient-editor", { id, label, stops }),
  colorWheel: (id, label, rgba) => node("color-wheel", { id, label, rgba }),
  imageView: (id, label, leaseId, width, height) => node("image-view", { id, label, lease: leaseId, width, height }),
  tree: (id, label, items) => node("tree", { id, label, items }),
  treeItem: (key, label, children = []) => (children.length ? { key, label, children } : { key, label }),
  split: (id, axis, ratio, first, second) => node("split", { id, axis, ratio, first, second }),
});

class Model {
  #handle;
  constructor(reply) {
    this.#handle = reply.model;
    this.inputs = reply.inputs;
    this.outputs = reply.outputs;
    Object.freeze(this);
  }
  get handle() {
    return this.#handle;
  }
  run(image, { layout, output } = {}) {
    const args = { model: this.#handle, image };
    if (layout !== undefined) args.layout = layout;
    if (output !== undefined) args.output = output;
    return call("nn.run", args);
  }
  unload() {
    return call("nn.unload", { model: this.#handle }).then(() => undefined);
  }
}

export const nn = Object.freeze({
  async load(model, { sha256 } = {}) {
    const args = { model: typeof model === "string" ? { path: model } : model };
    if (sha256 !== undefined) args.sha256 = String(sha256);
    return new Model(await call("nn.load", args));
  },
});

export const kernels = Object.freeze({
  run: (name, args) => call(`kernel.${name}`, args),
});

export const gpu = Object.freeze({
  effect({ wgsl, entry, workgroup = [8, 8, 1], params = [] }) {
    if (typeof wgsl !== "string" || wgsl.trim() === "") throw new TypeError("the GPU effect has no WGSL source");
    if (typeof entry !== "string" || entry === "") throw new TypeError("the GPU effect names no entry point");
    if (workgroup.length !== 3 || workgroup.some((n) => !Number.isInteger(n) || n <= 0)) throw new TypeError("a workgroup size of 0 runs nothing");
    return Object.freeze({ wgsl, entry, workgroup: [...workgroup], params: params.map(String) });
  },
});

export default Object.freeze({ app, call, events, gpu, hooks, kernels, lease, log, nn, ui, verdict });
