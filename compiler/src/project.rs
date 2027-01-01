//! Projects: `vant.toml`, dependencies, the lock file and module lookup.
use std::{fs, path::{Path, PathBuf}, process::Command};

#[derive(Clone, Debug)]
pub enum Source { Path(PathBuf), Git { url: String, rev: Option<String> } }
#[derive(Clone, Debug)]
pub struct Dep { pub name: String, pub src: Source, pub dir: PathBuf }
#[derive(Clone, Debug, Default)]
pub struct Project { pub root: PathBuf, pub name: String, pub version: String, pub deps: Vec<Dep>, pub gui: bool }

type Toml = Vec<(String, String, String)>;
/// The subset of TOML that manifests use: tables, `key = "text"` and inline tables.
pub fn toml(s: &str) -> Result<Toml, String> {
    let (mut t, mut out) = (String::new(), vec![]);
    for (i, l) in s.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') { continue }
        if let Some(x) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) { t = x.trim().into(); continue }
        let (k, v) = l.split_once('=').ok_or(format!("vant.toml line {}: expected `key = value`", i + 1))?;
        out.push((t.clone(), k.trim().into(), v.trim().into()));
    }
    Ok(out)
}
fn unq(s: &str) -> String { s.trim().trim_matches('"').into() }
fn inline(v: &str) -> Vec<(String, String)> { v.trim().trim_start_matches('{').trim_end_matches('}').split(',').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.trim().into(), unq(v))).collect() }

