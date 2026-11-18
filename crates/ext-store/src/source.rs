use crate::{
    state::Origin,
    store::{Result, error},
};
use craft_ext_core::manifest::Manifest;
use serde::{Deserialize, Serialize};

pub const MAX_FIELD: usize = 1000;
pub const MAX_KIND: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Source {
    Github { owner: String, name: String },
    Other { kind: String, location: String },
}

impl Source {
    pub fn check(&self) -> Result<()> {
        let texts: Vec<&str> = match self {
            Source::Github { owner, name } => vec![owner, name],
            Source::Other { kind, location } => {
                let plain =
                    !kind.is_empty() && kind.len() <= MAX_KIND && kind.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
                if !plain {
                    return Err(error(format!("a source kind is 1 to {MAX_KIND} lower-case letters, digits or '-'")));
                }
                vec![location]
            }
        };
        if texts.iter().any(|t| t.is_empty() || t.chars().count() > MAX_FIELD || t.chars().any(char::is_control)) {
            return Err(error("the plugin's source is empty, too long or holds control characters"));
        }
        Ok(())
    }

    pub fn publisher(&self) -> String {
        match self {
            Source::Github { owner, name } => github_publisher(owner, name),
            Source::Other { kind, location } => format!("{kind}:{location}"),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Source::Github { owner, name } => format!("https://github.com/{owner}/{name}"),
            Source::Other { kind, location } => format!("{kind} {location}"),
        }
    }
}

fn github_publisher(owner: &str, name: &str) -> String {
    format!("github:{}/{}", owner.to_ascii_lowercase(), name.to_ascii_lowercase())
}

fn publisher(origin: &Origin) -> Option<String> {
    match origin {
        Origin::Source(source) => Some(source.publisher()),
        Origin::Catalogue { vendor, repo } => Some(match github_repo(repo) {
            Some((owner, name)) => github_publisher(owner, name),
            None => format!("catalogue:{vendor}"),
        }),
        Origin::Local { .. } | Origin::Dev => None,
    }
}

pub(crate) fn github_repo(url: &str) -> Option<(&str, &str)> {
    let rest = url.get(..19).filter(|p| p.eq_ignore_ascii_case("https://github.com/")).and(url.get(19..))?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    (!owner.is_empty() && !name.is_empty() && !name.contains('/')).then_some((owner, name))
}

pub(crate) fn admit(manifest: &Manifest, origin: &Origin) -> Result<()> {
    let Origin::Source(source) = origin else { return Ok(()) };
    source.check()?;
    if let Source::Github { owner, name } = source {
        let declared = github_repo(&manifest.source).map(|(o, n)| github_publisher(o, n));
        if declared.as_deref() != Some(github_publisher(owner, name).as_str()) {
            return Err(error(format!("the package says its source is {}, not https://github.com/{owner}/{name}", manifest.source)));
        }
    }
    Ok(())
}

pub(crate) fn check_replacement(installed: &Origin, incoming: &Origin) -> Result<()> {
    let Origin::Source(source) = incoming else { return Ok(()) };
    match publisher(installed) {
        Some(p) if p != source.publisher() => {
            Err(error(format!("this plugin id is already installed from {p}; a package from {} may not replace it", source.publisher())))
        }
        _ => Ok(()),
    }
}
