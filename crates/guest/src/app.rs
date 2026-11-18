//! Every command in the app: the same registry its menus, MCP tools and CLI use.
//!
//! [`run`] runs one command as one call. A [`Batch`] runs several as one transaction and one undo
//! step: if any step fails, every earlier step is rolled back. A later step can use an earlier
//! step's result through [`Step::at`].
//!
//! ```rust,no_run
//! use craft_guest::app::{self, Batch};
//! use craft_guest::json;
//!
//! # fn go() -> Result<(), craft_guest::CallError> {
//! let count: u32 = app::run("layer.count", json!({}))?;
//! let mut batch = Batch::new();
//! let glow = batch.run("layer.add", json!({ "name": "Glow" }));
//! batch.run("layer.rename", json!({ "layer": glow.at("/layer/id"), "name": format!("Glow {count}") }));
//! let results = batch.commit()?;
//! # let _ = results; Ok(()) }
//! ```

use crate::host::{CallError, call};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn args_of(args: impl Serialize) -> Result<Value, CallError> {
    serde_json::to_value(args).map_err(|e| CallError::Invalid(format!("the arguments cannot be sent: {e}")))
}

fn typed<R: DeserializeOwned>(op: &str, value: Value) -> Result<R, CallError> {
    serde_json::from_value(value).map_err(|e| CallError::Failed { code: -7, message: format!("{op}: the reply has an unexpected shape: {e}") })
}

/// Runs the command `id` with `args` and reads its result as `R` (use [`Value`] to keep it raw).
/// An unknown command and a command plugins may never run both fail with [`CallError::NotFound`].
pub fn run<R: DeserializeOwned>(id: &str, args: impl Serialize) -> Result<R, CallError> {
    let args = args_of(args)?;
    let request = if args.is_null() { json!({ "id": id }) } else { json!({ "id": id, "args": args }) };
    typed(id, call("app.run", request)?)
}

/// The ids of every command this plugin may run, as the app lists them.
pub fn commands() -> Result<Value, CallError> {
    call("app.commands", Value::Null)
}

/// The parameters, result and permission of the command `id`.
pub fn describe(id: &str) -> Result<Value, CallError> {
    call("app.describe", json!({ "id": id }))
}

/// A reference to an earlier step's result inside a [`Batch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step(usize);

impl Step {
    /// The step's position in its batch, from 0.
    pub fn index(self) -> usize {
        self.0
    }

    /// The whole result of this step, as an argument value of a later step.
    pub fn value(self) -> Value {
        json!({ "$step": self.0 })
    }

    /// The part of this step's result at the JSON pointer `path` (such as `"/layer/id"`).
    pub fn at(self, path: &str) -> Value {
        json!({ "$step": self.0, "path": path })
    }
}

/// Several commands and ops sent as one transaction and one undo step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    steps: Vec<Value>,
}

impl Batch {
    /// An empty batch.
    pub fn new() -> Batch {
        Batch::default()
    }

    /// Adds the command `id` with `args`. Arguments that cannot be sent become `null`, and the app
    /// then refuses the step.
    pub fn run(&mut self, id: &str, args: impl Serialize) -> Step {
        let args = serde_json::to_value(args).unwrap_or(Value::Null);
        self.op("app.run", json!({ "id": id, "args": args }))
    }

    /// Adds any other op, such as an adapter op or `ui.update`.
    pub fn op(&mut self, op: &str, args: Value) -> Step {
        self.steps.push(json!({ "op": op, "args": args }));
        Step(self.steps.len() - 1)
    }

    /// The steps added so far, as they will be sent.
    pub fn steps(&self) -> &[Value] {
        &self.steps
    }

    /// Runs every step in order and returns each step's result.
    pub fn commit(self) -> Result<Vec<Value>, CallError> {
        typed("app.batch", call("app.batch", json!({ "steps": self.steps }))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockHost;

    #[test]
    fn run_sends_the_command_and_reads_a_typed_result() {
        let host = MockHost::new(|op, args| match (op, args["id"].as_str()) {
            ("app.run", Some("layer.count")) => Ok(json!(3)),
            _ => Err(CallError::from_reply(-3, String::new())),
        });
        let count: u32 = run("layer.count", Value::Null).unwrap();
        assert_eq!(count, 3);
        assert_eq!(run::<Value>("app.quit", json!({})), Err(CallError::NotFound("not found".into())));
        assert_eq!(run::<String>("layer.count", ()).unwrap_err().code(), -7);
        assert_eq!(
            host.calls(),
            vec![
                ("app.run".to_owned(), json!({ "id": "layer.count" })),
                ("app.run".to_owned(), json!({ "id": "app.quit", "args": {} })),
                ("app.run".to_owned(), json!({ "id": "layer.count" })),
            ]
        );
    }

    #[test]
    fn a_batch_is_one_call_whose_steps_refer_to_earlier_results() {
        let host = MockHost::new(|_, _| Ok(json!([{ "layer": { "id": 9 } }, null])));
        let mut batch = Batch::new();
        let added = batch.run("layer.add", json!({ "name": "Glow" }));
        let hidden = batch.op("layer.hide", json!({ "layer": added.at("/layer/id"), "all": added.value() }));
        assert_eq!((added.index(), hidden.index()), (0, 1));
        assert_eq!(batch.commit().unwrap(), vec![json!({ "layer": { "id": 9 } }), Value::Null]);
        assert_eq!(
            host.calls(),
            vec![(
                "app.batch".to_owned(),
                json!({ "steps": [
                    { "op": "app.run", "args": { "id": "layer.add", "args": { "name": "Glow" } } },
                    { "op": "layer.hide", "args": { "layer": { "$step": 0, "path": "/layer/id" }, "all": { "$step": 0 } } },
                ] })
            )]
        );
    }
}
