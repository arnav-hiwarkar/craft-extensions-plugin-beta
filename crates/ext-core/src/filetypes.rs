use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Macos,
    Linux,
    Windows,
}

impl Os {
    pub const fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        }
    }

    const fn folds_case(self) -> bool {
        !matches!(self, Os::Linux)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathRefusal {
    BadPath,
    NetworkPath,
}

impl PathRefusal {
    pub const fn code(self) -> i32 {
        match self {
            Self::BadPath => -1,
            Self::NetworkPath => -9,
        }
    }

    pub const fn kind(self) -> &'static str {
        match self {
            Self::BadPath => "BadPath",
            Self::NetworkPath => "NetworkPath",
        }
    }
}

impl fmt::Display for PathRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BadPath => "the path is not a full local path",
            Self::NetworkPath => "the path points at a network location",
        })
    }
}

impl std::error::Error for PathRefusal {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Local,
    PickedNetworkRoot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathTable {
    os: Os,
    network_mounts: Vec<Vec<String>>,
    picked_roots: Vec<Vec<String>>,
}

impl PathTable {
    pub fn new(os: Os, network_mounts: &[&str], picked_roots: &[&str]) -> PathTable {
        let parse = |list: &[&str]| list.iter().filter_map(|p| segments(os, p).ok()).collect();
        PathTable { os, network_mounts: parse(network_mounts), picked_roots: parse(picked_roots) }
    }
}

pub fn admit_path(path: &str, table: &PathTable) -> Result<Admission, PathRefusal> {
    let parts = segments(table.os, path)?;
    let under = |root: &Vec<String>| parts.starts_with(root);
    if !table.network_mounts.iter().any(under) {
        return Ok(Admission::Local);
    }
    if table.picked_roots.iter().any(under) {
        Ok(Admission::PickedNetworkRoot)
    } else {
        Err(PathRefusal::NetworkPath)
    }
}

fn segments(os: Os, path: &str) -> Result<Vec<String>, PathRefusal> {
    if path.is_empty() || path.contains('\0') {
        return Err(PathRefusal::BadPath);
    }
    if let Some(local) = url_form(path) {
        return Err(if local { PathRefusal::BadPath } else { PathRefusal::NetworkPath });
    }
    let body = match os {
        Os::Windows => windows_body(path)?,
        Os::Macos | Os::Linux => path,
    };
    if starts_with_two_separators(body) {
        return Err(PathRefusal::NetworkPath);
    }
    let absolute = match os {
        Os::Windows => is_drive_absolute(body),
        Os::Macos | Os::Linux => body.starts_with('/'),
    };
    if !absolute {
        return Err(PathRefusal::BadPath);
    }
    let mut parts: Vec<String> = Vec::new();
    for raw in body.split(|c| c == '/' || (os == Os::Windows && c == '\\')) {
        let part = if os == Os::Windows { raw.trim_end_matches(['.', ' ']) } else { raw };
        match (raw, part) {
            ("", _) | (".", _) => {}
            ("..", _) => {
                if parts.len() > usize::from(os == Os::Windows) {
                    parts.pop();
                }
            }
            (_, "") => return Err(PathRefusal::BadPath),
            _ => parts.push(if os.folds_case() { part.to_lowercase() } else { part.to_owned() }),
        }
    }
    if os == Os::Macos && parts.starts_with(&owned(&["system", "volumes", "data"])) {
        parts.drain(..3);
    }
    lexical_network(os, &parts)?;
    Ok(parts)
}

fn owned(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_owned()).collect()
}

fn url_form(path: &str) -> Option<bool> {
    let (scheme, rest) = path.split_once(':')?;
    let scheme_ok = scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !scheme_ok {
        return None;
    }
    if !scheme.eq_ignore_ascii_case("file") {
        return Some(false);
    }
    let host = rest.strip_prefix("//").map(|r| r.split(['/', '\\']).next().unwrap_or(""));
    Some(matches!(host, Some(h) if h.is_empty() || h.eq_ignore_ascii_case("localhost")) && !rest.starts_with("////"))
}

