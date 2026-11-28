use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use craft_plugin::{Cx, Effect, EffectSpec, Frame, HookKind, HookReply, Layout, Param, RenderCx, Value};
use craft_plugin_host::{Host, Limits, Plugin, PluginError};
use serde_json::json;

struct Quiet;
impl Host for Quiet {}

fn load(manifest: serde_json::Value, plugin: craft_plugin::Plugin, files: &[(&str, &str)]) -> (tempfile::TempDir, Result<Plugin, PluginError>) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let manifest = serde_json::from_value(manifest).unwrap();
    let loaded = Plugin::in_process(manifest, plugin, dir.path().into(), dir.path().join("data"), Limits::default());
    (dir, loaded)
}

fn manifest(id: &str) -> serde_json::Value {
    json!({"id": id, "name": "Caps", "version": "1.0.0", "api": 2, "entry": {"wasm": "caps.wasm"}})
}

#[test]
fn a_declared_hook_answers_and_an_undeclared_one_continues_without_a_call() {
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    let plugin = craft_plugin::Plugin::new().hook(HookKind::BeforeExport, |path| {
        ASKED.fetch_add(1, Ordering::SeqCst);
        Ok(if path.ends_with(".gif") { HookReply::Veto { reason: "GIF has no alpha".into() } } else { HookReply::Continue })
    });
    let (_dir, loaded) = load(manifest("test.hooks"), plugin, &[]);
    let plugin = loaded.unwrap();
    assert_eq!(plugin.contributions().hooks, [HookKind::BeforeExport]);
    assert_eq!(plugin.hook(&mut Quiet, HookKind::BeforeExport, "/out/a.gif"), Ok(HookReply::Veto { reason: "GIF has no alpha".into() }));
    assert_eq!(plugin.hook(&mut Quiet, HookKind::BeforeExport, "/out/a.mov"), Ok(HookReply::Continue));
    assert_eq!(ASKED.load(Ordering::SeqCst), 2);
    assert_eq!(plugin.hook(&mut Quiet, HookKind::BeforeSave, "/p.ec"), Ok(HookReply::Continue));
    assert_eq!(ASKED.load(Ordering::SeqCst), 2);
}

#[test]
fn a_failing_hook_is_an_error_the_app_sees() {
    let plugin = craft_plugin::Plugin::new().hook(HookKind::BeforeSave, |_| Err("disk table missing".into()));
    let (_dir, loaded) = load(manifest("test.hookfail"), plugin, &[]);
    let error = loaded.unwrap().hook(&mut Quiet, HookKind::BeforeSave, "/p.ec").unwrap_err();
    assert_eq!(error, PluginError::Failed("disk table missing".into()));
}

static DARKENED: AtomicUsize = AtomicUsize::new(0);

struct Darken;

impl Effect for Darken {
    fn spec(&self) -> EffectSpec {
        EffectSpec::new("darken", "Darken", "Test")
            .param(Param::slider("amount", "Amount", 1.0, 0.0..=1.0))
            .identity_when([("amount", Value::Number(0.0))])
    }

    fn layout(&self, _cx: &Cx) -> Layout {
        Layout::pointwise()
    }

    fn render(&self, cx: &Cx, frame: &mut Frame) -> craft_plugin::Result<()> {
        DARKENED.fetch_add(1, Ordering::SeqCst);
        let keep = 1.0 - cx.f("amount") as f32;
        frame.pixels.iter_mut().for_each(|pixel| pixel[..3].iter_mut().for_each(|c| *c *= keep));
        Ok(())
    }
}

fn darken(plugin: &Plugin, amount: f64) -> (craft_plugin::Rect, Vec<craft_plugin::Pixel>) {
    let cx = RenderCx { params: BTreeMap::from([("amount".to_string(), Value::Number(amount))]), size: [4, 2], scale: 1.0, ..Default::default() };
    let mut pixels = vec![[0.8, 0.6, 0.4, 1.0]; 8];
    let rect = plugin.render("darken", &cx, &Layout::pointwise(), None, &mut pixels, || Quiet).unwrap();
    (rect, pixels)
}

#[test]
fn an_identity_rule_passes_the_input_through_without_calling_the_plugin() {
    let (_dir, loaded) = load(manifest("test.identity"), craft_plugin::Plugin::new().effect(Darken), &[]);
    let plugin = loaded.unwrap();
    let (rect, pixels) = darken(&plugin, 0.0);
    assert_eq!(DARKENED.load(Ordering::SeqCst), 0);
    assert_eq!((rect.left, rect.top, rect.right, rect.bottom), (0, 0, 4, 2));
    assert_eq!(pixels, vec![[0.8, 0.6, 0.4, 1.0]; 8]);
    assert!(plugin.passes_through("darken", &BTreeMap::from([("amount".to_string(), Value::Number(0.0))])));
    assert!(!plugin.passes_through("other", &BTreeMap::from([("amount".to_string(), Value::Number(0.0))])));

    let (_, pixels) = darken(&plugin, 0.5);
    assert!(DARKENED.load(Ordering::SeqCst) > 0);
    assert_eq!(pixels[0], [0.4, 0.3, 0.2, 1.0]);
}

