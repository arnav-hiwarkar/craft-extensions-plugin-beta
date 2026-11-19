use craft_ext_core::classes::ClassTable;
use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::Permission;
use craft_ext_core::version::Version;
use craft_ext_runtime::caller::Identity;
use craft_ext_runtime::gate::{self, Activity, Caller, Cx, Grants};
use craft_ext_runtime::host::{AppEvent, AppHost, Command, HookPoint, OpError, OpKind, OpSpec, PixelRegion, SurfaceChange};
use serde_json::{Value, json};
use std::hint::black_box;
use std::time::{Duration, Instant};

fn edit_needed(_: &Value) -> Vec<Permission> {
    vec![Permission::parse("document.edit:document").unwrap_or(Permission::NativeFull)]
}

struct App {
    commands: Vec<Command>,
    classes: ClassTable,
    ops: Vec<OpSpec>,
}

impl AppHost for App {
    type Gpu = ();

    fn commands(&self) -> &[Command] {
        &self.commands
    }

    fn class_table(&self) -> &ClassTable {
        &self.classes
    }

    fn adapter_ops(&self) -> &[OpSpec] {
        &self.ops
    }

    fn run(&mut self, _id: &str, args: Value) -> Result<Value, OpError> {
        Ok(args)
    }

    fn op(&mut self, _id: &str, args: Value) -> Result<Value, OpError> {
        Ok(args)
    }

    fn begin(&mut self, _label: &str) -> Result<(), OpError> {
        Ok(())
    }

    fn commit(&mut self) {}

    fn abort(&mut self) {}

    fn read_pixels(&self, _region: &PixelRegion, _into: &mut [u8]) -> Result<(), OpError> {
        Ok(())
    }

    fn write_pixels(&mut self, _region: &PixelRegion, _from: &[u8]) -> Result<(), OpError> {
        Ok(())
    }

    fn present(&mut self, _caller: &Identity, _change: SurfaceChange) -> Result<(), OpError> {
        Ok(())
    }

    fn poll_events(&mut self, _into: &mut Vec<AppEvent>) {}

    fn hook_points(&self) -> &[HookPoint] {
        &[]
    }

    fn gpu(&self) -> Option<&()> {
        None
    }
}

struct AllGranted;

impl Grants for AllGranted {
    fn generation(&self, _plugin: &ExtensionId) -> u64 {
        1
    }

    fn allowed(&self, _plugin: &ExtensionId, _permission: &Permission) -> bool {
        true
    }

    fn live(&self, _plugin: &ExtensionId, _version: Version) -> bool {
        true
    }
}

fn app() -> App {
    let ids: Vec<String> = (0..2000).map(|n| format!("command.n{n}")).collect();
    let registry: Vec<&str> = ids.iter().map(String::as_str).collect();
    let classes = ClassTable::parse(&registry.iter().map(|id| format!("\"{id}\" = \"edit\"\n")).collect::<String>(), &registry).unwrap_or_default();
    let commands = ids.iter().map(|id| Command { id: id.clone(), label: id.clone(), params: json!({}) }).collect();
    let ops = (0..85)
        .map(|n| OpSpec {
            id: Box::leak(format!("node.op{n}").into_boxed_str()),
            kind: OpKind::Edit,
            summary: "",
            args: "",
            result: "",
            requires: edit_needed,
            permission_rule: "",
        })
        .collect();
    App { commands, classes, ops }
}

fn p99(app: &App, op: &str, args: &[u8]) -> Duration {
    let caller = Caller {
        plugin: ExtensionId::new("dev.craft.bench").unwrap_or_else(|_| std::process::exit(2)),
        version: Version::new(1, 0, 0),
        label: "Bench".into(),
        declared: vec![Permission::parse("document.edit:all").unwrap_or(Permission::NativeFull)].into(),
        generation: 1,
    };
    let mut activity = Activity::default();
    let mut samples: Vec<Duration> = (0..20_000)
        .map(|_| {
            let mut cx = Cx { caller: &caller, grants: &AllGranted, activity: &mut activity };
            let start = Instant::now();
            let admitted = black_box(gate::admit(app, &mut cx, op, args));
            let took = start.elapsed();
            if admitted.is_err() {
                std::process::exit(3);
            }
            took
        })
        .collect();
    samples.sort();
    samples[samples.len() * 99 / 100]
}

fn main() {
    let app = app();
    let budget = Duration::from_micros(5);
    let cases: [(&str, &[u8]); 3] = [
        ("app.run", br#"{"id":"command.n1999","args":{"name":"Glow","opacity":0.5,"blend":"screen"}}"#),
        ("node.op84", br#"{"node":"12:34","props":{"x":10,"y":20}}"#),
        ("app.batch", br#"{"steps":[{"op":"app.run","args":{"id":"command.n1","args":{}}},{"op":"node.op3","args":{"node":{"$step":0}}}]}"#),
    ];
    let mut over = false;
    for (op, args) in cases {
        let took = p99(&app, op, args);
        println!("gate::admit {op}: p99 {:.2} us (budget 5 us)", took.as_secs_f64() * 1e6);
        over |= took > budget;
    }
    if over {
        std::process::exit(1);
    }
}
