mod activity;
mod batch;

pub use activity::{Activity, Entry};

use crate::host::{AppHost, OpError, none};
use craft_ext_core::classes::{Access, CommandClass};
use craft_ext_core::id::ExtensionId;
use craft_ext_core::limits::LIMITS;
use craft_ext_core::permission::{DocScope, Permission};
use craft_ext_core::version::Version;
use serde_json::{Map, Value, json};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Caller {
    pub plugin: ExtensionId,
    pub version: Version,
    pub label: String,
    pub declared: Arc<[Permission]>,
    pub generation: u64,
}

pub trait Grants {
    fn generation(&self, plugin: &ExtensionId) -> u64;
    fn allowed(&self, plugin: &ExtensionId, permission: &Permission) -> bool;
    fn live(&self, plugin: &ExtensionId, version: Version) -> bool;
}

pub struct Cx<'a> {
    pub caller: &'a Caller,
    pub grants: &'a dyn Grants,
    pub activity: &'a mut Activity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Ui,
    Fs,
    Gpu,
    Pixels,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Run { id: String, args: Value },
    Adapter { id: String, args: Value },
    Batch(Vec<Call>),
    Commands,
    Describe(String),
    Service { service: Service, op: &'static str, args: Value },
}

#[derive(Debug)]
pub struct Admitted {
    call: Call,
    caller: Caller,
}

type Rule = fn(&Value) -> Vec<Permission>;

fn shown(args: &Value) -> Vec<Permission> {
    match args.pointer("/surface/surface").and_then(Value::as_str) {
        Some("window") => vec![Permission::UiWindow],
        _ => Vec::new(),
    }
}

fn files_read(_: &Value) -> Vec<Permission> {
    vec![Permission::FilesRead]
}

fn files_write(_: &Value) -> Vec<Permission> {
    vec![Permission::FilesWrite]
}

fn pick(args: &Value) -> Vec<Permission> {
    match args.get("mode").and_then(Value::as_str) {
        Some("open") => vec![Permission::FilesRead],
        Some("folder" | "save") => vec![Permission::FilesWrite],
        _ => vec![Permission::FilesRead, Permission::FilesWrite],
    }
}

fn document_read(_: &Value) -> Vec<Permission> {
    vec![Permission::DocumentRead(DocScope::Document)]
}

fn document_edit(_: &Value) -> Vec<Permission> {
    vec![Permission::DocumentEdit(DocScope::Document)]
}

static SERVICE_OPS: &[(&str, Service, Rule)] = &[
    ("ui.show", Service::Ui, shown),
    ("ui.update", Service::Ui, none),
    ("ui.close", Service::Ui, none),
    ("ui.menu", Service::Ui, none),
    ("ui.tool", Service::Ui, none),
    ("ui.overlay", Service::Ui, none),
    ("fs.pick", Service::Fs, pick),
    ("fs.read", Service::Fs, files_read),
    ("fs.list", Service::Fs, files_read),
    ("fs.stat", Service::Fs, files_read),
    ("fs.write", Service::Fs, files_write),
    ("fs.mkdir", Service::Fs, files_write),
    ("fs.remove", Service::Fs, files_write),
    ("fs.rename", Service::Fs, files_write),
    ("media.decode", Service::Fs, files_read),
    ("gpu.compile", Service::Gpu, none),
    ("gpu.dispatch", Service::Gpu, none),
    ("gpu.release", Service::Gpu, none),
    ("pixels.read", Service::Pixels, document_read),
    ("pixels.write", Service::Pixels, document_edit),
];

pub fn admit<H: AppHost>(host: &H, cx: &mut Cx<'_>, op: &str, args: &[u8]) -> Result<Admitted, OpError> {
    let caller = cx.caller;
    if !cx.grants.live(&caller.plugin, caller.version) {
        return Err(OpError::denied("this plugin has been turned off"));
    }
    if cx.grants.generation(&caller.plugin) != caller.generation {
        return Err(OpError::denied("permissions changed while this was running"));
    }
    LIMITS.check_json(args).map_err(|why| OpError::invalid(format!("{op}: the arguments are {why}")))?;
    let args = if args.is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_slice(args).map_err(|_| OpError::invalid(format!("{op}: the arguments are not JSON")))?
    };
    let mut needs = Vec::new();
    let call = resolve(host, op, args, &mut needs, false)?;
    authorize(caller, cx.grants, &needs)?;
    cx.activity.record(&caller.plugin, call.activity_name(op));
    Ok(Admitted { call, caller: caller.clone() })
}

