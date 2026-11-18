use crate::{
    fetch::{Fetch, fetch},
    reviewed::Reviewed,
    source::Source,
    state::Origin,
    store::{Result, digest, error},
};
use craft_ext_core::{manifest::PACKAGE_EXTENSION, tier::Tier};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_API_BYTES: u64 = 4 << 20;
pub const MAX_SUMS_BYTES: u64 = 1 << 20;
pub const MAX_PACKAGE_BYTES: u64 = 300 << 20;
pub const SUMS_NAMES: [&str; 2] = ["SHA256SUMS", "SHA256SUMS.txt"];
pub const NOT_IN_CATALOGUE: &str = "This plugin is not in any catalogue: nobody has reviewed it. It comes straight from its GitHub repository; install it only if you trust its author.";
const MAX_TAG: usize = 64;
const MAX_REPO_PART: usize = 100;
const MAX_FILE_NAME: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
    pub tag: Option<String>,
}

impl RepoRef {
    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    pub fn releases_api_url(&self) -> String {
        let base = format!("https://api.github.com/repos/{}/{}/releases", self.owner, self.name);
        match &self.tag {
            Some(tag) => format!("{base}/tags/{}", tag.replace('+', "%2B")),
            None => format!("{base}/latest"),
        }
    }

    pub fn same_repo(&self, owner: &str, name: &str) -> bool {
        self.owner.eq_ignore_ascii_case(owner) && self.name.eq_ignore_ascii_case(name)
    }
}

pub fn parse_repo_spec(spec: &str) -> Result<RepoRef> {
    let spec = spec.trim();
    let shown: String = spec.chars().take(80).collect();
    let bad = || error(format!("`{shown}` is not a GitHub repository: type owner/repo, or owner/repo@tag for one release"));
    if spec.len() > 400 {
        return Err(bad());
    }
    let (repo, tag) = match spec.rsplit_once('@') {
        Some((repo, tag)) => (repo, Some(tag)),
        None => (spec, None),
    };
    if let Some(tag) = tag
        && !valid_tag(tag)
    {
        return Err(error(format!("`{}` is not a release tag (letters, digits, '.', '_', '+' or '-')", tag.chars().take(80).collect::<String>())));
    }
    let lower = repo.to_ascii_lowercase();
    let path = match lower.strip_prefix("https://github.com/") {
        Some(_) => repo.get("https://github.com/".len()..).ok_or_else(bad)?,
        None => repo,
    };
    let path = path.strip_suffix('/').unwrap_or(path);
    let (owner, name) = path.split_once('/').ok_or_else(bad)?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    if !valid_owner(owner) || !valid_repo_name(name) {
        return Err(bad());
    }
    Ok(RepoRef { owner: owner.to_string(), name: name.to_string(), tag: tag.map(str::to_string) })
}

