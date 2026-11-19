use craft_ext_core::manifest::MANIFEST_NAME;
use craft_ext_core::manifest::v2::Manifest;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

pub const UI: &str = "figma_ui";
pub const ENTRY: &str = "main.js";
pub const SHELL: &str = "ui.html";
const SHELL_SOURCE: &str = include_str!("../../../sdk/js/figma-compat/ui-shell.html");
const CONTRACT: &str = "figcraft.session@1.0";
const MAX_SOURCE: u64 = 8 << 20;
const MAX_ID: usize = 40;

pub struct Converted {
    pub manifest: Manifest,
    pub commands: Vec<Command>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub contribution: String,
    pub figma: String,
    pub label: String,
}

pub fn convert(source: &Path, out: &Path) -> Result<Converted, String> {
    let figma: Value = serde_json::from_slice(&read(source, "manifest.json")?).map_err(|e| format!("manifest.json is not JSON: {e}"))?;
    let text = |key: &str| figma.get(key).and_then(Value::as_str).filter(|v| !v.trim().is_empty());
    let name = text("name").ok_or("manifest.json has no name")?;
    let figma_id = text("id").ok_or("manifest.json has no id")?;
    let main = text("main").ok_or("manifest.json has no main script")?;
    if let Some(editors) = figma.get("editorType").and_then(Value::as_array)
        && !editors.iter().any(|e| e == "figma")
    {
        return Err(format!("{name} is made for {editors:?}, not the Figma design editor that FigCraft follows"));
    }
    let code = utf8(read(source, main)?, main)?;
    let (html, ui_files) = match figma.get("ui") {
        None | Some(Value::Null) => (None, None),
        Some(Value::String(path)) => (Some(utf8(read(source, path)?, path)?), None),
        Some(Value::Object(files)) => {
            let mut loaded = Map::new();
            for (key, path) in files {
                let path = path.as_str().ok_or_else(|| format!("ui.{key} is not a file path"))?;
                loaded.insert(key.clone(), Value::String(utf8(read(source, path)?, path)?));
            }
            (None, Some(Value::Object(loaded)))
        }
        Some(other) => return Err(format!("ui is {other}, not a file path or a map of them")),
    };
    let has_ui = html.is_some() || ui_files.is_some() || code.contains("showUI");
    let commands = commands(&figma, name)?;
    let id = format!("com.figma.p{}", slug(figma_id, '-').ok_or_else(|| format!("the Figma id {figma_id} has no letters or digits"))?);
    let toml = manifest(&id, name, figma_id, &commands, has_ui)?;
    let manifest = Manifest::parse(toml.as_bytes()).map_err(|e| format!("the converted manifest is invalid: {e}"))?;
    let spec = json!({
        "id": figma_id,
        "name": name,
        "code": code,
        "html": html,
        "uiFiles": ui_files,
        "ui": has_ui.then_some(UI),
    });
    let mut entry = format!("import {{ plugin }} from \"craft:figma\";\nconst figma = plugin({spec});\n");
    for (at, command) in commands.iter().enumerate() {
        entry.push_str(&format!(
            "const command{at} = figma.command({});\nexport {{ command{at} as {} }};\n",
            json!(command.figma),
            command.contribution
        ));
    }
    if has_ui {
        entry.push_str(&format!("export const {UI} = figma.ui;\n"));
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{} cannot be created: {e}", out.display()))?;
    let write = |file: &str, body: &str| std::fs::write(out.join(file), body).map_err(|e| format!("{file} cannot be written: {e}"));
    write(MANIFEST_NAME, &toml)?;
    write(ENTRY, &entry)?;
    if has_ui {
        write(SHELL, &SHELL_SOURCE.replacen("<html>", &format!("<html data-plugin=\"{}\">", attribute(figma_id)), 1))?;
    }
    Ok(Converted { manifest, commands })
}

pub fn cli(args: &[String]) -> Result<Value, String> {
    match args {
        [verb, source, out] if verb == "convert" => {
            let converted = convert(Path::new(source), Path::new(out))?;
            Ok(json!({
                "id": converted.manifest.id.as_str(),
                "out": out,
                "commands": converted.commands.iter().map(|c| json!({ "contribution": c.contribution, "figma": c.figma, "label": c.label })).collect::<Vec<_>>(),
            }))
        }
        _ => Err("usage: craft-ext figma convert <figma-plugin-folder> <out-folder>".into()),
    }
}

fn commands(figma: &Value, name: &str) -> Result<Vec<Command>, String> {
    let mut leaves = Vec::new();
    if let Some(menu) = figma.get("menu") {
        flatten(menu, &mut leaves)?;
    }
    if leaves.is_empty() {
        leaves.push((name.to_owned(), String::new()));
    }
    let mut taken = BTreeSet::from([UI.to_owned()]);
    let mut out = Vec::new();
    for (label, command) in leaves {
        let base = slug(&command, '_')
            .filter(|s| s.starts_with(|c: char| c.is_ascii_lowercase()))
            .unwrap_or_else(|| format!("c_{}", slug(&command, '_').unwrap_or_else(|| "run".into())));
        let base: String = base.chars().take(MAX_ID).collect();
        let contribution = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}_{n}") }).find(|id| !taken.contains(id)).unwrap_or(base);
        taken.insert(contribution.clone());
        out.push(Command { contribution, figma: command, label: clip(&label, 64) });
    }
    Ok(out)
}

