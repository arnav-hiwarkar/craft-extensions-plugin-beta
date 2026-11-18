use craft_ext_core::manifest::v2::{Engine, HostFormat, Kind, Manifest, Runtime, ScriptDialect};
use craft_ext_core::permission::Permission;
use craft_ext_core::risk::{Risk, disclaimer, risk};
use craft_ext_core::tier::Tier;
use std::path::Path;

const HEAD: &str = r#"
schema = 3
id = "io.github.ink.suite"
name = "Ink suite"
version = "2.0.0"
license = "MIT"
source = "https://github.com/ink/suite"
summary = "Every kind of contribution"
apps = ["effectcraft", "photocraft"]

[runtime]
kind = "js"
entry = "main.js"
"#;

const BODY: &str = r#"
[[contribution]]
id = "panel"
kind = "panel"
contract = "photocraft.session@1.0"
label = "Panel"
permissions = ["document.read:document"]

[[contribution]]
id = "glow"
kind = "effect"
contract = "raster.filter@1.0"
label = "Glow"
cpu = "glow.wasm"
wgsl = ["glow.wgsl"]

[[contribution]]
id = "sharpen"
kind = "filter"
contract = "raster.filter@1.0"
label = "Sharpen"
smart = true

[[contribution]]
id = "rename"
kind = "script"
contract = "photocraft.session@1.0"
label = "Rename layers"
dialect = "extendscript-ps"
entry = "rename.jsx"

[[contribution]]
id = "legacy"
kind = "host-plugin"
contract = "raster.filter@1.0"
label = "Legacy filter"
host = "8bf"
entry = "legacy.8bf"
"#;

fn parse(text: &str) -> Result<Manifest, String> {
    Manifest::parse(text.as_bytes()).map_err(|e| e.to_string())
}

fn with(body: &str) -> String {
    format!("{HEAD}{body}")
}

#[test]
fn v2_parses_every_contribution_shape_and_round_trips() {
    let m = parse(&with(BODY)).unwrap();
    assert_eq!(m.runtime, Some(Runtime { kind: Engine::Js, entry: "main.js".into() }));
    assert_eq!(m.kinds(), vec![Kind::Panel, Kind::Effect, Kind::Filter, Kind::Script, Kind::HostPlugin]);
    let glow = m.contribution("glow").unwrap();
    assert_eq!((glow.cpu.as_deref(), glow.wgsl.clone()), (Some("glow.wasm"), vec!["glow.wgsl".to_string()]));
    assert!(m.contribution("sharpen").unwrap().smart);
    assert_eq!(m.contribution("rename").unwrap().dialect, Some(ScriptDialect::ExtendscriptPs));
    assert_eq!(m.contribution("legacy").unwrap().host, Some(HostFormat::EightBf));
    assert_eq!(parse(&m.to_toml()).unwrap(), m);
}

#[test]
fn every_new_kind_parses() {
    for kind in ["command", "panel", "window", "overlay", "tool", "menu", "hook", "filter", "brush"] {
        let body = format!("[[contribution]]\nid = \"x\"\nkind = \"{kind}\"\ncontract = \"photocraft.session@1.0\"\nlabel = \"X\"\n");
        assert!(parse(&with(&body)).is_ok(), "{kind}");
    }
    let native = "[native]\nexecutables = { \"macos-aarch64\" = \"bin/helper\" }\n[[contribution]]\nid = \"x\"\nkind = \"native\"\ncontract = \"photocraft.session@1.0\"\nlabel = \"X\"\n";
    assert_eq!(parse(&with(native)).unwrap().kinds(), vec![Kind::Native]);
    let ae = "[[contribution]]\nid = \"x\"\nkind = \"host-plugin\"\ncontract = \"raster.filter@1.0\"\nlabel = \"X\"\nhost = \"ae\"\nentry = \"x.plugin\"\n";
    assert_eq!(parse(&with(ae)).unwrap().contributions[0].host, Some(HostFormat::Ae));
    for dialect in ["extendscript-ae", "uxp"] {
        let script = format!(
            "[[contribution]]\nid = \"x\"\nkind = \"script\"\ncontract = \"photocraft.session@1.0\"\nlabel = \"X\"\ndialect = \"{dialect}\"\nentry = \"x.js\"\n"
        );
        assert!(parse(&with(&script)).is_ok(), "{dialect}");
    }
}

