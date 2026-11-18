use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{Ctx, Error, Module, Result};
use std::path::PathBuf;

pub const PRELUDE: &str = "craft:";

#[derive(Clone)]
pub struct Package {
    root: PathBuf,
    preludes: &'static [(&'static str, &'static str)],
}

impl Package {
    pub fn open(handle: &[u8], preludes: &'static [(&'static str, &'static str)]) -> std::result::Result<Package, String> {
        let path = std::str::from_utf8(handle).map_err(|_| "the package handle is not a UTF-8 path".to_owned())?;
        let root = std::fs::canonicalize(path).map_err(|e| format!("the package folder {path} cannot be opened: {e}"))?;
        if !root.is_dir() {
            return Err(format!("the package {path} is not a folder"));
        }
        Ok(Package { root, preludes })
    }

    pub fn resolve(&self, base: &str, name: &str) -> std::result::Result<String, String> {
        if let Some(prelude) = name.strip_prefix(PRELUDE) {
            return match self.preludes.iter().any(|(known, _)| *known == prelude) {
                true => Ok(name.to_owned()),
                false => Err(format!("no prelude module named {prelude} is available")),
            };
        }
        let relative = name.starts_with("./") || name.starts_with("../");
        if !relative && (name.starts_with('/') || name.contains(':') || !name.contains('.')) {
            return Err(format!("{name} is not a module in the package; only package files and craft: preludes can be imported"));
        }
        let mut parts: Vec<&str> = match (relative, base.rsplit_once('/')) {
            (true, Some((dir, _))) if !base.starts_with(PRELUDE) => dir.split('/').collect(),
            _ => Vec::new(),
        };
        for part in name.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop().ok_or_else(|| format!("{name} reaches outside the package"))?;
                }
                part => parts.push(part),
            }
        }
        if parts.is_empty() || parts.iter().any(|p| p.contains('\\')) {
            return Err(format!("{name} is not a module path"));
        }
        Ok(parts.join("/"))
    }

    pub fn source(&self, name: &str) -> std::result::Result<Vec<u8>, String> {
        if let Some(prelude) = name.strip_prefix(PRELUDE) {
            return self
                .preludes
                .iter()
                .find(|(known, _)| *known == prelude)
                .map(|(_, source)| source.as_bytes().to_vec())
                .ok_or_else(|| format!("no prelude module named {prelude} is available"));
        }
        let path = std::fs::canonicalize(self.root.join(name)).map_err(|e| format!("{name} cannot be read from the package: {e}"))?;
        if !path.starts_with(&self.root) || !path.is_file() {
            return Err(format!("{name} is not a file inside the package"));
        }
        std::fs::read(&path).map_err(|e| format!("{name} cannot be read from the package: {e}"))
    }
}

impl Resolver for Package {
    fn resolve<'js>(&mut self, _ctx: &Ctx<'js>, base: &str, name: &str, _attributes: Option<ImportAttributes<'js>>) -> Result<String> {
        Package::resolve(self, base, name).map_err(|e| Error::new_resolving_message(base, name, e))
    }
}

impl Loader for Package {
    fn load<'js>(&mut self, ctx: &Ctx<'js>, name: &str, _attributes: Option<ImportAttributes<'js>>) -> Result<Module<'js, Declared>> {
        let source = self.source(name).map_err(|e| Error::new_loading_message(name, e))?;
        Module::declare(ctx.clone(), name, source)
    }
}
