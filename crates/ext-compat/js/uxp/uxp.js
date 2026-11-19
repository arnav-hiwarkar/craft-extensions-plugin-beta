import * as photoshop from "craft:uxp/photoshop";
import { UnsupportedError } from "craft:ps/descriptors";
import { utf8 } from "craft:extendscript/files";

const host = () => globalThis.craft;

const NOT_FOUND = -3;

const unless = (fallback) => (error) => {
  if (error.code === NOT_FOUND) return fallback;
  throw error;
};

const failure = (op, error) => Object.assign(new Error(`${op}: ${error && error.message !== undefined ? error.message : String(error)}`), { code: error ? error.code : undefined });

const ask = (op, args) =>
  host()
    .call(op, args)
    .catch((error) => {
      throw failure(op, error);
    });

export const formats = Object.freeze({ utf8: "utf8", binary: "binary" });
export const modes = Object.freeze({ readOnly: "readOnly", readWrite: "readWrite" });
export const types = Object.freeze({ file: "file", folder: "folder" });

const join = (folder, name) => {
  if (typeof name !== "string" || name === "" || name === "." || name === ".." || name.includes("/")) throw new TypeError(`${JSON.stringify(name)} is not a file name`);
  return `${folder.replace(/\/+$/, "")}/${name}`;
};

const baseName = (path) => path.slice(path.lastIndexOf("/") + 1);

const bytesOf = async (value) => {
  if (typeof value === "string") return utf8.encode(value);
  if (value instanceof Uint8Array) return value;
  if (value && Array.isArray(value.data)) return Uint8Array.from(value.data);
  if (value && typeof value.lease === "number") return new Uint8Array(host().lease(value.lease).buffer, 0, value.bytes).slice();
  throw new Error("fs.read returned no bytes");
};

class Entry {
  constructor(path) {
    this.nativePath = path;
    this.name = baseName(path);
  }

  get url() {
    return `file://${this.nativePath}`;
  }

  async delete() {
    await ask("fs.remove", { path: this.nativePath });
  }

  async getMetadata() {
    const stat = await ask("fs.stat", { path: this.nativePath });
    return { size: stat.size, dateModified: stat.modified === null ? null : new Date(stat.modified), isFile: !stat.dir, isFolder: stat.dir };
  }

  async moveTo(folder, options = {}) {
    const to = join(folder.nativePath, options.newName ?? this.name);
    await ask("fs.rename", { from: this.nativePath, to });
    this.nativePath = to;
    this.name = baseName(to);
  }

  toString() {
    return this.nativePath;
  }
}

export class File extends Entry {
  get isFile() {
    return true;
  }

  get isFolder() {
    return false;
  }

  async read(options = {}) {
    const bytes = await bytesOf(await ask("fs.read", { path: this.nativePath }));
    return options.format === formats.binary ? bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) : utf8.decode(bytes);
  }

  async write(data, options = {}) {
    let bytes = typeof data === "string" ? utf8.encode(data) : new Uint8Array(data instanceof ArrayBuffer ? data : data.buffer);
    if (options.append) {
      const before = await bytesOf(await ask("fs.read", { path: this.nativePath }).catch(unless("")));
      const joined = new Uint8Array(before.length + bytes.length);
      joined.set(before);
      joined.set(bytes, before.length);
      bytes = joined;
    }
    await ask("fs.write", { path: this.nativePath, data: Array.from(bytes) });
    return bytes.length;
  }
}

export class Folder extends Entry {
  get isFile() {
    return false;
  }

  get isFolder() {
    return true;
  }

  async getEntries() {
    const listed = await ask("fs.list", { path: this.nativePath });
    return listed.map((entry) => (entry.dir ? new Folder(join(this.nativePath, entry.name)) : new File(join(this.nativePath, entry.name))));
  }

  async getEntry(name) {
    const path = join(this.nativePath, name);
    const stat = await ask("fs.stat", { path });
    return stat.dir ? new Folder(path) : new File(path);
  }

  async createFile(name, options = {}) {
    const file = new File(join(this.nativePath, name));
    if (!options.overwrite) {
      const exists = await ask("fs.stat", { path: file.nativePath }).then(() => true, unless(false));
      if (exists) throw new Error(`${file.nativePath} already exists`);
    }
    await file.write("");
    return file;
  }

  async createFolder(name) {
    const path = join(this.nativePath, name);
    await ask("fs.mkdir", { path });
    return new Folder(path);
  }
}

const tokens = new Map();

const picked = async (mode, options) => {
  const reply = await ask("fs.pick", { mode, title: options.title ?? "" });
  return reply && typeof reply.path === "string" ? reply.path : null;
};

