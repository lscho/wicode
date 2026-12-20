//! A small literal grammar for public dependency downloads. Never pass the
//! incoming command line to a network-enabled shell, even after a low verdict.
use super::*;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

#[derive(Clone, PartialEq)]
pub(super) struct Download {
    pub(super) script: String,
    target: Target,
}

#[derive(Clone, PartialEq)]
enum Target {
    New(PathBuf),
    Wheels,
    Status,
    Node {
        pnpm: bool,
        clean: bool,
        named: bool,
    },
}

static PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:@[a-z0-9][a-z0-9._-]*/)?[a-z0-9][a-z0-9._-]*(?:@(?:latest|[~^]?[0-9][a-zA-Z0-9._+-]*))?$").unwrap()
});
static WHEEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9._-]*(?:==[0-9][a-zA-Z0-9._+-]*)?$").unwrap()
});

impl Download {
    pub(super) fn parse(command: &str) -> Option<Self> {
        if command.contains(['\n', '\r']) {
            return None;
        }
        // Permit whole-token quotes only. The reconstructed script contains
        // only validated literals and app-owned flags.
        let words = command
            .split_ascii_whitespace()
            .map(|raw| {
                let word = ['"', '\'']
                    .into_iter()
                    .find_map(|q| raw.strip_prefix(q)?.strip_suffix(q))
                    .unwrap_or(raw);
                if matches!(word, "%{http_code}" | r"%{http_code}\n") {
                    return Some(word);
                }
                (!word.is_empty()
                    && word
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"/:._-@=+~^".contains(&b)))
                .then_some(word)
            })
            .collect::<Option<Vec<_>>>()?;
        match words.as_slice() {
            [name @ ("curl" | "wget"), args @ ..] => Self::asset(*name == "curl", args),
            [
                name @ ("npm" | "pnpm"),
                op @ ("i" | "install" | "add" | "ci"),
                args @ ..,
            ] => Self::node(*name == "pnpm", op, args),
            ["pip" | "pip3", op @ ("download" | "install"), args @ ..]
            | [
                "python" | "python3",
                "-m",
                "pip",
                op @ ("download" | "install"),
                args @ ..,
            ] => Self::python(op, args),
            _ => None,
        }
    }

    fn asset(curl: bool, args: &[&str]) -> Option<Self> {
        let (mut url, mut output, mut timeout) = (None, None, None);
        let mut status_only = false;
        let mut it = args.iter().copied();
        while let Some(arg) = it.next() {
            match arg {
                "-o" | "--output" if curl && output.is_none() => output = Some(it.next()?),
                "-O" | "--output-document" if !curl && output.is_none() => {
                    output = Some(it.next()?)
                }
                "--max-time" if curl && timeout.is_none() => {
                    timeout = Some(it.next()?.parse::<u16>().ok()?.clamp(1, 300))
                }
                "-w" | "--write-out" if curl && !status_only => {
                    if !matches!(it.next()?, "%{http_code}" | r"%{http_code}\n") {
                        return None;
                    }
                    status_only = true;
                }
                "-q" | "--quiet" if !curl => {}
                "--silent" | "--fail" | "--show-error" | "--location" | "--create-dirs" if curl => {
                }
                flag if curl
                    && flag.strip_prefix('-').is_some_and(|s| {
                        !s.is_empty() && s.chars().all(|c| "fsSL".contains(c))
                    }) => {}
                s if s.starts_with("https://") && url.is_none() => url = Some(s),
                _ => return None,
            }
        }
        let url = url?;
        let (host, resource) = url.strip_prefix("https://")?.split_once('/')?;
        if !matches!(
            host,
            "cdn.jsdelivr.net"
                | "unpkg.com"
                | "cdnjs.cloudflare.com"
                | "registry.npmjs.org"
                | "files.pythonhosted.org"
        ) || resource
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
        {
            return None;
        }
        let file = output?;
        if status_only {
            let seconds = timeout.unwrap_or(15);
            return (file == "/dev/null").then(|| Self {
                script: format!("/usr/bin/curl -q -sS --proto =https --max-time {seconds} --max-filesize 67108864 --output /dev/null --write-out '%{{http_code}}\\n' '{url}'"),
                target: Target::Status,
            });
        }
        let path = destination(file)?;
        if !matches!(
            path.extension()?.to_str()?,
            "js" | "mjs" | "css" | "map" | "wasm" | "woff" | "woff2" | "whl" | "tgz" | "zip"
        ) {
            return None;
        }
        // Do not follow a redirect to a different host, send credentials,
        // read ~/.curlrc, or replace an existing file.
        let seconds = timeout.unwrap_or(90);
        let script = format!(
            "/usr/bin/curl -q -fsSL --proto =https --max-redirs 0 --max-time {seconds} --max-filesize 67108864 --create-dirs --remove-on-error --output '{file}' '{url}'"
        );
        Some(Self {
            script,
            target: Target::New(path),
        })
    }

    fn node(pnpm: bool, op: &str, args: &[&str]) -> Option<Self> {
        let mut names = Vec::new();
        let mut flags = Vec::new();
        for &arg in args {
            match arg {
                "--ignore-scripts" | "--no-fund" | "--no-audit" => {}
                "-D" | "--save-dev" | "-E" | "--save-exact" | "--save" => flags.push(arg),
                "--no-save" | "--no-package-lock" | "--package-lock-only" if !pnpm => {
                    flags.push(arg)
                }
                "--frozen-lockfile" if pnpm => flags.push(arg),
                package if PACKAGE.is_match(package) => names.push(package),
                _ => return None,
            }
        }
        let named = !names.is_empty();
        let clean = op == "ci";
        if (clean && (named || pnpm)) || (op == "add" && !named) || names.len() > 32 {
            return None;
        }
        let base = if pnpm {
            if named {
                "pnpm add --ignore-pnpmfile --config.manage-package-manager-versions=false"
            } else {
                "pnpm install --ignore-pnpmfile --config.manage-package-manager-versions=false"
            }
        } else if clean {
            "npm ci --prefix . --no-fund --no-audit"
        } else {
            "npm install --prefix . --no-fund --no-audit"
        };
        let mut script = format!("{base} --ignore-scripts --registry=https://registry.npmjs.org/");
        for token in flags.into_iter().chain(names) {
            script.push_str(&format!(" '{token}'"));
        }
        Some(Self {
            script,
            target: Target::Node { pnpm, clean, named },
        })
    }

    fn python(op: &str, args: &[&str]) -> Option<Self> {
        let mut it = args.iter().copied();
        let (mut dir, mut packages) = (None, Vec::new());
        while let Some(arg) = it.next() {
            match arg {
                "-d" | "--dest" if op == "download" && dir.is_none() => dir = Some(it.next()?),
                "-t" | "--target" if op == "install" && dir.is_none() => dir = Some(it.next()?),
                "--no-deps" | "--no-cache-dir" => packages.push(arg),
                package if WHEEL.is_match(package) => packages.push(package),
                _ => return None,
            }
        }
        if !packages.iter().any(|s| !s.starts_with('-')) || packages.len() > 32 {
            return None;
        }
        let mut script = format!(
            "python3 -I -m pip --isolated --disable-pip-version-check {op} --only-binary=:all: --index-url https://pypi.org/simple"
        );
        let target = if let Some(dir) = dir {
            let flag = if op == "install" {
                "--target"
            } else {
                "--dest"
            };
            script.push_str(&format!(" {flag} '{dir}'"));
            Target::New(destination(dir)?)
        } else if op == "download" {
            Target::Wheels
        } else {
            return None;
        };
        script.push(' ');
        script.push_str(&packages.join(" "));
        Some(Self { script, target })
    }

    pub(super) fn inspect(
        &self,
        files: &Files,
        dir: &Path,
        revisions: &mut Vec<[u8; 32]>,
    ) -> Result<Json, CommandReview> {
        let mut packages = BTreeMap::new();
        match &self.target {
            Target::New(path) => {
                let dest = dir.join(path);
                if files.check_write_path(&dest).is_err()
                    || !missing(&files.root.join(&dest))
                    || files.buffers.contains_key(&files.root.join(&dest))
                {
                    return Err(CommandReview::Destructive);
                }
            }
            Target::Wheels | Target::Status => {}
            Target::Node { pnpm, clean, named } => {
                packages = node_inputs(files, dir, *pnpm, *clean, *named, revisions)
                    .ok_or(CommandReview::Uncertain)?;
            }
        }
        Ok(Json::object([
            ("restricted_command", Json::String(self.script.clone())),
            ("dependencies", Json::Object(packages)),
        ]))
    }
}