pub fn find_root(from: &Path) -> Option<PathBuf> { let mut d = Some(from); while let Some(x) = d { if x.join("vant.toml").is_file() { return Some(x.into()) } d = x.parent() } None }
fn home() -> PathBuf { std::env::var_os("VANT_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").or(std::env::var_os("HOME")).unwrap_or_default()).join(".vant")) }
fn git(args: &[&str], dir: Option<&Path>) -> Result<String, String> {
    let mut c = Command::new("git"); c.args(args); if let Some(d) = dir { c.current_dir(d); }
    let o = c.output().map_err(|e| format!("cannot run git: {e}"))?;
    if !o.status.success() { return Err(format!("git {} failed: {}", args[0], String::from_utf8_lossy(&o.stderr).trim())) }
    Ok(String::from_utf8_lossy(&o.stdout).trim().into())
}
impl Project {
    pub fn load(root: &Path) -> Result<Project, String> {
        let text = fs::read_to_string(root.join("vant.toml")).map_err(|e| format!("cannot read {}: {e}", root.join("vant.toml").display()))?;
        let mut p = Project { root: root.into(), name: "app".into(), version: "0.1.0".into(), ..Default::default() };
        let lock = fs::read_to_string(root.join("vant.lock")).ok().and_then(|s| toml(&s).ok()).unwrap_or_default();
        for (t, k, v) in toml(&text)? {
            match (t.as_str(), k.as_str()) {
                ("package", "name") => p.name = unq(&v), ("package", "version") => p.version = unq(&v), ("package", "window") => p.gui = v == "true", ("package", _) => {}
                ("deps", _) => {
                    let f = inline(&v); let g = |k: &str| f.iter().find(|x| x.0 == k).map(|x| x.1.clone());
                    let src = if let Some(d) = g("path") { Source::Path(root.join(d)) } else if let Some(u) = g("git") { Source::Git { url: u, rev: lock.iter().find(|l| l.1 == k).map(|l| unq(&l.2)).or(g("rev")) } } else { return Err(format!("dependency `{k}` needs `path` or `git`")) };
                    p.deps.push(Dep { name: k, dir: PathBuf::new(), src });
                }
                _ => return Err(format!("vant.toml: unknown setting `{k}` in [{t}]")),
            }
        }
        Ok(p)
    }
    /// Make every dependency available on disk. Git dependencies are cached and work offline afterwards.
    pub fn resolve(&mut self, update: bool) -> Result<(), String> {
        let mut lock = String::new();
        let mut i = 0;
        while i < self.deps.len() {
            let d = self.deps[i].clone();
            let dir = match &d.src {
                Source::Path(p) => { if !p.is_dir() { return Err(format!("dependency `{}` was not found at {}", d.name, p.display())) } p.clone() }
                Source::Git { url, rev } => {
                    let key: u64 = url.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
                    let repo = home().join("git").join(format!("{}-{key:016x}", d.name));
                    if !repo.is_dir() { fs::create_dir_all(repo.parent().unwrap()).map_err(|e| e.to_string())?; git(&["clone", "--quiet", "--", url, &repo.to_string_lossy()], None)?; } else if update { git(&["fetch", "--quiet", "origin"], Some(&repo))?; }
                    let want = if update { None } else { rev.clone() };
                    let want = match want { Some(r) => r, None => git(&["rev-parse", "origin/HEAD"], Some(&repo))? };
                    if want.starts_with('-') { return Err(format!("dependency `{}` has an invalid revision", d.name)) }
                    if git(&["rev-parse", "HEAD"], Some(&repo))? != want { if git(&["checkout", "--quiet", &want], Some(&repo)).is_err() { git(&["fetch", "--quiet", "origin"], Some(&repo))?; git(&["checkout", "--quiet", &want], Some(&repo))?; } }
                    let full = git(&["rev-parse", "HEAD"], Some(&repo))?;
                    lock += &format!("{} = \"{full}\"\n", d.name);
                    repo
                }
            };
            self.deps[i].dir = dir.clone();
            // Dependencies of dependencies share one flat list; the first mention of a name wins.
            if dir.join("vant.toml").is_file() { for x in Project::load(&dir)?.deps { if !self.deps.iter().any(|y| y.name == x.name) { self.deps.push(x) } } }
            i += 1;
        }
        let f = self.root.join("vant.lock");
        if !lock.is_empty() { let s = format!("# Exact versions of git dependencies. Commit this file.\n[lock]\n{lock}"); if fs::read_to_string(&f).ok().as_deref() != Some(&s) { fs::write(&f, s).map_err(|e| e.to_string())?; } }
        Ok(())
    }
    /// Find the file of a module path such as `geo.shapes`.
    pub fn module(&self, m: &str) -> Option<(String, String)> {
        let read = |p: PathBuf| fs::read_to_string(&p).ok().map(|t| (show_path(&p), t));
        let rel = m.replace('.', "/");
        if let Some(x) = read(self.root.join("src").join(&rel).with_extension("vant")) { return Some(x) }
        let (d, rest) = m.split_once('.').unwrap_or((m, "lib"));
        let d = self.deps.iter().find(|x| x.name == d)?;
        read(d.dir.join("src").join(rest.replace('.', "/")).with_extension("vant"))
    }
}
/// Paths are shown relative to the working directory, with forward slashes.
pub fn show_path(p: &Path) -> String {
    let p = std::env::current_dir().ok().and_then(|d| p.strip_prefix(d).ok().map(Path::to_path_buf)).unwrap_or(p.into());
    let s = p.to_string_lossy().replace('\\', "/"); s.strip_prefix("./").unwrap_or(&s).into()
}
pub fn create(dir: &Path, name: &str, lib: bool) -> Result<(), String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') { return Err("project names use letters, digits, `_` and `-`".into()) }
    if dir.join("vant.toml").exists() { return Err(format!("{} already contains a project", dir.display())) }
    let w = |f: &str, s: &str| -> Result<(), String> { let p = dir.join(f); fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?; if p.exists() { return Ok(()) } fs::write(p, s).map_err(|e| e.to_string()) };
    w("vant.toml", &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n\n[deps]\n"))?;
    if lib { w("src/lib.vant", "/// Add two numbers.\nfn add(a: int, b: int) -> int = a + b\n\ntest \"add\" {\n    assert add(2, 3) == 5\n}\n")? }
    else { w("src/main.vant", &format!("fn greeting(name: str) -> str = \"Hello, {{name}}!\"\n\nfn main() {{\n    print(greeting(\"{name}\"))\n}}\n\ntest \"greeting\" {{\n    assert greeting(\"Vant\") == \"Hello, Vant!\"\n}}\n"))? }
    w(".gitignore", "build/\n")
}
pub fn add(root: &Path, name: &str, kind: &str, val: &str) -> Result<(), String> {
    if !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') { return Err("dependency names are lower_snake, because they are module names".into()) }
    let f = root.join("vant.toml"); let mut s = fs::read_to_string(&f).map_err(|e| e.to_string())?;
    if Project::load(root)?.deps.iter().any(|d| d.name == name) { return Err(format!("`{name}` is already a dependency")) }
    let line = format!("{name} = {{ {kind} = \"{}\" }}\n", val.replace('\\', "/"));
    match s.find("[deps]") { Some(i) => { let j = s[i..].find('\n').map_or(s.len(), |j| i + j + 1); if j == s.len() && !s.ends_with('\n') { s.push('\n') } let j = j.min(s.len()).max(i + 6); let j = if s.is_char_boundary(j) { j } else { s.len() }; s.insert_str(j, &line) } None => { s += &format!("\n[deps]\n{line}") } }
    fs::write(f, s).map_err(|e| e.to_string())
}
pub fn remove(root: &Path, name: &str) -> Result<(), String> {
    let f = root.join("vant.toml"); let s = fs::read_to_string(&f).map_err(|e| e.to_string())?;
    let mut on = false; let mut hit = false;
    let out: Vec<&str> = s.lines().filter(|l| { if l.trim().starts_with('[') { on = l.trim() == "[deps]" } let m = on && l.split('=').next().is_some_and(|k| k.trim() == name); hit |= m; !m }).collect();
    if !hit { return Err(format!("`{name}` is not a dependency")) }
    fs::write(f, out.join("\n") + "\n").map_err(|e| e.to_string())
}
