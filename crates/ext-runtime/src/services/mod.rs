mod surfaces;

use crate::caller::Identity;
use crate::files::{Dialogs, Files, INLINE_BYTES, Pick};
use crate::host::{AppHost, Code, OpError};
use craft_ext_core::id::ExtensionId;
use serde_json::Value;
use std::path::{Path, PathBuf};
use surfaces::Surfaces;

pub struct Services {
    files: Files,
    surfaces: Surfaces,
}

struct Picker<'a, H> {
    host: &'a mut H,
    caller: &'a Identity,
}

impl<H: AppHost> Dialogs for Picker<'_, H> {
    fn pick(&mut self, _plugin: &ExtensionId, mode: Pick, title: &str) -> Option<PathBuf> {
        self.host.pick(self.caller, mode, title)
    }
}

impl Services {
    pub fn open(folders: &Path) -> Result<Services, OpError> {
        Ok(Services { files: Files::open(folders)?, surfaces: Surfaces::default() })
    }

    pub(crate) fn serve<H: AppHost>(&mut self, host: &mut H, caller: &Identity, op: &str, args: Value) -> Result<Value, OpError> {
        match op.split_once('.').map(|(service, _)| service) {
            Some("ui") => self.surfaces.serve(caller, op, args),
            Some("fs" | "media") => self.files(host, caller, op, &args),
            _ => Err(OpError::new(Code::Unsupported, format!("{op} is not served in this app yet"))),
        }
    }

    pub(crate) fn retain(&mut self, running: impl Fn(&ExtensionId) -> bool) {
        self.surfaces.retain(running);
    }

    fn files<H: AppHost>(&mut self, host: &mut H, caller: &Identity, op: &str, args: &Value) -> Result<Value, OpError> {
        let served = self.files.serve(&caller.plugin, op, args, &mut Picker { host, caller })?;
        match served.get("lease").and_then(Value::as_u64) {
            Some(lease) => {
                self.files.release(&caller.plugin, lease);
                let bytes = served.get("bytes").and_then(Value::as_u64).unwrap_or_default();
                Err(OpError::new(
                    Code::Budget,
                    format!("{op}: {bytes} bytes is more than the {INLINE_BYTES} a reply carries; fs.read takes an offset and length"),
                ))
            }
            None => Ok(served),
        }
    }

    pub(crate) fn present<H: AppHost>(&mut self, host: &mut H) -> Vec<(ExtensionId, String)> {
        let mut refused = Vec::new();
        for (caller, change) in self.surfaces.take() {
            if let Err(error) = host.present(&caller, change) {
                refused.push((caller.plugin, format!("the app could not show this plugin's interface: {error}")));
            }
        }
        refused
    }
}
