import { session } from "craft:ae";

export async function serve(message, options = {}) {
  if (!message || message.cep !== "evalScript" || typeof message.script !== "string") {
    const error = new Error("a CEP panel message must be { cep: \"evalScript\", script }");
    error.name = "UnsupportedError";
    throw error;
  }
  const prelude = typeof options.host === "string" ? `${options.host}\n` : "";
  const result = await session(`${prelude}${message.script}`, options).run();
  if (result.errors.length > 0 || result.state !== "done") return "EvalScript error.";
  return result.value === undefined ? "undefined" : String(result.value);
}
