(() => {
  const unsupported = (name) => {
    const error = new Error(`__adobe_cep__.${name} is not supported by EffectCraft's CEP panels`);
    error.name = "UnsupportedError";
    return error;
  };
  const color = (red, green, blue) => ({ antialiasLevel: 0, type: 1, color: { red, green, blue, alpha: 255 } });
  const environment = {
    appName: "AEFT",
    appVersion: "24.0",
    appLocale: "en_US",
    appUILocale: "en_US",
    appId: "AEFT",
    isAppOnline: false,
    appSkinInfo: {
      baseFontFamily: "-apple-system",
      baseFontSize: 13,
      appBarBackgroundColor: color(38, 38, 38),
      panelBackgroundColor: color(38, 38, 38),
      appBarBackgroundColorSRGB: color(38, 38, 38),
      panelBackgroundColorSRGB: color(38, 38, 38),
      systemHighlightColor: { red: 46, green: 120, blue: 220, alpha: 255 },
    },
  };
  const listeners = new Map();
  const cep = {
    evalScript(script, callback) {
      const answer = typeof callback === "function" ? callback : () => {};
      window.craft.post({ cep: "evalScript", script: String(script) }).then(
        (result) => answer(result),
        () => answer("EvalScript error."),
      );
    },
    getHostEnvironment: () => JSON.stringify(environment),
    getCurrentApiVersion: () => JSON.stringify({ major: 11, minor: 0, micro: 0 }),
    getExtensionId: () => location.host,
    getSystemPath(kind) {
      if (kind === "extension") return `${location.protocol}//${location.host}`;
      throw unsupported(`getSystemPath("${kind}")`);
    },
    addEventListener(type, handler) {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type).add(handler);
    },
    removeEventListener(type, handler) {
      listeners.get(type)?.delete(handler);
    },
    dispatchEvent(event) {
      for (const handler of listeners.get(event.type) ?? []) handler(event);
    },
  };
  const guarded = new Proxy(Object.freeze(cep), {
    get(target, key) {
      if (typeof key === "symbol" || key in target) return target[key];
      throw unsupported(String(key));
    },
  });
  Object.defineProperty(window, "__adobe_cep__", { value: guarded });
})();
