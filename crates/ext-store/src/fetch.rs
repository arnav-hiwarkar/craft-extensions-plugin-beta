use crate::store::{Result, error};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const HOSTS: &[&str] =
    &["raw.githubusercontent.com", "github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com", API_HOST];
pub const API_HOST: &str = "api.github.com";
pub const MAX_REDIRECTS: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Https(String),
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Body(Vec<u8>),
    Redirect(String),
}

pub trait Fetch {
    fn get(&mut self, url: &str, token: Option<&str>, max: u64) -> Result<Reply>;
    fn read_local(&mut self, path: &Path, max: u64) -> Result<Vec<u8>> {
        read_local_file(path, max)
    }
}

pub fn read_local_file(path: &Path, max: u64) -> Result<Vec<u8>> {
    let mut b = vec![];
    std::fs::File::open(path)
        .map_err(|e| error(format!("cannot read {}: {e}", path.display())))?
        .take(max.saturating_add(1))
        .read_to_end(&mut b)
        .map_err(error)?;
    bounded(b, max)
}

fn bounded(b: Vec<u8>, max: u64) -> Result<Vec<u8>> {
    if b.len() as u64 > max {
        return Err(error(format!("the download is too large (more than {max} bytes)")));
    }
    Ok(b)
}

pub fn check_url(url: &str) -> Result<Location> {
    if let Some(path) = url.strip_prefix("file://") {
        return file_path(path).map(Location::File).ok_or_else(|| error("a file URL must name an absolute local path with plain segments"));
    }
    let rest = url.strip_prefix("https://").ok_or_else(|| error("only https:// URLs are fetched"))?;
    if !url.chars().all(|c| c.is_ascii_graphic()) || url.contains(['\\', '#']) {
        return Err(error("the URL holds a backslash, fragment, space, control or non-ASCII character"));
    }
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(end);
    if !HOSTS.contains(&host) {
        return Err(error(format!("{host} is not a host Craft extensions are fetched from")));
    }
    let path = tail.split('?').next().unwrap_or_default();
    if !plain_path(path) {
        return Err(error("the URL path holds a dot segment or an encoded separator"));
    }
    Ok(Location::Https(url.to_string()))
}

fn plain_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !["%2f", "%5c", "%2e"].iter().any(|e| lower.contains(e)) && path.split('/').all(|s| s != "." && s != "..")
}

fn file_path(path: &str) -> Option<PathBuf> {
    let segments = path.strip_prefix('/')?;
    let plain = !segments.is_empty()
        && plain_path(segments)
        && !path.contains(['\\', '?', '#'])
        && path.chars().all(|c| c == ' ' || !(c.is_whitespace() || c.is_control()))
        && segments.split('/').all(|s| !s.is_empty());
    if !plain {
        return None;
    }
    let decoded = String::from_utf8(percent_decode(path)?).ok()?;
    if decoded.chars().any(char::is_control) {
        return None;
    }
    let drive = decoded.as_bytes().get(1..3).is_some_and(|d| d[0].is_ascii_alphabetic() && d[1] == b':');
    Some(PathBuf::from(if cfg!(windows) && drive { &decoded[1..] } else { &decoded[..] }))
}

fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hex = [bytes.next()?, bytes.next()?];
        out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
    }
    Some(out)
}

fn host(url: &str) -> &str {
    let rest = url.strip_prefix("https://").unwrap_or_default();
    &rest[..rest.find(['/', '?']).unwrap_or(rest.len())]
}

fn resolve(base: &str, location: &str) -> Result<String> {
    if location.is_empty() {
        return Err(error("the redirect has no location"));
    }
    if location.contains("://") {
        return Ok(location.to_string());
    }
    if let Some(rest) = location.strip_prefix("//") {
        return Ok(format!("https://{rest}"));
    }
    let host = host(base);
    if location.starts_with('/') {
        return Ok(format!("https://{host}{location}"));
    }
    let path = &base["https://".len() + host.len()..];
    let path = path.split('?').next().unwrap_or_default();
    let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
    Ok(format!("https://{host}{dir}{location}"))
}

pub fn fetch(client: &mut dyn Fetch, url: &str, max: u64, token: Option<&str>) -> Result<Vec<u8>> {
    let mut here = match check_url(url)? {
        Location::File(path) => return bounded(client.read_local(&path, max)?, max),
        Location::Https(url) => url,
    };
    let api = host(&here) == API_HOST;
    let mut token = token.filter(|_| api);
    for _ in 0..=MAX_REDIRECTS {
        match client.get(&here, token.take(), max)? {
            Reply::Body(b) => return bounded(b, max),
            Reply::Redirect(location) => {
                let Location::Https(next) = check_url(&resolve(&here, location.trim())?)? else {
                    return Err(error("a redirect to a local file is refused"));
                };
                if (host(&next) == API_HOST) != api {
                    return Err(error("a redirect may not move between the GitHub API and downloads"));
                }
                here = next;
            }
        }
    }
    Err(error(format!("the download was redirected more than {MAX_REDIRECTS} times")))
}

#[cfg(feature = "net")]
pub struct Http;

#[cfg(feature = "net")]
impl Fetch for Http {
    fn get(&mut self, url: &str, token: Option<&str>, max: u64) -> Result<Reply> {
        let Location::Https(url) = check_url(url)? else {
            return Err(error("only https:// URLs go over the network"));
        };
        let mut request = crate::catalogue::http().get(&url);
        if let Some(token) = token {
            if host(&url) != API_HOST {
                return Err(error("a GitHub token is sent only to api.github.com"));
            }
            request = request.header("Authorization", &format!("Bearer {token}"));
        }
        let mut response = request.call().map_err(error)?;
        if response.status().is_redirection() {
            let location = response.headers().get("location").and_then(|l| l.to_str().ok()).ok_or_else(|| error("the redirect has no location"))?;
            return Ok(Reply::Redirect(location.to_string()));
        }
        let mut b = vec![];
        response.body_mut().as_reader().take(max.saturating_add(1)).read_to_end(&mut b).map_err(error)?;
        bounded(b, max).map(Reply::Body)
    }
}
