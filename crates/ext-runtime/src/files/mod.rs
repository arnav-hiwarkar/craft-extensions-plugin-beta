mod media;

use crate::host::{Code, OpError};
use craft_ext_core::id::ExtensionId;
use craft_ext_ipc::{Access, Buffer, Format, Layout, Lease, MAX_BUFFER_BYTES};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const INLINE_BYTES: usize = 64 * 1024;
pub const LENT_BYTES: usize = MAX_BUFFER_BYTES;
const LEASE_ROW_PIXELS: u32 = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Open,
    Save,
    Folder,
}

pub trait Dialogs {
    fn pick(&mut self, plugin: &ExtensionId, mode: Pick, title: &str) -> Option<PathBuf>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Need {
    Read,
    Write,
}

pub struct Files {
    record: PathBuf,
    folders: BTreeMap<String, Vec<PathBuf>>,
    picked: BTreeMap<String, Vec<(PathBuf, Need)>>,
    leases: BTreeMap<String, BTreeMap<u64, Buffer>>,
    next_lease: u64,
}

impl Files {
    pub fn open(record: &Path) -> Result<Files, OpError> {
        let folders = match fs::read(record) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| internal(format!("{} is not a folder grant record", record.display())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(internal(format!("{} cannot be read: {e}", record.display()))),
        };
        Ok(Files { record: record.to_path_buf(), folders, picked: BTreeMap::new(), leases: BTreeMap::new(), next_lease: 1 })
    }

    pub fn folders(&self, plugin: &ExtensionId) -> &[PathBuf] {
        self.folders.get(plugin.as_str()).map_or(&[], Vec::as_slice)
    }

    pub fn forget(&mut self, plugin: &ExtensionId) -> Result<(), OpError> {
        self.stopped(plugin);
        self.picked.remove(plugin.as_str());
        if self.folders.remove(plugin.as_str()).is_some() {
            self.save()?;
        }
        Ok(())
    }

    pub fn lease(&self, plugin: &ExtensionId, id: u64) -> Option<Lease> {
        self.leases.get(plugin.as_str())?.get(&id).map(|buffer| buffer.lease(id, Access::Read))
    }

    pub fn release(&mut self, plugin: &ExtensionId, id: u64) {
        if let Some(lent) = self.leases.get_mut(plugin.as_str()) {
            lent.remove(&id);
            if lent.is_empty() {
                self.leases.remove(plugin.as_str());
            }
        }
    }

    pub fn stopped(&mut self, plugin: &ExtensionId) {
        self.leases.remove(plugin.as_str());
    }

    pub fn serve(&mut self, plugin: &ExtensionId, op: &str, args: &Value, dialogs: &mut dyn Dialogs) -> Result<Value, OpError> {
        match op {
            "fs.pick" => self.pick(plugin, args, dialogs),
            "fs.read" => {
                let path = self.granted(plugin, args, "path", Need::Read)?;
                self.read(plugin, &path, args)
            }
            "fs.write" => {
                let path = self.granted(plugin, args, "path", Need::Write)?;
                write(&path, args)
            }
            "fs.list" => list(&self.granted(plugin, args, "path", Need::Read)?),
            "fs.stat" => stat(&self.granted(plugin, args, "path", Need::Read)?),
            "fs.mkdir" => {
                let path = self.inside(plugin, args, "path")?;
                fs::create_dir(&path).map_err(|e| io(&path, &e))?;
                Ok(json!({ "path": shown(&path) }))
            }
            "fs.remove" => {
                let path = self.inside(plugin, args, "path")?;
                let metadata = fs::symlink_metadata(&path).map_err(|e| io(&path, &e))?;
                if metadata.is_dir() { fs::remove_dir(&path) } else { fs::remove_file(&path) }.map_err(|e| io(&path, &e))?;
                Ok(json!({ "removed": shown(&path) }))
            }
            "fs.rename" => {
                let from = self.inside(plugin, args, "from")?;
                let to = self.granted(plugin, args, "to", Need::Write)?;
                fs::rename(&from, &to).map_err(|e| io(&from, &e))?;
                Ok(json!({ "path": shown(&to) }))
            }
            "media.decode" => {
                let path = self.granted(plugin, args, "path", Need::Read)?;
                let file = File::open(&path).map_err(|e| io(&path, &e))?;
                match media::decode(file, args)? {
                    media::Decoded::Info(info) => Ok(info),
                    media::Decoded::Sample(mut fields, bytes) => {
                        fields.extend(self.bytes(plugin, bytes)?);
                        Ok(Value::Object(fields))
                    }
                }
            }
            _ => Err(OpError::not_found(&format!("file operation {op}"))),
        }
    }

