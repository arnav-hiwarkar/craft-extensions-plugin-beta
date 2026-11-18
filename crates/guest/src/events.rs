//! App events a session listens to. Subscribe once (usually on [`Event::Init`](crate::Event::Init));
//! each event then arrives as [`Event::App`](crate::Event::App) with its name and payload.
//! Subscribing is free; events about the document need `document.read`.

use crate::host::{CallError, call};
use serde_json::json;

/// Starts delivering the events `names`, such as `"selection.changed"`.
pub fn subscribe(names: &[&str]) -> Result<(), CallError> {
    call("events.subscribe", json!({ "names": names })).map(drop)
}

/// Stops delivering the events `names`.
pub fn unsubscribe(names: &[&str]) -> Result<(), CallError> {
    call("events.unsubscribe", json!({ "names": names })).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, MockHost};
    use serde_json::Value;

    #[test]
    fn subscriptions_name_the_events_and_deliveries_parse_as_app_events() {
        let host = MockHost::new(|_, _| Ok(Value::Null));
        subscribe(&["selection.changed", "document.saved"]).unwrap();
        unsubscribe(&["document.saved"]).unwrap();
        assert_eq!(
            host.calls(),
            vec![
                ("events.subscribe".to_owned(), json!({ "names": ["selection.changed", "document.saved"] })),
                ("events.unsubscribe".to_owned(), json!({ "names": ["document.saved"] })),
            ]
        );
        let delivered = Event::from_value(json!({ "event": "app", "name": "selection.changed", "payload": { "ids": [4] } }));
        assert_eq!(delivered, Event::App { name: "selection.changed".into(), payload: json!({ "ids": [4] }) });
    }
}
