use crate::manifest::v2::Kind;
use crate::permission::Permission;
use crate::tier::Tier;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Risk {
    Low,
    Medium,
    High,
    Full,
}

impl Risk {
    pub fn label(self) -> &'static str {
        match self {
            Risk::Low => "Low risk",
            Risk::Medium => "Medium risk",
            Risk::High => "High risk",
            Risk::Full => "Full access",
        }
    }

    pub fn sentence(self) -> &'static str {
        match self {
            Risk::Low => "Looks at your work and shows its own panels; it cannot change anything.",
            Risk::Medium => "Can change your documents and the files you pick.",
            Risk::High => "Can change how the app behaves, or read and change whole folders you grant.",
            Risk::Full => "Runs its own program with the same access to your computer as you have.",
        }
    }
}

fn permission_risk(p: &Permission) -> Risk {
    match p {
        Permission::NativeFull => Risk::Full,
        Permission::FilesReadFolder | Permission::FilesWriteFolder | Permission::AppHooks | Permission::Network(_) => Risk::High,
        Permission::DocumentEdit(_) | Permission::FilesRead | Permission::FilesWrite | Permission::ClipboardRead => Risk::Medium,
        Permission::DocumentRead(_) | Permission::ClipboardWrite | Permission::UiWindow | Permission::AppEvents => Risk::Low,
    }
}

fn kind_risk(k: Kind) -> Risk {
    match k {
        Kind::Native | Kind::HostPlugin => Risk::Full,
        Kind::Script | Kind::Hook => Risk::High,
        Kind::Command
        | Kind::Panel
        | Kind::Window
        | Kind::Overlay
        | Kind::Tool
        | Kind::Menu
        | Kind::Effect
        | Kind::Filter
        | Kind::Brush
        | Kind::Preset
        | Kind::Lut
        | Kind::Font
        | Kind::Theme
        | Kind::Data => Risk::Low,
    }
}

pub fn risk(permissions: &[Permission], kinds: &[Kind]) -> Risk {
    permissions.iter().map(permission_risk).chain(kinds.iter().copied().map(kind_risk)).max().unwrap_or(Risk::Low)
}

pub fn disclaimer(risk: Risk, tier: Tier) -> Option<&'static str> {
    if tier == Tier::Official {
        return None;
    }
    Some(match risk {
        Risk::Low => {
            "This plugin is made by a third party, not by ArtCraft. ArtCraft has not checked its code. Install it only if you trust its author."
        }
        Risk::Medium => {
            "This plugin is made by a third party, not by ArtCraft. ArtCraft has not checked its code, and it can change your documents and the files you pick. Install it only if you trust its author and keep backups of your work."
        }
        Risk::High => {
            "This plugin is made by a third party, not by ArtCraft. ArtCraft has not checked its code, and it can change how the app behaves and read or change whole folders you grant. Install it only if you trust its author and keep backups of your work."
        }
        Risk::Full => {
            "This plugin is made by a third party, not by ArtCraft, and runs its own program with full access to your computer: your files, your accounts and other apps. ArtCraft cannot limit or undo what it does. Install it only if you fully trust its author. You use it at your own risk."
        }
    })
}
