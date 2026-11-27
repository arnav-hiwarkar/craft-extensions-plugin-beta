# Plugin installs and updates

Installed releases never change. Every consent names the exact bytes it approved.

## Layout

| Path | What |
|---|---|
| `<suite>/plugins/<id>/<digest>/` | One installed release, named by its bundle digest. Holds `.origin.json` (file or store, archive sha256, vendor) and `.leases/`, both outside the digest. |
| `<suite>/plugins/<id>/.current` | The digest the store offers: the release installed last, or the one a rollback chose. |
| `<suite>/plugins/.tmp/` | Unpacking and deleting happen here. Anything left in it is garbage. |
| `<suite>/plugins/.data/<id>/` | The plugin's data. One folder per id, shared by all its releases. |
| `<suite>/apps/<app>/state.json` | Per plugin id: the approved version and digest, grants, the full-access choice, enabled, quarantine. |

## Rules

1. **Publish.** Unpack or copy into `.tmp/<random>/`, then hash those bytes and check them. One rename moves the
   folder to `<id>/<digest>/`. If that folder already exists and its files still match, the copy is thrown
   away, so installing the same bytes twice does nothing. A damaged folder that no app is running is replaced.
   The install makes the new digest current. It turns nothing on.
2. **Locks.** The install lock (`plugins/.install.lock`) covers publish, approve, rebind, rollback,
   uninstall and collection. Each app's `state.lock` covers every write to its `state.json`. They are always
   taken in that order. Taking a lease takes the install lock shared.
3. **Approve.** An approval names a digest folder. Under both locks the store reads that folder, checks that
   its files hash to its name (and to the digest the consent sheet showed), checks revocations with the origin
   from the same folder, and only then writes the consent.
4. **Load.** `Registry::bundle(id)` is the folder this app approved. `Registry::approved` takes a lease on
   that folder, hashes it, and checks grants, full access and revocations against the manifest it just read.
   The returned `Bundle` and every clone of it hold the lease. Wasm bytes and native helpers read the digest
   folder directly. There are no snapshot copies.
5. **Update.** An update installs the new digest. `Registry::rebind(id)` then moves each app whose enabled
   consent covers the new manifest (every permission granted, full access chosen if the plugin is native only).
   For the other apps, `Registry::pending(id)` returns the new release. The manager shows "Update waiting for
   your approval", and its consent sheet is bound to that digest. Those apps keep running their approved
   release until they approve the new one.
6. **Rollback.** The current version moves back to the newest older release that is still installed. If
   there is none, the store reinstalls the verified kept download. Apps whose consent covers the older release
   move back to it.
7. **Collect.** Under the install lock, the store deletes a digest folder only when no app's consent names it,
   no lease on it is held, and it is not current. A deleted folder is renamed into `.tmp/` first, so a
   half-deleted folder never keeps its name. A lease file that nobody holds a lock on is stale and does not
   count.
8. **Uninstall.** Clear every app's consent for the id, remove `.current`, then collect. A folder a running
   app still leases stays on disk, but no app can see it. The next install collects it once the lease ends.
9. **Open.** Opening a registry repairs nothing and recovers nothing, because nothing is ever swapped. It only
   deletes `.tmp/` leftovers, under the install lock. It also converts the old `<plugins>/<id>/` layout once:
   the folder is moved to `.convert-<random>`, then published as `<id>/<digest>`. Its origin comes along. A
   conversion cut short finishes on the next open.

## API (`craft_ext_store::Registry`)

- `bundles()`, `bundle(id)`: the release this app loads.
- `current(id)`: the release the store offers.
- `versions(id)`: every installed release, oldest first.
- `version(id, digest)`: one installed release.
- `pending(id)`: the current release, when this app approved another one and its consent does not cover the
  current one.
- `approve(&bundle)`, `approve_digest(&bundle, shown)`: approve exactly that digest folder.
- `rebind(id)`, `make_current(id, digest)`, `uninstall(id)`, `disable(id)`.
- `approved(&bundle)`: the load check. It holds a lease. `revocation_of(&bundle)` reads the origin from the
  bundle's own folder.
