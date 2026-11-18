//! App events a session listens to. The app holds one set of event names per plugin and replaces
//! it on every `events.subscribe`, so this module keeps the plugin's whole set and always sends all
//! of it: [`subscribe`] adds names, [`unsubscribe`] removes them, and removing the last one ends
//! delivery. Subscribing needs `app.events`.
//!
//! The app batches what happened since the last frame into one event per plugin,
//! `{"events": [{"name", "payload"}, ...]}`; [`delivered`] reads it.
//!
//! ```rust,no_run
//! use craft_guest::{Event, events};
//!
//! fn handle(event: Event) -> Result<(), String> {
//!     if let Event::Init = event {
//!         events::subscribe(&["selection.changed"]).map_err(|e| e.to_string())?;
//!     }
//!     for (name, payload) in events::delivered(&event) {
//!         craft_guest::log(craft_guest::LogLevel::Info, &format!("{name}: {payload}"));
//!     }
//!     Ok(())
//! }
//! ```

use crate::Event;
use crate::host::CallError;
use crate::subscription::{self, Held};
use serde_json::Value;

std::thread_local! {
    static HELD: Held = const { Held::new(std::collections::BTreeSet::new()) };
}

/// Adds `names`, such as `"selection.changed"`, to the events this plugin receives.
pub fn subscribe(names: &[&str]) -> Result<(), CallError> {
    subscription::change(&HELD, "events", names, &[])
}

/// Removes `names` from the events this plugin receives. The rest stay subscribed.
pub fn unsubscribe(names: &[&str]) -> Result<(), CallError> {
    subscription::change(&HELD, "events", &[], names)
}

/// The event names this plugin is subscribed to, sorted.
pub fn subscribed() -> Vec<String> {
    subscription::names(&HELD)
}

/// The app events carried by `event`, as `(name, payload)` in the order they happened. Empty when
/// `event` carries none.
pub fn delivered(event: &Event) -> Vec<(String, Value)> {
    match event {
        Event::App { name, payload } => vec![(name.clone(), payload.clone())],
        Event::Unknown(value) => value
            .get("events")
            .and_then(Value::as_array)
            .map(|events| {
                events
                    .iter()
                    .filter_map(|event| Some((event.get("name")?.as_str()?.to_owned(), event.get("payload").cloned().unwrap_or(Value::Null))))
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockHost;
    use serde_json::json;

    #[test]
    fn every_change_sends_the_whole_set_and_removing_the_last_name_unsubscribes() {
        let host = MockHost::new(|_, _| Ok(Value::Null));
        subscribe(&["selection.changed"]).unwrap();
        subscribe(&["document.saved"]).unwrap();
        unsubscribe(&["selection.changed"]).unwrap();
        assert_eq!(subscribed(), vec!["document.saved".to_owned()]);
        unsubscribe(&["document.saved"]).unwrap();
        assert_eq!(
            host.calls(),
            vec![
                ("events.subscribe".to_owned(), json!({ "names": ["selection.changed"] })),
                ("events.subscribe".to_owned(), json!({ "names": ["document.saved", "selection.changed"] })),
                ("events.subscribe".to_owned(), json!({ "names": ["document.saved"] })),
                ("events.unsubscribe".to_owned(), json!({})),
            ]
        );
        assert_eq!(subscribed(), Vec::<String>::new());
    }

    #[test]
    fn a_refused_subscribe_keeps_the_set_the_app_holds() {
        let _host = MockHost::new(|_, args| {
            if args["names"].as_array().is_some_and(|n| n.len() > 1) { Err(CallError::from_reply(-2, String::new())) } else { Ok(Value::Null) }
        });
        subscribe(&["selection.changed"]).unwrap();
        assert!(matches!(subscribe(&["document.saved"]), Err(CallError::PermissionNeeded(_))));
        assert_eq!(subscribed(), vec!["selection.changed".to_owned()]);
    }

    #[test]
    fn a_batched_frame_and_a_single_app_event_both_read_as_named_payloads() {
        let frame = Event::from_value(json!({ "events": [
            { "name": "document.changed", "payload": { "document": "doc-1", "ids": [4] } },
            { "name": "time.changed", "payload": { "time": 2.5 } },
        ] }));
        assert_eq!(
            delivered(&frame),
            vec![("document.changed".to_owned(), json!({ "document": "doc-1", "ids": [4] })), ("time.changed".to_owned(), json!({ "time": 2.5 })),]
        );
        let single = Event::from_value(json!({ "event": "app", "name": "selection.changed", "payload": { "ids": [4] } }));
        assert_eq!(delivered(&single), vec![("selection.changed".to_owned(), json!({ "ids": [4] }))]);
        assert_eq!(delivered(&Event::Init), Vec::new());
    }
}