fn valid_owner(p: &str) -> bool {
    !p.is_empty() && p.len() <= MAX_REPO_PART && !p.starts_with('-') && !p.ends_with('-') && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn valid_repo_name(p: &str) -> bool {
    !p.is_empty() && p.len() <= MAX_REPO_PART && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn valid_tag(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= MAX_TAG && !tag.starts_with('.') && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

pub fn valid_file_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(stem.as_bytes(), [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']);
    !name.is_empty()
        && name.len() <= MAX_FILE_NAME
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        && !device
}

pub fn is_asset_url(url: &str, repo: &RepoRef, tag: &str, file: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://github.com/") else { return false };
    let mut parts = rest.splitn(3, '/');
    let (Some(owner), Some(name), Some(path)) = (parts.next(), parts.next(), parts.next()) else { return false };
    repo.same_repo(owner, name) && valid_tag(tag) && valid_file_name(file) && path.replace("%2B", "+") == format!("releases/download/{tag}/{file}")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub size: u64,
    pub url: String,
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub name: String,
    pub prerelease: bool,
    pub assets: Vec<ReleaseAsset>,
}

pub fn parse_release(json: &str, repo: &RepoRef) -> Result<Release> {
    if json.len() as u64 > MAX_API_BYTES {
        return Err(error(format!("GitHub's answer is larger than {} MB", MAX_API_BYTES >> 20)));
    }
    let v: Value = serde_json::from_str(json).map_err(|e| error(format!("unreadable answer from GitHub ({e})")))?;
    if let Some(msg) = v.get("message").and_then(Value::as_str) {
        return Err(error(if msg == "Not Found" {
            format!("{} has no such release (or is not a public repository)", repo.slug())
        } else {
            format!("GitHub says: {}", msg.chars().filter(|c| !c.is_control()).take(200).collect::<String>())
        }));
    }
    let tag = v.get("tag_name").and_then(Value::as_str).filter(|t| valid_tag(t)).ok_or_else(|| error("GitHub's answer has no usable release tag"))?;
    if let Some(want) = repo.tag.as_deref()
        && want != tag
    {
        return Err(error(format!("GitHub answered with release {tag}, not {want}")));
    }
    if v.get("draft").and_then(Value::as_bool) != Some(false) {
        return Err(error(format!("release {tag} is a draft")));
    }
    let assets = v
        .get("assets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let name = a.get("name").and_then(Value::as_str).filter(|n| valid_file_name(n))?;
            let url = a.get("browser_download_url").and_then(Value::as_str).filter(|u| is_asset_url(u, repo, tag, name))?;
            let sha256 =
                a.get("digest").and_then(Value::as_str).and_then(|d| d.strip_prefix("sha256:")).filter(|h| is_hex64(h)).map(str::to_ascii_lowercase);
            let size = a.get("size").and_then(Value::as_u64).unwrap_or(0);
            Some(ReleaseAsset { name: name.to_string(), size, url: url.to_string(), sha256 })
        })
        .collect();
    let name = v.get("name").and_then(Value::as_str).map(|n| n.chars().filter(|c| !c.is_control()).take(120).collect::<String>());
    Ok(Release {
        tag: tag.to_string(),
        name: name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| tag.to_string()),
        prerelease: v.get("prerelease").and_then(Value::as_bool).unwrap_or(false),
        assets,
    })
}

impl Release {
    pub fn package_asset(&self) -> Result<&ReleaseAsset> {
        let suffix = format!(".{PACKAGE_EXTENSION}");
        let mut packages = self.assets.iter().filter(|a| a.name.to_ascii_lowercase().ends_with(&suffix));
        match (packages.next(), packages.next()) {
            (Some(a), None) => Ok(a),
            (None, _) => Err(error(format!("release {} has no .{PACKAGE_EXTENSION} file", self.tag))),
            (Some(_), Some(_)) => Err(error(format!("release {} has several .{PACKAGE_EXTENSION} files", self.tag))),
        }
    }

    pub fn sums_asset(&self) -> Option<&ReleaseAsset> {
        SUMS_NAMES.iter().find_map(|n| self.assets.iter().find(|a| a.name == *n))
    }
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn parse_sha256sums(text: &str) -> BTreeMap<String, String> {
    let mut sums = BTreeMap::new();
    let mut conflicting = BTreeSet::new();
    for line in text.lines() {
        let Some((hash, rest)) = line.trim().split_once(char::is_whitespace) else { continue };
        let name = rest.trim_start().trim_start_matches('*');
        if !is_hex64(hash) || !valid_file_name(name) {
            continue;
        }
        let hash = hash.to_ascii_lowercase();
        if sums.get(name).is_some_and(|h| *h != hash) {
            conflicting.insert(name.to_string());
        }
        sums.entry(name.to_string()).or_insert(hash);
    }
    sums.retain(|n, _| !conflicting.contains(n));
    sums
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoDownload {
    pub owner: String,
    pub name: String,
    pub tag: String,
    pub release_name: String,
    pub asset: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

pub fn plan_download(release: &Release, sums: &str) -> Result<RepoDownload> {
    let asset = release.package_asset()?;
    if asset.size > MAX_PACKAGE_BYTES {
        return Err(error(format!("{} is larger than {} MB", asset.name, MAX_PACKAGE_BYTES >> 20)));
    }
    let listed = parse_sha256sums(sums).remove(&asset.name);
    let sha256 = match (listed, &asset.sha256) {
        (Some(listed), Some(computed)) if listed == *computed => listed,
        (Some(_), Some(_)) => return Err(error(format!("{} lists a different SHA-256 for {} than GitHub computed", SUMS_NAMES[0], asset.name))),
        (None, _) => return Err(error(format!("release {} lists no SHA-256 for {} in {}", release.tag, asset.name, SUMS_NAMES[0]))),
        (_, None) => return Err(error(format!("GitHub reports no SHA-256 digest for {}", asset.name))),
    };
    let mut parts = asset.url.strip_prefix("https://github.com/").unwrap_or_default().split('/');
    let (owner, name) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    Ok(RepoDownload {
        owner: owner.to_string(),
        name: name.to_string(),
        tag: release.tag.clone(),
        release_name: release.name.clone(),
        asset: asset.name.clone(),
        url: asset.url.clone(),
        size: asset.size,
        sha256,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct RepoReview {
    pub download: RepoDownload,
    pub reviewed: Reviewed,
}

impl RepoReview {
    pub fn notice(&self) -> &'static str {
        NOT_IN_CATALOGUE
    }
}

pub fn review(client: &mut dyn Fetch, repo: &RepoRef, token: Option<&str>) -> Result<RepoReview> {
    let answer = fetch(client, &repo.releases_api_url(), MAX_API_BYTES, token)?;
    let release = parse_release(std::str::from_utf8(&answer).map_err(|_| error("GitHub's answer is not UTF-8"))?, repo)?;
    let sums = release.sums_asset().ok_or_else(|| error(format!("release {} has no {} file", release.tag, SUMS_NAMES[0])))?;
    let sums = fetch(client, &sums.url, MAX_SUMS_BYTES, None)?;
    let download = plan_download(&release, &String::from_utf8_lossy(&sums))?;
    let max = if download.size == 0 { MAX_PACKAGE_BYTES } else { download.size };
    let bytes = fetch(client, &download.url, max, None)?;
    if digest(&bytes) != download.sha256 || (download.size != 0 && bytes.len() as u64 != download.size) {
        return Err(error(format!("{} does not match the SHA-256 and size its release publishes", download.asset)));
    }
    let origin = Origin::Source(Source::Github { owner: download.owner.clone(), name: download.name.clone() });
    let reviewed = Reviewed::new(bytes, Tier::Local, origin)?;
    Ok(RepoReview { download, reviewed })
}