const localFileSystem = Object.freeze({
  async getFileForOpening(options = {}) {
    const path = await picked("open", options);
    if (path === null) return options.allowMultiple ? [] : null;
    return options.allowMultiple ? [new File(path)] : new File(path);
  },
  async getFileForSaving(name, options = {}) {
    const path = await picked("save", { title: options.title ?? name });
    return path === null ? null : new File(path);
  },
  async getFolder(options = {}) {
    const path = await picked("folder", options);
    return path === null ? null : new Folder(path);
  },
  async getDataFolder() {
    throw new UnsupportedError("localFileSystem.getDataFolder", "is not available: ask the user for a folder with getFolder");
  },
  async getTemporaryFolder() {
    throw new UnsupportedError("localFileSystem.getTemporaryFolder", "is not available: ask the user for a folder with getFolder");
  },
  async getPluginFolder() {
    throw new UnsupportedError("localFileSystem.getPluginFolder", "is not available: package files are served to web panels only");
  },
  async createSessionToken(entry) {
    const token = `session:${entry.nativePath}`;
    tokens.set(token, entry);
    return token;
  },
  async getEntryForSessionToken(token) {
    const entry = tokens.get(token);
    if (!entry) throw new Error(`${token} is not a session token`);
    return entry;
  },
  async createPersistentToken(entry) {
    return `persistent:${entry.isFolder ? "folder" : "file"}:${entry.nativePath}`;
  },
  async getEntryForPersistentToken(token) {
    const found = /^persistent:(file|folder):(.+)$/.exec(String(token));
    if (!found) throw new Error(`${token} is not a persistent token`);
    return found[1] === "folder" ? new Folder(found[2]) : new File(found[2]);
  },
});

export const storage = Object.freeze({ localFileSystem, formats, modes, types, File, Folder, Entry });

const registered = { plugin: {}, panels: {}, commands: {} };
let setUp = false;

export const entrypoints = Object.freeze({
  setup(entries = {}) {
    if (setUp) throw new Error("entrypoints.setup can only be called once");
    setUp = true;
    registered.plugin = entries.plugin ?? {};
    registered.panels = entries.panels ?? {};
    registered.commands = entries.commands ?? {};
  },
  getPanel(id) {
    const panel = registered.panels[id];
    if (!panel) throw new Error(`no panel ${id} was set up`);
    return panel;
  },
  getCommand(id) {
    const command = registered.commands[id];
    if (!command) throw new Error(`no command ${id} was set up`);
    return command;
  },
});

export const uxpHost = Object.freeze({ name: "Photoshop", version: "25.0.0", uiLocale: "en_US" });
export const versions = Object.freeze({ uxp: "uxp-7.4.0", plugin: "1.0.0" });
export const shell = Object.freeze({
  async openExternal() {
    throw new UnsupportedError("shell.openExternal", "is not available: plugins have no network");
  },
  async openPath() {
    throw new UnsupportedError("shell.openPath");
  },
});

const uxp = Object.freeze({ storage, entrypoints, host: uxpHost, versions, shell });

const modules = Object.freeze({ photoshop, uxp });

export function require(name) {
  const found = modules[name];
  if (!found) throw new UnsupportedError(`require('${name}')`, "is not available");
  return found;
}

const PANEL_EVENTS = new Set(["create", "show", "hide", "destroy", "invokeMenu"]);

const callable = (name, path) => {
  let at = modules[name];
  if (!at) throw new UnsupportedError(`require('${name}')`, "is not available");
  const parts = String(path).split(".");
  let owner = null;
  for (const part of parts) {
    if (at === null || typeof at !== "object" || !Object.prototype.hasOwnProperty.call(at, part)) throw new UnsupportedError(`${name}.${path}`);
    owner = at;
    at = at[part];
  }
  if (typeof at !== "function") throw new TypeError(`${name}.${path} is not a function`);
  return [owner, at];
};

const settled = (value) => (value === undefined ? null : JSON.parse(JSON.stringify(value)));

export async function handle(message) {
  if (!message || typeof message !== "object" || typeof message.uxp !== "string") throw new TypeError("a UXP panel message must be { uxp: \"panel\" | \"command\" | \"call\", … }");
  await photoshop.refresh();
  if (message.uxp === "panel") {
    const panel = registered.panels[message.panel];
    if (!panel) throw new Error(`no panel ${message.panel} was set up`);
    if (!PANEL_EVENTS.has(message.event)) throw new UnsupportedError(`the panel event ${message.event}`);
    const handler = panel[message.event];
    return settled(typeof handler === "function" ? await handler.call(panel, message.event === "invokeMenu" ? message.menuId : message.node ?? null) : undefined);
  }
  if (message.uxp === "command") {
    const command = registered.commands[message.command];
    const run = typeof command === "function" ? command : command && command.run;
    if (typeof run !== "function") throw new Error(`no command ${message.command} was set up`);
    return settled(await run.call(command));
  }
  if (message.uxp === "call") {
    const [owner, fn] = callable(message.module, message.path);
    return settled(await fn.apply(owner, Array.isArray(message.args) ? message.args : []));
  }
  throw new UnsupportedError(`the UXP panel message ${message.uxp}`);
}
