import { session as script } from "craft:extendscript";
import { dom } from "craft:ps/dom";

export function session(source, options = {}) {
  const extra = typeof options.globals === "function" ? options.globals : () => ({});
  return script(String(source), { ...options, globals: (io) => ({ ...dom(io), ...extra(io) }) });
}

export async function run(source, options = {}) {
  return session(source, options).run();
}
