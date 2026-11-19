use crate::host::{AppHost, OpError};
use crate::runtime::{Action, ActionId, ActionKind, Outcome, Runtime};
use craft_ext_core::id::ExtensionId;
use craft_ext_core::manifest::MANIFEST_NAME;
use craft_ext_core::manifest::v2::{Kind, Manifest};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

pub const SCHEME: &str = "craft-web";
pub const LIMIT: usize = 1 << 20;
pub const BLOCKED: &str =
    r#"[{"trigger":{"url-filter":"^https?://"},"action":{"type":"block"}},{"trigger":{"url-filter":"^wss?://"},"action":{"type":"block"}}]"#;
pub const BRIDGE: &str = r#"(() => {
  const waiting = new Map();
  let next = 0;
  const craft = {
    post(message) {
      const id = ++next;
      return new Promise((resolve, reject) => {
        waiting.set(id, { resolve, reject });
        window.ipc.postMessage(JSON.stringify({ id, message }));
      });
    },
  };
  Object.defineProperty(craft, "settle", {
    value(id, ok, value) {
      const pending = waiting.get(id);
      if (!pending) return;
      waiting.delete(id);
      if (ok) {
        pending.resolve(value);
      } else {
        const error = new Error(value.message);
        error.code = value.error;
        pending.reject(error);
      }
    },
  });
  Object.defineProperty(window, "craft", { value: Object.freeze(craft) });
})();"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    plugin: ExtensionId,
    root: PathBuf,
}

impl Package {
    pub fn serve(&self, url: &str) -> Result<(Vec<u8>, &'static str), OpError> {
        let missing = || OpError::not_found(&format!("file {url} in this plugin"));
        let rest = url.strip_prefix(SCHEME).and_then(|rest| rest.strip_prefix("://")).ok_or_else(missing)?;
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let (host, path) = rest.split_once('/').ok_or_else(missing)?;
        if host != self.plugin.as_str() {
            return Err(missing());
        }
        let path = decode(path).ok_or_else(missing)?;
        let relative = Path::new(&path);
        if path.is_empty() || !relative.components().all(|part| matches!(part, Component::Normal(_))) {
            return Err(missing());
        }
        let root = self.root.canonicalize().map_err(|_| missing())?;
        let file = root.join(relative).canonicalize().map_err(|_| missing())?;
        if !file.starts_with(&root) || !file.is_file() {
            return Err(missing());
        }
        let bytes = std::fs::read(&file).map_err(|_| missing())?;
        Ok((bytes, mime(&file)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub id: u64,
    pub result: Result<Value, OpError>,
}

impl Reply {
    pub fn script(&self) -> String {
        let (ok, value) = match &self.result {
            Ok(value) => (true, value.to_string()),
            Err(error) => (false, error.to_json().to_string()),
        };
        format!("window.craft.settle({}, {ok}, {value});", self.id)
    }
}

pub struct Page {
    package: Package,
    contribution: String,
    entry: String,
    waiting: BTreeMap<ActionId, u64>,
    ready: Vec<Reply>,
}

impl Page {
    pub fn open<A: AppHost>(runtime: &Runtime<A>, plugin: &ExtensionId, contribution: &str) -> Result<Page, OpError> {
        let not_web = || OpError::invalid(format!("{} has no web panel {contribution}", plugin.as_str()));
        if !runtime.contributions().iter().any(|c| c.plugin == *plugin && c.id == contribution) {
            return Err(not_web());
        }
        let root = runtime.package(plugin).ok_or_else(not_web)?.to_path_buf();
        let manifest = std::fs::read(root.join(MANIFEST_NAME)).map_err(|_| not_web())?;
        let manifest = Manifest::parse(&manifest).map_err(|_| not_web())?;
        let entry = manifest
            .contribution(contribution)
            .filter(|c| matches!(c.kind, Kind::Panel | Kind::Window))
            .and_then(|c| c.entry.clone())
            .filter(|entry| entry.ends_with(".html"))
            .ok_or_else(not_web)?;
        Ok(Page {
            package: Package { plugin: plugin.clone(), root },
            contribution: contribution.to_owned(),
            entry,
            waiting: BTreeMap::new(),
            ready: Vec::new(),
        })
    }

    pub fn package(&self) -> Package {
        self.package.clone()
    }

    pub fn url(&self) -> String {
        format!("{SCHEME}://{}/{}", self.package.plugin.as_str(), self.entry)
    }

    pub fn post<A: AppHost>(&mut self, runtime: &mut Runtime<A>, text: &str) {
        let parsed: Option<Value> = serde_json::from_str(text).ok();
        let Some(id) = parsed.as_ref().and_then(|value| value["id"].as_u64()) else { return };
        if text.len() > LIMIT {
            self.ready.push(Reply { id, result: Err(too_large("message")) });
            return;
        }
        let message = parsed.and_then(|mut value| value.get_mut("message").map(Value::take)).unwrap_or(Value::Null);
        let action =
            Action { plugin: self.package.plugin.clone(), contribution: self.contribution.clone(), kind: ActionKind::UiEvent, payload: message };
        match runtime.dispatch(action) {
            Ok(action) => {
                self.waiting.insert(action, id);
            }
            Err(error) => self.ready.push(Reply { id, result: Err(error) }),
        }
    }

    pub fn replies(&mut self, outcomes: &mut Vec<Outcome>) -> Vec<Reply> {
        let mut replies = std::mem::take(&mut self.ready);
        outcomes.retain(|outcome| {
            let Some(id) = self.waiting.remove(&outcome.action) else { return true };
            let result = outcome.result.clone().and_then(|value| if value.to_string().len() > LIMIT { Err(too_large("reply")) } else { Ok(value) });
            replies.push(Reply { id, result });
            false
        });
        replies
    }
}

fn too_large(what: &str) -> OpError {
    OpError::invalid(format!("a web {what} is limited to {LIMIT} bytes"))
}

fn decode(path: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let hex = [rest.next()?, rest.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

fn mime(file: &Path) -> &'static str {
    let extension = file.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