fn flatten(menu: &Value, into: &mut Vec<(String, String)>) -> Result<(), String> {
    for item in menu.as_array().ok_or("menu is not a list")? {
        if item.get("separator").is_some() {
            continue;
        }
        if let Some(sub) = item.get("menu") {
            flatten(sub, into)?;
            continue;
        }
        let label = item.get("name").and_then(Value::as_str).ok_or("a menu item has no name")?;
        let command = item.get("command").and_then(Value::as_str).ok_or_else(|| format!("menu item {label} has no command"))?;
        into.push((label.to_owned(), command.to_owned()));
    }
    Ok(())
}

fn manifest(id: &str, name: &str, figma_id: &str, commands: &[Command], has_ui: bool) -> Result<String, String> {
    let mut contributions: Vec<Value> = commands
        .iter()
        .map(|command| {
            json!({
                "id": command.contribution,
                "kind": "command",
                "contract": CONTRACT,
                "label": command.label,
                "permissions": ["document.read:document", "document.edit:document"],
                "optional_permissions": ["app.events", "files.write:picked"],
            })
        })
        .collect();
    if has_ui {
        contributions.push(json!({ "id": UI, "kind": "window", "contract": CONTRACT, "label": clip(name, 64), "entry": SHELL }));
    }
    let manifest = json!({
        "schema": 3,
        "id": id,
        "name": clip(name, 64),
        "version": "1.0.0",
        "license": "LicenseRef-Figma-Community",
        "source": format!("https://www.figma.com/community/plugin/{}", slug(figma_id, '-').unwrap_or_default()),
        "summary": clip(&format!("Figma plugin {name}, converted to run on FigCraft's figma-compat shim"), 140),
        "apps": ["figcraft"],
        "runtime": { "kind": "js", "entry": ENTRY },
        "contribution": contributions,
    });
    toml::to_string(&manifest).map_err(|e| e.to_string())
}

fn clip(text: &str, max: usize) -> String {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(max).collect()
}

fn slug(text: &str, gap: char) -> Option<String> {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with(gap) {
            out.push(gap);
        }
    }
    let out = out.trim_matches(gap).to_owned();
    (!out.is_empty()).then_some(out)
}

fn attribute(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

fn utf8(bytes: Vec<u8>, path: &str) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|_| format!("{path} is not UTF-8 text"))
}

fn read(root: &Path, relative: &str) -> Result<Vec<u8>, String> {
    let path = Path::new(relative);
    if relative.is_empty() || !path.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir)) {
        return Err(format!("{relative} is not a path inside the plugin folder"));
    }
    let root = root.canonicalize().map_err(|e| format!("{} cannot be opened: {e}", root.display()))?;
    let file: PathBuf = root.join(path).canonicalize().map_err(|e| format!("{relative} cannot be read: {e}"))?;
    if !file.starts_with(&root) || !file.is_file() {
        return Err(format!("{relative} is not a file inside the plugin folder"));
    }
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_SOURCE {
        return Err(format!("{relative} is larger than {} MiB", MAX_SOURCE >> 20));
    }
    std::fs::read(&file).map_err(|e| format!("{relative} cannot be read: {e}"))
}
