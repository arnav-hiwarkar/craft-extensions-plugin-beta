//! `craft-ext-store`: maintainer and store commands over the suite store and the signed catalogue.

use craft_ext_core::catalogue::{Index, PackageFile, Severity};
use craft_ext_core::id::{AppId, ExtensionId};
use craft_ext_core::signature::{PublicKey, SecretKey, trusted_keys, verify};
use craft_ext_market::{Catalogue, Curl, DEFAULT_INDEX};
use craft_ext_store::location::{Os, root_for};
use craft_ext_store::{Origin, Registry, Source};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "craft-ext-store index keygen --out <file>
craft-ext-store index sign --key <seed-file> [--dir <dist>]
craft-ext-store index verify --pub <hex> [--dir <dist>]
craft-ext-store install <file|id> --app <app> [--suite <dir>] [--index <url>]
craft-ext-store list --app <app> [--suite <dir>]
craft-ext-store enable <id> --app <app> [--suite <dir>]
craft-ext-store disable <id> --app <app> [--suite <dir>]";

type Outcome = Result<String, String>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(text) => {
            eprintln!("{text}");
            ExitCode::FAILURE
        }
    }
}

struct Args<'a> {
    words: Vec<&'a str>,
    options: Vec<(&'a str, &'a str)>,
}

impl<'a> Args<'a> {
    fn parse(args: &'a [String]) -> Result<Args<'a>, String> {
        let mut words = Vec::new();
        let mut options = Vec::new();
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.strip_prefix("--") {
                Some(name) => options.push((name, iter.next().map(String::as_str).ok_or_else(|| format!("--{name} needs a value"))?)),
                None => words.push(arg.as_str()),
            }
        }
        Ok(Args { words, options })
    }

    fn opt(&self, name: &str) -> Option<&'a str> {
        self.options.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    fn need(&self, name: &str) -> Result<&'a str, String> {
        self.opt(name).ok_or_else(|| format!("--{name} is required\n{USAGE}"))
    }

    fn suite(&self) -> Result<PathBuf, String> {
        match self.opt("suite") {
            Some(dir) => Ok(PathBuf::from(dir)),
            None => root_for(Os::current(), |name| std::env::var(name).ok()).map_err(|e| e.to_string()),
        }
    }

    fn registry(&self) -> Result<Registry, String> {
        let app = self.need("app")?;
        AppId::new(app).map_err(|e| format!("{app}: {e}"))?;
        let suite = self.suite()?;
        let mut registry = Registry::for_app(&suite, app);
        if let Ok(index) = catalogue(self, &suite).cached() {
            registry.set_revocations(index.revocations);
        }
        Ok(registry)
    }
}

fn run(args: &[String]) -> Outcome {
    let a = Args::parse(args)?;
    match a.words.as_slice() {
        ["index", "keygen"] => keygen(Path::new(a.need("out")?)),
        ["index", "sign"] => sign(&dist(&a), Path::new(a.need("key")?)),
        ["index", "verify"] => verify_dist(&dist(&a), a.need("pub")?),
        ["install", what] => install(&a, what),
        ["list"] => list(&a),
        ["enable", id] => {
            let mut registry = a.registry()?;
            let bundle = find(&registry, id)?;
            registry.approve(&bundle).map_err(|e| e.to_string())?;
            Ok(format!("{id} {} enabled in {}", bundle.manifest.version, registry_app(&a)))
        }
        ["disable", id] => {
            a.registry()?.disable(id).map_err(|e| e.to_string())?;
            Ok(format!("{id} disabled in {}", registry_app(&a)))
        }
        _ => Err(USAGE.to_string()),
    }
}

fn registry_app<'a>(a: &Args<'a>) -> &'a str {
    a.opt("app").unwrap_or_default()
}

fn dist(a: &Args<'_>) -> PathBuf {
    PathBuf::from(a.opt("dir").unwrap_or("dist"))
}

fn keygen(out: &Path) -> Outcome {
    let seed = random_seed()?;
    let key = SecretKey::from_seed(seed);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(out).map_err(|e| format!("{}: {e}", out.display()))?;
    std::io::Write::write_all(&mut file, hex_seed(&seed).as_bytes()).map_err(|e| e.to_string())?;
    Ok(format!("public key {}\nadd it to craft_ext_core::TRUSTED_KEYS", key.public().to_hex()))
}