struct Labelled;

impl Effect for Labelled {
    fn spec(&self) -> EffectSpec {
        EffectSpec::new("glow", "@glow", "@light").param(Param::slider("amount", "@amount", 1.0, 0.0..=1.0))
    }
}

fn labels(locale: &str, files: &[(&str, &str)], strings: serde_json::Value) -> (Vec<String>, Vec<String>) {
    craft_plugin_host::set_locale(locale);
    let mut manifest = manifest("test.locali");
    manifest["strings"] = strings;
    let (_dir, loaded) = load(manifest, craft_plugin::Plugin::new().effect(Labelled).command("hello", "@hello", || Ok(())), files);
    let plugin = loaded.unwrap();
    let effect = &plugin.contributions().effects[0];
    let shown = vec![effect.name.clone(), effect.category.clone(), effect.params[0].name.clone(), plugin.contributions().commands[0].title.clone()];
    (shown, plugin.logs(0).into_iter().map(|line| line.message).collect())
}

const EN: &str = r#"{"glow": "Glow", "light": "Light", "amount": "Amount", "hello": "Say hello"}"#;
const DE: &str = r#"{"glow": "Leuchten", "amount": "Stärke"}"#;

#[test]
fn localised_labels_use_the_app_locale_then_its_language_then_english_then_the_key() {
    let files = [("strings/en.json", EN), ("strings/de.json", DE)];
    let both = json!({"en": "strings/en.json", "de": "strings/de.json"});
    assert_eq!(labels("de", &files, both.clone()).0, ["Leuchten", "Light", "Stärke", "Say hello"]);
    assert_eq!(labels("de-AT", &files, both.clone()).0, ["Leuchten", "Light", "Stärke", "Say hello"]);
    assert_eq!(labels("fr", &files, both).0, ["Glow", "Light", "Amount", "Say hello"]);
    assert_eq!(labels("de", &files, json!({"de": "strings/de.json"})).0, ["Leuchten", "light", "Stärke", "hello"]);
    let (shown, logs) = labels("en", &[("strings/en.json", "{not json")], json!({"en": "strings/en.json"}));
    assert_eq!(shown, ["glow", "light", "amount", "hello"]);
    assert!(logs.iter().any(|line| line.starts_with("string table `strings/en.json` was not read: ")), "{logs:?}");
}

#[derive(Default)]
struct Asked(Vec<craft_plugin::Form>);

impl Host for Asked {
    fn form(&mut self, form: &craft_plugin::Form) -> Result<Option<BTreeMap<String, Value>>, String> {
        self.0.push(form.clone());
        Ok(None)
    }
}

#[test]
fn a_form_shows_its_labels_from_the_plugins_string_table() {
    craft_plugin_host::set_locale("de");
    let mut manifest = manifest("test.localform");
    manifest["strings"] = json!({"de": "strings/de.json"});
    let ask = || {
        let form = craft_plugin::Form::new("@title").field(Param::popup("mode", "@mode", &["@soft", "Hard"], 0)).field(Param::slider(
            "size",
            "@size",
            1.0,
            0.0..=2.0,
        ));
        craft_plugin::host::form(form).map(drop)
    };
    let table = r#"{"title": "Einstellungen", "mode": "Modus", "soft": "Weich"}"#;
    let (_dir, loaded) = load(manifest, craft_plugin::Plugin::new().command("ask", "Ask", ask), &[("strings/de.json", table)]);
    let mut asked = Asked::default();
    loaded.unwrap().call::<()>(&craft_plugin::Call::Command { command: "ask".into() }, None, &mut asked).unwrap();
    let form = &asked.0[0];
    assert_eq!(form.title, "Einstellungen");
    assert_eq!([form.fields[0].name.as_str(), form.fields[1].name.as_str()], ["Modus", "size"]);
    assert!(matches!(&form.fields[0].kind, craft_plugin::ParamKind::Popup { options, .. } if options == &["Weich", "Hard"]));
    assert_eq!([form.fields[0].id.as_str(), form.fields[1].id.as_str()], ["mode", "size"], "ids stay as the plugin wrote them");
}
