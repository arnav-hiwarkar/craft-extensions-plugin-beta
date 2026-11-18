use craft_ext_core::manifest::{MANIFEST_NAME, MAX_MANIFEST_BYTES, Manifest, ManifestError};
use craft_ext_core::path::{PathError, validate_all, validate_path};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::Path;
use zip::ZipArchive;

#[derive(Clone, Copy, Debug)]
pub struct Caps {
    pub max_archive: u64,
    pub max_ratio: u64,
}

impl Default for Caps {
    fn default() -> Self {
        Self { max_archive: 300 * 1024 * 1024, max_ratio: 200 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnpackError {
    TooBig,
    NotAnArchive,
    TrailingBytes,
    TooManyEntries,
    NoManifest,
    Manifest(ManifestError),
    BadName(PathError),
    Encrypted,
    Link,
    Unlisted,
    Missing,
    SizeMismatch,
    HashMismatch,
    Bomb,
    Unsupported,
    Write,
}

impl fmt::Display for UnpackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UnpackError::TooBig => f.write_str("the package file is too big"),
            UnpackError::NotAnArchive => f.write_str("this is not a package file"),
            UnpackError::TrailingBytes => f.write_str("the package file has extra bytes after its end"),
            UnpackError::TooManyEntries => f.write_str("the package holds too many files"),
            UnpackError::NoManifest => f.write_str("the package has no description of itself"),
            UnpackError::Manifest(e) => write!(f, "{e}"),
            UnpackError::BadName(e) => write!(f, "{e}"),
            UnpackError::Encrypted => f.write_str("the package is locked with a password"),
            UnpackError::Link => f.write_str("the package contains a shortcut, which is not allowed"),
            UnpackError::Unlisted => f.write_str("the package holds a file its description does not mention"),
            UnpackError::Missing => f.write_str("the package is missing a file its description promises"),
            UnpackError::SizeMismatch => f.write_str("a file in the package is not the size it claims to be"),
            UnpackError::HashMismatch => f.write_str("a file in the package has been changed or damaged"),
            UnpackError::Bomb => f.write_str("a file in the package unpacks to far more than it should"),
            UnpackError::Unsupported => f.write_str("the package is packed in a way this app does not support"),
            UnpackError::Write => f.write_str("the package's files could not be saved"),
        }
    }
}

impl std::error::Error for UnpackError {}

pub const MAX_ENTRIES: usize = 600;
const RATIO_FLOOR: u64 = 1024 * 1024;
const END_RECORD: usize = 22;
const MIN_DIRECTORY_ENTRY: usize = 46;

pub fn check(bytes: &[u8], caps: Caps) -> Result<Manifest, UnpackError> {
    read(bytes, caps, None)
}

pub fn unpack_into(bytes: &[u8], dest: &Path, caps: Caps) -> Result<Manifest, UnpackError> {
    read(bytes, caps, Some(dest))
}

fn le16(b: &[u8], at: usize) -> usize {
    b.get(at..at + 2).map_or(0, |s| usize::from(u16::from_le_bytes([s[0], s[1]])))
}

fn le32(b: &[u8], at: usize) -> usize {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
}

fn central_directory(bytes: &[u8]) -> Result<(), UnpackError> {
    let end = bytes.len().checked_sub(END_RECORD).ok_or(UnpackError::NotAnArchive)?;
    let record = &bytes[end..];
    if !record.starts_with(b"PK\x05\x06") {
        return Err(if bytes.windows(4).any(|w| w == b"PK\x05\x06") { UnpackError::TrailingBytes } else { UnpackError::NotAnArchive });
    }
    let (disk, directory_disk, here, entries) = (le16(record, 4), le16(record, 6), le16(record, 8), le16(record, 10));
    let (size, offset, comment) = (le32(record, 12), le32(record, 16), le16(record, 20));
    if comment != 0 {
        return Err(UnpackError::TrailingBytes);
    }
    if disk != 0 || directory_disk != 0 || here != entries {
        return Err(UnpackError::Unsupported);
    }
    if entries > MAX_ENTRIES {
        return Err(UnpackError::TooManyEntries);
    }
    if offset.checked_add(size) != Some(end) || entries * MIN_DIRECTORY_ENTRY > size {
        return Err(UnpackError::NotAnArchive);
    }
    if entries > 0 && !bytes.starts_with(b"PK\x03\x04") {
        return Err(UnpackError::NotAnArchive);
    }
    Ok(())
}

