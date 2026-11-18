import { twice } from "./lib/math.js";

craft.on("doc.changed", async (payload) => {
  const reply = await craft.app.run("layer.rename", { name: payload.name });
  console.warn("renamed", reply);
});

craft.on("spin", () => {
  for (;;) {}
});

export async function rename({ name }) {
  const renamed = await craft.app.run("layer.rename", { name });
  return { renamed, twice: twice(21) };
}

export async function together() {
  return Promise.all([craft.call("app.commands"), craft.batch([{ op: "layer.hide", args: { id: 3 } }])]);
}

export async function refused() {
  try {
    await craft.app.run("app.quit");
    return "ran";
  } catch (error) {
    return { code: error.code, message: error.message };
  }
}

export async function reach(name) {
  try {
    await import(name);
    return "loaded";
  } catch (error) {
    return error.message;
  }
}

export function spin() {
  for (;;) {}
}

export function hog() {
  const kept = [];
  for (;;) kept.push(new Float64Array(1 << 21));
}

export function ping() {
  console.log("ping", { n: 1 });
  return "pong";
}

export function brighten({ lease }) {
  const view = craft.lease(lease);
  const pixels = new Float32Array(view.buffer);
  for (let i = 0; i < pixels.length; i++) pixels[i] = pixels[i] * 2 + 0.25;
  globalThis.kept = pixels;
  return { width: view.width, height: view.height, format: view.format, writable: view.writable };
}

export function stale() {
  return globalThis.kept.length;
}

export function escape({ lease }) {
  const view = craft.lease(lease);
  globalThis.held = new Float32Array(view.buffer);
  const moved = ["transfer", "transferToFixedLength", "transferToImmutable"].map((name) => {
    try {
      globalThis.moved = new Float32Array(view.buffer[name]());
      return "moved";
    } catch (error) {
      return `${error.name}: ${error.message}`;
    }
  });
  let replaced;
  try {
    Object.defineProperty(ArrayBuffer.prototype, "transfer", { value: () => null });
    replaced = "replaced";
  } catch (error) {
    replaced = error.name;
  }
  return { moved, replaced, own: new ArrayBuffer(8).transfer().byteLength, length: globalThis.held.length };
}

export function held() {
  return [globalThis.held.length, globalThis.moved === undefined];
}
