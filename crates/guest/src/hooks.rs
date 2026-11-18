//! Hooks: the app asks this plugin before a command runs, and tells it after a command, before a
//! save and before an export. The points are `"before-command"`, `"after-command"`,
//! `"before-save"` and `"before-export"`. Needs the `app.hooks` permission.
//!
//! The app holds one set of points per plugin and replaces it on every `hooks.subscribe`, so this
//! module keeps the plugin's whole set and always sends all of it: [`subscribe`] adds points,
//! [`unsubscribe`] removes them, and removing the last one ends the hooks.
//!
//! Each firing reaches the hook contribution as an action. [`Hook::from_event`] reads it, and a
//! [`Hook::BeforeCommand`] is answered with [`Verdict::answer`], which hands the verdict back as the
//! action's result. All before-command hooks share one 50 ms budget and fail open: a plugin that
//! errs, is slow or never answers lets the command run with the rewrites made so far. A rewrite
//! runs as this plugin, so it needs the permissions the new command needs.
//!
//! ```rust,no_run
//! use craft_guest::hooks::{self, Hook, Verdict};
//! use craft_guest::{Event, json};
//!
//! fn handle(event: Event) -> Result<(), String> {
//!     if let Event::Init = event {
//!         hooks::subscribe(&["before-command"]).map_err(|e| e.to_string())?;
//!     } else if let Some(Hook::BeforeCommand { command, args }) = Hook::from_event(&event) {
//!         let verdict = match command.as_str() {
//!             "layer.delete" => Verdict::Cancel("Layers are locked".into()),
//!             "layer.add" if args["name"].is_null() => Verdict::Rewrite { id: None, args: json!({ "name": "Untitled" }) },
//!             _ => Verdict::Continue,
//!         };
//!         verdict.answer().map_err(|e| e.to_string())?;
//!     }
//!     Ok(())
//! }
//! ```

use crate::Event;
use crate::host::CallError;
use crate::subscription::{self, Held};
use serde_json::{Value, json};

std::thread_local! {
    static HELD: Held = const { Held::new(std::collections::BTreeSet::new()) };
}

/// Adds `points`, such as `"before-command"`, to the hooks this plugin receives.
pub fn subscribe(points: &[&str]) -> Result<(), CallError> {
    subscription::change(&HELD, "hooks", points, &[])
}

/// Removes `points` from the hooks this plugin receives. The rest stay subscribed.
pub fn unsubscribe(points: &[&str]) -> Result<(), CallError> {
    subscription::change(&HELD, "hooks", &[], points)
}

/// The points this plugin is subscribed to, sorted.
pub fn subscribed() -> Vec<String> {
    subscription::names(&HELD)
}

/// One firing of a subscribed hook.
#[derive(Clone, Debug, PartialEq)]
pub enum Hook {
    /// A command is about to run. Answer with a [`Verdict`].
    BeforeCommand {
        /// The command id, such as `"layer.add"`.
        command: String,
        /// The arguments it will run with, after earlier plugins' rewrites.
        args: Value,
    },
    /// Something happened or is about to; no answer is read.
    Notice {
        /// `"after-command"`, `"before-save"` or `"before-export"`.
        point: String,
        /// What the app reports about it.
        payload: Value,
    },
}

impl Hook {
    /// The hook in a session event, or `None` when the event is not a hook.
    pub fn from_event(event: &Event) -> Option<Hook> {
        match event {
            Event::Unknown(value) => Hook::from_value(value),
            _ => None,
        }
    }

    /// The hook in the app's JSON: `{"hook", "command", "args"}` for a before-command ask and
    /// `{"hook", "payload"}` for a notice, bare or inside the action `{"kind": "hook", "payload"}`.
    pub fn from_value(value: &Value) -> Option<Hook> {
        let fired = match value.get("kind").and_then(Value::as_str) {
            Some("hook") => value.get("payload")?,
            Some(_) => return None,
            None => value,
        };
        match fired.get("hook")?.as_str()? {
            "before-command" => Some(Hook::BeforeCommand {
                command: fired.get("command")?.as_str()?.to_owned(),
                args: fired.get("args").cloned().unwrap_or(Value::Null),
            }),
            point @ ("after-command" | "before-save" | "before-export") => {
                Some(Hook::Notice { point: point.to_owned(), payload: fired.get("payload").cloned().unwrap_or(Value::Null) })
            }
            _ => None,
        }
    }
}

