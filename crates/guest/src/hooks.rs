//! Hooks: the app asks this plugin before or after something happens, such as a command, a save or
//! a drop. [`register`] a hook once; each time it fires the session receives an event that
//! [`Hook::from_event`] reads, and the plugin answers with [`Hook::answer`].
//!
//! A hook has a 50 ms budget and fails open: if the plugin errs, is slow or never answers, the app
//! carries on as if it said [`Verdict::Continue`]. Needs the `app.hooks` permission.
//!
//! ```rust,no_run
//! use craft_guest::hooks::{self, Hook, Verdict};
//! use craft_guest::{Event, json};
//!
//! fn handle(event: Event) -> Result<(), String> {
//!     if let Event::Init = event {
//!         hooks::register("before-save").map_err(|e| e.to_string())?;
//!     } else if let Some(hook) = Hook::from_event(&event) {
//!         let verdict = if hook.payload["save_as"] == json!(true) { Verdict::Continue } else { Verdict::Cancel("Name the file first".into()) };
//!         hook.answer(verdict).map_err(|e| e.to_string())?;
//!     }
//!     Ok(())
//! }
//! ```

use crate::Event;
use crate::host::{CallError, call};
use serde_json::{Value, json};

/// Asks the app to fire the hook `name` (such as `"before-save"` or `"command:layer.add"`).
pub fn register(name: &str) -> Result<(), CallError> {
    call("hooks.register", json!({ "hook": name })).map(drop)
}

/// Stops the hook `name`.
pub fn unregister(name: &str) -> Result<(), CallError> {
    call("hooks.unregister", json!({ "hook": name })).map(drop)
}

/// One firing of a registered hook.
#[derive(Clone, Debug, PartialEq)]
pub struct Hook {
    /// The hook's name, as registered.
    pub name: String,
    /// The id the answer refers to.
    pub call: u64,
    /// What the app is about to do or has done.
    pub payload: Value,
}

/// How the plugin answers a hook that runs before something.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Go ahead unchanged.
    Continue,
    /// Go ahead with these arguments instead. They pass the same checks as the original.
    Rewrite(Value),
    /// Do not do it, and tell the person why.
    Cancel(String),
}

impl Verdict {
    /// The verdict as the app reads it.
    pub fn to_value(&self) -> Value {
        match self {
            Verdict::Continue => json!({ "continue": true }),
            Verdict::Rewrite(args) => json!({ "rewrite": args }),
            Verdict::Cancel(reason) => json!({ "cancel": reason }),
        }
    }
}

impl Hook {
    /// The hook in a session event, or `None` when the event is not a hook.
    pub fn from_event(event: &Event) -> Option<Hook> {
        let Event::Unknown(value) = event else { return None };
        if value.get("event").and_then(Value::as_str) != Some("hook") {
            return None;
        }
        Some(Hook {
            name: value.get("hook")?.as_str()?.to_owned(),
            call: value.get("call")?.as_u64()?,
            payload: value.get("payload").cloned().unwrap_or(Value::Null),
        })
    }

    /// Answers this firing.
    pub fn answer(&self, verdict: Verdict) -> Result<(), CallError> {
        call("hooks.answer", json!({ "call": self.call, "verdict": verdict.to_value() })).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockHost;

    #[test]
    fn a_registered_hook_fires_as_an_event_and_is_answered_by_id() {
        let host = MockHost::new(|_, _| Ok(Value::Null));
        register("before-save").unwrap();
        let fired = Event::from_value(json!({ "event": "hook", "hook": "before-save", "call": 12, "payload": { "save_as": false } }));
        let hook = Hook::from_event(&fired).unwrap();
        assert_eq!(hook, Hook { name: "before-save".into(), call: 12, payload: json!({ "save_as": false }) });
        hook.answer(Verdict::Cancel("Name the file first".into())).unwrap();
        hook.answer(Verdict::Rewrite(json!({ "format": "png" }))).unwrap();
        unregister("before-save").unwrap();
        assert_eq!(
            host.calls(),
            vec![
                ("hooks.register".to_owned(), json!({ "hook": "before-save" })),
                ("hooks.answer".to_owned(), json!({ "call": 12, "verdict": { "cancel": "Name the file first" } })),
                ("hooks.answer".to_owned(), json!({ "call": 12, "verdict": { "rewrite": { "format": "png" } } })),
                ("hooks.unregister".to_owned(), json!({ "hook": "before-save" })),
            ]
        );
        assert_eq!(Hook::from_event(&Event::Init), None);
        assert_eq!(Hook::from_event(&Event::from_value(json!({ "event": "hook", "hook": "x" }))), None);
    }
}
