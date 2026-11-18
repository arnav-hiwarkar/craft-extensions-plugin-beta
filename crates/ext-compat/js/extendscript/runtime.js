import { files, utf8 } from "craft:extendscript/files";
import { UnitValue } from "craft:extendscript/units";
import { XML, XMLList } from "craft:extendscript/xml";
import { scriptui } from "craft:scriptui";

const RealDate = Date;
const DIRECTIVE = /^\s*(?:#|\/\/@)(include|includepath|target|targetengine|strict|script|engine)\b[ \t]*(.*?)[ \t;]*$/;
const MAX_INCLUDE_DEPTH = 32;
const SUSPEND = Object.freeze({ suspended: true });
const NAMES = ["$", "File", "Folder", "UnitValue", "XML", "XMLList", "Window", "Panel", "ScriptUI", "alert", "confirm", "prompt", "localize", "isValid", "write", "writeln", "Date", "Math"];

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
  const evaluate = (text, self) => {
    const run = Function(...NAMES, ...Object.keys(extra), `return eval(arguments[${NAMES.length + Object.keys(extra).length}]);`);
    return run.call(self, ...NAMES.map((name) => globals[name]), ...Object.values(extra), text);
  };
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
      return evaluate(text, self);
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
  const scope = Object.create(null);
  const self = options.dock ? ui.dock(options.dock.title) : scope;
  $.global = scope;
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
  const extra = typeof options.globals === "function" ? options.globals({ step: io.step, local: io.local }) : {};
  return { disk, ui, self, run: (text) => evaluate(text, self) };
}

const plain = (value) => {
  if (value === undefined || value === null || typeof value === "number" || typeof value === "boolean" || typeof value === "string") return value;
  return String(value);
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
  let text = null;
  let state = "new";
  let queue = Promise.resolve();

  const attempt = () => {
    const io = { cursor: 0, want: null, diverged: false, output: "", errors: [], dir: folderOf(path) };
    const halt = () => {
      throw SUSPEND;
    };
    const diverge = () => {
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
      if (entry.kind !== "call" || entry.key !== key) diverge();
      io.cursor++;
      return { ok: entry.ok, value: entry.value };
    };
    io.local = (make) => {
      if (io.halted()) halt();
      const entry = journal[io.cursor];
      if (entry === undefined) journal.push({ kind: "local", value: make() });
      else if (entry.kind !== "local") diverge();
      return journal[io.cursor++].value;
    };
    io.next = () => {
      if (io.halted()) halt();
      const entry = journal[io.cursor];
      if (entry === undefined) {
        io.want = { event: true };
        halt();
      }
      if (entry.kind !== "event") diverge();
      io.cursor++;
      return entry.event;
    };
    const env = environment(io, options, path);
    let value;
    let failed = false;
    try {
      value = env.run(text);
      env.disk.closeAll();
      env.ui.finish();
      while (io.cursor < journal.length) {
        const entry = journal[io.cursor];
        if (entry.kind !== "event") diverge();
        io.cursor++;
        env.ui.dispatch(entry.event);
        env.disk.closeAll();
      }
    } catch (error) {
      if (io.want === null || io.diverged) {
        failed = true;
        if (error !== SUSPEND) io.report(error);
      }
    }
    if (io.diverged) failed = true;
    return { want: io.diverged ? null : io.want, failed, value, output: io.output, errors: io.errors, open: env.ui.open() };
  };

  const advance = async () => {
    if (text === null) {
      try {
        text = await expand(String(source), path, read, [], 0);
      } catch (error) {
        state = "done";
        return { state, output: "", value: undefined, errors: [message(error)], windows: [] };
      }
    }
    for (;;) {
      const result = attempt();
      if (result.want && result.want.op) {
        const { op, args, key } = result.want;
        const reply = await call(op, args).then(
          (value) => ({ ok: true, value }),
          (error) => ({ ok: false, value: { code: error && error.code !== undefined ? error.code : -7, message: error && error.message !== undefined ? error.message : String(error) } }),
        );
        journal.push({ kind: "call", key, ...reply });
        continue;
      }
      const waiting = !result.failed && (result.want !== null || result.open.length > 0);
      state = waiting ? "waiting" : "done";
      return { state, output: result.output, value: result.failed || waiting ? undefined : plain(result.value), errors: result.errors, windows: result.open };
    }
  };

  const serial = (work) => {
    const next = queue.then(work);
    queue = next.catch(() => {});
    return next;
  };

  return Object.freeze({
    run: () =>
      serial(() => {
        if (state !== "new") throw new Error("this ExtendScript session has already run");
        return advance();
      }),
    dispatch: (event) =>
      serial(() => {
        if (state !== "waiting") throw new Error("no ExtendScript window is waiting for events");
        journal.push({ kind: "event", event });
        return advance();
      }),
    get state() {
      return state;
    },
  });
}

export async function run(source, options = {}) {
  return session(source, options).run();
}