fn windows_body(path: &str) -> Result<&str, PathRefusal> {
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        return if is_drive_absolute(rest) { Ok(rest) } else { Err(PathRefusal::NetworkPath) };
    }
    if path.starts_with(r"\??\") || path.starts_with("/??/") {
        return Err(PathRefusal::NetworkPath);
    }
    Ok(path)
}

fn starts_with_two_separators(path: &str) -> bool {
    let sep = |b: Option<&u8>| matches!(b, Some(b'/' | b'\\'));
    let bytes = path.as_bytes();
    sep(bytes.first()) && sep(bytes.get(1))
}

fn is_drive_absolute(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic())
}

fn lexical_network(os: Os, parts: &[String]) -> Result<(), PathRefusal> {
    let at = |i: usize| parts.get(i).map(String::as_str);
    let network = match os {
        Os::Macos => matches!(at(0), Some("net" | "network")) || (at(0) == Some("private") && at(1) == Some("var") && at(2) == Some("automount")),
        Os::Linux => {
            matches!(at(0), Some("net" | "afs"))
                || (at(0) == Some("run") && at(1) == Some("user") && at(3) == Some("gvfs"))
                || (at(0) == Some("var") && at(1) == Some("run") && at(2) == Some("user") && at(4) == Some("gvfs"))
        }
        Os::Windows => false,
    };
    if network {
        return Err(PathRefusal::NetworkPath);
    }
    let magic = os == Os::Linux
        && ((at(0) == Some("proc") && matches!(at(2), Some("root" | "cwd" | "fd" | "map_files"))) || (at(0) == Some("dev") && at(1) == Some("fd")));
    if magic {
        Err(PathRefusal::BadPath)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileType {
    Executable,
    BrowserLike,
    OfflineOpen,
    Unlisted,
}

pub const EXECUTABLE: &[&str] = &[
    "action",
    "ade",
    "adp",
    "app",
    "application",
    "appimage",
    "appref-ms",
    "appx",
    "appxbundle",
    "bash",
    "bat",
    "bin",
    "bundle",
    "cab",
    "chm",
    "cmd",
    "com",
    "command",
    "cpl",
    "csh",
    "deb",
    "desktop",
    "diagcab",
    "dll",
    "dmg",
    "drv",
    "elf",
    "exe",
    "fish",
    "flatpak",
    "flatpakref",
    "gadget",
    "hta",
    "img",
    "inf",
    "ins",
    "iso",
    "isp",
    "jar",
    "jnlp",
    "job",
    "js",
    "jse",
    "kext",
    "ksh",
    "lnk",
    "mde",
    "mof",
    "msc",
    "msi",
    "msix",
    "msixbundle",
    "msp",
    "mst",
    "mpkg",
    "ocx",
    "osax",
    "pif",
    "pkg",
    "pl",
    "plugin",
    "prefpane",
    "ps1",
    "ps1xml",
    "ps2",
    "ps2xml",
    "psc1",
    "psc2",
    "psd1",
    "psm1",
    "py",
    "pyc",
    "pyw",
    "rb",
    "reg",
    "rpm",
    "run",
    "saver",
    "scf",
    "scpt",
    "scptd",
    "applescript",
    "scr",
    "sct",
    "settingcontent-ms",
    "sh",
    "shb",
    "shs",
    "snap",
    "so",
    "sys",
    "tcsh",
    "terminal",
    "tool",
    "vb",
    "vbe",
    "vbs",
    "vhd",
    "vhdx",
    "workflow",
    "ws",
    "wsc",
    "wsf",
    "wsh",
    "xbap",
    "xll",
    "xpi",
    "zsh",
    "dylib",
    "library-ms",
    "searchconnector-ms",
];

pub const BROWSER_LIKE: &[&str] = &[
    "htm",
    "html",
    "inetloc",
    "mht",
    "mhtml",
    "shtml",
    "svg",
    "svgz",
    "url",
    "webarchive",
    "webloc",
    "website",
    "xht",
    "xhtml",
    "xml",
    "xsl",
    "xslt",
];

pub const OFFLINE_OPEN: &[&str] = &[
    "aac", "abc", "ai", "aif", "aiff", "avi", "avif", "bmp", "csv", "doc", "docx", "dpx", "eps", "exr", "fbx", "flac", "gif", "glb", "gltf", "hdr",
    "heic", "heif", "jpeg", "jpg", "json", "key", "m4a", "m4v", "md", "mkv", "mov", "mp3", "mp4", "numbers", "obj", "odp", "ods", "odt", "ogg",
    "opus", "otf", "pages", "pdf", "png", "ppt", "pptx", "psd", "rtf", "stl", "tga", "tif", "tiff", "tsv", "ttf", "txt", "usd", "usdz", "wav",
    "webm", "webp", "xls", "xlsx",
];

pub fn file_type(name: &str) -> FileType {
    let name = name.trim_end_matches(['/', '\\']);
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let base = base.split(':').next().unwrap_or(base).trim_end_matches(['.', ' ']);
    let Some((_, ext)) = base.rsplit_once('.') else {
        return FileType::Unlisted;
    };
    let ext = ext.to_ascii_lowercase();
    let listed = |list: &[&str]| list.contains(&ext.as_str());
    if listed(EXECUTABLE) {
        FileType::Executable
    } else if listed(BROWSER_LIKE) {
        FileType::BrowserLike
    } else if listed(OFFLINE_OPEN) {
        FileType::OfflineOpen
    } else {
        FileType::Unlisted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTILE_ALL: &[&str] = &[
        r"\\server\share\x.png",
        "//server/share/x.png",
        r"\/server/share/x.png",
        r"/\server\share\x.png",
        "smb://server/share/x.png",
        "afp://server/share/x.png",
        "nfs://server/export/x.png",
        "http://example.com/x.png",
        "https://example.com/x.png",
        "webdav://server/x.png",
        "davs://server/x.png",
        "ftp://server/x.png",
        "sftp://server/x.png",
        "file://server/share/x.png",
        "file:////server/share/x.png",
        "SMB://SERVER/share/x.png",
        r"\\server@SSL\DavWWWRoot\x.png",
        r"\\server@8080\DavWWWRoot\x.png",
        r"\\localhost\c$\x.png",
    ];

    fn refused(os: Os, extra: &[&str], mounts: &[&str]) -> usize {
        let table = PathTable::new(os, mounts, &[]);
        let all: Vec<&str> = HOSTILE_ALL.iter().chain(extra).copied().collect();
        for path in &all {
            assert_eq!(admit_path(path, &table), Err(PathRefusal::NetworkPath), "{os:?} {path}");
        }
        all.len()
    }

    #[test]
    fn unc_smb_afp_webdav_and_url_forms_return_network_path() {
        let mac = refused(
            Os::Macos,
            &[
                "/net/server/share/x.png",
                "/Network/Servers/server/x.png",
                "/private/var/automount/Network/x.png",
                "/Volumes/NAS/x.png",
                "/volumes/nas/x.png",
                "/System/Volumes/Data/Volumes/NAS/x.png",
                "/Users/a/../../Volumes/NAS/x.png",
                "/Volumes//NAS/./x.png",
            ],
            &["/Volumes/NAS"],
        );
        let linux = refused(
            Os::Linux,
            &[
                "/net/server/x.png",
                "/afs/cell/x.png",
                "/run/user/1000/gvfs/smb-share:server=s,share=x/x.png",
                "/var/run/user/1000/gvfs/dav:host=s/x.png",
                "/mnt/nas/x.png",
                "/home/a/../../mnt/nas/x.png",
            ],
            &["/mnt/nas"],
        );
        let windows = refused(
            Os::Windows,
            &[
                r"\\?\UNC\server\share\x.png",
                r"\\.\UNC\server\share\x.png",
                r"\\?\GLOBALROOT\Device\Mup\server\share\x.png",
                r"\\.\pipe\x",
                r"\??\UNC\server\share\x.png",
                r"\\;LanmanRedirector\server\share\x.png",
                "Z:/x.png",
                r"z:\dir\x.png",
                r"C:\mnt\nas.\x.png",
                r"C:\Users\a\..\..\mnt\NAS\x.png",
            ],
            &[r"Z:\", r"C:\mnt\nas"],
        );
        assert_eq!((mac, linux, windows), (27, 25, 29));
        assert_eq!((PathRefusal::NetworkPath.code(), PathRefusal::NetworkPath.kind()), (-9, "NetworkPath"));
    }

    #[test]
    fn picked_roots_on_network_mounts_are_admitted_and_badged() {
        let mac = PathTable::new(Os::Macos, &["/Volumes/NAS"], &["/Volumes/NAS/Projects"]);
        assert_eq!(admit_path("/Volumes/nas/projects/a.png", &mac), Ok(Admission::PickedNetworkRoot));
        assert_eq!(admit_path("/Volumes/NAS/Projects/../Other/a.png", &mac), Err(PathRefusal::NetworkPath));
        assert_eq!(admit_path("/Users/a/Documents/a.png", &mac), Ok(Admission::Local));
        assert_eq!(admit_path("/Volumes/USB/a.png", &mac), Ok(Admission::Local));
        let win = PathTable::new(Os::Windows, &[r"Z:\"], &[r"Z:\Projects"]);
        assert_eq!(admit_path("z:/projects/a.png", &win), Ok(Admission::PickedNetworkRoot));
        assert_eq!(admit_path(r"\\?\C:\Users\a\a.png", &win), Ok(Admission::Local));
        let unc_picked = PathTable::new(Os::Windows, &[], &[r"\\server\share"]);
        assert_eq!(admit_path(r"\\server\share\a.png", &unc_picked), Err(PathRefusal::NetworkPath));
    }

    #[test]
    fn relative_url_and_magic_paths_are_bad_paths() {
        let linux = PathTable::new(Os::Linux, &[], &[]);
        for path in ["", "a.png", "../a.png", "file:///home/a/a.png", "file://localhost/a.png", "/proc/1/root/mnt/x", "/dev/fd/3/x", "/a\0b"] {
            assert_eq!(admit_path(path, &linux), Err(PathRefusal::BadPath), "{path}");
        }
        let win = PathTable::new(Os::Windows, &[], &[]);
        for path in [r"\Users\a.png", "C:a.png", r"C:\a\...\b"] {
            assert_eq!(admit_path(path, &win), Err(PathRefusal::BadPath), "{path}");
        }
        assert_eq!(PathRefusal::BadPath.code(), -1);
    }

    #[test]
    fn admit_path_does_no_io() {
        let source = include_str!("filetypes.rs");
        let body = source.split("#[cfg(test)]").next().unwrap_or("");
        let fs_access = ["std::fs", "std::path", "std::net", "std::env", "std::process", "std::io", "File::", "metadata(", "canonicalize("]
            .iter()
            .map(|token| body.matches(token).count())
            .sum::<usize>();
        assert_eq!(fs_access, 0);
        let table = PathTable::new(Os::current(), &["/nonexistent-mount-7f3a"], &["/nonexistent-mount-7f3a/picked"]);
        assert_eq!(admit_path("/nonexistent-mount-7f3a/picked/x.png", &table), Ok(Admission::PickedNetworkRoot));
    }

    #[test]
    fn file_names_classify_executables_first() {
        let cases = [
            ("photo.jpg.exe", FileType::Executable),
            ("Run.BAT. ", FileType::Executable),
            ("evil.exe:stream", FileType::Executable),
            ("/Applications/Tool.app/", FileType::Executable),
            ("page.HTML", FileType::BrowserLike),
            (r"C:\x\link.url", FileType::BrowserLike),
            ("render.png", FileType::OfflineOpen),
            ("archive.zip", FileType::Unlisted),
            ("Makefile", FileType::Unlisted),
        ];
        for (name, expected) in cases {
            assert_eq!(file_type(name), expected, "{name}");
        }
        for ext in BROWSER_LIKE.iter().chain(OFFLINE_OPEN) {
            assert!(!EXECUTABLE.contains(ext), "{ext}");
        }
        assert!(BROWSER_LIKE.iter().all(|ext| !OFFLINE_OPEN.contains(ext)));
    }
}
