# Plugin installs and updates

Installed releases never change. Every consent names the exact bytes it approved.

## Layout

| Path | What |
|---|---|
| `<suite>/plugins/<id>/<digest>/` | One installed release, named by its bundle digest. Holds `.origin.json` (every origin the same bytes came from: file, or store with archive sha256 and vendor) and `.leases/`, both outside the digest. |
| `<suite>/plugins/<id>/.intent.json` | The multi-step operation in progress on the id (`bind` a digest, `uninstall`, `convert` a digest). |
| `<suite>/plugins/<id>/.current` | The digest the store offers: the release installed last, or the one a rollback chose. |
| `<suite>/plugins/.tmp/` | Unpacking and deleting happen here. Anything left in it is garbage. |
| `<suite>/plugins/.data/<id>/` | The plugin's data. One folder per id, shared by all its releases. |
| `<suite>/apps/<app>/state.json` | Per plugin id: the approved version and digest, grants, the full-access choice, enabled, quarantine. |

## Rules

1. **Publish.** Unpack or copy into `.tmp/<random>/`, then hash those bytes and check them. One rename moves the
   folder to `<id>/<digest>/`. If that folder already exists and its files still match, the copy is thrown
   away, and only its origin is added to the folder's origins. A damaged folder that no app is running is
   replaced. Staged files and folders are synced before the rename, and the parent folder after it and after
   `.current` changes. The install makes the new digest current. It turns nothing on.
2. **Intents.** Every multi-step operation (update, rollback, uninstall, conversion) holds the install lock
   for its whole length. It writes `<id>/.intent.json`, naming the operation and the exact digest, before its
   first step, and removes it after its last. Every step can run twice safely. Taking the install lock
   replays any intent left behind until it is done, so a crash at any point ends in the finished state.
3. **Locks.** The install lock (`plugins/.install.lock`) covers publish, approve, rebind, rollback,
   uninstall and collection. Each app's `state.lock` covers every write to its `state.json`. They are always
   taken in that order. Taking a lease takes the install lock shared.
4. **Approve.** An approval names a digest folder. Under both locks the store reads that folder, checks that
   its files hash to its name (and to the digest the consent sheet showed), checks revocations against every
   origin in the same folder, and only then writes the consent. The full-access choice goes in the same
   write. Approval is refused while the id has no `.current` or has an uninstall intent.
5. **Load.** `Registry::bundle(id)` is the folder this app approved. `Registry::approved` reads this app's
   consent fresh under its state lock while it takes a lease on that folder (under the install lock, shared).
   It then hashes the folder and checks grants, full access and revocations against the manifest it just read.
   The returned `Bundle` and every clone of it hold the lease. Wasm bytes and native helpers read the leased
   digest folder directly. A bundle without a lease, such as a development folder, runs its native helper
   from a private copy checked against the digest. Crash markers record each unsandboxed plugin with its
   approved digest, and only that approval is quarantined.
6. **Update.** `Registry::install_and_rebind` installs the new digest from the private verified download,
   under one bind intent. It moves each app whose enabled
   consent covers the new manifest (every permission granted, full access chosen if the plugin is native only).
   For the other apps, `Registry::pending(id)` returns the new release. The manager shows "Update waiting for
   your approval", and its consent sheet is bound to that digest. Those apps keep running their approved
   release until they approve the new one.
7. **Rollback.** `Registry::roll_back(id, digest)` moves the current version back to the newest older
   release that is still installed. Apps whose consent covers it move back to it, under one bind intent. If
   no older release is installed, the store reinstalls the verified kept download with `install_and_rebind`.
8. **Collect.** Under the install lock, the store deletes a digest folder only when no app's consent names it,
   no lease on it is held, and it is not current. A deleted folder is renamed into `.tmp/` first, so a
   half-deleted folder never keeps its name. A lease file that nobody holds a lock on is stale and does not
   count. Collection deletes nothing while any app's state file or any lease entry cannot be read.
9. **Uninstall.** Under an uninstall intent: clear every app's consent for the id, remove `.current`, then
   collect. A folder a running
   app still leases stays on disk, but no app can see it. The next install collects it once the lease ends.
10. **Open.** Nothing is ever swapped, so opening a registry only deletes `.tmp/` leftovers and replays
    intents, both under the install lock. It also converts the old `<plugins>/<id>/` layout once: the folder
    moves to `.convert-<random>`, then is published as `<id>/<digest>` under a convert intent. Its origin
    comes along. A conversion cut short at any point finishes on the next open.

## API (`craft_ext_store::Registry`)

- `bundles()`, `bundle(id)`: the release this app loads.
- `current(id)`: the release the store offers.
- `versions(id)`: every installed release, oldest first.
- `version(id, digest)`: one installed release.
- `pending(id)`: the current release, when this app approved another one and its consent does not cover the
  current one.
- `approve(&bundle)`, `approve_digest(&bundle, shown)`: approve exactly that digest folder.
- `approve_choosing(&bundle, shown, unsandboxed)`: approve plus the full-access choice in one write.
- `install_and_rebind(archive, origin)`, `rebind(id)`, `roll_back(id, digest)`, `uninstall(id)`, `disable(id)`.
- `origins(id)`: every origin of the current release.
- `approved(&bundle)`: the load check. It holds a lease. `revocation_of(&bundle)` reads the origin from the
  bundle's own folder.
