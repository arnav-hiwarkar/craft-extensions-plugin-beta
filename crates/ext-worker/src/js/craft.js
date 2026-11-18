(host) => {
  const apply = Reflect.apply;
  const defineProperty = Object.defineProperty;
  const lent = new WeakSet();
  const lend = WeakSet.prototype.add;
  const leased = WeakSet.prototype.has;
  for (const name of ["transfer", "transferToFixedLength", "transferToImmutable"]) {
    const original = ArrayBuffer.prototype[name];
    if (typeof original !== "function") continue;
    const guarded = {
      [name](...args) {
        if (apply(leased, lent, [this])) throw new TypeError(`a leased buffer cannot be moved by ${name}; copy it with slice`);
        return apply(original, this, args);
      },
    }[name];
    defineProperty(ArrayBuffer.prototype, name, { value: guarded, writable: false, enumerable: false, configurable: false });
  }
  const pending = new Map();
  const listeners = new Map();
  const request = (op, args) =>
    new Promise((resolve, reject) => {
      pending.set(host.send(String(op), args === undefined ? null : args), { resolve, reject });
    });
  const show = (part) => {
    if (typeof part === "string") return part;
    if (part instanceof Error) return part.stack ? `${part}\n${part.stack}` : String(part);
    try {
      const json = JSON.stringify(part);
      return json === undefined ? String(part) : json;
    } catch {
      return String(part);
    }
  };
  const log = (level, parts) => host.log(level, parts.map(show).join(" "));
  const run = (handler, payload) => {
    try {
      return handler(payload);
    } catch (error) {
      return Promise.reject(error);
    }
  };
  const craft = Object.freeze({
    call: (op, args) => request(op, args),
    batch: (steps) => request("app.batch", { steps }),
    app: Object.freeze({
      run: (id, args) => request("app.run", args === undefined ? { id } : { id, args }),
    }),
    on(name, handler) {
      if (typeof handler !== "function") throw new TypeError("craft.on needs a function");
      const key = String(name);
      if (!listeners.has(key)) listeners.set(key, new Set());
      const set = listeners.get(key);
      const entry = (payload) => handler(payload);
      set.add(entry);
      return () => set.delete(entry);
    },
    log: (level, ...parts) => log(level, parts),
    lease(id) {
      const view = host.lease(id);
      apply(lend, lent, [view.buffer]);
      return view;
    },
  });
  const console = Object.freeze({
    log: (...parts) => log("info", parts),
    info: (...parts) => log("info", parts),
    warn: (...parts) => log("warn", parts),
    error: (...parts) => log("error", parts),
    debug: (...parts) => log("debug", parts),
  });
  Object.defineProperty(globalThis, "craft", { value: craft, enumerable: true });
  Object.defineProperty(globalThis, "console", { value: console, enumerable: true, writable: true, configurable: true });
  return Object.freeze({
    settle(id, ok, value) {
      const waiting = pending.get(id);
      if (!waiting) return;
      pending.delete(id);
      if (ok) waiting.resolve(value);
      else waiting.reject(Object.assign(new Error(value.message), { code: value.code }));
    },
    forget() {
      pending.clear();
    },
    emit(name, payload) {
      const set = listeners.get(name);
      return Promise.all(set ? [...set].map((handler) => run(handler, payload)) : []).then(() => null);
    },
    invoke(handler, args) {
      return Promise.resolve(run(handler, args));
    },
  });
};