fn destination(file: &str) -> Option<PathBuf> {
    let path = files::relative(file).ok()?;
    (!file.starts_with('-')
        && !file.contains([':', '=', '%'])
        && path != Path::new(".")
        && inspection::normal(&path)
        && !reviewer::sensitive(file))
    .then_some(path)
}

fn missing(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

fn node_inputs(
    files: &Files,
    dir: &Path,
    pnpm: bool,
    clean: bool,
    named: bool,
    revisions: &mut Vec<[u8; 32]>,
) -> Option<BTreeMap<String, Json>> {
    let cwd = files.root.join(dir);
    for parent in cwd.ancestors().take_while(|p| p.starts_with(&files.root)) {
        for name in [
            ".npmrc",
            ".pnpmfile.cjs",
            ".pnpmfile.mjs",
            "pnpm-workspace.yaml",
            "npm-shrinkwrap.json",
            "yarn.lock",
        ] {
            if !missing(&parent.join(name)) {
                return None;
            }
        }
    }
    let modules = dir.join("node_modules");
    files.check_write_path(&modules).ok()?;
    if clean && !missing(&files.root.join(modules)) {
        return None;
    }
    let mut deps = BTreeMap::new();
    for name in [
        "package.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "node_modules/.package-lock.json",
    ] {
        let path = dir.join(name);
        if missing(&files.root.join(&path)) {
            if (name == "package.json" && !named) || (name == "package-lock.json" && clean) {
                return None;
            }
            continue;
        }
        if !(project_asset(files, &path)
            || name == "node_modules/.package-lock.json" && files.check_write_path(&path).is_ok())
        {
            return None;
        }
        let bytes = files.image_bytes(&path).ok()?;
        let text = std::str::from_utf8(&bytes).ok()?;
        revisions.push(
            Sha256::new()
                .chain_update(name)
                .chain_update([0])
                .chain_update(&bytes)
                .finalize()
                .into(),
        );
        if name == "package.json" {
            let pkg = Json::parse(text)?;
            let object = pkg.as_object()?;
            if [
                "workspaces",
                "overrides",
                "resolutions",
                "pnpm",
                "devEngines",
            ]
            .iter()
            .any(|key| object.contains_key(*key))
                || (pnpm && object.contains_key("packageManager"))
            {
                return None;
            }
            for key in [
                "dependencies",
                "devDependencies",
                "optionalDependencies",
                "peerDependencies",
            ] {
                if let Some(values) = object.get(key) {
                    for (name, value) in values.as_object()? {
                        let version = value.as_str()?;
                        if !PACKAGE.is_match(name)
                            || reviewer::sensitive(name)
                            || reviewer::sensitive(version)
                            || version.is_empty()
                            || !version
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b".^~* -+|<=>".contains(&b))
                        {
                            return None;
                        }
                    }
                    deps.insert(key.to_owned(), values.clone());
                }
            }
        } else if !public_lock(name, text) {
            return None;
        }
    }
    (Json::Object(deps.clone()).compact().len() <= 8192).then_some(deps)
}

