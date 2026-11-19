import { session as script } from "craft:extendscript";
import { dom } from "craft:ae/dom";

const wrapped = (source) => `try {\n${source}\n} finally { app[Symbol.for("craft.ae.close")](); }`;

export function session(source, options = {}) {
  const extra = typeof options.globals === "function" ? options.globals : () => ({});
  return script(wrapped(String(source)), { ...options, globals: (io) => ({ ...dom(io), ...extra(io) }) });
}

export async function run(source, options = {}) {
  return session(source, options).run();
}
