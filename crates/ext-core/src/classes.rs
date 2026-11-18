use crate::permission::{DocScope, Permission};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CommandClass {
    Read,
    Edit,
    FileRead,
    FileWrite,
    Clipboard,
    Ui,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    Free,
    Needs(Vec<Permission>),
    Refused,
}

impl CommandClass {
    pub const ALL: [CommandClass; 7] = [Self::Read, Self::Edit, Self::FileRead, Self::FileWrite, Self::Clipboard, Self::Ui, Self::Never];

    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::FileRead => "file-read",
            Self::FileWrite => "file-write",
            Self::Clipboard => "clipboard",
            Self::Ui => "ui",
            Self::Never => "never",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    pub fn access(self) -> Access {
        match self {
            Self::Read => Access::Needs(vec![Permission::DocumentRead(DocScope::Document)]),
            Self::Edit => Access::Needs(vec![Permission::DocumentEdit(DocScope::Document)]),
            Self::FileRead => Access::Needs(vec![Permission::FilesRead]),
            Self::FileWrite => Access::Needs(vec![Permission::FilesWrite]),
            Self::Clipboard => Access::Needs(vec![Permission::ClipboardRead, Permission::ClipboardWrite]),
            Self::Ui => Access::Free,
            Self::Never => Access::Refused,
        }
    }
}

impl fmt::Display for CommandClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandInfo<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub menu: &'a [&'a str],
    pub journal: bool,
    pub params: &'a str,
}

const NEVER_WORDS: &[&str] = &[
    "quit",
    "exit",
    "prefs",
    "preferences",
    "settings",
    "shortcuts",
    "keymap",
    "plugin",
    "plugins",
    "extension",
    "extensions",
    "updates",
    "updater",
    "mcp",
    "automation",
    "server",
    "script",
    "scripts",
    "extendscript",
    "jsx",
    "eval",
    "console",
    "shell",
    "exec",
];
const NEVER_LABELS: &[&str] = &["quit", "preferences", "settings", "check for updates", "manage plugins"];
const WRITE_WORDS: &[&str] = &["save", "export", "package"];
const READ_WORDS: &[&str] = &["open", "import", "browse", "load", "place"];
const CLIPBOARD_WORDS: &[&str] = &["copy", "cut", "paste", "clipboard"];
const CODE_PARAMS: &[&str] = &["code", "script", "source"];
const FILE_PARAMS: &[&str] = &["file", "files", "filename", "dir", "directory"];
const UI_ROOTS: &[&str] = &["window", "view", "help", "workspace", "panel"];
const UI_MENUS: &[&str] = &["Window", "View", "Help"];

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_ascii_lowercase()).collect()
}

pub fn classify(c: &CommandInfo<'_>) -> CommandClass {
    let id = words(c.id);
    let has = |set: &[&str]| id.iter().any(|w| set.contains(&w.as_str()));
    let params = words(c.params);
    let label = c.label.trim().to_ascii_lowercase();
    if has(NEVER_WORDS) || NEVER_LABELS.iter().any(|l| label.starts_with(l)) || params.iter().any(|w| CODE_PARAMS.contains(&w.as_str())) {
        CommandClass::Never
    } else if has(WRITE_WORDS) {
        CommandClass::FileWrite
    } else if has(READ_WORDS) {
        CommandClass::FileRead
    } else if has(CLIPBOARD_WORDS) {
        CommandClass::Clipboard
    } else if params.iter().any(|w| FILE_PARAMS.contains(&w.as_str())) {
        CommandClass::FileWrite
    } else if id.first().is_some_and(|w| UI_ROOTS.contains(&w.as_str())) || c.menu.first().is_some_and(|m| UI_MENUS.contains(m)) {
        CommandClass::Ui
    } else if !c.journal {
        CommandClass::Read
    } else {
        CommandClass::Edit
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ClassError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ClassError {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClassTable(BTreeMap<String, CommandClass>);

fn quoted(text: &str) -> Option<&str> {
    let inner = text.trim().strip_prefix('"')?.strip_suffix('"')?;
    (!inner.is_empty() && !inner.contains(['"', '\\'])).then_some(inner)
}

impl ClassTable {
    pub fn generate<'a>(commands: impl IntoIterator<Item = CommandInfo<'a>>) -> Self {
        Self(commands.into_iter().map(|c| (c.id.to_string(), classify(&c))).collect())
    }

    pub fn parse(text: &str, registry: &[&str]) -> Result<Self, ClassError> {
        let mut table = BTreeMap::new();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fail = |message: String| Err(ClassError { line: index + 1, message });
            let Some((id, class)) = line.split_once('=').and_then(|(k, v)| Some((quoted(k)?, quoted(v)?))) else {
                return fail("expected \"command.id\" = \"class\"".into());
            };
            let Some(class) = CommandClass::from_name(class) else {
                return fail(format!("unknown class \"{class}\""));
            };
            if !registry.contains(&id) {
                return fail(format!("unknown command \"{id}\""));
            }
            if table.insert(id.to_string(), class).is_some() {
                return fail(format!("\"{id}\" is listed twice"));
            }
        }
        Ok(Self(table))
    }

    pub fn to_toml(&self) -> String {
        self.0.iter().map(|(id, class)| format!("\"{id}\" = \"{class}\"\n")).collect()
    }

    pub fn merge(mut self, overrides: ClassTable) -> Self {
        self.0.extend(overrides.0);
        self
    }

    pub fn class(&self, id: &str) -> CommandClass {
        self.0.get(id).copied().unwrap_or(CommandClass::Never)
    }

    pub fn missing<'a>(&self, registry: &[&'a str]) -> Vec<&'a str> {
        registry.iter().copied().filter(|id| !self.0.contains_key(*id)).collect()
    }
}