fn public_lock(name: &str, text: &str) -> bool {
    // npm includes non-fetchable funding links in otherwise public locks.
    // Validate actual package locators, including JSON-escaped values.
    if name.ends_with(".json") {
        return Json::parse(text).is_some_and(|doc| public_json(&doc));
    }
    let stripped = text.replace("https://registry.npmjs.org/", "");
    ![
        "\\",
        "://",
        "git+",
        "git@",
        "file:",
        "link:",
        "workspace:",
        "tarball:",
        "patch:",
        "../",
    ]
    .iter()
    .any(|s| stripped.contains(s))
}

fn public_json(value: &Json) -> bool {
    match value {
        Json::Array(list) => list.iter().all(public_json),
        Json::Object(map) => map.iter().all(|(key, value)| match key.as_str() {
            "funding" => true,
            "resolved" => value
                .as_str()
                .is_some_and(|s| s.starts_with("https://registry.npmjs.org/") && !s.contains("..")),
            "link" => value.as_bool() == Some(false),
            _ => public_json(value),
        }),
        Json::String(s) => ![
            "\\",
            "://",
            "git+",
            "git@",
            "file:",
            "link:",
            "workspace:",
            "../",
        ]
        .iter()
        .any(|part| s.contains(part)),
        _ => true,
    }
}

#[cfg(test)]
mod tests;
