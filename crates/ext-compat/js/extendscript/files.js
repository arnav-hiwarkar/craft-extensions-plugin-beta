const decode = (text) => {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
};

export const utf8 = {
  encode(text) {
    const latin = unescape(encodeURIComponent(text));
    const bytes = new Uint8Array(latin.length);
    for (let i = 0; i < latin.length; i++) bytes[i] = latin.charCodeAt(i);
    return bytes;
  },
  decode(bytes) {
    let latin = "";
    for (let i = 0; i < bytes.length; i += 8192) latin += String.fromCharCode.apply(null, bytes.subarray(i, i + 8192));
    try {
      return decodeURIComponent(escape(latin));
    } catch {
      return latin;
    }
  },
};

const latin1 = {
  encode(text) {
    const bytes = new Uint8Array(text.length);
    for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i) & 0xff;
    return bytes;
  },
  decode(bytes) {
    let text = "";
    for (let i = 0; i < bytes.length; i += 8192) text += String.fromCharCode.apply(null, bytes.subarray(i, i + 8192));
    return text;
  },
};

const asBytes = (value) => {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (typeof value === "string") return utf8.encode(value);
  return new Uint8Array(0);
};

const glob = (mask) => {
  const patterns = String(mask)
    .split(/[;,]/)
    .map((part) => part.trim())
    .filter(Boolean)
    .map((part) => new RegExp(`^${part.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*").replace(/\?/g, ".")}$`, "i"));
  return (name) => patterns.some((pattern) => pattern.test(name));
};

