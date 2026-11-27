use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::{Result, pack, read_manifest};

const TARGET: &str = "wasm32-unknown-unknown";

#[derive(Deserialize)]
#[serde(tag = "reason")]
enum Message {
    #[serde(rename = "compiler-artifact")]
    Artifact { manifest_path: PathBuf, filenames: Vec<PathBuf> },
    #[serde(rename = "compiler-message")]
    Diagnostic { message: Diagnostic },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Diagnostic {
    rendered: Option<String>,
}

pub(crate) fn run(directory: &Path) -> Result<()> {
    let dir = directory.canonicalize()?;
    let (manifest, _) = read_manifest(&dir)?;
    let wasm = manifest.entry.wasm.as_deref().ok_or("plugin.json needs a WASM entry to build")?;
    let target = dir.join(wasm);
    let parent = target.parent().ok_or("invalid WASM entry path")?;
    if !parent.canonicalize()?.starts_with(&dir) || target == dir.join(craft_plugin::MANIFEST_FILE) || target == dir.join("Cargo.toml") {
        return Err("the WASM entry must be a separate file inside the plugin directory".into());
    }

    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let manifest_path = dir.join("Cargo.toml");
    let mut child = Command::new(cargo)
        .current_dir(&dir)
        .args(["build", "--target", TARGET, "--release", "--lib", "--message-format=json-render-diagnostics", "--manifest-path"])
        .arg(&manifest_path)
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("Cargo did not provide output")?;
    let artifacts = artifacts(BufReader::new(stdout), &manifest_path);
    let status = child.wait()?;
    if !status.success() {
        return Err(format!("Cargo build failed ({status})").into());
    }
    let artifacts = artifacts?;
    let [artifact] = artifacts.as_slice() else {
        return Err("expected one WASM library from Cargo; set crate-type = [\"cdylib\"] in Cargo.toml".into());
    };
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    io::copy(&mut File::open(artifact)?, &mut output)?;
    output.persist(&target)?;
    pack::run(&dir)
}

fn artifacts(stdout: impl BufRead, manifest_path: &Path) -> Result<Vec<PathBuf>> {
    let mut artifacts = Vec::new();
    for line in stdout.lines() {
        let line = line?;
        match serde_json::from_str::<Message>(&line) {
            Ok(Message::Artifact { manifest_path: source, filenames }) if fs::canonicalize(&source).is_ok_and(|path| path == manifest_path) => {
                artifacts.extend(filenames.into_iter().filter(|path| path.extension().is_some_and(|ext| ext == "wasm")));
            }
            Ok(Message::Diagnostic { message: Diagnostic { rendered: Some(rendered) } }) => eprint!("{rendered}"),
            Ok(_) => {}
            Err(_) => eprintln!("{line}"),
        }
    }
    Ok(artifacts)
}