    fn pick(&mut self, plugin: &ExtensionId, args: &Value, dialogs: &mut dyn Dialogs) -> Result<Value, OpError> {
        let mode = match args.get("mode").and_then(Value::as_str) {
            None | Some("open") => Pick::Open,
            Some("save") => Pick::Save,
            Some("folder") => Pick::Folder,
            Some(other) => return Err(OpError::invalid(format!("fs.pick: mode must be open, save or folder, not {other}"))),
        };
        let title = args.get("title").and_then(Value::as_str).unwrap_or("");
        let Some(chosen) = dialogs.pick(plugin, mode, title) else {
            return Ok(json!({ "path": null }));
        };
        let real = resolve(&chosen)?;
        match mode {
            Pick::Folder => {
                let folders = self.folders.entry(plugin.as_str().to_owned()).or_default();
                if !folders.contains(&real) {
                    folders.push(real.clone());
                    self.save()?;
                }
            }
            Pick::Open => self.picked.entry(plugin.as_str().to_owned()).or_default().push((real.clone(), Need::Read)),
            Pick::Save => self.picked.entry(plugin.as_str().to_owned()).or_default().push((real.clone(), Need::Write)),
        }
        Ok(json!({ "path": shown(&real) }))
    }

    fn granted(&self, plugin: &ExtensionId, args: &Value, key: &str, need: Need) -> Result<PathBuf, OpError> {
        let real = resolve(&argument(args, key)?)?;
        let in_folder = self.folders(plugin).iter().any(|folder| real.starts_with(folder));
        let picked = self
            .picked
            .get(plugin.as_str())
            .is_some_and(|picked| picked.iter().any(|(path, has)| *path == real && (need == Need::Read || *has == Need::Write)));
        if in_folder || picked {
            Ok(real)
        } else {
            Err(OpError::denied(format!("{} is outside the files and folders you granted this plugin", shown(&real))))
        }
    }

    fn inside(&self, plugin: &ExtensionId, args: &Value, key: &str) -> Result<PathBuf, OpError> {
        let real = self.granted(plugin, args, key, Need::Write)?;
        if self.folders(plugin).iter().any(|folder| real.starts_with(folder) && real != *folder) {
            Ok(real)
        } else {
            Err(OpError::denied(format!("{} can only be changed inside a folder you granted this plugin", shown(&real))))
        }
    }

    fn read(&mut self, plugin: &ExtensionId, path: &Path, args: &Value) -> Result<Value, OpError> {
        let mut file = File::open(path).map_err(|e| io(path, &e))?;
        let size = file.metadata().map_err(|e| io(path, &e))?.len();
        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0).min(size);
        let wanted = args.get("length").and_then(Value::as_u64).unwrap_or(u64::MAX).min(size - offset);
        let length = usize::try_from(wanted)
            .ok()
            .filter(|length| *length <= MAX_BUFFER_BYTES)
            .ok_or_else(|| OpError::new(Code::Budget, format!("fs.read: read at most {MAX_BUFFER_BYTES} bytes at a time")))?;
        file.seek(SeekFrom::Start(offset)).map_err(|e| io(path, &e))?;
        if length <= INLINE_BYTES {
            let mut bytes = vec![0; length];
            file.read_exact(&mut bytes).map_err(|e| io(path, &e))?;
            return Ok(Value::Object(self.bytes(plugin, bytes)?));
        }
        let (id, buffer) = self.lend(plugin, length)?;
        let into = buffer.pixels_mut().map_err(|e| internal(format!("the read buffer cannot be written: {e}")))?;
        file.read_exact(&mut into[..length]).map_err(|e| io(path, &e))?;
        Ok(json!({ "lease": id, "bytes": length }))
    }

    fn bytes(&mut self, plugin: &ExtensionId, bytes: Vec<u8>) -> Result<Map<String, Value>, OpError> {
        let mut fields = Map::new();
        if bytes.len() <= INLINE_BYTES {
            fields.insert("data".into(), Value::Array(bytes.into_iter().map(Value::from).collect()));
            return Ok(fields);
        }
        let (id, buffer) = self.lend(plugin, bytes.len())?;
        let into = buffer.pixels_mut().map_err(|e| internal(format!("the read buffer cannot be written: {e}")))?;
        into[..bytes.len()].copy_from_slice(&bytes);
        fields.insert("lease".into(), json!(id));
        fields.insert("bytes".into(), json!(bytes.len()));
        Ok(fields)
    }

