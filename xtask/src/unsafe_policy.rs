use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

const FILE: &str = "unsafe.toml";
const REPOS: [(&str, &str); 2] = [("craft-extensions", "."), ("../craft-libs", "../craft-libs")];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    #[serde(rename = "crate", default)]
    rows: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    name: String,
    repo: String,
    modules: Vec<String>,
    level: Level,
    target: String,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Level {
    Forbid,
    Deny,
    Warn,
    Allow,
}

impl Level {
    fn parse(text: &str) -> Option<Level> {
        match text {
            "forbid" => Some(Level::Forbid),
            "deny" => Some(Level::Deny),
            "warn" => Some(Level::Warn),
            "allow" => Some(Level::Allow),
            _ => None,
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Forbid => "forbid",
            Level::Deny => "deny",
            Level::Warn => "warn",
            Level::Allow => "allow",
        })
    }
}

struct Crate {
    name: String,
    dir: PathBuf,
    level: Level,
}

pub fn check(root: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(root.join(FILE)).map_err(|e| format!("unsafe-policy: cannot read {FILE}: {e}"))?;
    let policy: Policy = toml::from_str(&text).map_err(|e| format!("unsafe-policy: {FILE} is malformed: {e}"))?;
    let mut problems = row_problems(&policy.rows);
    let mut rows: BTreeMap<(String, String), &Row> = policy.rows.iter().map(|r| ((r.repo.clone(), r.name.clone()), r)).collect();
    let (mut checked, mut active) = (0, 0);
    for (repo, rel) in REPOS {
        let (workspace_level, crates) = members(&root.join(rel)).map_err(|e| format!("unsafe-policy: {repo}: {e}"))?;
        if workspace_level != Level::Forbid {
            problems.push(format!("{repo}: workspace unsafe_code = \"{workspace_level}\", must be \"forbid\""));
        }
        for krate in crates {
            checked += 1;
            let row = rows.remove(&(repo.to_owned(), krate.name.clone()));
            active += usize::from(row.is_some_and(|r| r.modules.iter().any(|m| module_exists(&krate.dir, m))));
            crate_problems(repo, &krate, row, &mut problems)?;
        }
    }
    if !problems.is_empty() {
        return Err(format!("unsafe-policy: {} problems\n{}", problems.len(), problems.join("\n")));
    }
    Ok(format!(
        "unsafe-policy: {checked} crates checked, {active} rows active, {} rows waiting for their crate or modules",
        policy.rows.len() - active
    ))
}

fn row_problems(rows: &[Row]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for row in rows {
        let name = &row.name;
        if !REPOS.iter().any(|(repo, _)| *repo == row.repo) {
            problems.push(format!("{FILE} {name}: repo \"{}\" is neither \"craft-extensions\" nor \"../craft-libs\"", row.repo));
        }
        if !seen.insert(name.as_str()) {
            problems.push(format!("{FILE} {name}: listed twice"));
        }
        if row.level != Level::Deny {
            problems.push(format!("{FILE} {name}: level \"{}\", must be \"deny\" with allow only on its modules", row.level));
        }
        if row.target.trim().is_empty() {
            problems.push(format!("{FILE} {name}: target is empty; name the fuzz or Miri target, or \"Unbuilt\""));
        }
        if row.modules.is_empty() {
            problems.push(format!("{FILE} {name}: lists no modules"));
        }
        for module in &row.modules {
            if module.is_empty()
                || module.ends_with(".rs")
                || module.ends_with('/')
                || module.split('/').any(|p| p.is_empty() || p == "." || p == "..")
            {
                problems.push(format!("{FILE} {name}: module \"{module}\" must be a path like src/ffi, relative to the crate"));
            }
        }
    }
    problems
}

