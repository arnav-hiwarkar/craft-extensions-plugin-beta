use super::tree::{Mods, UiError, id, label};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

pub const MAX_MENU_DEPTH: usize = 6;
pub const APP: &str = "app";

const NAMED_KEYS: &[&str] = &[
    "Enter",
    "Tab",
    "Space",
    "Backspace",
    "Delete",
    "Escape",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "ArrowLeft",
    "ArrowRight",
    "ArrowUp",
    "ArrowDown",
    "Minus",
    "Plus",
    "Equals",
    "Comma",
    "Period",
    "Slash",
    "Backslash",
    "Semicolon",
    "Quote",
    "OpenBracket",
    "CloseBracket",
    "Backtick",
];

const BARE_REFUSED: &[&str] = &["Enter", "Tab", "Space", "Backspace", "Delete", "Escape"];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Shortcut {
    cmd: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: String,
}

impl Shortcut {
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn mods(&self) -> Mods {
        Mods { shift: self.shift, alt: self.alt, ctrl: self.ctrl, cmd: self.cmd }
    }

    pub fn matches(&self, mods: Mods, key: &str) -> bool {
        self.mods() == mods && self.key == key
    }
}

fn canonical_key(k: &str) -> Option<String> {
    let mut chars = k.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c.is_ascii_alphanumeric()
    {
        return Some(c.to_ascii_uppercase().to_string());
    }
    if let Some(n) = k.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u8>().ok())
        && (1..=24).contains(&n)
        && !k[1..].starts_with('0')
    {
        return Some(format!("F{n}"));
    }
    NAMED_KEYS.iter().find(|n| n.eq_ignore_ascii_case(k)).map(|n| n.to_string())
}

impl FromStr for Shortcut {
    type Err = UiError;

    fn from_str(s: &str) -> Result<Self, UiError> {
        let refuse = || UiError(format!("shortcut \"{s}\" is not valid"));
        let parts: Vec<&str> = s.split('+').map(str::trim).collect();
        let (key, mods) = parts.split_last().ok_or_else(refuse)?;
        let key = canonical_key(key).ok_or_else(refuse)?;
        let mut out = Shortcut { cmd: false, ctrl: false, alt: false, shift: false, key };
        for m in mods {
            let slot = match m.to_ascii_lowercase().as_str() {
                "cmd" | "command" | "mod" => &mut out.cmd,
                "ctrl" | "control" => &mut out.ctrl,
                "alt" | "option" | "opt" => &mut out.alt,
                "shift" => &mut out.shift,
                _ => return Err(refuse()),
            };
            if *slot {
                return Err(refuse());
            }
            *slot = true;
        }
        if !(out.cmd || out.ctrl || out.alt) && BARE_REFUSED.contains(&out.key.as_str()) {
            return Err(UiError(format!("shortcut \"{s}\" would take a key the app needs for typing and navigation")));
        }
        Ok(out)
    }
}

impl TryFrom<String> for Shortcut {
    type Error = UiError;
    fn try_from(s: String) -> Result<Self, UiError> {
        s.parse()
    }
}

impl From<Shortcut> for String {
    fn from(s: Shortcut) -> String {
        s.to_string()
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [(self.cmd, "Cmd+"), (self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(&self.key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MenuPlace {
    App(Vec<String>),
    Context(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MenuItem {
    pub command: String,
    pub label: String,
    pub place: MenuPlace,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<Shortcut>,
}

impl MenuItem {
    pub fn check(&self) -> Result<(), UiError> {
        id(&self.command, "menu command")?;
        label(&self.label, &self.command)?;
        match &self.place {
            MenuPlace::App(path) => {
                if path.is_empty() || path.len() > MAX_MENU_DEPTH {
                    return Err(UiError(format!("menu item \"{}\" needs a path of 1 to {MAX_MENU_DEPTH} menus", self.command)));
                }
                path.iter().try_for_each(|p| label(p, &self.command))
            }
            MenuPlace::Context(target) => id(target, "context menu target"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Command(String),
    Tool(String),
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command(c) => write!(f, "\"{c}\""),
            Self::Tool(t) => write!(f, "the tool \"{t}\""),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub owner: String,
    pub target: Target,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keymap {
    bound: BTreeMap<Shortcut, Binding>,
}

impl Keymap {
    pub fn bind(&mut self, shortcut: &Shortcut, owner: &str, target: Target) -> Result<(), UiError> {
        match self.bound.get(shortcut) {
            Some(b) if b.owner == owner && b.target == target => Ok(()),
            Some(b) => {
                let by = if b.owner == APP { "the app".to_string() } else { format!("\"{}\"", b.owner) };
                Err(UiError(format!("{shortcut} is already used by {by} for {}", b.target)))
            }
            None => {
                self.bound.insert(shortcut.clone(), Binding { owner: owner.to_string(), target });
                Ok(())
            }
        }
    }

    pub fn rebind(&mut self, shortcut: Option<&Shortcut>, owner: &str, target: Target) -> Result<(), UiError> {
        if let Some(s) = shortcut {
            self.bind(s, owner, target.clone())?;
        }
        self.bound.retain(|s, b| Some(s) == shortcut || b.owner != owner || b.target != target);
        Ok(())
    }

    pub fn unbind(&mut self, owner: &str, target: &Target) {
        self.bound.retain(|_, b| b.owner != owner || b.target != *target);
    }

    pub fn bind_menu(&mut self, owner: &str, items: &[MenuItem]) -> Result<(), UiError> {
        items.iter().try_for_each(MenuItem::check)?;
        let mut staged = self.clone();
        for item in items {
            if let Some(s) = &item.shortcut {
                staged.bind(s, owner, Target::Command(item.command.clone()))?;
            }
        }
        *self = staged;
        Ok(())
    }

    pub fn release(&mut self, owner: &str) {
        self.bound.retain(|_, b| b.owner != owner);
    }

    pub fn lookup(&self, mods: Mods, key: &str) -> Option<&Binding> {
        self.bound.iter().find(|(s, _)| s.matches(mods, key)).map(|(_, b)| b)
    }
}
