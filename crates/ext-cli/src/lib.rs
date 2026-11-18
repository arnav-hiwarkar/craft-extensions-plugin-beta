//! Embeddable plugin management and the standalone author/maintainer CLI.
use craft_ext_core::{
    id::ExtensionId,
    manifest::Manifest,
    permission::Permission,
    version::{Version, VersionReq},
};
use craft_ext_store::Manager;
use serde_json::{Value, json};
use std::{io::Write, path::Path};
#[cfg(feature = "tools")]
pub mod author;
#[cfg(feature = "tools")]
pub mod catalogue;
pub mod install_repo;
pub mod known_apps;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[derive(Debug)]
pub struct Usage(pub String);
impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Usage {}
#[derive(Default, Debug)]
pub struct Args {
    pub pos: Vec<String>,
    pub opts: std::collections::BTreeMap<String, Vec<String>>,
}
impl Args {
    pub fn parse(args: &[String], values: &[&str], flags: &[&str]) -> Result<Self> {
        let mut a = Self::default();
        let mut it = args.iter();
        while let Some(s) = it.next() {
            if let Some(k) = s.strip_prefix("--") {
                if values.contains(&k) {
                    let v = it.next().filter(|v| !v.starts_with("--")).ok_or_else(|| Usage(format!("--{k} needs a value")))?;
                    a.opts.entry(k.into()).or_default().push(v.clone());
                } else if flags.contains(&k) || ["json", "help"].contains(&k) {
                    a.opts.entry(k.into()).or_default();
                } else {
                    return Err(Usage(format!("unknown option --{k}")).into());
                }
            } else {
                a.pos.push(s.clone());
            }
        }
        Ok(a)
    }
    pub fn has(&self, k: &str) -> bool {
        self.opts.contains_key(k)
    }
    pub fn opt(&self, k: &str) -> Option<&str> {
        self.opts.get(k)?.last().map(String::as_str)
    }
    pub fn at(&self, n: usize) -> Result<&str> {
        self.pos.get(n).map(String::as_str).ok_or_else(|| Usage("missing argument; use --help".into()).into())
    }
    pub fn arity(&self, n: usize) -> Result<()> {
        if self.pos.len() == n { Ok(()) } else { Err(Usage("wrong number of arguments; use --help".into()).into()) }
    }
}
const HELP: &str = "plugin search <q> [--kind k]\nplugin info|versions|permissions|report <id>\nplugin list|updates|refresh\nplugin install <id> [--version req] [--with-deps|--no-deps]\nplugin install <owner/repo[@tag]> [--approve sha256] (shows the setup sheet; installs only the approved bytes)\nplugin install-file <path>\nplugin setup <id> [--enable c1,c2|--all] [--grant permission] [--full-access]\nplugin setup <id> --approve <sha256> [--enable c1,c2] [--without p1,p2] (approves the whole setup sheet of that package once, withholding the listed optional permissions)\nplugin enable|disable <id> <contribution>\nplugin grant|revoke <id> <permission>\nplugin update <id>|--all\nplugin rollback <id> <version>\nplugin pin <id> <req>\nplugin unpin <id>\nplugin remove <id> [--force]\nplugin resume <id> (turns a plugin stopped after repeated crashes back on)\nplugin project <references.json> (apps: plugin project <project-file> extracts references)\nAll commands accept --json and --help. Install never enables; setup grants only named permissions.";
pub fn emit(out: &mut dyn Write, v: &Value, json: bool) -> std::io::Result<()> {
    if json {
        writeln!(out, "{}", serde_json::to_string(v)?)
    } else if let Some(s) = v.as_str() {
        writeln!(out, "{s}")
    } else {
        writeln!(out, "{}", serde_json::to_string_pretty(v)?)
    }
}
/// Apps implement `plugin project <project-file>` by extracting references from their project
/// format, then passing the parsed list here. Standalone CLI accepts `references.json` only.
pub fn print_project_status(manager: &Manager, refs: &[craft_ext_core::project::PluginRef], json: bool, out: &mut dyn Write) -> Result<()> {
    let rows = manager.check_project(refs)?;
    let value = json!(rows.into_iter().map(|(r,s)|json!({"status":s,"install":format!("plugin install {} --version ={}",r.id,r.version),"setup":format!("plugin setup {} --all",r.id)})).collect::<Vec<_>>());
    emit(out, &value, json)?;
    Ok(())
}
pub fn run_plugin(manager: &Manager, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    run_plugin_with(manager, &mut craft_ext_store::fetch::Http, args, out, err)
}
pub fn run_plugin_with(
    manager: &Manager,
    client: &mut dyn craft_ext_store::fetch::Fetch,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let json = args.iter().any(|s| s == "--json");
    match plugin(manager, client, args) {
        Ok(v) => {
            if emit(out, &v, json).is_ok() {
                0
            } else {
                1
            }
        }
        Err(e) => {
            let code = if e.is::<Usage>() {
                2
            } else if e.to_string().contains("Fix: plugin") {
                4
            } else {
                1
            };
            let _ = emit(err, &json!({"error":e.to_string(),"code":code}), json);
            code
        }
    }
}
fn installed(m: &Manager, id: &ExtensionId) -> Result<Manifest> {
    let s = m.store.state()?;
    let p = s.packages.get(id).ok_or_else(|| format!("Plugin is missing. Fix: plugin install {id}"))?;
    let v = m
        .app
        .as_ref()
        .and_then(|a| s.apps.get(a))
        .and_then(|a| a.get(id))
        .and_then(|a| a.pending.or(a.active))
        .or_else(|| p.releases.keys().next_back().copied())
        .ok_or("no installed releases")?;
    Ok(m.store.manifest(&s, id, v)?)
}
fn enable(m: &Manager, id: &ExtensionId, c: &str) -> Result<()> {
    let manifest = installed(m, id)?;
    let contribution = manifest.contribution(c).ok_or_else(|| Usage(format!("unknown contribution {c}")))?;
    if contribution.contract.check(&m.provided).is_some()
        || !manifest.apps.contains(m.app.as_ref().ok_or("choose an app")?)
        || (!contribution.apps.is_empty() && !contribution.apps.contains(m.app.as_ref().ok_or("choose an app")?))
    {
        return Err(format!("Contribution is unavailable in this app. Fix: plugin versions {id}").into());
    }
    let s = m.store.state()?;
    let setup = m.app.as_ref().and_then(|a| s.apps.get(a)).and_then(|a| a.get(id));
    let missing: Vec<_> = contribution.permissions.iter().filter(|p| !setup.is_some_and(|s| s.grants.iter().any(|g| g.covers(p)))).collect();
    if !missing.is_empty() {
        return Err(missing.iter().map(|p| format!("Permission needed. Fix: plugin grant {id} {p}")).collect::<Vec<_>>().join("\n").into());
    }
    if manifest.is_native() && !setup.is_some_and(|s| s.full_access) {
        return Err(format!("Native consent needed. Fix: plugin setup {id} --full-access").into());
    }
    m.enable(id, c)?;
    Ok(())
}
fn approve(m: &Manager, id: &ExtensionId, sha256: &str, enable: Option<&str>, without: Option<&str>) -> Result<Value> {
    let app = m.app.as_ref().ok_or("choose an app")?;
    let sheet = m.setup_sheet(id)?;
    if sheet.sha256 != sha256 {
        return Err(format!("The setup sheet is for package {}. Fix: plugin permissions {id}, then approve that SHA-256", sheet.sha256).into());
    }
    let manifest = m.store.manifest(&m.store.state()?, id, sheet.version)?;
    let contributions: std::collections::BTreeSet<String> = match enable {
        Some(list) => list.split(',').map(String::from).collect(),
        None => manifest.contributions_for(app).filter(|c| c.contract.check(&m.provided).is_none()).map(|c| c.id.clone()).collect(),
    };
    let (required, mut optional) = manifest.permissions_for(app, |c| contributions.contains(c));
    for name in without.into_iter().flat_map(|list| list.split(',')) {
        let p = Permission::parse(name).map_err(|e| Usage(e.to_string()))?;
        if required.contains(&p) {
            return Err(Usage(format!("{p} is required by the setup sheet; only optional permissions can be withheld")).into());
        }
        let before = optional.len();
        optional.retain(|o| o != &p);
        if optional.len() == before {
            return Err(Usage(format!("{p} is not an optional permission on the setup sheet")).into());
        }
    }
    let approval = craft_ext_store::manager::Approval {
        version: sheet.version,
        contributions,
        grants: required.into_iter().chain(optional).collect(),
        full_access: manifest.is_native(),
    };
    Ok(json!({"approved": m.approve(id, &approval)?, "sheet": sheet}))
}
fn sheet(manifest: &Manifest) -> Value {
    // One row per permission even when several contributions declare it; optional omits required.
    let required: std::collections::BTreeSet<&Permission> = manifest.contributions.iter().flat_map(|c| &c.permissions).collect();
    let optional: std::collections::BTreeSet<&Permission> =
        manifest.contributions.iter().flat_map(|c| &c.optional_permissions).filter(|p| !required.contains(p)).collect();
    json!({"required":required.iter().map(|p|json!({"permission":p,"sentence":p.sentence(),"why":manifest.why.get(&p.to_string())})).collect::<Vec<_>>(),"optional":optional.iter().map(|p|json!({"permission":p,"sentence":p.sentence(),"why":manifest.why.get(&p.to_string())})).collect::<Vec<_>>(),"warnings":craft_ext_core::permission::warnings(&manifest.contributions.iter().flat_map(|c|c.permissions.iter().chain(&c.optional_permissions)).cloned().collect::<Vec<_>>()),"native":manifest.native_mode().map(|m|m.sentence())})
}
fn plugin(m: &Manager, client: &mut dyn craft_ext_store::fetch::Fetch, args: &[String]) -> Result<Value> {
    let a =
        Args::parse(args, &["kind", "version", "enable", "grant", "approve", "without"], &["all", "full-access", "with-deps", "no-deps", "force"])?;
    if a.pos.is_empty() || a.has("help") || a.pos[0] == "help" {
        return Ok(json!(HELP));
    }
    let cmd = a.at(0)?;
    if a.has("with-deps") && a.has("no-deps") {
        return Err(Usage("choose --with-deps or --no-deps".into()).into());
    }
    let allowed: &[&str] = match cmd {
        "search" => &["kind"],
        "install" => &["version", "with-deps", "no-deps", "approve"],
        "remove" => &["force"],
        "setup" => &["enable", "all", "grant", "full-access", "approve", "without"],
        "update" => &["all"],
        _ => &[],
    };
    for key in a.opts.keys() {
        if !["json", "help"].contains(&key.as_str()) && !allowed.contains(&key.as_str()) {
            return Err(Usage(format!("--{key} is not valid for plugin {cmd}")).into());
        }
    }

    match cmd {
        "install" if install_repo::is_repo_spec(a.at(1)?) => {
            a.arity(2)?;
            if a.has("version") || a.has("with-deps") || a.has("no-deps") {
                return Err(Usage("--version, --with-deps and --no-deps are for catalogue installs".into()).into());
            }
            return install_repo::install(m, client, a.at(1)?, a.opt("approve"));
        }
        "install" if a.has("approve") => return Err(Usage("--approve is for installs from a GitHub repository (owner/repo@tag)".into()).into()),
        "list" => {
            a.arity(1)?;
            return Ok(serde_json::to_value(m.store.state()?)?);
        }
        "refresh" => {
            a.arity(1)?;
            m.refresh(craft_ext_store::store::now())?;
            return Ok(json!("Catalogue refreshed"));
        }
        "updates" => {
            a.arity(1)?;
            return Ok(json!(m.update_check()?));
        }
        "search" => {
            a.arity(2)?;
            let mut rows = m.search(a.at(1)?)?;
            if let Some(k) = a.opt("kind") {
                let kind = serde_json::from_value(json!(k)).map_err(|_| Usage("unknown kind".into()))?;
                rows.retain(|r| r.kinds.contains(&kind));
            }
            let index = craft_ext_store::catalogue::Catalogue::cached(&m.store.root().join("catalogue"))?;
            let rows = rows
                .into_iter()
                .map(|row| {
                    let tier = index.tier_of(&row.id);
                    let mut value = serde_json::to_value(row)?;
                    value["tier"] = json!(tier);
                    Ok(value)
                })
                .collect::<Result<Vec<_>>>()?;
            return Ok(json!(rows));
        }
        "install-file" => {
            a.arity(2)?;
            let (i, c, permissions, dependencies) = m.install_file(Path::new(a.at(1)?))?;
            return Ok(json!({"id":i.id,"dependencies":dependencies,"compatibility":c,"permissions":permissions}));
        }
        "project" => {
            a.arity(2)?;
            let refs = serde_json::from_slice::<Vec<craft_ext_core::project::PluginRef>>(&std::fs::read(a.at(1)?)?)?;
            let mut out = Vec::new();
            print_project_status(m, &refs, true, &mut out)?;
            return Ok(serde_json::from_slice(&out)?);
        }
        "update" if a.has("all") => {
            a.arity(1)?;
            let mut rows = vec![];
            let (updates, problems) = m.update_check()?;
            rows.extend(problems.into_iter().map(|(id, reason)| json!({"id":id,"error":reason})));
            for (id, _, _, _) in updates {
                let (_, _, permissions, _) = m.update(&id)?;
                rows.push(json!({"id":id,"permissions":permissions,"pending":m.store.state()?.apps.get(m.app.as_ref().ok_or("choose an app")?).and_then(|s|s.get(&id)).and_then(|s|s.pending)}));
            }
            return Ok(json!(rows));
        }
        _ => {}
    }
    if ![
        "info",
        "versions",
        "install",
        "update",
        "permissions",
        "setup",
        "enable",
        "disable",
        "grant",
        "revoke",
        "rollback",
        "pin",
        "unpin",
        "remove",
        "report",
        "resume",
    ]
    .contains(&cmd)
    {
        return Err(Usage(format!("unknown plugin command {cmd}\n{HELP}")).into());
    }
    let id = ExtensionId::new(a.at(1)?).map_err(|e| Usage(e.to_string()))?;
    match cmd {
        "info" => {
            a.arity(2)?;
            let index = craft_ext_store::catalogue::Catalogue::cached(&m.store.root().join("catalogue"))?;
            let mut value = json!(m.info(&id)?);
            value["tier"] = json!(index.tier_of(&id));
            Ok(value)
        }
        "versions" => {
            a.arity(2)?;
            Ok(json!(m.versions(&id)?))
        }
        "install" | "update" => {
            a.arity(2)?;
            let (_, c, permissions, dependencies) = if cmd == "update" {
                m.update(&id)?
            } else {
                m.install_with_deps(&id, a.opt("version").map(VersionReq::parse).transpose().map_err(|e| Usage(e.to_string()))?, !a.has("no-deps"))?
            };
            Ok(
                json!({"id":id,"dependencies":dependencies,"compatibility":c,"permissions":permissions,"message":"New permissions remain pending until explicitly granted and setup accepted"}),
            )
        }
        "permissions" => {
            a.arity(2)?;
            Ok(json!(m.setup_sheet(&id)?))
        }
        "setup" if a.has("approve") => {
            a.arity(2)?;
            if a.has("grant") || a.has("full-access") || a.has("all") {
                return Err(Usage("--approve grants the whole sheet; leave out --grant, --full-access and --all".into()).into());
            }
            approve(m, &id, a.opt("approve").unwrap_or_default(), a.opt("enable"), a.opt("without"))
        }
        "setup" if a.has("without") => Err(Usage("--without is for plugin setup <id> --approve <sha256>".into()).into()),
        "setup" => {
            a.arity(2)?;
            if a.has("all") && a.has("enable") {
                return Err(Usage("choose --all or --enable".into()).into());
            }
            let mf = installed(m, &id)?;
            let app = m.app.as_ref().ok_or("choose an app")?;
            m.store.set_active(app, &id, mf.version)?;
            for p in a.opts.get("grant").into_iter().flatten() {
                m.grant(&id, Permission::parse(p).map_err(|e| Usage(e.to_string()))?)?;
            }
            if a.has("full-access") {
                m.store.set_full_access(app, &id, true)?;
            }
            let selected: Vec<String> = if a.has("all") {
                // Only what this app can run: a multi-app package also lists other apps' contracts.
                mf.contributions_for(app).filter(|c| c.contract.check(&m.provided).is_none()).map(|c| c.id.clone()).collect()
            } else {
                a.opt("enable").map(|s| s.split(',').map(String::from).collect()).unwrap_or_default()
            };
            let state = m.store.state()?;
            let setup = state.apps.get(app).and_then(|s| s.get(&id)).ok_or("setup missing")?;
            let required = mf.permissions_for(app, |c| selected.iter().any(|s| s == c) || setup.enabled.contains(c)).0;
            let missing = required
                .iter()
                .filter(|p| !setup.grants.iter().any(|g| g.covers(p)))
                .map(|p| format!("Permission needed. Fix: plugin grant {id} {p}"))
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                return Err(missing.join("\n").into());
            }
            if mf.is_native() && !setup.full_access {
                return Err(format!("Native consent needed. Fix: plugin setup {id} --full-access").into());
            }
            if setup.pending.is_some() {
                m.store.accept_pending(app, &id)?;
            }
            for c in selected {
                enable(m, &id, &c)?;
            }
            if m.store.state()?.apps.get(app).and_then(|s| s.get(&id)).is_some_and(|s| s.pending.is_some()) {
                m.store.accept_pending(app, &id)?;
            }
            Ok(json!("Plugin setup saved"))
        }
        "enable" | "disable" => {
            a.arity(3)?;
            if cmd == "enable" {
                enable(m, &id, a.at(2)?)?
            } else {
                m.disable(&id, a.at(2)?)?
            }
            Ok(json!("Contribution changed"))
        }
        "grant" | "revoke" => {
            a.arity(3)?;
            let _ = installed(m, &id)?;
            let p = Permission::parse(a.at(2)?).map_err(|e| Usage(e.to_string()))?;
            if cmd == "grant" {
                m.grant(&id, p)?
            } else {
                m.revoke(&id, &p)?
            }
            Ok(json!("Permission changed"))
        }
        "resume" => {
            a.arity(2)?;
            let app = m.app.as_ref().ok_or("choose an app")?;
            if !m.store.state()?.apps.get(app).and_then(|s| s.get(&id)).is_some_and(|s| s.quarantine.is_some()) {
                return Err(format!("{id} is not turned off").into());
            }
            m.store.clear_quarantine(app, &id)?;
            Ok(json!(format!("Turned {id} back on")))
        }
        "rollback" => {
            a.arity(3)?;
            Ok(json!(m.rollback(&id, Version::parse(a.at(2)?).map_err(|e| Usage(e.to_string()))?)?))
        }
        "pin" => {
            a.arity(3)?;
            m.pin(&id, VersionReq::parse(a.at(2)?).map_err(|e| Usage(e.to_string()))?)?;
            Ok(json!("Version pinned"))
        }
        "unpin" => {
            a.arity(2)?;
            m.unpin(&id)?;
            Ok(json!("Version unpinned"))
        }
        "remove" => {
            a.arity(2)?;
            m.remove_force(&id, a.has("force"))?;
            Ok(json!("Plugin removed"))
        }
        "report" => {
            a.arity(2)?;
            Ok(json!(m.report_url(&id, installed(m, &id)?.version)))
        }
        _ => Err(Usage(format!("unknown plugin command {cmd}\n{HELP}")).into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn args() {
        assert!(Args::parse(&["--version".into()], &["version"], &[]).is_err());
        assert!(Args::parse(&["--typo".into()], &[], &[]).is_err());
        let a = Args::parse(&["setup".into(), "--grant".into(), "clipboard.read".into(), "--json".into()], &["grant"], &[]).unwrap();
        assert!(a.has("json"));
        assert_eq!(a.at(0).unwrap(), "setup");
    }
    #[test]
    fn permission_sheet_lists_each_permission_once() {
        let m = Manifest::parse(
            br#"schema=2
id="io.github.alice.shapes"
name="Shapes"
version="1.0.0"
license="MIT"
source="https://github.com/alice/shapes"
summary="Shapes"
apps=["figcraft"]
[[contribution]]
id="a"
kind="command"
contract="figcraft.session@1.0"
label="A"
module="m.wasm"
permissions=["document.edit:document"]
optional_permissions=["app.events"]
[[contribution]]
id="b"
kind="tool"
contract="figcraft.session@1.0"
label="B"
module="m.wasm"
permissions=["document.edit:document"]
optional_permissions=["app.events", "document.edit:document"]
"#,
        )
        .unwrap();
        let s = sheet(&m);
        assert_eq!(s["required"].as_array().unwrap().len(), 1, "{s}");
        assert_eq!(s["optional"].as_array().unwrap().len(), 1, "{s}");
        assert_eq!(s["optional"][0]["permission"], "app.events");
    }
}
pub fn manager(app: &str) -> Result<Manager> {
    let provided = known_apps::provided(app).ok_or_else(|| Usage(format!("unknown app {app}; choose effectcraft, photocraft or figcraft")))?;
    Ok(Manager::new(
        craft_ext_store::Store::at(craft_ext_store::location::default_root()?),
        Some(craft_ext_core::id::AppId::new(app)?),
        provided,
        format!("{}-{}", if cfg!(target_os = "macos") { "macos" } else { std::env::consts::OS }, std::env::consts::ARCH),
    ))
}
#[cfg(test)]
mod consent_tests {
    use super::*;
    #[test]
    fn setup_never_grants_required_permissions() {
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            source.join("craft-plugin.toml"),
            r#"schema=2
id="io.github.alice.test"
name="Test"
version="1.0.0"
license="MIT"
source="https://github.com/alice/test"
summary="Test"
apps=["effectcraft"]
[[contribution]]
id="data"
kind="preset"
contract="resource.preset@1.0"
label="Data"
files=["data.json"]
permissions=["clipboard.read"]
"#,
        )
        .unwrap();
        std::fs::write(source.join("data.json"), "{}").unwrap();
        let (_, archive, _) = author::pack(&source, None).unwrap();
        let app = craft_ext_core::id::AppId::new("effectcraft").unwrap();
        let m = Manager::new(
            craft_ext_store::Store::at(d.path().join("store")),
            Some(app.clone()),
            known_apps::provided("effectcraft").unwrap(),
            "linux-x86_64".into(),
        );
        m.install_file(&archive).unwrap();
        let mut out = vec![];
        let mut err = vec![];
        let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(run_plugin(&m, &args("setup io.github.alice.test --all"), &mut out, &mut err), 4);
        assert!(String::from_utf8(err).unwrap().contains("plugin grant io.github.alice.test clipboard.read"));
        let id = ExtensionId::new("io.github.alice.test").unwrap();
        let state = m.store.state().unwrap();
        assert!(state.apps[&app][&id].grants.is_empty());
        assert!(state.apps[&app][&id].enabled.is_empty());
        assert_eq!(run_plugin(&m, &args("setup io.github.alice.test --all --grant clipboard.read"), &mut out, &mut vec![]), 0);
        assert!(m.store.state().unwrap().apps[&app][&id].enabled.contains("data"));
        assert_eq!(
            run_plugin(&m, &args("resume io.github.alice.test"), &mut vec![], &mut vec![]),
            1,
            "a plugin that was not stopped has nothing to resume"
        );
        m.store.quarantine(&app, &id, Version::new(1, 0, 0), "stopped after 3 failures in a row").unwrap();
        let mut said = vec![];
        assert_eq!(run_plugin(&m, &args("resume io.github.alice.test"), &mut said, &mut vec![]), 0);
        assert_eq!(String::from_utf8(said).unwrap(), "Turned io.github.alice.test back on\n");
        assert!(m.store.state().unwrap().apps[&app][&id].quarantine.is_none());
    }
    #[test]
    fn setup_approve_grants_the_whole_sheet_of_the_named_bytes_once() {
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            source.join("craft-plugin.toml"),
            r#"schema=2
id="io.github.alice.approve"
name="Approve"
version="1.0.0"
license="MIT"
source="https://github.com/alice/approve"
summary="Approve"
apps=["effectcraft"]
[[contribution]]
id="data"
kind="preset"
contract="resource.preset@1.0"
label="Data"
files=["data.json"]
permissions=["clipboard.read"]
optional_permissions=["clipboard.write"]
"#,
        )
        .unwrap();
        std::fs::write(source.join("data.json"), "{}").unwrap();
        let (_, archive, _) = author::pack(&source, None).unwrap();
        let app = craft_ext_core::id::AppId::new("effectcraft").unwrap();
        let root = d.path().join("store");
        let m =
            Manager::new(craft_ext_store::Store::at(&root), Some(app.clone()), known_apps::provided("effectcraft").unwrap(), "linux-x86_64".into());
        m.install_file(&archive).unwrap();
        let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let mut out = vec![];
        assert_eq!(run_plugin(&m, &args("permissions io.github.alice.approve --json"), &mut out, &mut vec![]), 0);
        let sheet: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!((sheet["tier"].as_str(), sheet["risk"].as_str()), (Some("local"), Some("medium")));
        assert!(sheet["disclaimer"].as_str().is_some_and(|t| t.starts_with("This plugin is made by a third party")));
        let sha = sheet["sha256"].as_str().unwrap().to_string();
        let mut err = vec![];
        assert_eq!(run_plugin(&m, &args(&format!("setup io.github.alice.approve --approve {}", "0".repeat(64))), &mut vec![], &mut err), 4);
        assert!(String::from_utf8(err).unwrap().contains(&sha));
        let mut out = vec![];
        assert_eq!(run_plugin(&m, &args(&format!("setup io.github.alice.approve --approve {sha} --json")), &mut out, &mut vec![]), 0);
        let done: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!((done["approved"]["sha256"].as_str(), done["approved"]["risk"].as_str()), (Some(sha.as_str()), Some("medium")));
        assert_eq!(done["approved"]["disclaimer"], sheet["disclaimer"]);
        let view = craft_ext_store::view::GrantView::open(&root, app).unwrap();
        let id = ExtensionId::new("io.github.alice.approve").unwrap();
        assert!(view.allowed(&id, &Permission::ClipboardRead) && view.allowed(&id, &Permission::ClipboardWrite));
        assert!(!view.stopped(&id, Version::new(1, 0, 0)));
    }
    #[test]
    fn setup_approve_without_withholds_the_listed_optional_permissions() {
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            source.join("craft-plugin.toml"),
            r#"schema=2
id="io.github.alice.withhold"
name="Withhold"
version="1.0.0"
license="MIT"
source="https://github.com/alice/withhold"
summary="Withhold"
apps=["effectcraft"]
[[contribution]]
id="data"
kind="preset"
contract="resource.preset@1.0"
label="Data"
files=["data.json"]
permissions=["clipboard.read"]
optional_permissions=["clipboard.write"]
"#,
        )
        .unwrap();
        std::fs::write(source.join("data.json"), "{}").unwrap();
        let (_, archive, _) = author::pack(&source, None).unwrap();
        let app = craft_ext_core::id::AppId::new("effectcraft").unwrap();
        let root = d.path().join("store");
        let m =
            Manager::new(craft_ext_store::Store::at(&root), Some(app.clone()), known_apps::provided("effectcraft").unwrap(), "linux-x86_64".into());
        m.install_file(&archive).unwrap();
        let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let mut out = vec![];
        assert_eq!(run_plugin(&m, &args("permissions io.github.alice.withhold --json"), &mut out, &mut vec![]), 0);
        let sha = serde_json::from_slice::<Value>(&out).unwrap()["sha256"].as_str().unwrap().to_string();
        let mut err = vec![];
        assert_eq!(
            run_plugin(&m, &args(&format!("setup io.github.alice.withhold --approve {sha} --without clipboard.read")), &mut vec![], &mut err),
            2
        );
        assert!(String::from_utf8(err).unwrap().contains("clipboard.read is required by the setup sheet"));
        let mut err = vec![];
        assert_eq!(
            run_plugin(&m, &args(&format!("setup io.github.alice.withhold --approve {sha} --without document.edit:all")), &mut vec![], &mut err),
            2
        );
        assert!(String::from_utf8(err).unwrap().contains("document.edit:all is not an optional permission on the setup sheet"));
        assert_eq!(run_plugin(&m, &args("setup io.github.alice.withhold --without clipboard.write"), &mut vec![], &mut vec![]), 2);
        assert_eq!(
            run_plugin(&m, &args(&format!("setup io.github.alice.withhold --approve {sha} --without clipboard.write")), &mut vec![], &mut vec![]),
            0
        );
        let view = craft_ext_store::view::GrantView::open(&root, app).unwrap();
        let id = ExtensionId::new("io.github.alice.withhold").unwrap();
        assert_eq!((view.allowed(&id, &Permission::ClipboardRead), view.allowed(&id, &Permission::ClipboardWrite)), (true, false));
    }
    #[test]
    fn setup_all_enables_only_contracts_this_app_provides() {
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("source");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            source.join("craft-plugin.toml"),
            r#"schema=2
id="io.github.alice.multi"
name="Multi"
version="1.0.0"
license="MIT"
source="https://github.com/alice/multi"
summary="Multi"
apps=["effectcraft","photocraft"]
[[contribution]]
id="data"
kind="preset"
contract="resource.preset@1.0"
label="Data"
files=["data.json"]
[[contribution]]
id="photo"
kind="command"
contract="photocraft.session@1.0"
label="Photo"
module="m.wasm"
"#,
        )
        .unwrap();
        std::fs::write(source.join("data.json"), "{}").unwrap();
        std::fs::write(source.join("m.wasm"), b"\0asm\x01\0\0\0").unwrap();
        let (_, archive, _) = author::pack(&source, None).unwrap();
        let app = craft_ext_core::id::AppId::new("effectcraft").unwrap();
        let m = Manager::new(
            craft_ext_store::Store::at(d.path().join("store")),
            Some(app.clone()),
            known_apps::provided("effectcraft").unwrap(),
            "linux-x86_64".into(),
        );
        m.install_file(&archive).unwrap();
        let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let mut err = vec![];
        assert_eq!(run_plugin(&m, &args("setup io.github.alice.multi --all"), &mut vec![], &mut err), 0, "{}", String::from_utf8_lossy(&err));
        let id = ExtensionId::new("io.github.alice.multi").unwrap();
        let enabled = m.store.state().unwrap().apps[&app][&id].enabled.clone();
        assert!(enabled.contains("data") && !enabled.contains("photo"), "{enabled:?}");
    }
}