fn crate_problems(repo: &str, krate: &Crate, row: Option<&Row>, problems: &mut Vec<String>) -> Result<(), String> {
    let name = &krate.name;
    let found = unsafe_sites(&krate.dir)?;
    let modules: &[String] = row.map_or(&[], |r| &r.modules);
    match row {
        None if krate.level != Level::Forbid => {
            problems.push(format!("{repo} {name}: unsafe_code = \"{}\" without a row in {FILE}", krate.level));
        }
        Some(row) if modules.iter().any(|m| module_exists(&krate.dir, m)) => {
            if krate.level != row.level {
                problems.push(format!("{repo} {name}: unsafe_code = \"{}\", its {FILE} row says \"{}\"", krate.level, row.level));
            }
            for module in modules.iter().filter(|m| !found.iter().any(|(file, _)| in_module(file, m))) {
                problems.push(format!("{repo} {name}: row module {module} holds no unsafe"));
            }
        }
        Some(row) if krate.level != Level::Forbid && krate.level != row.level => {
            problems.push(format!("{repo} {name}: unsafe_code = \"{}\", its {FILE} row says \"{}\"", krate.level, row.level));
        }
        _ => {}
    }
    for (file, line) in found.iter().filter(|(file, _)| !modules.iter().any(|m| in_module(file, m))) {
        problems.push(format!("{repo} {name}: unsafe at {file}:{line} is outside its {FILE} row modules"));
    }
    Ok(())
}

fn in_module(file: &str, module: &str) -> bool {
    file == format!("{module}.rs") || file.starts_with(&format!("{module}/"))
}

fn module_exists(dir: &Path, module: &str) -> bool {
    dir.join(format!("{module}.rs")).is_file() || dir.join(module).is_dir()
}

fn read_toml(path: &Path) -> Result<toml::Table, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    text.parse::<toml::Table>().map_err(|e| format!("{} is malformed: {e}", path.display()))
}

fn lint_level(lints: Option<&toml::Value>) -> Result<Option<Level>, String> {
    let Some(value) = lints.and_then(|l| l.get("rust")).and_then(|r| r.get("unsafe_code")) else { return Ok(None) };
    let text = value.as_str().or_else(|| value.get("level").and_then(toml::Value::as_str)).unwrap_or_default();
    Level::parse(text).map(Some).ok_or_else(|| format!("unsafe_code = {value} is not a lint level"))
}

fn strings(value: Option<&toml::Value>) -> Vec<String> {
    value.and_then(toml::Value::as_array).into_iter().flatten().filter_map(toml::Value::as_str).map(str::to_owned).collect()
}

fn members(repo: &Path) -> Result<(Level, Vec<Crate>), String> {
    let manifest = read_toml(&repo.join("Cargo.toml"))?;
    let workspace = manifest.get("workspace").ok_or("Cargo.toml has no [workspace]")?;
    let workspace_level = lint_level(workspace.get("lints"))?.unwrap_or(Level::Allow);
    let excluded = strings(workspace.get("exclude"));
    let mut dirs = Vec::new();
    for pattern in strings(workspace.get("members")) {
        if let Some(parent) = pattern.strip_suffix("/*") {
            let entries = std::fs::read_dir(repo.join(parent)).map_err(|e| format!("member glob {pattern}: {e}"))?;
            let mut found: Vec<String> = entries
                .flatten()
                .filter(|e| e.path().join("Cargo.toml").is_file())
                .map(|e| format!("{parent}/{}", e.file_name().to_string_lossy()))
                .collect();
            found.sort();
            dirs.extend(found);
        } else if pattern.contains(['*', '?', '[']) {
            return Err(format!("member pattern {pattern} is not supported; use a path or dir/*"));
        } else {
            dirs.push(pattern);
        }
    }
    let mut crates = Vec::new();
    for rel in dirs.into_iter().filter(|d| !excluded.contains(d)) {
        let dir = repo.join(&rel);
        let package = read_toml(&dir.join("Cargo.toml"))?;
        let name = package
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str)
            .ok_or(format!("{rel}/Cargo.toml has no package name"))?;
        let lints = package.get("lints");
        let inherits = lints.and_then(|l| l.get("workspace")).and_then(toml::Value::as_bool) == Some(true);
        let level = match lint_level(lints).map_err(|e| format!("{rel}: {e}"))? {
            Some(level) => level,
            None if inherits => workspace_level,
            None => Level::Allow,
        };
        crates.push(Crate { name: name.to_owned(), dir, level });
    }
    Ok((workspace_level, crates))
}