fn check_names(files: &[String], dirs: &[String]) -> Result<(), UnpackError> {
    validate_all(files.iter().map(String::as_str)).map_err(UnpackError::BadName)?;
    let lower: BTreeSet<String> = files.iter().map(|f| f.to_ascii_lowercase()).collect();
    let mut spelled: BTreeMap<String, &str> = BTreeMap::new();
    for dir in dirs {
        validate_path(dir).map_err(UnpackError::BadName)?;
        let key = dir.to_ascii_lowercase();
        if lower.contains(&key) || spelled.insert(key.clone(), dir).is_some_and(|seen| seen != dir) {
            return Err(UnpackError::BadName(PathError::CaseCollision));
        }
        let inside = format!("{key}/");
        if files.iter().any(|f| f.to_ascii_lowercase().starts_with(&inside) && !f.starts_with(&format!("{dir}/"))) {
            return Err(UnpackError::BadName(PathError::CaseCollision));
        }
    }
    Ok(())
}

fn read(bytes: &[u8], caps: Caps, dest: Option<&Path>) -> Result<Manifest, UnpackError> {
    if bytes.len() as u64 > caps.max_archive {
        return Err(UnpackError::TooBig);
    }
    central_directory(bytes)?;
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| UnpackError::NotAnArchive)?;
    if zip.len() > MAX_ENTRIES {
        return Err(UnpackError::TooManyEntries);
    }

    let mut files: Vec<(usize, String)> = Vec::new();
    let mut dirs = Vec::new();
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(|_| UnpackError::NotAnArchive)?;
        let raw = entry.name().map_err(|_| UnpackError::NotAnArchive)?.into_owned();
        if entry.encrypted() {
            return Err(UnpackError::Encrypted);
        }
        if entry.is_symlink() {
            return Err(UnpackError::Link);
        }
        match raw.strip_suffix('/') {
            Some(dir) if entry.is_dir() => dirs.push(dir.to_string()),
            _ => files.push((index, raw)),
        }
    }
    let names: Vec<String> = files.iter().map(|(_, n)| n.clone()).collect();
    check_names(&names, &dirs)?;

    let manifest_index = files.iter().find(|(_, n)| n == MANIFEST_NAME).map(|(i, _)| *i).ok_or(UnpackError::NoManifest)?;
    let mut text = Vec::new();
    {
        let entry = zip.by_index(manifest_index).map_err(|_| UnpackError::Unsupported)?;
        entry.take(MAX_MANIFEST_BYTES as u64 + 1).read_to_end(&mut text).map_err(|_| UnpackError::Unsupported)?;
    }
    let manifest = Manifest::parse(&text).map_err(UnpackError::Manifest)?;

    let present: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let required = manifest
        .contributions
        .iter()
        .flat_map(|c| c.module.iter().chain(c.files.iter()))
        .chain(manifest.native.iter().flat_map(|n| n.executables.values()));
    if required.into_iter().any(|p| !present.contains(p.as_str())) {
        return Err(UnpackError::Missing);
    }
    if let Some(dest) = dest {
        fs::create_dir_all(dest).map_err(|_| UnpackError::Write)?;
    }
    let mut budget = caps.max_archive;
    for (index, name) in files {
        let entry = zip.by_index(index).map_err(|_| UnpackError::Unsupported)?;
        let size = entry.size();
        if size > budget {
            return Err(UnpackError::TooBig);
        }
        budget -= size;
        if size > RATIO_FLOOR && size / entry.compressed_size().max(1) > caps.max_ratio {
            return Err(UnpackError::Bomb);
        }
        let mut limited = entry.take(size + 1);
        let copied = match dest {
            None => std::io::copy(&mut limited, &mut std::io::sink()).map_err(|_| UnpackError::HashMismatch)?,
            Some(dest) => {
                let target = dest.join(&name);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(|_| UnpackError::Write)?;
                }
                let mut out = fs::OpenOptions::new().write(true).create_new(true).open(&target).map_err(|_| UnpackError::Write)?;
                let copied = std::io::copy(&mut limited, &mut out).map_err(|_| UnpackError::HashMismatch)?;
                out.flush().map_err(|_| UnpackError::Write)?;
                craft_atomic::sync_file(&out).map_err(|_| UnpackError::Write)?;
                #[cfg(unix)]
                if manifest.native.as_ref().is_some_and(|n| n.executables.values().any(|p| p == &name)) {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).map_err(|_| UnpackError::Write)?;
                }
                copied
            }
        };
        if copied != size {
            return Err(UnpackError::SizeMismatch);
        }
    }
    Ok(manifest)
}
