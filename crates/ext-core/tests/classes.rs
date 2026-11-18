use craft_ext_core::classes::{Access, ClassTable, CommandClass, CommandInfo, classify};
use craft_ext_core::permission::Permission;

fn info<'a>(id: &'a str, label: &'a str, menu: &'a [&'a str], journal: bool, params: &'a str) -> CommandInfo<'a> {
    CommandInfo { id, label, menu, journal, params }
}

fn class_of(id: &str, label: &str, journal: bool) -> CommandClass {
    classify(&info(id, label, &[], journal, ""))
}

#[test]
fn app_level_commands_classify_never() {
    for (id, label) in [
        ("app.quit", "Quit EffectCraft"),
        ("file.exit", "Exit"),
        ("prefs.set", "Set Preference"),
        ("edit.preferences.general", "General..."),
        ("app.settings", "Settings..."),
        ("plugin.list", "Plugins"),
        ("extensions.install", "Install Extension"),
        ("app.updater.check", "Check for Updates..."),
        ("help.updates", "Updates"),
        ("mcp.start", "Start MCP Server"),
        ("automation.server.start", "Start Automation Server"),
        ("app.about", "Quit Now"),
        ("file.scripts.run", "Run Script File..."),
        ("console.eval", "Evaluate"),
    ] {
        assert_eq!(class_of(id, label, true), CommandClass::Never, "{id}");
    }
    assert_eq!(classify(&info("script.run", "Run Script", &[], true, "{code}")), CommandClass::Never);
    assert_eq!(classify(&info("script.run", "Run Script", &[], false, "{code}")), CommandClass::Never);
    assert_eq!(classify(&info("layer.apply", "Apply", &[], true, "{layer, code}")), CommandClass::Never);
}

#[test]
fn open_import_and_export_classify_as_file_access() {
    assert_eq!(classify(&info("file.open", "Open Project...", &["File"], true, "{path}")), CommandClass::FileRead);
    assert_eq!(class_of("file.import", "Import...", true), CommandClass::FileRead);
    assert_eq!(class_of("file.import.notes", "Import Notes", true), CommandClass::FileRead);
    assert_eq!(class_of("file.save", "Save", true), CommandClass::FileWrite);
    assert_eq!(class_of("file.export", "Export...", true), CommandClass::FileWrite);
    assert_eq!(class_of("view.export", "Export View", false), CommandClass::FileWrite);
    assert_eq!(classify(&info("templates.delete", "Delete Template", &[], true, "{id: user/<file>}")), CommandClass::FileWrite);
}

#[test]
fn queries_read_and_journalled_commands_edit() {
    assert_eq!(class_of("layer.list", "List Layers", false), CommandClass::Read);
    assert_eq!(class_of("edit.history.list", "History", false), CommandClass::Read);
    assert_eq!(class_of("layer.new", "New Layer", true), CommandClass::Edit);
    assert_eq!(class_of("layer.update", "Update Layer", true), CommandClass::Edit);
    assert_eq!(classify(&info("keys.set", "Set Key", &[], true, "{layer, path, value}")), CommandClass::Edit);
    assert_eq!(class_of("edit.copy", "Copy", true), CommandClass::Clipboard);
    assert_eq!(class_of("edit.paste", "Paste", true), CommandClass::Clipboard);
    assert_eq!(class_of("window.toggle.layers", "Layers", true), CommandClass::Ui);
    assert_eq!(classify(&info("canvas.zoom", "Zoom In", &["View"], false, "")), CommandClass::Ui);
}

#[test]
fn each_class_maps_to_one_access() {
    assert_eq!(CommandClass::Read.access(), Access::Needs(vec![Permission::parse("document.read:document").unwrap()]));
    assert_eq!(CommandClass::Edit.access(), Access::Needs(vec![Permission::parse("document.edit:document").unwrap()]));
    assert_eq!(CommandClass::FileRead.access(), Access::Needs(vec![Permission::FilesRead]));
    assert_eq!(CommandClass::FileWrite.access(), Access::Needs(vec![Permission::FilesWrite]));
    assert_eq!(CommandClass::Clipboard.access(), Access::Needs(vec![Permission::ClipboardRead, Permission::ClipboardWrite]));
    assert_eq!(CommandClass::Ui.access(), Access::Free);
    assert_eq!(CommandClass::Never.access(), Access::Refused);
}

const REGISTRY: &[&str] = &["app.quit", "file.open", "layer.list", "layer.new", "comp.open"];

fn registry() -> Vec<CommandInfo<'static>> {
    vec![
        info("app.quit", "Quit", &[], false, ""),
        info("file.open", "Open...", &["File"], true, "{path}"),
        info("layer.list", "List Layers", &[], false, ""),
        info("layer.new", "New Layer", &[], true, ""),
        info("comp.open", "Open Composition", &[], false, "{comp}"),
    ]
}

#[test]
fn generated_table_round_trips_and_overrides_win() {
    let generated = ClassTable::generate(registry());
    assert_eq!(
        generated.to_toml(),
        "\"app.quit\" = \"never\"\n\"comp.open\" = \"file-read\"\n\"file.open\" = \"file-read\"\n\"layer.list\" = \"read\"\n\"layer.new\" = \"edit\"\n"
    );
    let parsed = ClassTable::parse(&generated.to_toml(), REGISTRY).unwrap();
    assert_eq!(parsed, generated);
    let overrides = ClassTable::parse("# comp.open only switches the viewer\n\n\"comp.open\" = \"ui\"\n", REGISTRY).unwrap();
    let table = parsed.merge(overrides);
    assert_eq!(table.class("comp.open"), CommandClass::Ui);
    assert_eq!(table.class("layer.new"), CommandClass::Edit);
    assert_eq!(table.class("not.registered"), CommandClass::Never);
}

#[test]
fn missing_lists_registered_commands_without_a_class() {
    let table = ClassTable::parse("\"file.open\" = \"file-read\"\n\"app.quit\" = \"never\"\n", REGISTRY).unwrap();
    assert_eq!(table.missing(REGISTRY), vec!["layer.list", "layer.new", "comp.open"]);
    assert!(ClassTable::generate(registry()).missing(REGISTRY).is_empty());
}

#[test]
fn bad_override_lines_are_refused_with_the_line_number() {
    let unknown_class = ClassTable::parse("\"file.open\" = \"file-read\"\n\n\"layer.new\" = \"admin\"\n", REGISTRY).unwrap_err();
    assert_eq!(unknown_class.to_string(), "line 3: unknown class \"admin\"");
    let unknown_command = ClassTable::parse("# overrides\n\"layer.delete\" = \"edit\"\n", REGISTRY).unwrap_err();
    assert_eq!(unknown_command.to_string(), "line 2: unknown command \"layer.delete\"");
    assert_eq!(ClassTable::parse("layer.new = \"edit\"\n", REGISTRY).unwrap_err().line, 1);
    assert_eq!(
        ClassTable::parse("\"layer.new\" = \"edit\"\n\"layer.new\" = \"read\"\n", REGISTRY).unwrap_err().to_string(),
        "line 2: \"layer.new\" is listed twice"
    );
}