fn unsafe_sites(dir: &Path) -> Result<Vec<(String, usize)>, String> {
    let mut files = Vec::new();
    package_sources(dir, true, &mut files);
    files.sort();
    let mut sites = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        let rel = file.strip_prefix(dir).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        sites.extend(unsafe_lines(&text).into_iter().map(|line| (rel.clone(), line)));
    }
    Ok(sites)
}

fn package_sources(dir: &Path, top: bool, out: &mut Vec<PathBuf>) {
    if !top && dir.join("Cargo.toml").is_file() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() && !path.ends_with("target") {
            package_sources(&path, false, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn unsafe_lines(text: &str) -> Vec<usize> {
    let s: Vec<char> = text.chars().collect();
    let at = |i: usize| s.get(i).copied().unwrap_or('\0');
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let (mut i, mut line, mut out) = (0, 1, Vec::new());
    let advance = |from: usize, to: usize, line: &mut usize| {
        *line += s[from..to.min(s.len())].iter().filter(|c| **c == '\n').count();
        to
    };
    while i < s.len() {
        let c = s[i];
        if c == '/' && at(i + 1) == '/' {
            while i < s.len() && s[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && at(i + 1) == '*' {
            let (mut j, mut depth) = (i + 2, 1);
            while j < s.len() && depth > 0 {
                if s[j] == '/' && at(j + 1) == '*' {
                    depth += 1;
                    j += 2;
                } else if s[j] == '*' && at(j + 1) == '/' {
                    depth -= 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            i = advance(i, j, &mut line);
        } else if c == '"' {
            let mut j = i + 1;
            while j < s.len() && s[j] != '"' {
                j += if s[j] == '\\' { 2 } else { 1 };
            }
            i = advance(i, j + 1, &mut line);
        } else if c == '\'' {
            i += if at(i + 1) == '\\' {
                let mut j = i + 2;
                while j < s.len() && s[j] != '\'' && s[j] != '\n' {
                    j += 1;
                }
                j + 1 - i
            } else if at(i + 2) == '\'' {
                3
            } else {
                1
            };
        } else if ident(c) {
            let start = i;
            while i < s.len() && ident(s[i]) {
                i += 1;
            }
            let word: String = s[start..i].iter().collect();
            let hashes = s[i..].iter().take_while(|c| **c == '#').count();
            if matches!(word.as_str(), "r" | "br" | "cr") && at(i + hashes) == '"' {
                let close: Vec<char> = std::iter::once('"').chain(std::iter::repeat_n('#', hashes)).collect();
                let mut j = i + hashes + 1;
                while j < s.len() && !s[j..].starts_with(&close) {
                    j += 1;
                }
                i = advance(i, j + close.len(), &mut line);
            } else if word == "unsafe" && !(start > 0 && s[start - 1] == '#' && s.get(start.wrapping_sub(2)) == Some(&'r')) {
                out.push(line);
            }
        } else {
            if c == '\n' {
                line += 1;
            }
            i += 1;
        }
    }
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::{check, unsafe_lines};
    use std::path::PathBuf;

    const WORKSPACE: &str = "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
    const INHERITS: &str = "[lints]\nworkspace = true\n";
    const DENY: &str = "[lints.rust]\nunsafe_code = \"deny\"\n";
    const FFI_ROW: &str =
        "[[crate]]\nname = \"craft-ffi\"\nrepo = \"craft-extensions\"\nmodules = [\"src/ffi\"]\nlevel = \"deny\"\ntarget = \"Unbuilt\"\n";

    fn manifest(name: &str, lints: &str) -> String {
        format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n{lints}")
    }

    fn tree(case: &str, policy: &str, files: &[(&str, &str)]) -> PathBuf {
        let base = std::env::temp_dir().join(format!("xtask-unsafe-policy-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("craft-extensions");
        let all = [("craft-extensions/Cargo.toml", WORKSPACE), ("craft-libs/Cargo.toml", WORKSPACE), ("craft-extensions/unsafe.toml", policy)];
        for (path, text) in all.iter().chain(files) {
            let path = base.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        std::fs::create_dir_all(base.join("craft-libs/crates")).unwrap();
        std::fs::create_dir_all(root.join("crates")).unwrap();
        root
    }

    #[test]
    fn override_without_row() {
        let root = tree(
            "override",
            "",
            &[("craft-extensions/crates/a/Cargo.toml", &manifest("craft-a", DENY)), ("craft-extensions/crates/a/src/lib.rs", "pub fn f() {}\n")],
        );
        assert_eq!(
            check(&root),
            Err("unsafe-policy: 1 problems\ncraft-extensions craft-a: unsafe_code = \"deny\" without a row in unsafe.toml".to_owned())
        );
    }

    #[test]
    fn unsafe_outside_row_modules() {
        let root = tree(
            "outside",
            FFI_ROW,
            &[
                ("craft-extensions/crates/ffi/Cargo.toml", &manifest("craft-ffi", DENY)),
                ("craft-extensions/crates/ffi/src/lib.rs", "#[allow(unsafe_code)]\nmod ffi;\npub fn g() {\n    unsafe { ffi::f() }\n}\n"),
                ("craft-extensions/crates/ffi/src/ffi.rs", "pub unsafe fn f() {}\n"),
            ],
        );
        assert_eq!(
            check(&root),
            Err("unsafe-policy: 1 problems\ncraft-extensions craft-ffi: unsafe at src/lib.rs:4 is outside its unsafe.toml row modules".to_owned())
        );
    }

    #[test]
    fn unsafe_in_a_crate_without_a_row_fails_even_at_forbid() {
        let root = tree(
            "norow",
            "",
            &[("craft-libs/crates/b/Cargo.toml", &manifest("craft-b", INHERITS)), ("craft-libs/crates/b/src/lib.rs", "pub unsafe fn f() {}\n")],
        );
        assert_eq!(
            check(&root),
            Err("unsafe-policy: 1 problems\n../craft-libs craft-b: unsafe at src/lib.rs:1 is outside its unsafe.toml row modules".to_owned())
        );
    }

    #[test]
    fn row_module_without_unsafe_fails() {
        let root = tree(
            "stale",
            &FFI_ROW.replace("[\"src/ffi\"]", "[\"src/ffi\", \"src/gl\"]"),
            &[
                ("craft-extensions/crates/ffi/Cargo.toml", &manifest("craft-ffi", DENY)),
                ("craft-extensions/crates/ffi/src/lib.rs", "mod ffi;\nmod gl;\n"),
                ("craft-extensions/crates/ffi/src/ffi/mod.rs", "pub unsafe fn f() {}\n"),
                ("craft-extensions/crates/ffi/src/gl.rs", "pub fn f() {}\n"),
            ],
        );
        assert_eq!(check(&root), Err("unsafe-policy: 1 problems\ncraft-extensions craft-ffi: row module src/gl holds no unsafe".to_owned()));
    }

    #[test]
    fn active_row_level_must_match_the_crate_lints() {
        let root = tree(
            "level",
            FFI_ROW,
            &[
                ("craft-extensions/crates/ffi/Cargo.toml", &manifest("craft-ffi", INHERITS)),
                ("craft-extensions/crates/ffi/src/ffi.rs", "pub unsafe fn f() {}\n"),
            ],
        );
        assert_eq!(
            check(&root),
            Err("unsafe-policy: 1 problems\ncraft-extensions craft-ffi: unsafe_code = \"forbid\", its unsafe.toml row says \"deny\"".to_owned())
        );
    }

    #[test]
    fn malformed_rows_and_a_relaxed_workspace_fail() {
        let policy = "[[crate]]\nname = \"x\"\nrepo = \"elsewhere\"\nmodules = [\"src/ffi.rs\"]\nlevel = \"allow\"\ntarget = \"\"\n";
        let root = tree("rows", policy, &[]);
        std::fs::write(root.join("Cargo.toml"), WORKSPACE.replace("forbid", "deny")).unwrap();
        assert_eq!(
            check(&root),
            Err([
                "unsafe-policy: 5 problems",
                "unsafe.toml x: repo \"elsewhere\" is neither \"craft-extensions\" nor \"../craft-libs\"",
                "unsafe.toml x: level \"allow\", must be \"deny\" with allow only on its modules",
                "unsafe.toml x: target is empty; name the fuzz or Miri target, or \"Unbuilt\"",
                "unsafe.toml x: module \"src/ffi.rs\" must be a path like src/ffi, relative to the crate",
                "craft-extensions: workspace unsafe_code = \"deny\", must be \"forbid\"",
            ]
            .join("\n"))
        );
    }

    #[test]
    fn rows_wait_until_their_crate_or_modules_exist_and_text_mentions_do_not_count() {
        let lib = "#![forbid(unsafe_code)]\n// unsafe\n/* unsafe /* nested */ unsafe */\nconst A: &str = \"unsafe \\\" unsafe\";\nconst B: &str = r#\"unsafe \" unsafe\"#;\nconst C: char = '\"';\nfn f<'a>(x: &'a str) -> &'a str { x }\n";
        let policy = format!("{FFI_ROW}{}", FFI_ROW.replace("craft-ffi", "craft-later"));
        let root = tree(
            "pass",
            &policy,
            &[
                ("craft-extensions/crates/ffi/Cargo.toml", &manifest("craft-ffi", DENY)),
                ("craft-extensions/crates/ffi/src/lib.rs", lib),
                ("craft-extensions/crates/ffi/fuzz/Cargo.toml", &manifest("craft-ffi-fuzz", "")),
                ("craft-extensions/crates/ffi/fuzz/src/main.rs", "fn main() { unsafe {} }\n"),
            ],
        );
        assert_eq!(check(&root), Ok("unsafe-policy: 1 crates checked, 0 rows active, 2 rows waiting for their crate or modules".to_owned()));
    }

    #[test]
    fn the_checked_file_lists_every_unsafe_crate_at_deny_with_an_unbuilt_target() {
        let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../unsafe.toml")).unwrap();
        let policy: super::Policy = toml::from_str(&text).unwrap();
        let rows: Vec<String> =
            policy.rows.iter().map(|r| format!("{} {} {} {} {}", r.repo, r.name, r.modules.join(","), r.level, r.target)).collect();
        assert_eq!(
            rows,
            [
                "craft-extensions craft-ext-shm src/segment,src/arena,src/guest_mem deny Unbuilt",
                "../craft-libs craft-command src/sink/fs deny Unbuilt",
                "../craft-libs craft-gpu src/native,src/interop deny Unbuilt",
                "craft-extensions craft-ext-surface src/platform deny Unbuilt",
                "craft-extensions craft-ext-web src/engine deny Unbuilt",
                "craft-extensions craft-plugin-web src/cef deny Unbuilt",
                "craft-extensions craft-sandbox-launch src/os deny Unbuilt",
                "craft-extensions craft-ext-pshost src/ffi deny Unbuilt",
                "craft-extensions craft-ext-aehost src/ffi deny Unbuilt",
                "craft-extensions craft-ofx-bridge src/ffi deny Unbuilt",
                "craft-extensions craft-ext-uxpaddon src/ffi deny Unbuilt",
                "craft-extensions craft-native src/gl deny Unbuilt",
                "craft-extensions craft-plugin-bridge src/ffi deny Unbuilt",
                "craft-extensions craft-ext-wfp src/ffi deny Unbuilt",
                "craft-extensions craft-helper-svc src/ffi deny Unbuilt",
                "craft-extensions craft-guest src/abi,src/lib deny Unbuilt",
                "../craft-libs craft-win32 src/lib deny Unbuilt",
                "../craft-libs craft-ui-bench src/alloc deny Unbuilt",
                "../craft-libs craft-platform src/clipboard/backend deny Unbuilt",
            ]
        );
    }

    #[test]
    fn unsafe_lines_count_lines_across_strings_and_comments() {
        assert_eq!(unsafe_lines("/*\n*/\nlet s = \"a\nb\";\nunsafe { x }\nlet r#unsafe = 1;\n#[unsafe(no_mangle)]\n"), vec![5, 7]);
    }
}
