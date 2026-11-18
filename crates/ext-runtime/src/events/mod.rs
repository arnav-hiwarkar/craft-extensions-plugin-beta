use crate::gate::{self, Caller, Grants};
use crate::host::{AppEvent, AppHost, OpError};
use craft_ext_core::id::ExtensionId;
use craft_ext_core::permission::Permission;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub const NAMES: [&str; 7] =
    ["document.changed", "selection.changed", "document.opened", "document.closed", "document.saved", "time.changed", "render.finished"];

pub(crate) fn permitted(caller: &Caller, grants: &dyn Grants, permission: &Permission) -> Result<(), OpError> {
    if !grants.live(&caller.plugin, caller.version) {
        return Err(OpError::denied("this plugin has been turned off"));
    }
    if grants.generation(&caller.plugin) != caller.generation {
        return Err(OpError::denied("permissions changed while this was running"));
    }
    gate::authorize(caller, grants, std::slice::from_ref(permission))
}

struct Pending {
    event: AppEvent,
    seen: HashSet<String>,
}

impl Pending {
    fn new(event: AppEvent) -> Pending {
        let mut pending = Pending { event: AppEvent { name: event.name, payload: Value::Null }, seen: HashSet::new() };
        pending.merge(event);
        pending
    }

    fn holds(&self, event: &AppEvent) -> bool {
        self.event.name == event.name && self.event.payload.get("document") == event.payload.get("document")
    }

    fn merge(&mut self, newer: AppEvent) {
        if newer.name != "document.changed" {
            self.event = newer;
            return;
        }
        let held = match self.event.payload.get_mut("ids") {
            Some(Value::Array(held)) => std::mem::take(held),
            _ => Vec::new(),
        };
        self.event.payload = newer.payload;
        let Some(Value::Array(fresh)) = self.event.payload.get_mut("ids") else {
            self.seen.clear();
            return;
        };
        let mut ids = held;
        for id in std::mem::take(fresh) {
            if self.seen.insert(id.to_string()) {
                ids.push(id);
            }
        }
        *fresh = ids;
    }
}

struct Subscriber {
    caller: Caller,
    names: BTreeSet<&'static str>,
    pending: Vec<Pending>,
}

#[derive(Default)]
pub struct Events {
    subscribers: BTreeMap<ExtensionId, Subscriber>,
}

impl Events {
    pub fn subscribe(&mut self, caller: &Caller, grants: &dyn Grants, names: &[&str]) -> Result<(), OpError> {
        permitted(caller, grants, &Permission::AppEvents)?;
        let mut wanted = BTreeSet::new();
        for name in names {
            let known = NAMES.iter().find(|known| *known == name).ok_or_else(|| OpError::invalid(format!("there is no event named {name}")))?;
            wanted.insert(*known);
        }
        self.subscribers.insert(caller.plugin.clone(), Subscriber { caller: caller.clone(), names: wanted, pending: Vec::new() });
        Ok(())
    }

    pub fn unsubscribe(&mut self, plugin: &ExtensionId) {
        self.subscribers.remove(plugin);
    }

    pub fn push(&mut self, event: AppEvent) {
        for subscriber in self.subscribers.values_mut() {
            if !subscriber.names.contains(event.name) {
                continue;
            }
            match subscriber.pending.iter_mut().find(|pending| pending.holds(&event)) {
                Some(pending) => pending.merge(event.clone()),
                None => subscriber.pending.push(Pending::new(event.clone())),
            }
        }
    }

    pub fn poll<H: AppHost>(&mut self, host: &mut H, grants: &dyn Grants) -> Vec<(ExtensionId, Value)> {
        let mut events = Vec::new();
        host.poll_events(&mut events);
        for event in events {
            self.push(event);
        }
        self.frame(grants)
    }

    pub fn frame(&mut self, grants: &dyn Grants) -> Vec<(ExtensionId, Value)> {
        self.subscribers.retain(|_, subscriber| permitted(&subscriber.caller, grants, &Permission::AppEvents).is_ok());
        self.subscribers
            .iter_mut()
            .filter(|(_, subscriber)| !subscriber.pending.is_empty())
            .map(|(plugin, subscriber)| {
                let events: Vec<Value> =
                    subscriber.pending.drain(..).map(|pending| json!({ "name": pending.event.name, "payload": pending.event.payload })).collect();
                (plugin.clone(), json!({ "events": events }))
            })
            .collect()
    }
}
