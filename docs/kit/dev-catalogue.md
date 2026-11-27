# Dev catalogue

A local signed catalogue lets the whole store flow run without the owner's signing key. Debug builds only; release builds ignore the two variables.

```
craft-ext store index keygen --out dev.key          # prints the public key
craft-ext store index build --bundles ~/effectcraft/plugins --out /tmp/dev-cat --key dev.key --vendor me
CRAFT_PLUGIN_INDEX=file:///tmp/dev-cat/index.json CRAFT_PLUGIN_KEYS=<public key> cargo run   # in the EffectCraft checkout
```

Each folder with a `plugin.json` under `--bundles` is packed to `packages/<id>/<version>.craftplugin`; the index is valid for 30 days and `file://` asset URLs are accepted only because the index itself is a `file://` one. Several keys go comma-separated in `CRAFT_PLUGIN_KEYS`. Rebuild to republish: the serial is the unix time.
