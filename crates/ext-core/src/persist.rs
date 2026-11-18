use crate::filetypes::Os;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersistKind {
    Tree,
    File,
    RegistryKey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistPath {
    pub kind: PersistKind,
    pub path: String,
}

const MACOS_HOME_TREES: &[&str] = &[
    "Library/LaunchAgents",
    "Library/LaunchDaemons",
    "Library/StartupItems",
    "Library/Application Support/com.apple.backgroundtaskmanagementagent",
    "Library/Scripts/Folder Action Scripts",
    "Library/Workflows/Applications/Folder Actions",
    "Library/Address Book Plug-Ins",
    "Library/Spotlight",
    "Library/QuickLook",
    "Library/Input Methods",
    "Library/Screen Savers",
    "Library/PreferencePanes",
    ".ssh",
    ".config/fish",
    ".config/git",
];

const MACOS_HOME_FILES: &[&str] = &[
    "Library/Preferences/com.apple.loginitems.plist",
    "Library/Preferences/com.apple.loginwindow.plist",
    "Library/Preferences/com.apple.Terminal.plist",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".zlogout",
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".profile",
    ".bash_aliases",
    ".cshrc",
    ".tcshrc",
    ".login",
    ".logout",
    ".gitconfig",
];

const MACOS_SYSTEM_TREES: &[&str] = &[
    "/Library/LaunchAgents",
    "/Library/LaunchDaemons",
    "/Library/StartupItems",
    "/Library/Security/SecurityAgentPlugins",
    "/Library/PrivilegedHelperTools",
    "/System/Library/LaunchAgents",
    "/System/Library/LaunchDaemons",
    "/etc/periodic",
    "/usr/lib/cron/tabs",
    "/var/at/tabs",
    "/private/etc/periodic",
    "/private/var/at/tabs",
];

const MACOS_SYSTEM_FILES: &[&str] = &[
    "/Library/Preferences/com.apple.loginwindow.plist",
    "/etc/crontab",
    "/etc/zshrc",
    "/etc/zprofile",
    "/etc/zshenv",
    "/etc/profile",
    "/etc/bashrc",
    "/etc/rc.common",
    "/private/etc/crontab",
    "/private/etc/zshrc",
    "/private/etc/profile",
];

const LINUX_HOME_TREES: &[&str] = &[
    ".config/autostart",
    ".config/systemd/user",
    ".local/share/systemd/user",
    ".config/environment.d",
    ".config/fish",
    ".local/share/applications",
    ".local/share/dbus-1/services",
    ".config/autostart-scripts",
    ".config/plasma-workspace/env",
    ".config/plasma-workspace/shutdown",
    ".config/git",
    ".ssh",
];

const LINUX_HOME_FILES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".profile",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".zlogout",
    ".bash_aliases",
    ".cshrc",
    ".tcshrc",
    ".xprofile",
    ".xinitrc",
    ".xsession",
    ".xsessionrc",
    ".pam_environment",
    ".config/mimeapps.list",
    ".gitconfig",
];

const LINUX_SYSTEM_TREES: &[&str] = &[
    "/etc/xdg/autostart",
    "/etc/systemd/system",
    "/etc/systemd/user",
    "/usr/lib/systemd/system",
    "/usr/lib/systemd/user",
    "/lib/systemd/system",
    "/etc/profile.d",
    "/etc/cron.d",
    "/etc/cron.hourly",
    "/etc/cron.daily",
    "/etc/cron.weekly",
    "/etc/cron.monthly",
    "/var/spool/cron",
    "/etc/init.d",
    "/etc/udev/rules.d",
];

const LINUX_SYSTEM_FILES: &[&str] = &["/etc/crontab", "/etc/profile", "/etc/bash.bashrc", "/etc/environment", "/etc/rc.local", "/etc/ld.so.preload"];

const WINDOWS_HOME_TREES: &[&str] = &[
    r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup",
    r"AppData\Roaming\Microsoft\Word\STARTUP",
    r"AppData\Roaming\Microsoft\Excel\XLSTART",
    r"Documents\WindowsPowerShell",
    r"Documents\PowerShell",
    r".config\git",
    ".ssh",
];

const WINDOWS_HOME_FILES: &[&str] = &[".gitconfig"];

const WINDOWS_SYSTEM_TREES: &[&str] = &[
    r"ProgramData\Microsoft\Windows\Start Menu\Programs\Startup",
    r"Windows\System32\Tasks",
    r"Windows\Tasks",
    r"Windows\System32\GroupPolicy",
    r"Windows\System32\WindowsPowerShell\v1.0",
];

const WINDOWS_REGISTRY_KEYS: &[&str] = &[
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnce",
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnceEx",
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
    r"HKCU\Software\Microsoft\Command Processor",
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
    r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Windows",
    r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon",
    r"HKCU\Software\Classes",
    r"HKCU\Environment",
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run",
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\RunOnce",
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\RunOnceEx",
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
    r"HKLM\Software\Microsoft\Command Processor",
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\RunServices",
    r"HKLM\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
    r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
    r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\RunOnce",
    r"HKLM\Software\Microsoft\Windows NT\CurrentVersion\Winlogon",
    r"HKLM\Software\Microsoft\Windows NT\CurrentVersion\Image File Execution Options",
    r"HKLM\Software\Microsoft\Windows NT\CurrentVersion\Windows",
    r"HKLM\Software\Microsoft\Active Setup\Installed Components",
    r"HKLM\Software\Classes",
    r"HKLM\System\CurrentControlSet\Services",
    r"HKLM\System\CurrentControlSet\Control\Session Manager",
];

