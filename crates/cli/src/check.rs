use std::fs;
use std::path::Path;

use craft_plugin::{MANIFEST_FILE, ParamKind, RunMode};
use craft_plugin_host::Bundle;
use craft_plugin_host::testing::TestPlugin;

use crate::{Result, file_in, pack, read_manifest};

pub(crate) fn run(directory: &Path) -> Result<()> {
    let dir = directory.canonicalize()?;
    let (manifest, text) = read_manifest(&dir)?;
    if !manifest.has_wasm() {
        return Err("check needs a WASM entry in plugin.json".into());
    }
    let staged = tempfile::tempdir()?;
    fs::write(staged.path().join(MANIFEST_FILE), text)?;
    for name in pack::referenced_files(&manifest).into_iter().filter(|name| *name != MANIFEST_FILE) {
        let source = file_in(&dir, name)?;
        let destination = staged.path().join(name);
        let parent = destination.parent().ok_or("invalid bundle path")?;
        fs::create_dir_all(parent)?;
        fs::copy(source, destination)?;
    }
    let bundle = Bundle::open(staged.path())?.with_mode(RunMode::Sandboxed);
    let plugin = TestPlugin::load(&bundle)?;
    let contributions = plugin.plugin().contributions();
    craft_plugin_host::validate(&bundle.manifest, contributions)?;
    for effect in &contributions.effects {
        let render = plugin.render(&effect.id);
        let source = render.source();
        let render =
            effect.params.iter().filter(|param| param.kind == ParamKind::Layer).fold(render, |render, param| render.layer(&param.id, source.clone()));
        render.run().map_err(|error| format!("effect `{}` failed to render: {error}", effect.id))?;
    }
    println!("Checked {} and rendered {} effect(s).", bundle.manifest.id, contributions.effects.len());
    Ok(())
}
