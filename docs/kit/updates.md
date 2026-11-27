# Plugin updates

An app only loads files it approved. Its approval is a version and a bundle digest (`Approved` in
`<suite>/apps/<app>/state.json`).

## Two folders per plugin

- `<suite>/plugins/<id>/`: the live bundle.
- `<suite>/plugins/.staged/<id>/`: a staged update that asks for more than an app using the live version allowed.

An app "uses" a version when its consent is enabled, not quarantined, and approves that version.

## Where an incoming version goes

A consent *covers* a manifest when it grants every permission the manifest asks for and, for a native
plugin, the app already allowed full access (`Consent::covers`).

| Every user of the live version covered | Every user of the staged version covered | Result |
|---|---|---|
| yes | yes | Replaces the live bundle. Any staged copy is removed. |
| no | yes | Replaces the staged copy. The live bundle stays. |
| either | no | Refused (`BundleError::UpdateWaiting`). Approve or turn off the waiting update first. |

The manager then moves every app whose consent covers the newest files onto them (the staged copy first,
then the live one). The other apps keep the version they approved.

## Which folder an app loads

`Registry::bundles()` and `Registry::bundle(id)` return the staged copy for an app whose approval names
its version, and the live bundle for every other app. `Registry::approved` still checks the digest, so a
mismatch refuses the plugin instead of loading files the app did not approve.

## Promotion: per app, then once

Each app moves to the staged copy when it consents in the manager. The staged copy replaces the live
bundle when no app still uses the live version, because each app has either consented or turned the
plugin off. Promotion is checked after every approve or disable of that plugin, at every install or
uninstall, and when a registry opens with a staged copy present.

We chose per-app moves with one late promotion because an app's consent takes effect at once, without
waiting for other apps. The live folder changes only when nobody runs it.

## Crash safety

Staging, replacing and promotion each publish in one rename, with the same recovery as installs. A
retired folder (`.replaced-*`, beside the live or the staged slot) is put back when its slot is missing
or unreadable, otherwise removed. `.installing-*`, `.unpacking-*` and `.removing-*` folders are removed.
After recovery, a pending promotion runs.

## Uninstall

Uninstall removes the live bundle and any staged copy.

## API

Apps and the launcher need no change: they keep calling `bundles()` and `approved()`. The registry adds
`bundle(id)`, `live(id)`, `pending(id)`, `Consent::covers` and `BundleError::UpdateWaiting`. The manager
lists the newest files of each plugin. An app on an older version than those files shows "Update waiting
for your approval", and its Review fix opens the consent sheet for the staged digest.