pub fn paths(os: Os, home: &str) -> Vec<PersistPath> {
    let (sep, home) = match os {
        Os::Windows => ('\\', home.trim_end_matches(['\\', '/'])),
        Os::Macos | Os::Linux => ('/', home.trim_end_matches('/')),
    };
    let under = |base: &str, kind: PersistKind, list: &[&str]| -> Vec<PersistPath> {
        list.iter().map(|rel| PersistPath { kind, path: format!("{base}{sep}{rel}") }).collect()
    };
    let at =
        |kind: PersistKind, list: &[&str]| -> Vec<PersistPath> { list.iter().map(|path| PersistPath { kind, path: (*path).to_owned() }).collect() };
    let parts = match os {
        Os::Macos => [
            under(home, PersistKind::Tree, MACOS_HOME_TREES),
            under(home, PersistKind::File, MACOS_HOME_FILES),
            at(PersistKind::Tree, MACOS_SYSTEM_TREES),
            at(PersistKind::File, MACOS_SYSTEM_FILES),
        ],
        Os::Linux => [
            under(home, PersistKind::Tree, LINUX_HOME_TREES),
            under(home, PersistKind::File, LINUX_HOME_FILES),
            at(PersistKind::Tree, LINUX_SYSTEM_TREES),
            at(PersistKind::File, LINUX_SYSTEM_FILES),
        ],
        Os::Windows => {
            let drive = match home.as_bytes() {
                [letter, b':', ..] if letter.is_ascii_alphabetic() => &home[..2],
                _ => "C:",
            };
            [
                under(home, PersistKind::Tree, WINDOWS_HOME_TREES),
                under(home, PersistKind::File, WINDOWS_HOME_FILES),
                under(drive, PersistKind::Tree, WINDOWS_SYSTEM_TREES),
                at(PersistKind::RegistryKey, WINDOWS_REGISTRY_KEYS),
            ]
        }
    };
    parts.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(list: &[PersistPath], kind: PersistKind, path: &str) -> bool {
        list.contains(&PersistPath { kind, path: path.to_owned() })
    }

    #[test]
    fn launch_agents_autostart_shell_rc_and_registry_run_keys_listed_per_os() {
        let mac = paths(Os::Macos, "/Users/ana/");
        for (kind, path) in [
            (PersistKind::Tree, "/Users/ana/Library/LaunchAgents"),
            (PersistKind::Tree, "/Library/LaunchDaemons"),
            (PersistKind::File, "/Users/ana/.zshrc"),
            (PersistKind::File, "/Users/ana/.bash_profile"),
            (PersistKind::Tree, "/usr/lib/cron/tabs"),
            (PersistKind::File, "/Users/ana/Library/Preferences/com.apple.loginitems.plist"),
            (PersistKind::Tree, "/Users/ana/.config/git"),
            (PersistKind::File, "/Users/ana/.cshrc"),
            (PersistKind::File, "/Users/ana/.tcshrc"),
        ] {
            assert!(has(&mac, kind, path), "macos {path}");
        }
        let linux = paths(Os::Linux, "/home/ana");
        for (kind, path) in [
            (PersistKind::Tree, "/home/ana/.config/autostart"),
            (PersistKind::Tree, "/home/ana/.config/systemd/user"),
            (PersistKind::Tree, "/etc/xdg/autostart"),
            (PersistKind::File, "/home/ana/.bashrc"),
            (PersistKind::File, "/home/ana/.profile"),
            (PersistKind::File, "/etc/crontab"),
            (PersistKind::File, "/home/ana/.bash_aliases"),
            (PersistKind::File, "/home/ana/.zlogout"),
            (PersistKind::Tree, "/home/ana/.config/autostart-scripts"),
            (PersistKind::Tree, "/home/ana/.config/plasma-workspace/env"),
            (PersistKind::Tree, "/home/ana/.config/git"),
        ] {
            assert!(has(&linux, kind, path), "linux {path}");
        }
        let windows = paths(Os::Windows, r"D:\Users\ana\");
        for (kind, path) in [
            (PersistKind::Tree, r"D:\Users\ana\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup"),
            (PersistKind::Tree, r"D:\ProgramData\Microsoft\Windows\Start Menu\Programs\Startup"),
            (PersistKind::Tree, r"D:\Windows\System32\Tasks"),
            (PersistKind::Tree, r"D:\Users\ana\Documents\WindowsPowerShell"),
            (PersistKind::RegistryKey, r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"),
            (PersistKind::RegistryKey, r"HKLM\Software\Microsoft\Windows\CurrentVersion\RunOnce"),
            (PersistKind::RegistryKey, r"HKCU\Software\Microsoft\Command Processor"),
            (PersistKind::RegistryKey, r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders"),
            (PersistKind::RegistryKey, r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders"),
            (PersistKind::RegistryKey, r"HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnceEx"),
            (PersistKind::Tree, r"D:\Users\ana\AppData\Roaming\Microsoft\Word\STARTUP"),
            (PersistKind::Tree, r"D:\Users\ana\AppData\Roaming\Microsoft\Excel\XLSTART"),
        ] {
            assert!(has(&windows, kind, path), "windows {path}");
        }
        assert_eq!((mac.len(), linux.len(), windows.len()), (57, 53, 41));
        assert!(mac.iter().chain(&linux).all(|p| p.kind != PersistKind::RegistryKey));
    }
}