#[test]
fn fields_that_do_not_fit_the_kind_are_refused() {
    let smart_panel = BODY.replacen("label = \"Panel\"", "label = \"Panel\"\nsmart = true", 1);
    assert_eq!(parse(&with(&smart_panel)).unwrap_err(), "contribution panel cannot set smart");
    let bare_effect = BODY.replace("cpu = \"glow.wasm\"\nwgsl = [\"glow.wgsl\"]\n", "");
    assert_eq!(parse(&with(&bare_effect)).unwrap_err(), "contribution glow needs a cpu module or wgsl shaders");
    let no_dialect = BODY.replace("dialect = \"extendscript-ps\"\n", "");
    assert_eq!(parse(&with(&no_dialect)).unwrap_err(), "contribution rename needs a dialect and an entry script");
    let no_runtime = with(BODY).replace("[runtime]\nkind = \"js\"\nentry = \"main.js\"\n", "");
    assert_eq!(parse(&no_runtime).unwrap_err(), "contribution panel needs an entry or a package runtime");
    assert!(parse(&with(BODY).replace("host = \"8bf\"", "host = \"ofx\"")).is_err());
    assert!(parse(&with(BODY).replace("entry = \"legacy.8bf\"", "entry = \"../legacy.8bf\"")).is_err());
    assert_eq!(
        parse(&with(BODY).replace("schema = 3", "schema = 4")).unwrap_err(),
        "the package uses format 4; this app understands formats 2 and 3"
    );
}

#[test]
fn every_manifest_under_examples_parses_unchanged_and_maps_onto_v2() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut count = 0;
    for dir in std::fs::read_dir(&examples).unwrap() {
        let path = dir.unwrap().path().join("craft-plugin.toml");
        if !path.exists() {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let v1 = craft_ext_core::manifest::Manifest::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let v2 = Manifest::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(v2, Manifest::from(v1.clone()));
        v2.validate().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(parse(&v2.to_toml()).unwrap(), v2, "{}", path.display());
        assert_eq!(v2.contributions.len(), v1.contributions.len());
        count += 1;
    }
    assert_eq!(count, 21);
}

#[test]
fn v1_kinds_and_modules_map_onto_v2() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let ember = Manifest::parse(&std::fs::read(root.join("emberfield/craft-plugin.toml")).unwrap()).unwrap();
    assert_eq!(ember.schema, 3);
    assert_eq!(ember.runtime, Some(Runtime { kind: Engine::Wasm, entry: "emberfield.wasm".into() }));
    assert_eq!((ember.contributions[0].kind, ember.contributions[0].cpu.as_deref()), (Kind::Effect, Some("emberfield.wasm")));
    let native = Manifest::parse(&std::fs::read(root.join("native-system-stamp/craft-plugin.toml")).unwrap()).unwrap();
    assert_eq!(native.kinds(), vec![Kind::Command, Kind::Panel, Kind::Native]);
    assert_eq!(native.risk(), Risk::Full);
    let looks = Manifest::parse(&std::fs::read(root.join("film-looks/craft-plugin.toml")).unwrap()).unwrap();
    assert_eq!((looks.runtime.clone(), looks.kinds()), (None, vec![Kind::Preset, Kind::Lut]));
    assert_eq!(looks.risk(), Risk::Low);
}

#[test]
fn risk_levels() {
    let p = |t: &str| Permission::parse(t).unwrap();
    assert_eq!(risk(&[p("document.read:document"), p("ui.window")], &[Kind::Panel, Kind::Window]), Risk::Low);
    assert_eq!(risk(&[], &[]), Risk::Low);
    assert_eq!(risk(&[p("document.edit:selection")], &[Kind::Command]), Risk::Medium);
    assert_eq!(risk(&[p("files.write:picked")], &[Kind::Tool]), Risk::Medium);
    assert_eq!(risk(&[p("files.read:folder")], &[Kind::Panel]), Risk::High);
    assert_eq!(risk(&[p("app.hooks")], &[Kind::Hook]), Risk::High);
    assert_eq!(risk(&[], &[Kind::Script]), Risk::High);
    assert_eq!(risk(&[p("document.read:document")], &[Kind::Native]), Risk::Full);
    assert_eq!(risk(&[], &[Kind::Panel, Kind::HostPlugin]), Risk::Full);
    assert_eq!(risk(&[p("native.full")], &[Kind::Command]), Risk::Full);
    assert_eq!(parse(&with(BODY)).unwrap().risk(), Risk::Full);
}

#[test]
fn disclaimers_follow_risk_and_skip_official() {
    assert_eq!(disclaimer(Risk::Full, Tier::Official), None);
    assert_eq!(
        disclaimer(Risk::Low, Tier::Community),
        Some("This plugin is made by a third party, not by ArtCraft. ArtCraft has not checked its code. Install it only if you trust its author.")
    );
    assert!(disclaimer(Risk::Full, Tier::Local).is_some_and(|t| t.contains("full access to your computer")));
    for tier in [Tier::Verified, Tier::Community, Tier::Local, Tier::Dev] {
        let texts: Vec<_> = [Risk::Low, Risk::Medium, Risk::High, Risk::Full].map(|r| disclaimer(r, tier)).into_iter().flatten().collect();
        assert_eq!(texts.len(), 4);
    }
}
