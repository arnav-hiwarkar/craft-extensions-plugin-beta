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

const held = (family) => {
  let names = new Set();
  let tail = Promise.resolve();
  const change = (edit) => {
    const run = tail.then(async () => {
      const next = edit(new Set(names));
      if (next.size === 0) await call(`${family}.unsubscribe`, {});
      else await call(`${family}.subscribe`, { names: [...next].sort() });
      names = next;
    });
    tail = run.catch(() => undefined);
    return run;
  };
  return Object.freeze({
    add: (list) =>
      change((next) => {
        for (const name of list) next.add(String(name));
        return next;
      }),
    remove: (list) =>
      change((next) => {
        for (const name of list) next.delete(String(name));
        return next;
      }),
    names: () => [...names].sort(),
  });
};

const subscribedEvents = held("events");
const handlers = new Map();
let listening = false;

const deliver = (frame) => {
  const list = frame && Array.isArray(frame.events) ? frame.events : [];
  return Promise.all(list.flatMap(({ name, payload }) => [...(handlers.get(name) ?? [])].map((handler) => handler(payload))));
};

export const events = Object.freeze({
  subscribe: (list) => subscribedEvents.add(list),
  unsubscribe: (list) => subscribedEvents.remove(list),
  subscribed: () => subscribedEvents.names(),
  deliver,
  async on(name, handler) {
    const key = String(name);
    if (!listening) {
      host().on("events", deliver);
      listening = true;
    }
    if (!handlers.has(key)) handlers.set(key, new Set());
    const set = handlers.get(key);
    const entry = (payload) => handler(payload);
    set.add(entry);
    try {
      await subscribedEvents.add([key]);
    } catch (error) {
      set.delete(entry);
      throw error;
    }
    return () => {
      set.delete(entry);
      return set.size === 0 ? subscribedEvents.remove([key]) : Promise.resolve();
    };
  },
});

export const verdict = Object.freeze({
  continue: () => ({}),
  rewrite: (args, id) => (id === undefined ? { args: plain(args) } : { id: String(id), args: plain(args) }),
  cancel: (reason) => ({ cancel: true, reason: String(reason) }),
});

const POINTS = Object.freeze(["before-command", "after-command", "before-save", "before-export"]);
const subscribedHooks = held("hooks");

const fired = (value) => {
  const hook = value && value.kind === "hook" ? value.payload : value;
  if (!hook || !POINTS.includes(hook.hook)) throw new TypeError("this action is not a Craft hook");
  if (hook.hook !== "before-command") return { hook: hook.hook, payload: hook.payload ?? null };
  if (typeof hook.command !== "string") throw new TypeError("a before-command hook names no command");
  return { hook: hook.hook, command: hook.command, args: hook.args ?? null };
};

export const hooks = Object.freeze({
  points: POINTS,
  subscribe: (list) => subscribedHooks.add(list),
  unsubscribe: (list) => subscribedHooks.remove(list),
  subscribed: () => subscribedHooks.names(),
  handle(handler) {
    if (typeof handler !== "function") throw new TypeError("hooks.handle needs a function");
    return async (value) => {
      const answer = await handler(fired(value));
      return answer === undefined ? verdict.continue() : answer;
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
