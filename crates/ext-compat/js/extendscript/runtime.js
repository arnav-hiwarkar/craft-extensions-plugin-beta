import { files, utf8 } from "craft:extendscript/files";
import { UnitValue } from "craft:extendscript/units";
import { XML, XMLList } from "craft:extendscript/xml";
import { scriptui } from "craft:scriptui";

const RealDate = Date;
const DIRECTIVE = /^\s*(?:#|\/\/@)(include|includepath|target|targetengine|strict|script|engine)\b[ \t]*(.*?)[ \t;]*$/;
const MAX_INCLUDE_DEPTH = 32;
const MAX_REPLAYED = 1_000_000;
const MAX_BYTES = 64 * 1024 * 1024;
const SUSPEND = Object.freeze({ suspended: true });
const MISSING = Symbol("missing");
const IDENTIFIER = /^[\p{ID_Start}$_][\p{ID_Continue}$\u200c\u200d]*$/u;

const blocker = new Proxy(Object.create(null), {
  has: (_, name) => name !== "eval",
  get: (_, name) => (name === Symbol.unscopables ? undefined : MISSING),
});

const enclose = Function(
  "with (arguments[0]) return function () { arguments[1](function () { return eval(arguments[0]); }, function () { eval(arguments[0] + ' = arguments[1]'); }); with (arguments[0]) return eval(arguments[2]); };",
)(blocker);

const bindable = (name) => {
  if (typeof name !== "string" || name === "eval" || name === "arguments" || !IDENTIFIER.test(name)) return false;
  try {
    Function(name, "");
    return true;
  } catch {
    return false;
  }
};

export const isJsxbin = (text) => /^﻿?\s*@JSXBIN@/.test(String(text));

const message = (error) => (error instanceof Error ? `${error.name}: ${error.message}` : String(error));

const keyOf = (op, args) => `${op} ${JSON.stringify(args, (_, value) => (value instanceof Uint8Array ? `bytes:${value.length}` : value))}`;

const folderOf = (path) => {
  const cut = path.lastIndexOf("/");
  return cut <= 0 ? (path.startsWith("/") ? "/" : "~") : path.slice(0, cut);
};

const pathsAt = (dir) => files({ cwd: () => dir, step: () => ({ ok: false, value: null }) }).normalize;

async function expand(text, path, read, includePaths, depth) {
  if (isJsxbin(text)) throw new Error(`${path} is a compiled .jsxbin script, which this runtime cannot decode yet; run its .jsx source`);
  if (depth > MAX_INCLUDE_DEPTH) throw new Error(`#include nests deeper than ${MAX_INCLUDE_DEPTH} files at ${path}`);
  const resolve = pathsAt(folderOf(path));
  const out = [];
  for (const line of String(text).split(/\r\n|\n|\r/)) {
    const found = DIRECTIVE.exec(line);
    if (!found) {
      out.push(line);
      continue;
    }
    const argument = found[2].replace(/^(["'])(.*)\1$/, "$2");
    if (found[1] === "includepath") {
      includePaths.push(...argument.split(";").filter(Boolean).map((dir) => resolve(dir)));
      out.push("");
    } else if (found[1] === "include") {
      const candidates = argument.startsWith("/") || argument.startsWith("~") ? [resolve(argument)] : [resolve(argument), ...includePaths.map((dir) => pathsAt(dir)(argument))];
      let included = null;
      for (const candidate of candidates) {
        const body = await Promise.resolve()
          .then(() => read(candidate))
          .catch(() => null);
        if (body !== null) {
          included = await expand(body, candidate, read, includePaths, depth + 1);
          break;
        }
      }
      if (included === null) throw new Error(`#include ${argument} was not found from ${path}`);
      out.push(included);
    } else {
      out.push("");
    }
  }
  return out.join("\n");
}

const localize = (text, ...args) => {
  let chosen = text;
  if (text && typeof text === "object") chosen = text.en ?? text.en_US ?? Object.values(text)[0] ?? "";
  return String(chosen).replace(/%(\d+)/g, (whole, n) => (args[n - 1] === undefined ? whole : String(args[n - 1])));
};

function globalScope(provided) {
  const store = Object.create(null);
  const frames = [];
  const declared = (frame, name) => {
    let known = frame.known.get(name);
    if (known === undefined) {
      known = bindable(name) && frame.read(name) !== MISSING;
      frame.known.set(name, known);
    }
    return known;
  };
  const owner = (name, except) => frames.find((frame) => frame !== except && declared(frame, name));
  const lookup = (name, except) => {
    if (name in store) return store[name];
    const frame = owner(name, except);
    if (frame) return frame.read(name);
    if (Object.prototype.hasOwnProperty.call(provided, name)) return provided[name];
    return globalThis[name];
  };
  const assign = (name, value, except) => {
    const frame = name in store ? undefined : owner(name, except);
    if (frame) frame.write(name, value);
    else store[name] = value;
    return true;
  };
  const visible = (name) => name in store || owner(name, null) !== undefined || Object.prototype.hasOwnProperty.call(provided, name);
  const names = () => [...Object.keys(store), ...frames.flatMap((frame) => [...frame.known].filter(([, yes]) => yes).map(([name]) => name))];
  const global = new Proxy(Object.create(null), {
    has: (_, name) => typeof name === "string" && visible(name),
    get: (_, name) => (typeof name === "string" ? lookup(name, null) : undefined),
    set: (_, name, value) => typeof name === "string" && assign(name, value, null),
    deleteProperty: (_, name) => delete store[name],
    ownKeys: () => [...new Set(names())],
    getOwnPropertyDescriptor: (_, name) => (typeof name === "string" && visible(name) ? { value: lookup(name, null), writable: true, enumerable: true, configurable: true } : undefined),
  });
  const evaluate = (text, self) => {
    const frame = { known: new Map(), read: null, write: null };
    const scope = new Proxy(Object.create(null), {
      has: (_, name) => typeof name === "string" && name !== "eval" && name !== "arguments" && !declared(frame, name),
      get: (_, name) => (typeof name === "string" ? lookup(name, frame) : undefined),
      set: (_, name, value) => typeof name === "string" && assign(name, value, frame),
      deleteProperty: (_, name) => delete store[name],
    });
    const install = (read, write) => {
      frame.read = read;
      frame.write = write;
      frames.push(frame);
    };
    return enclose.call(self, scope, install, String(text));
  };
  return { global, evaluate };
}

function environment(io, options, path) {
  const disk = files(io);
  const ui = scriptui(io, options.surface ?? "script");
  const clock = () => io.local(() => RealDate.now());
  class ScriptDate extends RealDate {
    constructor(...args) {
      if (args.length === 0) super(clock());
      else super(...args);
    }
    static now() {
      return clock();
    }
  }
  const DateType = new Proxy(ScriptDate, { apply: () => new ScriptDate().toString() });
  const math = Object.create(Math, { random: { value: () => io.local(() => Math.random()) } });
  let timer = null;
  const $ = {
    version: "4.5.5",
    build: "craft",
    buildDate: new RealDate(0),
    engineName: options.engine ?? "main",
    os: "Macintosh OS",
    locale: "en_US",
    language: "en",
    decimalPoint: ".",
    level: 0,
    flags: 0,
    strict: false,
    stack: "",
    line: 0,
    error: null,
    fileName: path,
    includePath: folderOf(path),
    screens: [{ left: 0, top: 0, right: 1920, bottom: 1080, primary: true }],
    write: (...parts) => {
      io.output += parts.map(String).join("");
    },
    writeln: (...parts) => {
      io.output += `${parts.map(String).join("")}\n`;
    },
    sleep: () => {},
    bp: () => {},
    gc: () => {},
    summary: () => "",
    getenv: () => null,
    setenv: () => {},
    colorPicker: () => -1,
    localize,
    evalFile(file) {
      const target = file instanceof disk.File ? file.fsName : disk.normalize(file);
      const reply = io.step("fs.read", { path: target });
      if (!reply.ok) throw new Error(`$.evalFile cannot read ${target}: ${reply.value && reply.value.message}`);
      const text = typeof reply.value === "string" ? reply.value : utf8.decode(reply.value);
      if (isJsxbin(text)) throw new Error(`${target} is a compiled .jsxbin script, which this runtime cannot decode yet; run its .jsx source`);
      return scope.evaluate(text, self);
    },
    toString: () => "[object $]",
  };
  Object.defineProperty($, "hiresTimer", {
    get: () => {
      const now = clock();
      const elapsed = timer === null ? 0 : (now - timer) * 1000;
      timer = now;
      return elapsed;
    },
  });
  const globals = {
    $,
    File: disk.File,
    Folder: disk.Folder,
    UnitValue,
    XML,
    XMLList,
    Window: ui.Window,
    Panel: ui.Panel,
    ScriptUI: ui.ScriptUI,
    alert: (text, title) => ui.Window.alert(text, title),
    confirm: (text, noAsDefault, title) => ui.Window.confirm(text, noAsDefault, title),
    prompt: (text, preset, title) => ui.Window.prompt(text, preset, title),
    localize,
    isValid: (value) => value !== null && value !== undefined,
    write: $.write,
    writeln: $.writeln,
    Date: DateType,
    Math: math,
  };
  Object.assign(globals, typeof options.globals === "function" ? options.globals({ step: io.step, local: io.local }) : {});
  const scope = globalScope(globals);
  const self = options.dock ? ui.dock(options.dock.title) : scope.global;
  $.global = scope.global;
  return { disk, ui, run: (text) => scope.evaluate(text, self) };
}

const plain = (value) => {
  if (value === undefined || value === null || typeof value === "number" || typeof value === "boolean" || typeof value === "string") return value;
  return String(value);
};

const sizeOf = (value) => {
  if (value === null || value === undefined) return 0;
  if (typeof value === "string") return value.length * 2;
  if (value instanceof Uint8Array || value instanceof ArrayBuffer) return value.byteLength;
  return JSON.stringify(value).length * 2;
};

export function session(source, options = {}) {
  const call = options.call ?? ((op, args) => globalThis.craft.call(op, args));
  const path = pathsAt("~")(options.path ?? "~/untitled.jsx");
  const read =
    options.read ??
    (async (file) => {
      const value = await call("fs.read", { path: file });
      return typeof value === "string" ? value : utf8.decode(value instanceof Uint8Array ? value : new Uint8Array(value));
    });
  const journal = [];
  const pending = [];
  let bytes = 0;
  let replayed = 0;
  let text = null;
  let state = "new";
  let live = null;
  let queue = Promise.resolve();

  const weigh = (entry) => sizeOf(entry.value) + (entry.key ? entry.key.length * 2 : 0);
  const record = (entry) => {
    journal.push(entry);
    bytes += weigh(entry);
  };

  const serve = (op, args) =>
    Promise.resolve()
      .then(() => call(op, args))
      .then(
        (value) => ({ ok: true, value }),
        (error) => ({ ok: false, value: { code: error && error.code !== undefined ? error.code : -7, message: error && error.message !== undefined ? error.message : String(error) } }),
      );

  const track = () => {
    const io = { cursor: 0, want: null, diverged: false, output: "", errors: [], dir: folderOf(path) };
    const halt = () => {
      throw SUSPEND;
    };
    io.diverge = () => {
      io.diverged = true;
      throw new Error("the script took a different path when replayed; ExtendScript sessions must be deterministic");
    };
    io.halted = () => io.want !== null || io.diverged;
    io.cwd = () => io.dir;
    io.chdir = (dir) => {
      io.dir = dir;
    };
    io.report = (error) => io.errors.push(message(error));
    io.step = (op, args) => {
      if (io.halted()) halt();
      const key = keyOf(op, args);
      const entry = journal[io.cursor];
      if (entry === undefined) {
        io.want = { op, args, key };
        halt();
      }
      if (entry.kind !== "call" || entry.key !== key) io.diverge();
      io.cursor++;
      return { ok: entry.ok, value: entry.value };
    };
    io.post = (op, args) => {
      if (io.halted()) halt();
      if (journal[io.cursor] === undefined) {
        pending.push({ index: journal.length, op, args });
        record({ kind: "call", key: keyOf(op, args), ok: true, value: null });
      }
      return io.step(op, args);
    };
    io.local = (make) => {
      if (io.halted()) halt();
      const entry = journal[io.cursor];
      if (entry === undefined) record({ kind: "local", value: make() });
      else if (entry.kind !== "local") io.diverge();
      return journal[io.cursor++].value;
    };
    io.next = () => {
      if (io.halted()) halt();
      const entry = journal[io.cursor];
      if (entry === undefined) {
        io.want = { event: true };
        halt();
      }
      if (entry.kind !== "event") io.diverge();
      io.cursor++;
      return entry.event;
    };
    return io;
  };

  const attempt = () => {
    const io = track();
    const env = environment(io, options, path);
    const run = { io, env, value: undefined, failed: false };
    try {
      run.value = env.run(text);
      env.disk.closeAll();
      env.ui.finish();
      while (io.cursor < journal.length) {
        const entry = journal[io.cursor];
        if (entry.kind !== "event") io.diverge();
        io.cursor++;
        env.ui.dispatch(entry.event);
        env.disk.closeAll();
      }
    } catch (error) {
      if (io.want === null || io.diverged) {
        run.failed = true;
        if (error !== SUSPEND) io.report(error);
      }
    }
    if (io.diverged) {
      run.failed = true;
      io.want = null;
    }
    return run;
  };

  const flush = async () => {
    while (pending.length > 0) {
      const { index, op, args } = pending.shift();
      const reply = await serve(op, args);
      if (!reply.ok) {
        journal[index] = { kind: "call", key: journal[index].key, ...reply };
        journal.length = index + 1;
        pending.length = 0;
        bytes = journal.reduce((sum, entry) => sum + weigh(entry), 0);
        return false;
      }
    }
    return true;
  };

  const report = (run) => {
    const windows = run.env.ui.open();
    const waiting = !run.failed && (run.io.want !== null || windows.length > 0);
    state = waiting ? "waiting" : "done";
    live = waiting ? run : null;
    return { state, output: run.io.output, value: run.failed || waiting ? undefined : plain(run.value), errors: run.io.errors, windows };
  };

  const overflow = () => replayed > MAX_REPLAYED || bytes > MAX_BYTES;

  const stop = async (last) => {
    const windows = last ? last.env.ui.open() : [];
    const output = last ? last.io.output : "";
    live = null;
    state = "done";
    pending.length = 0;
    for (const surface of windows) await serve("ui.close", { surface });
    return { state, output, value: undefined, errors: [`Error: the ExtendScript session was stopped: it waited on the host so often that replaying it passed ${MAX_REPLAYED} recorded steps, or it recorded more than ${MAX_BYTES / 1024 / 1024} MiB of host data`], windows: [] };
  };

  const advance = async () => {
    let last = live;
    for (;;) {
      if (overflow()) return stop(last);
      replayed += journal.length;
      const run = attempt();
      last = run;
      if (!(await flush())) continue;
      const want = run.io.want;
      if (want !== null && want.op) {
        record({ kind: "call", key: want.key, ...(await serve(want.op, want.args)) });
        continue;
      }
      return report(run);
    }
  };

  const deliver = async (event) => {
    const run = live;
    const { io, env } = run;
    const blocked = io.want !== null;
    const before = env.ui.open();
    record({ kind: "event", event });
    io.want = null;
    io.cursor = journal.length;
    let escaped = false;
    try {
      env.ui.dispatch(event);
      if (!blocked) env.disk.closeAll();
    } catch (error) {
      escaped = error !== SUSPEND;
    }
    const closed = before.some((surface) => !env.ui.open().includes(surface));
    if (escaped || io.want !== null || (blocked && closed)) return advance();
    if (!(await flush())) return advance();
    if (blocked) io.want = { event: true };
    return report(run);
  };

  const serial = (work) => {
    const next = queue.then(work);
    queue = next.catch(() => {});
    return next;
  };

  return Object.freeze({
    run: () =>
      serial(async () => {
        if (state !== "new") throw new Error("this ExtendScript session has already run");
        try {
          text = await expand(String(source), path, read, [], 0);
        } catch (error) {
          state = "done";
          return { state, output: "", value: undefined, errors: [message(error)], windows: [] };
        }
        return advance();
      }),
    dispatch: (event) =>
      serial(() => {
        if (state !== "waiting") throw new Error("no ExtendScript window is waiting for events");
        if (overflow()) return stop(live);
        return deliver(event);
      }),
    get state() {
      return state;
    },
  });
}

export async function run(source, options = {}) {
  return session(source, options).run();
}