    fn lend(&mut self, plugin: &ExtensionId, length: usize) -> Result<(u64, &mut Buffer), OpError> {
        let row = LEASE_ROW_PIXELS as usize * Format::Rgba8.bytes_per_pixel();
        let rows = u32::try_from(length.div_ceil(row)).map_err(|_| internal("the read is too large to lend"))?;
        let layout = Layout::packed(Format::Rgba8, LEASE_ROW_PIXELS, rows).map_err(|e| internal(format!("the read cannot be lent: {e}")))?;
        let size = layout.byte_len().map_err(|e| internal(format!("the read cannot be lent: {e}")))?;
        let lent = self.leases.entry(plugin.as_str().to_owned()).or_default();
        let held: usize = lent.values().map(|buffer| buffer.pixels().len()).sum();
        if held + size > LENT_BYTES {
            return Err(OpError::new(
                Code::Budget,
                format!("this plugin already holds {held} lent bytes; release earlier reads before lending {size} more (at most {LENT_BYTES})"),
            ));
        }
        let buffer = Buffer::create(layout).map_err(|e| internal(format!("the read cannot be lent: {e}")))?;
        let id = self.next_lease;
        self.next_lease += 1;
        Ok((id, lent.entry(id).or_insert(buffer)))
    }

    fn save(&self) -> Result<(), OpError> {
        let fail = |e: &dyn std::fmt::Display| internal(format!("the granted folders cannot be saved: {e}"));
        if let Some(parent) = self.record.parent() {
            fs::create_dir_all(parent).map_err(|e| fail(&e))?;
        }
        let bytes = serde_json::to_vec_pretty(&self.folders).map_err(|e| fail(&e))?;
        let staged = self.record.with_extension("tmp");
        fs::write(&staged, bytes).map_err(|e| fail(&e))?;
        fs::rename(&staged, &self.record).map_err(|e| fail(&e))
    }
}

fn argument(args: &Value, key: &str) -> Result<PathBuf, OpError> {
    let text = args.get(key).and_then(Value::as_str).ok_or_else(|| OpError::invalid(format!("expected \"{key}\": an absolute path")))?;
    let path = PathBuf::from(text);
    if !path.is_absolute() || path.components().any(|part| matches!(part, Component::ParentDir | Component::CurDir)) {
        return Err(OpError::invalid(format!("{text} is not an absolute path without . or ..")));
    }
    Ok(path)
}

fn resolve(path: &Path) -> Result<PathBuf, OpError> {
    if fs::symlink_metadata(path).is_ok() {
        return fs::canonicalize(path).map_err(|_| OpError::denied(format!("{} does not lead to a file that exists", shown(path))));
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(OpError::invalid(format!("{} names no file", shown(path))));
    };
    Ok(fs::canonicalize(parent).map_err(|e| io(parent, &e))?.join(name))
}

fn write(path: &Path, args: &Value) -> Result<Value, OpError> {
    let bytes = match (args.get("text"), args.get("data")) {
        (Some(Value::String(text)), None) => text.as_bytes().to_vec(),
        (None, Some(Value::Array(data))) => data
            .iter()
            .map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
            .collect::<Option<Vec<u8>>>()
            .ok_or_else(|| OpError::invalid("fs.write: data must be an array of bytes"))?,
        _ => return Err(OpError::invalid("fs.write: give either text or data")),
    };
    fs::write(path, &bytes).map_err(|e| io(path, &e))?;
    Ok(json!({ "path": shown(path), "bytes": bytes.len() }))
}

fn list(path: &Path) -> Result<Value, OpError> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(path).map_err(|e| io(path, &e))? {
        let entry = entry.map_err(|e| io(path, &e))?;
        let kind = entry.file_type().map_err(|e| io(path, &e))?;
        entries.push(json!({ "name": entry.file_name().to_string_lossy(), "dir": kind.is_dir(), "link": kind.is_symlink() }));
    }
    entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(Value::Array(entries))
}

fn stat(path: &Path) -> Result<Value, OpError> {
    let metadata = fs::metadata(path).map_err(|e| io(path, &e))?;
    let modified = metadata.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map(|since| since.as_millis() as u64);
    Ok(json!({ "path": shown(path), "size": metadata.len(), "dir": metadata.is_dir(), "modified": modified }))
}

fn shown(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn io(path: &Path, error: &std::io::Error) -> OpError {
    let code = match error.kind() {
        std::io::ErrorKind::NotFound => Code::NotFound,
        std::io::ErrorKind::PermissionDenied => Code::Denied,
        _ => Code::Internal,
    };
    OpError::new(code, format!("{}: {error}", shown(path)))
}

fn internal(message: impl Into<String>) -> OpError {
    OpError::new(Code::Internal, message)
}
