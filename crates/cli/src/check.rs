use std::collections::BTreeSet;
use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};

use craft_plugin::{MANIFEST_FILE, Manifest, ParamKind, RunMode};
use craft_plugin_host::Bundle;
use craft_plugin_host::testing::{Picture, Render, TestPlugin};

use crate::{Result, file_in, fixture, pack};

pub(crate) fn run(directory: &Path, bless: bool) -> Result<()> {
    let unknown = Context { plugin: &directory.display().to_string(), contribution: "bundle" };
    let dir = directory.canonicalize().map_err(|error| unknown.error("manifest", error))?;
    let path = dir.join(MANIFEST_FILE);
    let text = fs::read_to_string(&path).map_err(|error| unknown.error("manifest", format_args!("{}: {error}", path.display())))?;
    let raw: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| unknown.error("manifest", format_args!("{}: {error}", path.display())))?;
    let context = Context { plugin: raw["id"].as_str().unwrap_or(unknown.plugin), contribution: "bundle" };
    let manifest = Manifest::parse(&text).map_err(|error| context.error("manifest", format_args!("{}: {error}", path.display())))?;
    if !manifest.has_wasm() {
        return Err(context.error("manifest", "check needs a WASM entry in plugin.json"));
    }
    let staged = tempfile::tempdir().map_err(|error| context.error("load", error))?;
    let bundle = stage(&dir, staged.path(), &manifest, &text).map_err(|error| context.error("load", error))?;
    let plugin = TestPlugin::load(&bundle).map_err(|error| match error.strip_prefix("the plugin could not be loaded: ") {
        Some(detail) if described_contribution(detail).is_none() => context.error("load", error),
        Some(detail) => context.describe(detail, &error),
        None => context.describe(&error, &error),
    })?;
    let contributions = plugin.plugin().contributions();
    craft_plugin_host::validate(&bundle.manifest, contributions).map_err(|error| context.describe(&error, &error))?;

    let fixtures = fixture_dirs(&dir).map_err(|error| context.error("fixture compare", error))?;
    if bless && fixtures.is_empty() {
        return Err(context.error("fixture compare", "no fixtures to bless"));
    }
    let mut tested = BTreeSet::new();
    for folder in &fixtures {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let contribution = format!("fixture `{name}`");
        let fixture_context = Context { contribution: &contribution, ..context };
        let config =
            file_in(folder, "params.json").and_then(|path| Ok(fs::read(path)?)).map_err(|error| fixture_context.error("fixture compare", error))?;
        let config: fixture::Fixture = serde_json::from_slice(&config).map_err(|error| fixture_context.error("fixture compare", error))?;
        let contribution = format!("effect `{}` fixture `{name}`", config.effect);
        let effect_context = Context { contribution: &contribution, ..context };
        let effect = contributions
            .effects
            .iter()
            .find(|effect| effect.id == config.effect)
            .ok_or_else(|| effect_context.error("describe", "unknown effect"))?;
        let source = config.source(folder).map_err(|error| effect_context.error("fixture compare", error))?;
        let render = plugin.render(&effect.id).with(config.params).input(source.clone());
        let actual = render_effect(effect_context, effect, render, source)?;
        fixture::compare(folder, &actual, config.tolerance, bless).map_err(|error| effect_context.error("fixture compare", error))?;
        tested.insert(&effect.id);
    }
    for effect in contributions.effects.iter().filter(|effect| !tested.contains(&effect.id)) {
        let contribution = format!("effect `{}`", effect.id);
        let render = plugin.render(&effect.id);
        let source = render.source();
        render_effect(Context { contribution: &contribution, ..context }, effect, render, source)?;
    }
    match (fixtures.len(), bless) {
        (0, _) => println!("no fixtures: smoke render only"),
        (1, false) => println!("1 fixture passed"),
        (count, false) => println!("{count} fixtures passed"),
        (1, true) => println!("1 fixture blessed"),
        (count, true) => println!("{count} fixtures blessed"),
    }
    println!("Checked {} and rendered {} effect(s).", manifest.id, contributions.effects.len());
    Ok(())
}

#[derive(Clone, Copy)]
struct Context<'a> {
    plugin: &'a str,
    contribution: &'a str,
}

impl Context<'_> {
    fn describe(self, detail: &str, error: &str) -> Box<dyn std::error::Error> {
        match described_contribution(detail) {
            Some(contribution) => Context { contribution, ..self }.error("describe", error),
            None => self.error("describe", error),
        }
    }

    fn error(self, phase: &str, error: impl Display) -> Box<dyn std::error::Error> {
        format!("plugin `{}`, {}, {phase}: {error}", self.plugin, self.contribution).lines().map(str::trim).collect::<Vec<_>>().join(" ").into()
    }
}

fn described_contribution(error: &str) -> Option<&str> {
    let (kind, rest) = error.split_once(" `")?;
    if !matches!(kind, "effect" | "effect id" | "panel" | "command" | "task" | "tool") {
        return None;
    }
    let (id, _) = rest.split_once('`')?;
    error.get(..kind.len() + id.len() + 3)
}

fn render_effect(context: Context<'_>, effect: &craft_plugin::EffectSpec, render: Render<'_>, source: Picture) -> Result<Picture> {
    let render =
        effect.params.iter().filter(|param| param.kind == ParamKind::Layer).fold(render, |render, param| render.layer(&param.id, source.clone()));
    render.layout().map_err(|error| context.error("layout", error))?;
    render.run().map_err(|error| context.error("render", error))
}

fn fixture_dirs(dir: &Path) -> Result<Vec<PathBuf>> {
    let root = dir.join("fixtures");
    match root.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Err(format!("{} must be a directory", root.display()).into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    }
    let mut fixtures = Vec::new();
    for entry in root.read_dir()? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(format!("{} is a symlink; fixture entries must not be symlinks", entry.path().display()).into());
        }
        if kind.is_dir() {
            fixtures.push(entry.path());
        }
    }
    fixtures.sort();
    Ok(fixtures)
}

fn stage(dir: &Path, staged: &Path, manifest: &Manifest, text: &str) -> Result<Bundle> {
    fs::write(staged.join(MANIFEST_FILE), text)?;
    for name in pack::referenced_files(manifest).into_iter().filter(|name| *name != MANIFEST_FILE) {
        let source = file_in(dir, name)?;
        let destination = staged.join(name);
        let parent = destination.parent().ok_or("invalid bundle path")?;
        fs::create_dir_all(parent)?;
        fs::copy(source, destination)?;
    }
    Ok(Bundle::open(staged)?.with_mode(RunMode::Sandboxed))
}
