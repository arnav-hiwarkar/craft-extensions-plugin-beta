# Build and check a plugin outside EffectCraft

Install the WebAssembly target and put `craft-ext` on your path. Create the example plugin from an empty directory.

```sh
rustup target add wasm32-unknown-unknown
craft-ext new demo
craft-ext build demo
craft-ext check demo
```

The build writes `demo/plugin.wasm` and `demo/com.example.demo-0.1.0.craftplugin`. The check renders the `tint-white` fixture and compares the result with its expected image.

## Add a fixture

Create a directory such as `demo/fixtures/full-strength/` with an `input.png` and a `params.json`. Set `effect` to the ID returned by the plugin's effect spec. Use `params` for parameter overrides.

```json
{
  "effect": "demo",
  "params": { "amount": 100.0, "tint": [1.0, 0.5, 0.25, 1.0] },
  "tolerance": 0
}
```

For a generator, supply `"size": [320, 180]` in `params.json` in place of `input.png`. Omit `params` to use effect defaults. Omit `tolerance` for an exact comparison of the testing host's 8-bit RGBA output. Set a tolerance from 0 to 255 to allow that much difference in each channel.

Supply an `expected.png` in the fixture directory or run `craft-ext check --bless demo` to create it before comparing.

## Record the expected image

```sh
craft-ext check --bless demo
craft-ext check demo
```

Bless replaces `expected.png` in each fixture. Review the output images before committing them. If a check fails to compare a rendered image, it reports the plugin ID, effect ID, fixture name, and `fixture compare` phase. Inspect `actual.png` and `diff.png` in the fixture directory. Red pixels mark differences beyond the tolerance.

## Pack the current build

```sh
craft-ext pack demo
```

Pack uses the WebAssembly file and assets referenced by `plugin.json`. Keep fixture files in your source project.
