//! Surfaces a plugin opens at run time: docked panels, windows, viewport overlays and tools.
//!
//! Build a [`Surface`] with [`dock`], [`window`], [`overlay`] or [`tool`], then [`Surface::show`] it
//! with a UI tree. Send later trees with [`update`] and a higher revision; [`close`] removes it.
//! The spec is checked with the host's own rules before anything is sent, so a bad key, title or
//! size fails here with the host's message.
//!
//! ```rust,no_run
//! use craft_guest::{surface, ui};
//!
//! # fn go() -> Result<(), craft_guest::CallError> {
//! let tree = ui::column(vec![ui::label("Ready")]);
//! surface::window("scopes", "Scopes").kind(surface::WindowKind::Palette).size([320.0, 240.0]).show(1, tree)?;
//! surface::close("scopes")?;
//! # Ok(()) }
//! ```

use crate::host::{CallError, call};
use crate::ui::Node;
pub use craft_ext_core::ui::surface::{DockSide, SurfaceSpec, WindowHost, WindowKind};
use serde_json::{Value, json};

/// A surface spec waiting to be shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Surface(SurfaceSpec);

/// A docked panel titled `title`. It docks on the right unless [`Surface::side`] says otherwise.
pub fn dock(key: &str, title: &str) -> Surface {
    Surface(SurfaceSpec::Dock { key: key.to_owned(), title: title.to_owned(), side: DockSide::default(), tab_with: None })
}

/// A floating window titled `title`. Needs the `ui.window` permission.
pub fn window(key: &str, title: &str) -> Surface {
    Surface(SurfaceSpec::Window {
        key: key.to_owned(),
        title: title.to_owned(),
        host: WindowHost::default(),
        kind: WindowKind::default(),
        size: None,
    })
}

/// An overlay drawn over the app surface named `target`, such as the viewport.
pub fn overlay(key: &str, target: &str) -> Surface {
    Surface(SurfaceSpec::Overlay { key: key.to_owned(), target: target.to_owned() })
}

/// A tool in the app's toolbar with a host icon name.
pub fn tool(key: &str, label: &str, icon: &str) -> Surface {
    Surface(SurfaceSpec::Tool {
        key: key.to_owned(),
        label: label.to_owned(),
        icon: icon.to_owned(),
        cursor: Default::default(),
        shortcut: None,
        options: None,
    })
}

impl Surface {
    /// The side a docked panel opens on.
    pub fn side(mut self, side: DockSide) -> Surface {
        if let SurfaceSpec::Dock { side: s, .. } = &mut self.0 {
            *s = side;
        }
        self
    }

    /// Opens a docked panel as a tab next to the panel `key`.
    pub fn tab_with(mut self, key: &str) -> Surface {
        if let SurfaceSpec::Dock { tab_with, .. } = &mut self.0 {
            *tab_with = Some(key.to_owned());
        }
        self
    }

    /// How a window behaves: floating, palette or modal.
    pub fn kind(mut self, kind: WindowKind) -> Surface {
        if let SurfaceSpec::Window { kind: k, .. } = &mut self.0 {
            *k = kind;
        }
        self
    }

    /// Whether a window is a Craft window or lives inside the viewport.
    pub fn host(mut self, host: WindowHost) -> Surface {
        if let SurfaceSpec::Window { host: h, .. } = &mut self.0 {
            *h = host;
        }
        self
    }

    /// A window's size in points.
    pub fn size(mut self, size: [f32; 2]) -> Surface {
        if let SurfaceSpec::Window { size: s, .. } = &mut self.0 {
            *s = Some(size);
        }
        self
    }

    /// The tool options shown while a tool is active.
    pub fn options(mut self, tree: Node) -> Result<Surface, CallError> {
        let tree = craft_ext_core::ui::tree::Node::parse(&tree).map_err(|e| CallError::Invalid(e.0))?;
        if let SurfaceSpec::Tool { options, .. } = &mut self.0 {
            *options = Some(Box::new(tree));
        }
        Ok(self)
    }

    /// The spec as the host receives it.
    pub fn spec(&self) -> &SurfaceSpec {
        &self.0
    }

    /// Opens the surface with `tree` at revision `rev` (`ui.show`).
    pub fn show(self, rev: u64, tree: Node) -> Result<Value, CallError> {
        self.0.check().map_err(|e| CallError::Invalid(e.0))?;
        let surface = serde_json::to_value(&self.0).map_err(|e| CallError::Invalid(e.to_string()))?;
        call("ui.show", json!({ "surface": surface, "rev": rev, "tree": tree }))
    }
}

/// Replaces the tree of the open surface `key`. `rev` must be higher than the last one sent.
pub fn update(key: &str, rev: u64, tree: Node) -> Result<Value, CallError> {
    call("ui.update", json!({ "surface": key, "rev": rev, "tree": tree }))
}

/// Closes the surface `key`.
pub fn close(key: &str) -> Result<Value, CallError> {
    call("ui.close", json!({ "surface": key }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MockHost, ui};

    #[test]
    fn surfaces_are_checked_then_shown_updated_and_closed() {
        let host = MockHost::new(|_, _| Ok(Value::Null));
        let tree = ui::column(vec![ui::label("Hi")]);
        dock("notes", "Notes").side(DockSide::Left).tab_with("layers").show(1, tree.clone()).unwrap();
        window("scopes", "Scopes").kind(WindowKind::Palette).size([320.0, 240.0]).show(1, tree.clone()).unwrap();
        tool("pin", "Pin", "star").options(ui::column(vec![ui::checkbox("snap", "Snap", true)])).unwrap().show(1, tree.clone()).unwrap();
        update("notes", 2, tree.clone()).unwrap();
        close("notes").unwrap();
        let calls = host.calls();
        assert_eq!(calls[0].1["surface"], json!({ "surface": "dock", "key": "notes", "title": "Notes", "side": "left", "tab_with": "layers" }));
        assert_eq!(
            calls[1].1["surface"],
            json!({ "surface": "window", "key": "scopes", "title": "Scopes", "host": "craft-window", "kind": "palette", "size": [320.0, 240.0] })
        );
        assert_eq!(calls[2].1["surface"]["options"]["children"][0]["id"], "snap");
        assert_eq!(calls[3], ("ui.update".to_owned(), json!({ "surface": "notes", "rev": 2, "tree": tree })));
        assert_eq!(calls[4], ("ui.close".to_owned(), json!({ "surface": "notes" })));
        assert_eq!(
            window("big", "Big").size([10.0, 10.0]).show(1, tree).unwrap_err(),
            CallError::Invalid("window \"big\" has an invalid size".into())
        );
        assert_eq!(host.calls().len(), 5, "a refused spec is never sent");
    }
}