pub(crate) fn authorize(caller: &Caller, grants: &dyn Grants, needs: &[Permission]) -> Result<(), OpError> {
    for permission in needs {
        if !caller.declared.iter().any(|declared| declared.covers(permission)) {
            return Err(OpError::denied(format!("{} does not declare {permission}", caller.plugin.as_str())));
        }
        if !grants.allowed(&caller.plugin, permission) {
            return Err(OpError::denied(format!("permission needed: {permission}")));
        }
    }
    Ok(())
}

fn resolve<H: AppHost>(host: &H, op: &str, args: Value, needs: &mut Vec<Permission>, in_batch: bool) -> Result<Call, OpError> {
    match op {
        "app.run" => {
            let (id, args) = command_args(args)?;
            match host.class_table().class(&id).access() {
                Access::Refused => return Err(no_command(&id)),
                Access::Free => {}
                Access::Needs(permissions) => needs.extend(permissions),
            }
            Ok(Call::Run { id, args })
        }
        "app.batch" if !in_batch => {
            let steps = batch::steps(args)?;
            let mut calls = Vec::with_capacity(steps.len());
            for (op, args) in steps {
                calls.push(resolve(host, &op, args, needs, true)?);
            }
            Ok(Call::Batch(calls))
        }
        "app.commands" if !in_batch => Ok(Call::Commands),
        "app.describe" if !in_batch => {
            let (id, _) = command_args(args)?;
            if host.class_table().class(&id) == CommandClass::Never {
                return Err(no_command(&id));
            }
            Ok(Call::Describe(id))
        }
        "app.batch" | "app.commands" | "app.describe" => Err(OpError::invalid(format!("app.batch: a step cannot be {op}"))),
        _ => {
            if let Some(spec) = host.adapter_ops().iter().find(|spec| spec.id == op) {
                needs.extend((spec.requires)(&args));
                return Ok(Call::Adapter { id: spec.id.to_string(), args });
            }
            let Some((name, service, rule)) = SERVICE_OPS.iter().find(|(name, ..)| *name == op) else {
                return Err(OpError::not_found(&format!("operation {op}")));
            };
            if in_batch {
                return Err(OpError::invalid(format!("app.batch: a step cannot be {op}")));
            }
            needs.extend(rule(&args));
            Ok(Call::Service { service: *service, op: name, args })
        }
    }
}

fn command_args(args: Value) -> Result<(String, Value), OpError> {
    let Value::Object(mut fields) = args else {
        return Err(OpError::invalid("expected {\"id\": \"command.id\", \"args\": {...}}"));
    };
    let Some(Value::String(id)) = fields.remove("id") else {
        return Err(OpError::invalid("expected {\"id\": \"command.id\", \"args\": {...}}"));
    };
    Ok((id, fields.remove("args").unwrap_or_else(|| Value::Object(Map::new()))))
}

fn no_command(id: &str) -> OpError {
    OpError::not_found(&format!("command {id}"))
}

impl Call {
    fn activity_name(&self, op: &str) -> String {
        match self {
            Call::Run { id, .. } => format!("app.run {id}"),
            Call::Describe(id) => format!("app.describe {id}"),
            Call::Batch(steps) => format!("app.batch {}", steps.len()),
            _ => op.to_string(),
        }
    }
}

impl Admitted {
    pub fn call(&self) -> &Call {
        &self.call
    }

    pub fn label(&self) -> &str {
        &self.caller.label
    }

    pub fn execute<H: AppHost>(self, host: &mut H, grants: &dyn Grants) -> Result<Value, OpError> {
        match self.call {
            Call::Batch(steps) => batch::run(host, &self.caller, grants, steps),
            call => run_one(host, call),
        }
    }
}

fn run_one<H: AppHost>(host: &mut H, call: Call) -> Result<Value, OpError> {
    match call {
        Call::Run { id, args } => host.run(&id, args),
        Call::Adapter { id, args } => host.op(&id, args),
        Call::Commands => Ok(Value::Array(
            host.commands()
                .iter()
                .filter_map(|command| {
                    let class = host.class_table().class(&command.id);
                    (class != CommandClass::Never).then(|| json!({ "id": command.id, "label": command.label, "class": class.name() }))
                })
                .collect(),
        )),
        Call::Describe(id) => {
            let command = host.commands().iter().find(|command| command.id == id).ok_or_else(|| no_command(&id))?;
            let class = host.class_table().class(&id);
            Ok(json!({ "id": command.id, "label": command.label, "class": class.name(), "params": command.params }))
        }
        Call::Batch(_) => Err(OpError::invalid("app.batch: a step cannot be app.batch")),
        Call::Service { op, args, .. } => host.service(op, args),
    }
}
