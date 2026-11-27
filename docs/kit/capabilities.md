# Plugin capabilities (kit api 2)

New in api 2. Everything here is optional: a v1 `plugin.json` and a plugin built with an older SDK keep working.

## plugin.json, version 2

```json
{
  "id": "io.github.alice.glow",
  "name": "Glow",
  "version": "1.2.0",
  "api": 2,
  "entry": { "wasm": "plugin.wasm" },
  "permissions": ["files.read"],
  "apps": { "effectcraft": ">=0.9, <2" },
  "reasons": { "files.read": "Loads the LUT files you pick" },
  "license": "MIT OR Apache-2.0",
  "source": "https://github.com/alice/glow",
  "help": "docs/help.md",
  "changes": "CHANGES.md",
  "strings": { "en": "strings/en.json", "de": "strings/de.json" },
  "settings": "glow-settings"
}
```

| Field | Meaning |
|---|---|
| `api` | Kit api the plugin was written for. Missing means 1. An app refuses a plugin whose `api` is newer than its own (`craft_plugin::API`). |
| `apps` | App id to semver range. Empty means every app. An app not listed does not load the plugin (`Manifest::supports(app, version)`). |
| `reasons` | Why each permission is asked. Shown next to the permission when the user is asked to allow it. Every key must be in `permissions`. |
| `license` | SPDX expression. |
| `source` | Public source repository URL. |
| `help`, `changes` | Markdown files in the bundle, shown in the plugin manager. |
| `strings` | Locale to a JSON `{ "key": "text" }` file in the bundle. See Localisation. |
| `settings` | Id of one of the plugin's panels. The manager offers "Open settings" for it. |

With `"api": 2`, `version` must be a semantic version (`1.2.0`). Paths are relative, inside the bundle, with no `..`.

## Hooks: before save and before export

```rust
use craft_plugin::prelude::*;
use craft_plugin::{HookKind, HookReply};

Plugin::new().hook(HookKind::BeforeExport, |path| {
    Ok(if path.ends_with(".gif") {
        HookReply::Veto { reason: "GIF drops the alpha this look needs; export to .mov".into() }
    } else {
        HookReply::Continue
    })
})
```

A veto stops an export. A save always goes ahead; the reason is shown as a notice. The app only calls hooks the plugin
declared. On the wire: `{"call":"hook","kind":"before_export","path":"/out/a.gif"}`, reply
`{"reply":"continue"}` or `{"reply":"veto","reason":"..."}`. Apps call `Plugin::hook(host, kind, path)`.

## Identity: skip the plugin when it would change nothing

```rust
EffectSpec::new("glow", "Glow", "Light")
    .param(Param::slider("amount", "Amount", 1.0, 0.0..=1.0))
    .identity_when([("amount", Value::Number(0.0))])
```

When every param named in one rule has its value, the app passes the layer through and does not call the plugin. A
param the app did not send counts as its default. A rule must name at least one of the effect's own params.

## Saved plugin identity

Apps save a `PluginRef { plugin, item, version }` for each plugin effect, panel, tool or data blob, as
`plugin/item@version`:

```rust
let saved = PluginRef::new("io.github.alice.glow", "bloom", "1.2.0").to_saved(); // "io.github.alice.glow/bloom@1.2.0"
let read = PluginRef::parse_saved("io.github.alice.glow.bloom", installed_ids);  // older "{plugin}.{effect}" form
```

An older `"{plugin}.{effect}"` string is split at the longest installed plugin id. A string that cannot be read stays
`Saved::Raw` and is written back unchanged. When the plugin is missing, `ItemKind::missing_policy()` says what happens:
an effect passes its input through, a panel or tool is hidden, plugin data is kept as it is.

## Localisation

Write a label as `"@key"`. Effect names, categories, param names, popup options, preset names, panel titles, command
titles and menus, task titles and tool names can all be keys.

```rust
EffectSpec::new("glow", "@glow.name", "@category.light").param(Param::slider("amount", "@glow.amount", 1.0, 0.0..=1.0))
```

`strings/de.json`:

```json
{ "glow.name": "Leuchten", "glow.amount": "Stärke" }
```

When the plugin loads, the app looks the key up in the table for its locale (`de-AT`), then its language (`de`), then
`en`. A key found nowhere shows as the key without `@`. Apps set the locale once with
`craft_plugin_host::set_locale("de")` before loading plugins.