#[cfg(not(target_family = "wasm"))]
fn random_seed() -> Result<[u8; 32], String> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| e.to_string())?;
    Ok(seed)
}

#[cfg(target_family = "wasm")]
fn random_seed() -> Result<[u8; 32], String> {
    Err("keys are made on a desktop".into())
}

fn hex_seed(seed: &[u8; 32]) -> String {
    seed.iter().map(|b| format!("{b:02x}")).collect()
}

fn sign(dist: &Path, key: &Path) -> Outcome {
    let seed = std::fs::read_to_string(key).map_err(|e| format!("{}: {e}", key.display()))?;
    let key = SecretKey::from_hex(&seed).map_err(|e| e.to_string())?;
    let index = std::fs::read(dist.join("index.json")).map_err(|e| format!("{}: {e}", dist.display()))?;
    let parsed = Index::parse_cached(&index).map_err(|e| e.to_string())?;
    std::fs::write(dist.join("index.json.sig"), key.sign(&index)).map_err(|e| e.to_string())?;
    Ok(format!("signed serial {} with {}", parsed.serial, key.public().to_hex()))
}

fn verify_dist(dist: &Path, public: &str) -> Outcome {
    let key = PublicKey::from_hex(public).map_err(|e| e.to_string())?;
    let read = |name: &str| std::fs::read(dist.join(name)).map_err(|e| format!("{name}: {e}"));
    let (index, sig) = (read("index.json")?, read("index.json.sig")?);
    verify(&index, &sig, &[key]).map_err(|e| e.to_string())?;
    let parsed = Index::parse_cached(&index).map_err(|e| e.to_string())?;
    Ok(format!("signature ok, serial {}, expires {}", parsed.serial, parsed.expires))
}

fn catalogue(a: &Args<'_>, suite: &Path) -> Catalogue<Curl> {
    let keys = match a.opt("pub").map(PublicKey::from_hex) {
        Some(Ok(key)) => vec![key],
        _ => trusted_keys(),
    };
    Catalogue::new(Curl::default(), a.opt("index").unwrap_or(DEFAULT_INDEX), keys, suite.join("catalogue"))
}

fn install(a: &Args<'_>, what: &str) -> Outcome {
    let mut registry = a.registry()?;
    let path = Path::new(what);
    if path.exists() {
        let bundle = registry.install(path).map_err(|e| e.to_string())?;
        return Ok(format!(
            "installed {} {} from a file; enable it with `enable {}`",
            bundle.manifest.id, bundle.manifest.version, bundle.manifest.id
        ));
    }
    let id = ExtensionId::new(what).map_err(|e| format!("{what}: not a file and not a plugin id ({e})"))?;
    let app = AppId::new(a.need("app")?).map_err(|e| e.to_string())?;
    let suite = a.suite()?;
    let market = catalogue(a, &suite);
    let snapshot = market.snapshot(now()).map_err(|e| e.to_string())?;
    if !snapshot.fresh {
        return Err("Can't reach the plugin catalogue; installs need a fresh catalogue".into());
    }
    let index = snapshot.index;
    registry.set_revocations(index.revocations.clone());
    let row = index.package(&id).ok_or_else(|| format!("{id} is not in the catalogue"))?;
    let file: PackageFile = market.package_file(row).map_err(|e| e.to_string())?;
    let release = file
        .releases
        .iter()
        .filter(|r| r.apps.is_empty() || r.apps.contains_key(&app))
        .filter(|r| index.revocation(&id, r.version, None).is_none_or(|rev| rev.severity < Severity::BlockNew))
        .max_by_key(|r| r.version)
        .ok_or_else(|| format!("{id} has no release for {app}"))?;
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let asset = release.asset_for(&platform).ok_or_else(|| format!("{id} {} has no file for {platform}", release.version))?;
    let download = market.download(asset, &row.repo, &suite.join("downloads")).map_err(|e| e.to_string())?;
    let bundle = registry.install_from_store(download.path(), Origin::store(&download.archive_sha256, &row.vendor)).map_err(|e| e.to_string())?;
    Ok(format!("installed {} {} from the store; enable it with `enable {}`", bundle.manifest.id, bundle.manifest.version, bundle.manifest.id))
}

