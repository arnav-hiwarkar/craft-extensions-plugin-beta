use crate::caller::Identity;
use crate::host::{Code, OpError, SurfaceChange};
use craft_ext_core::id::ExtensionId;
use craft_ext_core::ui::handles::Overlay;
use craft_ext_core::ui::menu::{Keymap, MenuItem, Target};
use craft_ext_core::ui::surface::{PluginSurfaces, SurfaceSpec};
use craft_ext_core::ui::tree::Node;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::BTreeMap;

struct Owned {
    caller: Identity,
    surfaces: PluginSurfaces,
    shown: BTreeMap<String, (u64, Node)>,
    menu: Vec<MenuItem>,
}

#[derive(Default)]
pub(crate) struct Surfaces {
    owned: BTreeMap<ExtensionId, Owned>,
    keys: Keymap,
    pending: Vec<(Identity, SurfaceChange)>,
}

impl Surfaces {
    pub(crate) fn serve(&mut self, caller: &Identity, op: &str, args: Value) -> Result<Value, OpError> {
        let owner = caller.plugin.as_str();
        let owned = self.owned.entry(caller.plugin.clone()).or_insert_with(|| Owned {
            caller: caller.clone(),
            surfaces: PluginSurfaces::new(owner),
            shown: BTreeMap::new(),
            menu: Vec::new(),
        });
        owned.caller.clone_from(caller);
        let change = match op {
            "ui.show" => {
                let spec: SurfaceSpec = field(op, &args, "surface")?;
                let (rev, tree) = (rev(op, &args)?, tree(op, &args, "tree")?);
                owned.surfaces.open(spec.clone(), &mut self.keys).map_err(|e| OpError::invalid(format!("{op}: {e}")))?;
                owned.shown.insert(spec.key().to_owned(), (rev, tree.clone()));
                SurfaceChange::Show { spec, rev, tree }
            }
            "ui.update" => {
                let key = key(op, &args)?;
                let (rev, tree) = (newer(op, owned, &key, &args)?, tree(op, &args, "tree")?);
                owned.shown.insert(key.clone(), (rev, tree.clone()));
                SurfaceChange::Update { key, rev, tree }
            }
            "ui.overlay" => {
                let key = key(op, &args)?;
                if !matches!(owned.surfaces.get(&key), Some(SurfaceSpec::Overlay { .. })) {
                    return Err(OpError::not_found(&format!("overlay {key} open for this plugin")));
                }
                let rev = newer(op, owned, &key, &args)?;
                let overlay: Overlay = field(op, &args, "overlay")?;
                overlay.validate().map_err(|e| OpError::invalid(format!("{op}: {e}")))?;
                owned.shown.entry(key.clone()).and_modify(|shown| shown.0 = rev);
                SurfaceChange::Overlay { key, rev, overlay }
            }
            "ui.tool" => {
                let key = key(op, &args)?;
                let mut spec = match owned.surfaces.get(&key) {
                    Some(spec @ SurfaceSpec::Tool { .. }) => spec.clone(),
                    _ => return Err(OpError::not_found(&format!("tool {key} open for this plugin"))),
                };
                let rev = newer(op, owned, &key, &args)?;
                if let SurfaceSpec::Tool { options, .. } = &mut spec {
                    *options = Some(Box::new(tree(op, &args, "options")?));
                }
                owned.surfaces.open(spec.clone(), &mut self.keys).map_err(|e| OpError::invalid(format!("{op}: {e}")))?;
                let tree = owned.shown.get(&key).map(|(_, tree)| tree.clone()).unwrap_or(Node::Separator);
                owned.shown.insert(key, (rev, tree.clone()));
                SurfaceChange::Show { spec, rev, tree }
            }
            "ui.close" => {
                let key = key(op, &args)?;
                if !owned.surfaces.close(&key, &mut self.keys) {
                    return Err(OpError::not_found(&format!("surface {key} open for this plugin")));
                }
                owned.shown.remove(&key);
                SurfaceChange::Close { key }
            }
            "ui.menu" => {
                let items: Vec<MenuItem> = field(op, &args, "items")?;
                if let Some(item) = items.iter().find(|item| !caller.contributions.contains(&item.command)) {
                    return Err(OpError::denied(format!("{op}: {} is not a contribution of {owner}", item.command)));
                }
                let mut keys = self.keys.clone();
                for item in &owned.menu {
                    keys.unbind(owner, &Target::Command(item.command.clone()));
                }
                keys.bind_menu(owner, &items).map_err(|e| OpError::invalid(format!("{op}: {e}")))?;
                self.keys = keys;
                owned.menu.clone_from(&items);
                SurfaceChange::Menu(items)
            }
            _ => return Err(OpError::not_found(&format!("interface operation {op}"))),
        };
        self.pending.push((caller.clone(), change));
        Ok(json!(null))
    }

    pub(crate) fn retain(&mut self, running: impl Fn(&ExtensionId) -> bool) {
        let gone: Vec<ExtensionId> = self.owned.keys().filter(|plugin| !running(plugin)).cloned().collect();
        for plugin in gone {
            let Some(owned) = self.owned.remove(&plugin) else { continue };
            self.keys.release(plugin.as_str());
            for spec in owned.surfaces.all() {
                self.pending.push((owned.caller.clone(), SurfaceChange::Close { key: spec.key().to_owned() }));
            }
            if !owned.menu.is_empty() {
                self.pending.push((owned.caller, SurfaceChange::Menu(Vec::new())));
            }
        }
    }

    pub(crate) fn take(&mut self) -> Vec<(Identity, SurfaceChange)> {
        std::mem::take(&mut self.pending)
    }
}

fn field<T: DeserializeOwned>(op: &str, args: &Value, name: &str) -> Result<T, OpError> {
    let value = args.get(name).ok_or_else(|| OpError::invalid(format!("{op}: expected \"{name}\"")))?;
    serde_json::from_value(value.clone()).map_err(|e| OpError::invalid(format!("{op}: \"{name}\" is not valid: {e}")))
}

fn key(op: &str, args: &Value) -> Result<String, OpError> {
    args.get("surface")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| OpError::invalid(format!("{op}: expected \"surface\": a surface key")))
}

fn rev(op: &str, args: &Value) -> Result<u64, OpError> {
    args.get("rev").and_then(Value::as_u64).ok_or_else(|| OpError::invalid(format!("{op}: expected \"rev\": a whole number")))
}

fn tree(op: &str, args: &Value, name: &str) -> Result<Node, OpError> {
    let value = args.get(name).ok_or_else(|| OpError::invalid(format!("{op}: expected \"{name}\"")))?;
    Node::parse(value).map_err(|e| OpError::invalid(format!("{op}: {e}")))
}

fn newer(op: &str, owned: &Owned, key: &str, args: &Value) -> Result<u64, OpError> {
    let last = owned.shown.get(key).map(|(rev, _)| *rev).ok_or_else(|| OpError::not_found(&format!("surface {key} open for this plugin")))?;
    let rev = rev(op, args)?;
    if rev <= last {
        return Err(OpError::new(Code::Stale, format!("{op}: revision {rev} is not newer than {last}")));
    }
    Ok(rev)
}
