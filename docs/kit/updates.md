# Plugin installs and updates

Installed releases never change. All store metadata is in one file, written by one rename.

## Layout

| Path | What |
|---|---|
| `<suite>/plugins/<id>/<digest>/` | One installed release, named by its bundle digest. Holds `.leases/`, which is outside the digest. |
| `<suite>/plugins/.tmp/` | Unpacking and deleting happen here. Anything left in it is garbage. |
| `<suite>/plugins/.data/<id>/` | The plugin's data. One folder per id, shared by all its releases. |
| `<suite>/store.json` | All metadata. Per plugin: the current digest and every recorded release (`{digest: {version, origins}}`). Per app: each plugin's approved version and digest, grants, the full-access choice and enabled. Plus quarantine records keyed by (app, id, digest) and the generation counter. |
| `<suite>/store.lock` | The one store lock. |
| `<suite>/apps/<app>/.runs/` | Crash markers for the app's running processes. |

## Rules

1. **One change.** Every operation takes the store lock exclusively and reads `store.json`. It changes the
   store in memory, collects garbage, and writes the file back: a temporary file in the same folder, fsync,
   rename, fsync of the folder. Then it releases the lock. Nothing is written if the operation fails or if
   `store.json` cannot be read. There are no intents, no replay and no other metadata files.
2. **Publish before naming.** An install unpacks or copies into `.tmp/<random>/`, then hashes and checks
   those bytes. It syncs every file and folder, creates and syncs `<id>/` when needed, renames to
   `<id>/<digest>/`, and syncs `<id>/`. Only then does the same change record the release, add its origin to
   the release's origins, and make the release current. A crash between the rename and the metadata write
   leaves an orphan folder that no metadata names. The next change collects it. Installing the same bytes
   again only adds the new origin.
3. **Approve.** In one change, the store reads the digest folder and checks that its files hash to its name
   (and to the digest the sheet showed). It checks that the plugin is still installed and that the digest is
   one of its recorded releases. It checks revocations against every recorded origin. Then it writes the
   consent and the full-access choice together and clears this app's quarantine for the plugin.
4. **Load.** `Registry::approved` takes the store lock shared and reads `store.json` for a fresh consent.
   It checks that the plugin is still installed, takes the lease under that lock, then releases it. Next it
   hashes the folder and checks grants, full access and revocations against the manifest and origins it just
   read. The returned `Bundle` and every clone of it hold the lease. Wasm bytes and native helpers read the
   leased digest folder directly. A bundle without a lease, such as a development folder, runs its native
   helper from a private copy checked against the digest.
5. **Update.** `install_and_rebind` publishes the new release from the private verified download. In the
   same change, it moves every app whose enabled consent covers the new manifest: every permission granted,
   full access chosen if the plugin has only a native build, and not quarantined. For the other apps,
   `pending(id)` returns the new release. They keep their approved release until they approve the new one,
   on a consent sheet bound to its digest.
6. **Rollback.** `roll_back(id, digest)` makes an older recorded release current and moves every covered app
   onto it, in one change. If no older release is recorded, the manager reinstalls the verified kept
   download with `install_and_rebind`.
7. **Collect.** In every change, the store deletes each digest folder that no consent and no current release
   names and that no held lease protects. Its record leaves `store.json` in the same write, and the folder is
   deleted after the write by renaming it into `.tmp/`. A lease file nobody holds a lock on is stale and does
   not count. If any lease cannot be read, nothing is deleted.
8. **Uninstall.** One change removes the plugin's record, every app's consent for it and its quarantine
   records. A sheet shown before the uninstall then finds nothing to approve. A reinstall starts with no
   consents. A folder a running app still leases stays on disk but is invisible. A later change collects it.
9. **Quarantine.** A helper that keeps crashing, or a run that ended without a clean quit, quarantines exactly
   (app, id, digest) in `store.json`. Crash markers record each unsandboxed plugin with its approved digest.
10. **Convert.** If `store.json` is missing and an older layout exists, the store converts it once under the
    store lock. It moves the mutable `<plugins>/<id>/` folders through `.convert-<random>` into
    `<id>/<digest>/`. It then reads the per-app `state.json` files, `.current`, `.origin.json` (one record or
    a list) and old quarantines, and writes `store.json` last. Only after that does it delete the old files.
    Old `.intent.json` files are dropped, not replayed. A conversion stopped early runs again from what is on
    disk.

## API (`craft_ext_store::Registry`)

- `bundles()`, `bundle(id)`: the release this app loads.
- `current(id)`: the release the store offers.
- `versions(id)`: every recorded release, oldest first.
- `version(id, digest)`: one recorded release.
- `origins(id)`, `origin(id)`: where the current release came from.
- `pending(id)`: the current release, when this app approved another one and its consent does not cover the
  current one.
- `approve(&bundle)`, `approve_digest(&bundle, shown)`, `approve_choosing(&bundle, shown, unsandboxed)`.
- `install`, `install_from_store`, `install_and_rebind(archive, origin)`, `rebind(id)`,
  `roll_back(id, digest)`, `uninstall(id)`, `disable(id)`.
- `approved(&bundle)`: the load check. It holds a lease. `revocation_of(&bundle)` uses the origins recorded
  for that bundle's digest.
- `protected_paths(id)` includes `store.json`, its lock and its staging file.
