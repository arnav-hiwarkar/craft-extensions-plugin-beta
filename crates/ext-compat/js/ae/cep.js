import { session } from "craft:ae";
import { files, utf8 } from "craft:extendscript/files";
import { decode, isJsxbin } from "craft:extendscript/jsxbin";

const FAILED = "EvalScript error.";
const NEXT = "cep.next";
const LOOP = "for (;;) { try { __craftCep.answer(eval(__craftCep.next())); } catch (error) { __craftCep.fail(); } }";

const refused = () => {
  const error = new Error("a CEP panel message must be { cep: \"evalScript\", script }");
  error.name = "UnsupportedError";
  return error;
};

export function panel(options = {}) {
  const call = options.call ?? ((op, args) => globalThis.craft.call(op, args));
  const path = files({ cwd: () => "~", step: () => ({ ok: false, value: null }) }).normalize(options.path ?? "~/host.jsx");
  const disk =
    options.read ??
    (async (file) => {
      const value = await call("fs.read", { path: file });
      return typeof value === "string" ? value : utf8.decode(value instanceof Uint8Array ? value : new Uint8Array(value));
    });
  const messages = [];
  const answers = new Map();
  let waiting = null;
  let ended = false;

  const settle = (n) => {
    const message = messages[n - 1];
    if (message && !message.done) {
      message.done = true;
      message.resolve(answers.get(n) ?? FAILED);
    }
  };

  const take = (n) => {
    settle(n - 1);
    if (messages[n - 1]) return messages[n - 1].script;
    return new Promise((resolve) => {
      waiting = { n, resolve };
    });
  };

  const end = () => {
    ended = true;
    for (let n = 1; n <= messages.length; n++) settle(n);
  };

  const engine = (io) => {
    let n = 0;
    return Object.freeze({
      next() {
        n += 1;
        const text = io.step(NEXT, { n }).value;
        return isJsxbin(text) ? decode(text, `${path}#evalScript${n}`) : text;
      },
      answer(value) {
        answers.set(n, value === undefined ? "undefined" : String(value));
      },
      fail() {
        io.local(() => null);
        answers.set(n, FAILED);
      },
    });
  };

  const source = typeof options.host === "string" ? `#include "${path}"\n${LOOP}` : LOOP;
  session(source, {
    ...options,
    path,
    call: (op, args) => (op === NEXT ? take(args.n) : call(op, args)),
    read: (file) => (typeof options.host === "string" && file === path ? options.host : disk(file)),
    globals: (io) => ({ ...(typeof options.globals === "function" ? options.globals(io) : {}), __craftCep: engine(io) }),
  })
    .run()
    .then(end, end);

  return Object.freeze({
    serve(message) {
      if (!message || message.cep !== "evalScript" || typeof message.script !== "string") return Promise.reject(refused());
      if (ended) return Promise.resolve(FAILED);
      return new Promise((resolve) => {
        messages.push({ script: message.script, resolve, done: false });
        if (waiting && waiting.n === messages.length) {
          const { resolve: wake } = waiting;
          waiting = null;
          wake(message.script);
        }
      });
    },
  });
}