/// How the plugin answers a before-command hook.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Run the command unchanged.
    Continue,
    /// Run `id` (or the same command when `None`) with `args` instead. The rewrite passes the same
    /// permission checks as a command this plugin runs itself; a refused rewrite leaves the command
    /// as it was.
    Rewrite {
        /// The command to run instead, or `None` to keep the command.
        id: Option<String>,
        /// The arguments to run it with.
        args: Value,
    },
    /// Do not run the command. The reason goes to the plugin console with the cancel.
    Cancel(String),
}

impl Verdict {
    /// The verdict as the app reads it: `{}`, `{"id"?, "args"}` or `{"cancel": true, "reason"}`.
    pub fn to_value(&self) -> Value {
        match self {
            Verdict::Continue => json!({}),
            Verdict::Rewrite { id: None, args } => json!({ "args": args }),
            Verdict::Rewrite { id: Some(id), args } => json!({ "id": id, "args": args }),
            Verdict::Cancel(reason) => json!({ "cancel": true, "reason": reason }),
        }
    }

    /// Hands the verdict to the app as the result of the hook action being handled.
    pub fn answer(&self) -> Result<(), CallError> {
        let bytes = serde_json::to_vec(&self.to_value()).map_err(|e| CallError::Invalid(e.to_string()))?;
        match crate::abi::result(&bytes) {
            0 => Ok(()),
            code => Err(CallError::from_reply(code, "the app did not take the hook's answer".to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockHost;

    #[test]
    fn subscribing_sends_the_whole_set_of_points() {
        let host = MockHost::new(|_, _| Ok(Value::Null));
        subscribe(&["before-command"]).unwrap();
        subscribe(&["before-save"]).unwrap();
        unsubscribe(&["before-command"]).unwrap();
        unsubscribe(&["before-save"]).unwrap();
        assert_eq!(
            host.calls(),
            vec![
                ("hooks.subscribe".to_owned(), json!({ "names": ["before-command"] })),
                ("hooks.subscribe".to_owned(), json!({ "names": ["before-command", "before-save"] })),
                ("hooks.subscribe".to_owned(), json!({ "names": ["before-save"] })),
                ("hooks.unsubscribe".to_owned(), json!({})),
            ]
        );
    }

    #[test]
    fn asks_and_notices_parse_bare_or_inside_the_hook_action() {
        let ask = json!({ "hook": "before-command", "command": "layer.add", "args": { "name": "Sky" } });
        let parsed = Hook::BeforeCommand { command: "layer.add".into(), args: json!({ "name": "Sky" }) };
        assert_eq!(Hook::from_value(&ask), Some(parsed.clone()));
        let action = Event::from_value(json!({ "contribution": "guard", "kind": "hook", "payload": ask }));
        assert_eq!(Hook::from_event(&action), Some(parsed));
        assert_eq!(
            Hook::from_value(&json!({ "hook": "before-save", "payload": { "document": "doc-1" } })),
            Some(Hook::Notice { point: "before-save".into(), payload: json!({ "document": "doc-1" }) })
        );
        assert_eq!(Hook::from_value(&json!({ "kind": "command", "payload": ask })), None);
        assert_eq!(Hook::from_value(&json!({ "hook": "command:layer.add", "command": "layer.add" })), None);
        assert_eq!(Hook::from_event(&Event::Init), None);
    }

    #[test]
    fn verdicts_are_handed_back_as_the_action_result() {
        let host = MockHost::new(|_, _| Ok(Value::Null));
        Verdict::Cancel("Layers are locked".into()).answer().unwrap();
        assert_eq!(host.result(), Some(json!({ "cancel": true, "reason": "Layers are locked" })));
        Verdict::Rewrite { id: Some("layer.duplicate".into()), args: json!({}) }.answer().unwrap();
        assert_eq!(host.result(), Some(json!({ "id": "layer.duplicate", "args": {} })));
        Verdict::Continue.answer().unwrap();
        assert_eq!(host.result(), Some(json!({})));
        drop(host);
        assert_eq!(Verdict::Continue.answer(), Err(CallError::Failed { code: -7, message: "the app did not take the hook's answer".into() }));
    }
}
