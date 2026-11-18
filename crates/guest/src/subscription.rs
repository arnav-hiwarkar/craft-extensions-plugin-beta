use crate::host::{CallError, call};
use serde_json::json;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::thread::LocalKey;

pub(crate) type Held = RefCell<BTreeSet<String>>;

pub(crate) fn change(held: &'static LocalKey<Held>, family: &str, add: &[&str], remove: &[&str]) -> Result<(), CallError> {
    let mut next = held.with(|held| held.borrow().clone());
    next.extend(add.iter().map(|name| (*name).to_owned()));
    for name in remove {
        next.remove(*name);
    }
    if next.is_empty() {
        call(&format!("{family}.unsubscribe"), json!({}))?;
    } else {
        call(&format!("{family}.subscribe"), json!({ "names": next }))?;
    }
    held.with(|held| *held.borrow_mut() = next);
    Ok(())
}

pub(crate) fn names(held: &'static LocalKey<Held>) -> Vec<String> {
    held.with(|held| held.borrow().iter().cloned().collect())
}
