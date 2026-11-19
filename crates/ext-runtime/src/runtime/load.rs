use super::wire::Wire;
use crate::supervisor::{Key, Plugin, Process};
use craft_ext_core::id::{AppId, ExtensionId};
use craft_ext_core::manifest::MANIFEST_NAME;
use craft_ext_core::manifest::v2::{Engine, Kind, Manifest};
use craft_ext_core::permission::Permission;
use craft_ext_ipc::EngineKind;
use craft_ext_store::Store;
use craft_ext_store::view::{EnabledRelease, GrantView};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

pub(crate) struct Loaded {
    pub(crate) plugin: Plugin,
    pub(crate) name: String,
    pub(crate) wire: Wire,
    pub(crate) declared: Arc<[Permission]>,
    pub(crate) contributions: BTreeMap<String, (String, Kind)>,
}

pub(crate) type Problems = Vec<(ExtensionId, String)>;

pub(crate) fn load(store: &Store, view: &GrantView, app: &AppId) -> (BTreeMap<ExtensionId, Loaded>, Problems) {
    let enabled = view.enabled_contributions(app);
    let mut problems = enabled.problems;
    let mut loaded = BTreeMap::new();
    for release in enabled.releases {
        let id = release.0.clone();
        match one(store, app, release) {
            Ok(Some(plugin)) => {
                loaded.insert(id, plugin);
            }
            Ok(None) => {}
            Err(problem) => problems.push((id, problem)),
        }
    }
    (loaded, problems)
}

fn one(store: &Store, app: &AppId, (id, version, dir, _, enabled): EnabledRelease) -> Result<Option<Loaded>, String> {
    if enabled.is_empty() {
        return Ok(None);
    }
    let manifest = read(&dir, MANIFEST_NAME)?;
    let parsed = Manifest::parse(&manifest).map_err(|e| format!("release {version} cannot be read: {e}"))?;
    let (process, wire) = match (&parsed.runtime, &parsed.native) {
        (Some(runtime), _) if runtime.kind == Engine::Wasm => {
            (Process::Worker { engine: EngineKind::Wasm, archive: read(&dir, &runtime.entry)?, manifest }, Wire::of(EngineKind::Wasm))
        }
        (Some(_), _) => {
            let handle = dir.to_str().ok_or("the release folder is not a UTF-8 path")?.as_bytes().to_vec();
            (Process::Worker { engine: EngineKind::Js, archive: handle, manifest }, Wire::of(EngineKind::Js))
        }
        (None, Some(native)) => {
            let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
            let exe = native.executables.get(&platform).ok_or_else(|| format!("release {version} has no helper for {platform}"))?;
            (Process::Native { exe: dir.join(exe) }, Wire::of(EngineKind::Wasm))
        }
        (None, None) => return Ok(None),
    };
    let data = store.private_dir(app, &id);
    std::fs::create_dir_all(&data).map_err(|e| format!("the data folder {} cannot be made: {e}", data.display()))?;
    let contributions = parsed.contributions.iter().filter(|c| enabled.contains(&c.id)).map(|c| (c.id.clone(), (c.label.clone(), c.kind))).collect();
    Ok(Some(Loaded {
        plugin: Plugin { key: Key { id, version }, package: dir, data, process },
        name: parsed.name.clone(),
        wire,
        declared: parsed.permissions().cloned().collect(),
        contributions,
    }))
}

fn read(dir: &Path, name: &str) -> Result<Vec<u8>, String> {
    std::fs::read(dir.join(name)).map_err(|e| format!("{name} cannot be read from the release: {e}"))
}