fn list(a: &Args<'_>) -> Outcome {
    let registry = a.registry()?;
    let mut lines = Vec::new();
    for bundle in registry.bundles() {
        let bundle = bundle.map_err(|e| e.to_string())?;
        let id = &bundle.manifest.id;
        let state = match registry.grants(&bundle) {
            Ok(_) => "enabled".to_string(),
            Err(refusal) => format!("off: {refusal}"),
        };
        let source = if registry.origin(id).is_some_and(|o| o.source == Source::Store) { "store" } else { "file" };
        lines.push(format!("{id} {} ({source}) {state}", bundle.manifest.version));
    }
    Ok(if lines.is_empty() { "no plugins installed".into() } else { lines.join("\n") })
}

fn find(registry: &Registry, id: &str) -> Result<craft_ext_store::Bundle, String> {
    registry.bundles().into_iter().flatten().find(|b| b.manifest.id == id).ok_or_else(|| format!("{id} is not installed"))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn call(args: &[&str]) -> Outcome {
        run(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn keygen_sign_and_verify_round_trip_and_a_changed_index_fails() {
        let dir = TempDir::new().unwrap();
        let key = dir.path().join("catalogue.key");
        let dist = dir.path().join("dist");
        std::fs::create_dir_all(&dist).unwrap();
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../ext-core/tests/fixtures/index.json"), dist.join("index.json")).unwrap();
        let made = call(&["index", "keygen", "--out", key.to_str().unwrap()]).unwrap();
        let public = made.split_whitespace().nth(2).unwrap().to_string();
        assert!(call(&["index", "keygen", "--out", key.to_str().unwrap()]).is_err(), "an existing key is never overwritten");
        call(&["index", "sign", "--key", key.to_str().unwrap(), "--dir", dist.to_str().unwrap()]).unwrap();
        let ok = call(&["index", "verify", "--pub", &public, "--dir", dist.to_str().unwrap()]).unwrap();
        assert!(ok.starts_with("signature ok, serial 2"), "{ok}");
        let path = dist.join("index.json");
        let text = std::fs::read_to_string(&path).unwrap().replace("\"serial\": 2", "\"serial\": 3");
        std::fs::write(&path, text).unwrap();
        assert!(call(&["index", "verify", "--pub", &public, "--dir", dist.to_str().unwrap()]).is_err());
    }

    #[test]
    fn install_from_a_file_then_enable_per_app() {
        let suite = TempDir::new().unwrap();
        let source = TempDir::new().unwrap();
        let manifest = r#"{"id":"io.github.alice.glow","name":"Glow","version":"1.0.0","entry":{"wasm":"glow.wasm"}}"#;
        std::fs::write(source.path().join("plugin.json"), manifest).unwrap();
        std::fs::write(source.path().join("glow.wasm"), b"\0asm\x01\0\0\0").unwrap();
        let s = suite.path().to_str().unwrap();
        let installed = call(&["install", source.path().to_str().unwrap(), "--app", "effectcraft", "--suite", s]).unwrap();
        assert!(installed.starts_with("installed io.github.alice.glow 1.0.0 from a file"), "{installed}");
        call(&["enable", "io.github.alice.glow", "--app", "effectcraft", "--suite", s]).unwrap();
        let ec = call(&["list", "--app", "effectcraft", "--suite", s]).unwrap();
        let pc = call(&["list", "--app", "photocraft", "--suite", s]).unwrap();
        assert_eq!(ec, "io.github.alice.glow 1.0.0 (file) enabled");
        assert_eq!(pc, "io.github.alice.glow 1.0.0 (file) off: it has not been approved yet");
        call(&["disable", "io.github.alice.glow", "--app", "effectcraft", "--suite", s]).unwrap();
        assert!(call(&["list", "--app", "effectcraft", "--suite", s]).unwrap().ends_with("off: it is turned off"));
        assert!(call(&["enable", "io.github.alice.glow", "--app", "Bad App", "--suite", s]).is_err());
    }
}