export function files(io) {
  const normalize = (input) => {
    let path = decode(String(input ?? "").replace(/\\/g, "/"));
    if (/^file:\/\//.test(path)) path = path.slice(7);
    if (!path) path = io.cwd();
    if (!path.startsWith("/") && !path.startsWith("~")) path = `${io.cwd()}/${path}`;
    const parts = [];
    for (const part of path.split("/")) {
      if (part === "" || part === ".") continue;
      if (part === "..") {
        if (parts.length > 1 || (parts.length === 1 && parts[0] !== "~")) parts.pop();
        continue;
      }
      parts.push(part);
    }
    if (path.startsWith("~")) return parts.join("/") || "~";
    return `/${parts.join("/")}`;
  };

  const stat = (path) => {
    const reply = io.step("fs.stat", { path });
    return reply.ok && reply.value && (reply.value.kind === "file" || reply.value.kind === "folder") ? reply.value : null;
  };

  class Entry {
    constructor(path) {
      this.fsName = normalize(path);
      this.error = "";
    }
    get fullName() {
      return encodeURI(this.fsName);
    }
    get absoluteURI() {
      return this.fullName;
    }
    get relativeURI() {
      return this.fullName;
    }
    get displayName() {
      return this.fsName.split("/").pop();
    }
    get name() {
      return encodeURIComponent(this.displayName);
    }
    get path() {
      const cut = this.fsName.lastIndexOf("/");
      return cut <= 0 ? (this.fsName.startsWith("/") ? "/" : "") : encodeURI(this.fsName.slice(0, cut));
    }
    get parent() {
      const cut = this.fsName.lastIndexOf("/");
      if (this.fsName === "/" || this.fsName === "~" || cut < 0) return null;
      return new Folder(cut === 0 ? "/" : this.fsName.slice(0, cut));
    }
    get modified() {
      const found = stat(this.fsName);
      return found && found.modified !== undefined ? new Date(found.modified) : null;
    }
    get created() {
      return this.modified;
    }
    fail(reply) {
      this.error = reply.value && reply.value.message ? reply.value.message : "the file operation failed";
      return false;
    }
    remove() {
      const reply = io.post("fs.remove", { path: this.fsName });
      return reply.ok ? true : this.fail(reply);
    }
    rename(name) {
      const target = String(name).includes("/") ? normalize(name) : `${this.fsName.slice(0, this.fsName.lastIndexOf("/"))}/${name}`;
      const reply = io.post("fs.rename", { from: this.fsName, to: target });
      if (!reply.ok) return this.fail(reply);
      this.fsName = target;
      return true;
    }
    resolve() {
      return this;
    }
    getRelativeURI(base) {
      const from = normalize(base ?? io.cwd()).split("/");
      const to = this.fsName.split("/");
      let same = 0;
      while (same < from.length && same < to.length && from[same] === to[same]) same++;
      return encodeURI([...from.slice(same).map(() => ".."), ...to.slice(same)].join("/"));
    }
    toString() {
      return this.fullName;
    }
    toSource() {
      return `(new ${this.constructor.name}("${this.fullName}"))`;
    }
  }

  class File extends Entry {
    constructor(path) {
      super(path);
      this.encoding = "UTF-8";
      this.lineFeed = "Unix";
      this.mode = null;
      this.buffer = "";
      this.position = 0;
      this.dirty = false;
    }
    get exists() {
      const found = stat(this.fsName);
      return found !== null && found.kind === "file";
    }
    get length() {
      if (this.mode) return this.buffer.length;
      const found = stat(this.fsName);
      return found ? Number(found.size ?? 0) : 0;
    }
    get eof() {
      return this.mode === null || this.position >= this.buffer.length;
    }
    codec() {
      return /^binary$/i.test(this.encoding) ? latin1 : utf8;
    }
    load() {
      const reply = io.step("fs.read", { path: this.fsName });
      if (!reply.ok) return this.fail(reply);
      this.buffer = typeof reply.value === "string" ? reply.value : this.codec().decode(asBytes(reply.value));
      return true;
    }
    open(mode = "r") {
      const kind = String(mode).toLowerCase();
      if (!["r", "w", "a", "e"].includes(kind)) {
        this.error = `${mode} is not a file open mode`;
        return false;
      }
      this.buffer = "";
      if (kind === "r" || kind === "a" || kind === "e") {
        const reply = io.step("fs.stat", { path: this.fsName });
        const found = reply.ok && reply.value && reply.value.kind === "file" ? reply.value : null;
        if (found === null && kind === "r") return this.fail(reply.ok ? { value: { message: `${this.fsName} is not a file` } } : reply);
        if (found !== null && !this.load()) return false;
      }
      this.mode = kind;
      this.position = kind === "a" ? this.buffer.length : 0;
      this.dirty = kind === "w";
      open.add(this);
      return true;
    }
    read(count) {
      if (!this.mode) return "";
      const end = count === undefined ? this.buffer.length : this.position + Number(count);
      const text = this.buffer.slice(this.position, end);
      this.position += text.length;
      return text;
    }
    readch() {
      return this.read(1);
    }
    readln() {
      if (!this.mode) return "";
      const rest = this.buffer.slice(this.position);
      const match = /\r\n|\n|\r/.exec(rest);
      const line = match ? rest.slice(0, match.index) : rest;
      this.position += match ? match.index + match[0].length : rest.length;
      return line;
    }
    write(...parts) {
      if (!this.mode || this.mode === "r") {
        this.error = `${this.fsName} is not open for writing`;
        return false;
      }
      const text = parts.map(String).join("");
      this.buffer = this.buffer.slice(0, this.position) + text + this.buffer.slice(this.position + text.length);
      this.position += text.length;
      this.dirty = true;
      return true;
    }
    writeln(...parts) {
      const feed = /^windows$/i.test(this.lineFeed) ? "\r\n" : /^macintosh$/i.test(this.lineFeed) ? "\r" : "\n";
      return this.write(...parts, feed);
    }
    seek(position, mode = 0) {
      if (!this.mode) return false;
      const base = mode === 1 ? this.position : mode === 2 ? this.buffer.length : 0;
      this.position = Math.max(0, Math.min(this.buffer.length, base + Number(position)));
      return true;
    }
    tell() {
      return this.position;
    }
    close() {
      if (!this.mode) return false;
      open.delete(this);
      const dirty = this.dirty;
      this.mode = null;
      this.dirty = false;
      if (!dirty) return true;
      const reply = io.post("fs.write", { path: this.fsName, data: this.codec().encode(this.buffer) });
      return reply.ok ? true : this.fail(reply);
    }
    copy(target) {
      const to = target instanceof Entry ? target.fsName : normalize(target);
      const reply = io.step("fs.read", { path: this.fsName });
      if (!reply.ok) return this.fail(reply);
      const written = io.post("fs.write", { path: to, data: asBytes(reply.value) });
      return written.ok ? true : this.fail(written);
    }
    execute() {
      this.error = "running files is not available to plugins";
      return false;
    }
    openDlg(prompt, filter, multiSelect) {
      return File.openDialog(prompt, filter, multiSelect);
    }
    saveDlg(prompt, filter) {
      return File.saveDialog(prompt, filter);
    }
  }

  class Folder extends Entry {
    get exists() {
      const found = stat(this.fsName);
      return found !== null && found.kind === "folder";
    }
    create() {
      const reply = io.post("fs.mkdir", { path: this.fsName });
      return reply.ok ? true : this.fail(reply);
    }
    getFiles(mask) {
      const reply = io.step("fs.list", { path: this.fsName });
      if (!reply.ok) {
        this.fail(reply);
        return null;
      }
      const test = typeof mask === "function" ? mask : mask === undefined ? () => true : null;
      const named = test ? null : glob(mask);
      const found = [];
      for (const entry of reply.value ?? []) {
        const path = `${this.fsName}/${entry.name}`;
        const item = entry.kind === "folder" ? new Folder(path) : new File(path);
        if (test ? test(item) : named(entry.name)) found.push(item);
      }
      return found;
    }
    selectDlg(prompt) {
      return Folder.selectDialog(prompt);
    }
  }

  const open = new Set();

  const picked = (mode, prompt, filter, multiple) => {
    const reply = io.step("fs.pick", { mode, prompt: prompt === undefined ? "" : String(prompt), filter: typeof filter === "string" ? filter : "", multiple: !!multiple });
    if (!reply.ok || reply.value === null || reply.value === undefined) return null;
    const make = (path) => (mode === "folder" ? new Folder(path) : new File(path));
    return Array.isArray(reply.value) ? reply.value.map(make) : make(reply.value);
  };

  const callable = (Class) =>
    new Proxy(Class, {
      apply: (target, _self, args) => new target(...args),
    });

  const FileType = callable(File);
  const FolderType = callable(Folder);
  Object.assign(File, {
    fs: "Macintosh",
    openDialog: (prompt, filter, multiple) => picked("open", prompt, filter, multiple),
    saveDialog: (prompt, filter) => picked("save", prompt, filter, false),
    encode: (text) => encodeURIComponent(text),
    decode: (text) => decode(text),
    isEncodingAvailable: (name) => /^(utf-?8|binary|ascii|iso-8859-1|latin1)$/i.test(String(name)),
  });
  Object.assign(Folder, {
    fs: "Macintosh",
    selectDialog: (prompt) => picked("folder", prompt),
    encode: (text) => encodeURIComponent(text),
    decode: (text) => decode(text),
  });
  Object.defineProperties(Folder, {
    current: { get: () => new Folder(io.cwd()), set: (folder) => io.chdir(folder instanceof Entry ? folder.fsName : normalize(folder)) },
    desktop: { get: () => new Folder("~/Desktop") },
    myDocuments: { get: () => new Folder("~/Documents") },
    userData: { get: () => new Folder("~/Library/Application Support") },
    appData: { get: () => new Folder("/Library/Application Support") },
    temp: { get: () => new Folder("/tmp") },
    trash: { get: () => new Folder("~/.Trash") },
    startup: { get: () => new Folder(io.cwd()) },
    system: { get: () => new Folder("/System") },
  });

  return {
    File: FileType,
    Folder: FolderType,
    normalize,
    closeAll() {
      for (const file of [...open]) file.close();
    },
  };
}
