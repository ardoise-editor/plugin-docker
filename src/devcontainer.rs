//! Dev Containers: the `devcontainer.json` of a project, read, and the
//! `docker` commands that bring the container up, open a shell in it, stop
//! it or make it again.
//!
//! The plugin does itself what an image, a Dockerfile or a compose file
//! asks (mounts, ports, variables, the commands run after the creation).
//! The *features* of a configuration are fetched and installed by the
//! `devcontainer` command of the Dev Containers project: when it is on the
//! machine it is given the whole `up`; else they are told to be left out.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::engine::{quote, split_words, Cli};

/// A command to run: a line for a shell, or the words of a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Shell(String),
    Program(Vec<String>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Build {
    pub dockerfile: String,
    pub context: String,
    pub args: Vec<(String, String)>,
    pub target: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// The `devcontainer.json`.
    pub path: PathBuf,
    /// The folder of the project: what is mounted in the container.
    pub root: PathBuf,
    pub name: String,
    pub image: String,
    pub build: Option<Build>,
    /// A compose project: its files (made absolute) and the service.
    pub compose: Option<(Vec<PathBuf>, String)>,
    pub run_services: Vec<String>,
    pub workspace_folder: String,
    pub workspace_mount: String,
    pub mounts: Vec<String>,
    pub forward_ports: Vec<String>,
    pub container_env: Vec<(String, String)>,
    pub remote_env: Vec<(String, String)>,
    pub remote_user: String,
    pub container_user: String,
    pub run_args: Vec<String>,
    pub features: Vec<String>,
    pub initialize: Vec<Command>,
    pub on_create: Vec<Command>,
    pub post_create: Vec<Command>,
    pub post_start: Vec<Command>,
    pub override_command: bool,
}

/// The text of a JSON file with comments and trailing commas (what the
/// editors that made the format read) as plain JSON. The lines stay where
/// they were.
pub fn strip_jsonc(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    // First the comments.
    let mut bare = String::with_capacity(text.len());
    let (mut i, mut in_string) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            bare.push(c);
            if c == '\\' && i + 1 < chars.len() {
                bare.push(chars[i + 1]);
                i += 1;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            bare.push(c);
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                if chars[i] == '\n' {
                    bare.push('\n');
                }
                i += 1;
            }
            i += 2;
            continue;
        } else {
            bare.push(c);
        }
        i += 1;
    }
    // Then a comma before a closing bracket.
    let chars: Vec<char> = bare.chars().collect();
    let mut out = String::with_capacity(bare.len());
    let mut in_string = false;
    for (i, &c) in chars.iter().enumerate() {
        if in_string {
            out.push(c);
            // A quote after an even number of backslashes ends the string.
            if c == '"' {
                let slashes = chars[..i].iter().rev().take_while(|c| **c == '\\').count();
                if slashes % 2 == 0 {
                    in_string = false;
                }
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            ',' => {
                let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
                if !matches!(next, Some('}' | ']')) {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Where the configuration of a project is: `.devcontainer/devcontainer.json`,
/// `.devcontainer.json`, or one folder down in `.devcontainer/`.
pub fn find(folder: &Path) -> Option<PathBuf> {
    let first = folder.join(".devcontainer").join("devcontainer.json");
    if first.is_file() {
        return Some(first);
    }
    let second = folder.join(".devcontainer.json");
    if second.is_file() {
        return Some(second);
    }
    let mut folders: Vec<PathBuf> = std::fs::read_dir(folder.join(".devcontainer"))
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path().join("devcontainer.json"))
        .filter(|p| p.is_file())
        .collect();
    folders.sort();
    folders.into_iter().next()
}

/// Whether a file is a `devcontainer.json`.
pub fn is_config(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "devcontainer.json" || n == ".devcontainer.json")
}

/// The project a configuration belongs to: the folder that holds
/// `.devcontainer`, or the one beside `.devcontainer.json`.
pub fn root_of(config: &Path) -> PathBuf {
    let dir = config.parent().unwrap_or(Path::new("."));
    if config
        .file_name()
        .is_some_and(|n| n == ".devcontainer.json")
    {
        return dir.to_path_buf();
    }
    // `.devcontainer/devcontainer.json` or `.devcontainer/name/devcontainer.json`.
    dir.ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == ".devcontainer"))
        .and_then(Path::parent)
        .unwrap_or(dir)
        .to_path_buf()
}

fn field(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

fn pairs(value: &Value, key: &str) -> Vec<(String, String)> {
    value[key]
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(k, v)| {
                    let v = match v {
                        Value::String(s) => s.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    (k.clone(), v)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    match &value[key] {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a
            .iter()
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A lifecycle command: a string, the words of a program, or an object of
/// named ones (run one after the other here).
fn commands(value: &Value, key: &str) -> Vec<Command> {
    fn one(v: &Value) -> Vec<Command> {
        match v {
            Value::String(s) if !s.trim().is_empty() => vec![Command::Shell(s.clone())],
            Value::Array(a) => {
                let words: Vec<String> = a
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                if words.is_empty() {
                    Vec::new()
                } else {
                    vec![Command::Program(words)]
                }
            }
            Value::Object(map) => map.values().flat_map(one).collect(),
            _ => Vec::new(),
        }
    }
    one(&value[key])
}

/// What a variable of a configuration stands for.
pub fn substitute(text: &str, root: &Path, workspace: &str) -> String {
    let base = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &rest[start + 2..start + end];
        let value = match name {
            "localWorkspaceFolder" => root.to_string_lossy().into_owned(),
            "localWorkspaceFolderBasename" => base.clone(),
            "containerWorkspaceFolder" => workspace.to_string(),
            "containerWorkspaceFolderBasename" => {
                workspace.rsplit('/').next().unwrap_or_default().to_string()
            }
            other => match other.strip_prefix("localEnv:") {
                Some(var) => {
                    let (var, default) = var.split_once(':').unwrap_or((var, ""));
                    std::env::var(var).unwrap_or_else(|_| default.to_string())
                }
                // What only the container knows is left as written.
                None => rest[start..start + end + 1].to_string(),
            },
        };
        out.push_str(&value);
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

pub fn parse(text: &str, path: &Path) -> Result<Config, String> {
    let json: Value = serde_json::from_str(&strip_jsonc(text)).map_err(|e| e.to_string())?;
    if !json.is_object() {
        return Err("not an object".into());
    }
    let root = root_of(path);
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let base = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".into());
    let workspace = match field(&json, "workspaceFolder") {
        w if !w.is_empty() => substitute(&w, &root, &format!("/workspaces/{base}")),
        _ => format!("/workspaces/{base}"),
    };
    let sub = |s: String| substitute(&s, &root, &workspace);
    let mut config = Config {
        path: path.to_path_buf(),
        root: root.clone(),
        name: match field(&json, "name") {
            n if n.is_empty() => base.clone(),
            n => n,
        },
        image: field(&json, "image"),
        workspace_folder: workspace.clone(),
        workspace_mount: sub(field(&json, "workspaceMount")),
        forward_ports: json["forwardPorts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|p| p.as_str().map_or_else(|| p.to_string(), str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        container_env: pairs(&json, "containerEnv")
            .into_iter()
            .map(|(k, v)| (k, sub(v)))
            .collect(),
        remote_env: pairs(&json, "remoteEnv")
            .into_iter()
            .map(|(k, v)| (k, sub(v)))
            .collect(),
        remote_user: field(&json, "remoteUser"),
        container_user: field(&json, "containerUser"),
        run_args: strings(&json, "runArgs").into_iter().map(sub).collect(),
        features: json["features"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default(),
        initialize: commands(&json, "initializeCommand"),
        on_create: commands(&json, "onCreateCommand"),
        post_create: commands(&json, "postCreateCommand"),
        post_start: commands(&json, "postStartCommand"),
        override_command: json["overrideCommand"].as_bool().unwrap_or(true),
        ..Config::default()
    };
    config.mounts = json["mounts"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| match m {
                    Value::String(s) => Some(sub(s.clone())),
                    Value::Object(o) => {
                        let part = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or_default();
                        Some(sub(format!(
                            "type={},source={},target={}",
                            part("type"),
                            part("source"),
                            part("target")
                        )))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(build) = json.get("build").filter(|b| b.is_object()) {
        config.build = Some(Build {
            dockerfile: field(build, "dockerfile"),
            context: match field(build, "context") {
                c if c.is_empty() => ".".into(),
                c => c,
            },
            args: pairs(build, "args"),
            target: field(build, "target"),
        });
    } else if !field(&json, "dockerFile").is_empty() {
        config.build = Some(Build {
            dockerfile: field(&json, "dockerFile"),
            context: match field(&json, "context") {
                c if c.is_empty() => ".".into(),
                c => c,
            },
            ..Build::default()
        });
    }
    let files = strings(&json, "dockerComposeFile");
    if !files.is_empty() {
        let service = field(&json, "service");
        if service.is_empty() {
            return Err("dockerComposeFile needs a service".into());
        }
        config.compose = Some((files.iter().map(|f| dir.join(f)).collect(), service));
        config.run_services = strings(&json, "runServices");
    } else if config.image.is_empty() && config.build.is_none() {
        return Err("nothing to start from: image, build or dockerComposeFile".into());
    }
    Ok(config)
}

impl Config {
    /// The name of the container: the one `runArgs` gives it, else one made
    /// of the folder.
    pub fn container(&self) -> String {
        let words: Vec<String> = self
            .run_args
            .iter()
            .flat_map(|a| split_words(a).unwrap_or_default())
            .collect();
        words
            .iter()
            .enumerate()
            .find_map(|(i, w)| match w.strip_prefix("--name") {
                Some("") => words.get(i + 1).cloned(),
                Some(rest) => rest.strip_prefix('=').map(str::to_string),
                None => None,
            })
            .unwrap_or_else(|| format!("ardoise-dev-{}", slug(&self.root)))
    }

    /// The image the plugin builds.
    pub fn image_name(&self) -> String {
        format!("ardoise-dev-{}:latest", slug(&self.root))
    }

    /// The Compose project of a compose-based configuration, as the
    /// Dev Containers project names it.
    pub fn project(&self) -> String {
        format!("{}_devcontainer", slug(&self.root).replace('-', "_"))
    }

    /// The label the Dev Containers project puts on its containers.
    pub fn label(&self) -> String {
        format!("devcontainer.local_folder={}", self.root.display())
    }

    /// The user the commands and shells run as.
    pub fn user(&self) -> &str {
        if self.remote_user.is_empty() {
            &self.container_user
        } else {
            &self.remote_user
        }
    }

    /// The programs a start needs that the plugin leaves to others.
    pub fn left_out(&self) -> &[String] {
        &self.features
    }
}

fn slug(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let clean = clean.trim_matches('-').to_string();
    if clean.is_empty() {
        "project".into()
    } else {
        clean
    }
}

/// A step of a start: a `docker` command, or a line for the shell of this
/// machine (`initializeCommand`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Docker(Vec<String>),
    Host(String),
}

/// The script of steps, each if the one before went well.
pub fn script(cli: &Cli, steps: &[Step]) -> String {
    steps
        .iter()
        .map(|step| match step {
            Step::Host(line) => format!("( {line} )"),
            Step::Docker(args) => {
                let quoted: Vec<String> = cli.args(args).iter().map(|a| quote(a)).collect();
                format!("docker {}", quoted.join(" "))
            }
        })
        .collect::<Vec<_>>()
        .join(" && ")
}

fn run_in(config: &Config, container: Option<&str>, command: &Command) -> Step {
    let mut args = vec!["exec".to_string()];
    let mut inside = Vec::new();
    if !config.user().is_empty() {
        inside.extend(["-u".to_string(), config.user().to_string()]);
    }
    inside.extend(["-w".to_string(), config.workspace_folder.clone()]);
    for (k, v) in &config.remote_env {
        inside.extend(["-e".to_string(), format!("{k}={v}")]);
    }
    let program: Vec<String> = match command {
        Command::Shell(line) => vec!["sh".into(), "-c".into(), line.clone()],
        Command::Program(words) => words.clone(),
    };
    match (&config.compose, container) {
        (Some((files, service)), _) => {
            args = compose_base(config, files);
            args.push("exec".into());
            args.push("-T".into());
            args.extend(inside);
            args.push(service.clone());
        }
        (None, Some(name)) => {
            args.extend(inside);
            args.push(name.to_string());
        }
        (None, None) => {}
    }
    args.extend(program);
    Step::Docker(args)
}

fn compose_base(config: &Config, files: &[PathBuf]) -> Vec<String> {
    let mut args = vec!["compose".to_string(), "-p".into(), config.project()];
    for file in files {
        args.push("-f".into());
        args.push(file.to_string_lossy().into_owned());
    }
    args
}

/// What the state of the container is when a start is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    No,
    Stopped,
    Running,
}

/// The steps that bring the container up. `fresh` makes it again (and
/// builds without the cache).
pub fn up(config: &Config, existing: Existing, fresh: bool) -> Result<Vec<Step>, String> {
    let mut steps: Vec<Step> = config
        .initialize
        .iter()
        .map(|c| match c {
            Command::Shell(line) => Step::Host(line.clone()),
            Command::Program(words) => {
                Step::Host(words.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" "))
            }
        })
        .collect();
    let created = fresh || existing == Existing::No;
    let container = config.container();

    if let Some((files, service)) = &config.compose {
        let mut args = compose_base(config, files);
        args.extend(["up".into(), "-d".into()]);
        if fresh {
            args.extend(["--build".into(), "--force-recreate".into()]);
        }
        args.push(service.clone());
        args.extend(config.run_services.iter().cloned());
        steps.push(Step::Docker(args));
        for c in config
            .on_create
            .iter()
            .chain(&config.post_create)
            .filter(|_| created)
        {
            steps.push(run_in(config, None, c));
        }
        for c in &config.post_start {
            steps.push(run_in(config, None, c));
        }
        return Ok(steps);
    }

    if existing != Existing::No && fresh {
        steps.push(Step::Docker(vec![
            "rm".into(),
            "-f".into(),
            container.clone(),
        ]));
    }
    if created {
        let image = match &config.build {
            Some(build) => {
                let dir = config.path.parent().unwrap_or(Path::new("."));
                let dockerfile = if build.dockerfile.is_empty() {
                    dir.join("Dockerfile")
                } else {
                    dir.join(&build.dockerfile)
                };
                let mut args = vec!["build".to_string()];
                if fresh {
                    args.push("--no-cache".into());
                }
                args.extend(["-t".into(), config.image_name(), "-f".into()]);
                args.push(dockerfile.to_string_lossy().into_owned());
                for (k, v) in &build.args {
                    args.extend(["--build-arg".into(), format!("{k}={v}")]);
                }
                if !build.target.is_empty() {
                    args.extend(["--target".into(), build.target.clone()]);
                }
                args.push(dir.join(&build.context).to_string_lossy().into_owned());
                steps.push(Step::Docker(args));
                config.image_name()
            }
            None => config.image.clone(),
        };
        let mut run: Vec<String> = ["run", "-d"].map(String::from).to_vec();
        // `runArgs` may name it: then it is that name, given there.
        if !config.run_args.iter().any(|a| a.contains("--name")) {
            run.extend(["--name".into(), container.clone()]);
        }
        run.extend(["--label".into(), config.label()]);
        run.extend(["--label".into(), "dev.ardoise.devcontainer=1".into()]);
        if config.workspace_mount.is_empty() {
            run.extend([
                "--mount".into(),
                format!(
                    "type=bind,source={},target={}",
                    config.root.display(),
                    config.workspace_folder
                ),
            ]);
        } else {
            run.extend(["--mount".into(), config.workspace_mount.clone()]);
        }
        run.extend(["-w".into(), config.workspace_folder.clone()]);
        if !config.container_user.is_empty() {
            run.extend(["-u".into(), config.container_user.clone()]);
        }
        for (k, v) in &config.container_env {
            run.extend(["-e".into(), format!("{k}={v}")]);
        }
        for mount in &config.mounts {
            run.extend(["--mount".into(), mount.clone()]);
        }
        for port in &config.forward_ports {
            // `3000` or `db:5432`: only the ports of this container are published.
            if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() {
                run.extend(["-p".into(), format!("127.0.0.1:{port}:{port}")]);
            }
        }
        for arg in &config.run_args {
            for word in split_words(arg)? {
                run.push(word);
            }
        }
        if config.override_command {
            run.extend([
                "--entrypoint".into(),
                "/bin/sh".into(),
                image,
                "-c".into(),
                "trap 'exit 0' TERM; while sleep 1 & wait $!; do :; done".into(),
            ]);
        } else {
            run.push(image);
        }
        steps.push(Step::Docker(run));
    } else if existing == Existing::Stopped {
        steps.push(Step::Docker(vec!["start".into(), container.clone()]));
    }
    for c in config
        .on_create
        .iter()
        .chain(&config.post_create)
        .filter(|_| created)
    {
        steps.push(run_in(config, Some(&container), c));
    }
    for c in &config.post_start {
        steps.push(run_in(config, Some(&container), c));
    }
    Ok(steps)
}

/// The command that opens a shell in the container.
pub fn shell(config: &Config) -> Vec<String> {
    let mut args = vec!["exec".to_string(), "-it".into()];
    let mut inside = Vec::new();
    if !config.user().is_empty() {
        inside.extend(["-u".to_string(), config.user().to_string()]);
    }
    inside.extend(["-w".to_string(), config.workspace_folder.clone()]);
    let program = [
        "sh",
        "-c",
        "command -v bash >/dev/null 2>&1 && exec bash || exec sh",
    ]
    .map(String::from);
    match &config.compose {
        Some((files, service)) => {
            args = compose_base(config, files);
            args.push("exec".into());
            args.extend(inside);
            args.push(service.clone());
        }
        None => {
            args.extend(inside);
            args.push(config.container());
        }
    }
    args.extend(program);
    args
}

/// Stops the container; with `remove`, takes it away.
pub fn stop(config: &Config, remove: bool) -> Vec<String> {
    match &config.compose {
        Some((files, _)) => {
            let mut args = compose_base(config, files);
            args.push(if remove { "down" } else { "stop" }.into());
            args
        }
        None if remove => vec!["rm".into(), "-f".into(), config.container()],
        None => vec!["stop".into(), config.container()],
    }
}

/// The line the `devcontainer` command of the Dev Containers project is
/// given to do the whole `up`.
pub fn cli_up(config: &Config, fresh: bool) -> Vec<String> {
    let mut args = vec![
        "devcontainer".to_string(),
        "up".into(),
        "--workspace-folder".into(),
        config.root.to_string_lossy().into_owned(),
        "--config".into(),
        config.path.to_string_lossy().into_owned(),
    ];
    if fresh {
        args.extend([
            "--remove-existing-container".into(),
            "--build-no-cache".into(),
        ]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{
        // The project
        "name": "Shop",
        "build": { "dockerfile": "Dockerfile", "context": "..", "args": { "NODE": "22" }, "target": "dev" },
        "forwardPorts": [3000, "db:5432"],
        "containerEnv": { "A": "1", "WS": "${containerWorkspaceFolder}" },
        "remoteUser": "node",
        "mounts": [ "source=cache,target=/cache,type=volume", { "type": "bind", "source": "${localEnv:HOME_X:/tmp}", "target": "/h" }, ],
        "runArgs": ["--cap-add=SYS_PTRACE", "--memory 1g"],
        "features": { "ghcr.io/devcontainers/features/git:1": {} },
        /* lifecycle */
        "initializeCommand": "echo host",
        "postCreateCommand": { "deps": "npm ci", "hooks": ["git", "config", "x"] },
        "postStartCommand": "echo started",
    }"#;

    fn config() -> Config {
        parse(
            JSON,
            Path::new("/work/shop/.devcontainer/devcontainer.json"),
        )
        .unwrap()
    }

    #[test]
    fn comments_and_trailing_commas_are_read() {
        let plain =
            strip_jsonc("{ \"a\": \"x // not a comment\", // c\n \"b\": [1, 2,], /* z\n */ }");
        let value: Value = serde_json::from_str(&plain).unwrap();
        assert_eq!(value["a"], "x // not a comment");
        assert_eq!(value["b"], serde_json::json!([1, 2]));
        // The lines stay where they were.
        assert_eq!(plain.matches('\n').count(), 2);
    }

    #[test]
    fn the_project_is_the_folder_with_the_devcontainer_folder() {
        for (path, root) in [
            ("/w/p/.devcontainer/devcontainer.json", "/w/p"),
            ("/w/p/.devcontainer.json", "/w/p"),
            ("/w/p/.devcontainer/node/devcontainer.json", "/w/p"),
        ] {
            assert_eq!(root_of(Path::new(path)), Path::new(root), "{path}");
        }
        assert!(is_config(Path::new("/a/devcontainer.json")));
        assert!(!is_config(Path::new("/a/other.json")));
    }

    #[test]
    fn a_configuration_is_read() {
        let c = config();
        assert_eq!(c.name, "Shop");
        assert_eq!(c.root, Path::new("/work/shop"));
        assert_eq!(c.workspace_folder, "/workspaces/shop");
        assert_eq!(c.build.as_ref().unwrap().target, "dev");
        assert_eq!(c.forward_ports, ["3000", "db:5432"]);
        assert_eq!(
            c.container_env[1],
            ("WS".to_string(), "/workspaces/shop".to_string())
        );
        assert_eq!(c.mounts[1], "type=bind,source=/tmp,target=/h");
        assert_eq!(c.features, ["ghcr.io/devcontainers/features/git:1"]);
        assert_eq!(c.post_create.len(), 2);
        assert_eq!(
            c.post_create[1],
            Command::Program(vec!["git".into(), "config".into(), "x".into()])
        );
        assert_eq!(c.initialize, [Command::Shell("echo host".into())]);
        assert_eq!(c.user(), "node");
        assert_eq!(c.container(), "ardoise-dev-shop");
    }

    #[test]
    fn a_configuration_needs_something_to_start_from() {
        let path = Path::new("/w/p/.devcontainer.json");
        assert!(parse("{\"name\": \"x\"}", path).is_err());
        assert!(parse("[1]", path).is_err());
        assert!(parse("{\"image\": ", path).is_err());
        assert!(parse("{\"dockerComposeFile\": \"c.yml\"}", path).is_err());
        assert!(parse("{\"image\": \"alpine:3\"}", path).is_ok());
    }

    #[test]
    fn variables_stand_for_what_they_name() {
        let root = Path::new("/w/My App");
        assert_eq!(
            substitute(
                "${localWorkspaceFolderBasename}:${localWorkspaceFolder}:${containerEnv:X}",
                root,
                "/ws"
            ),
            "My App:/w/My App:${containerEnv:X}"
        );
        assert_eq!(
            substitute("${localEnv:ARDOISE_NOT_SET_HERE:fallback}", root, "/ws"),
            "fallback"
        );
        assert_eq!(substitute("open ${", root, "/ws"), "open ${");
    }

    #[test]
    fn the_first_start_builds_runs_and_runs_the_commands_after() {
        let c = config();
        let steps = up(&c, Existing::No, false).unwrap();
        let docker: Vec<String> = steps
            .iter()
            .map(|s| match s {
                Step::Docker(a) => format!("docker {}", a.join(" ")),
                Step::Host(h) => format!("host {h}"),
            })
            .collect();
        assert_eq!(docker[0], "host echo host");
        assert_eq!(
            docker[1],
            "docker build -t ardoise-dev-shop:latest -f /work/shop/.devcontainer/Dockerfile --build-arg NODE=22 --target dev /work/shop/.devcontainer/.."
        );
        let run = &docker[2];
        for part in [
            "run -d --name ardoise-dev-shop",
            "--label devcontainer.local_folder=/work/shop",
            "--mount type=bind,source=/work/shop,target=/workspaces/shop",
            "-w /workspaces/shop",
            "-e A=1",
            "--mount source=cache,target=/cache,type=volume",
            "-p 127.0.0.1:3000:3000",
            "--cap-add=SYS_PTRACE --memory 1g",
            "--entrypoint /bin/sh ardoise-dev-shop:latest -c",
        ] {
            assert!(run.contains(part), "{part} in {run}");
        }
        assert!(!run.contains("5432"), "only the ports of this container");
        assert_eq!(
            docker[3],
            "docker exec -u node -w /workspaces/shop ardoise-dev-shop sh -c npm ci"
        );
        assert_eq!(
            docker[4],
            "docker exec -u node -w /workspaces/shop ardoise-dev-shop git config x"
        );
        assert_eq!(
            docker[5],
            "docker exec -u node -w /workspaces/shop ardoise-dev-shop sh -c echo started"
        );
        assert_eq!(docker.len(), 6);
    }

    #[test]
    fn a_container_already_there_is_started_not_made_again() {
        let c = config();
        let started = up(&c, Existing::Stopped, false).unwrap();
        let text = format!("{started:?}");
        assert!(
            text.contains("\"start\"") && !text.contains("\"build\"") && !text.contains("\"run\"")
        );
        // Only what runs at each start.
        assert!(text.contains("echo started") && !text.contains("npm ci"));
        let running = up(&c, Existing::Running, false).unwrap();
        assert!(!format!("{running:?}").contains("\"start\""));
        let fresh = up(&c, Existing::Running, true).unwrap();
        let text = format!("{fresh:?}");
        assert!(text.contains("\"rm\"") && text.contains("--no-cache") && text.contains("npm ci"));
    }

    #[test]
    fn a_compose_configuration_goes_through_compose() {
        let json = r#"{"dockerComposeFile": ["../compose.yml"], "service": "app", "workspaceFolder": "/code", "runServices": ["db"], "postCreateCommand": "make"}"#;
        let c = parse(json, Path::new("/w/p/.devcontainer/devcontainer.json")).unwrap();
        let steps = up(&c, Existing::No, false).unwrap();
        let first = match &steps[0] {
            Step::Docker(a) => a.join(" "),
            _ => panic!(),
        };
        assert_eq!(
            first,
            "compose -p p_devcontainer -f /w/p/.devcontainer/../compose.yml up -d app db"
        );
        let last = match &steps[1] {
            Step::Docker(a) => a.join(" "),
            _ => panic!(),
        };
        assert_eq!(
            last,
            "compose -p p_devcontainer -f /w/p/.devcontainer/../compose.yml exec -T -w /code app sh -c make"
        );
        assert_eq!(
            stop(&c, false)[3..],
            ["-f", "/w/p/.devcontainer/../compose.yml", "stop"]
        );
        assert_eq!(
            *shell(&c).last().unwrap(),
            "command -v bash >/dev/null 2>&1 && exec bash || exec sh"
        );
    }

    #[test]
    fn a_shell_and_a_stop_name_the_container() {
        let c = config();
        let shell = shell(&c);
        assert_eq!(
            shell[..6],
            ["exec", "-it", "-u", "node", "-w", "/workspaces/shop"]
        );
        assert_eq!(shell[6], "ardoise-dev-shop");
        assert_eq!(stop(&c, false), ["stop", "ardoise-dev-shop"]);
        assert_eq!(stop(&c, true), ["rm", "-f", "ardoise-dev-shop"]);
        assert!(cli_up(&c, true).contains(&"--remove-existing-container".to_string()));
    }

    #[test]
    fn the_script_quotes_the_docker_steps_and_not_the_host_ones() {
        let cli = Cli {
            context: Some("remote".into()),
        };
        let steps = [
            Step::Host("echo a b".into()),
            Step::Docker(vec!["run".into(), "it's".into()]),
        ];
        assert_eq!(
            script(&cli, &steps),
            "( echo a b ) && docker '--context' 'remote' 'run' 'it'\\''s'"
        );
    }

    #[test]
    fn the_configuration_is_found_where_the_project_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        assert!(find(dir.path()).is_none());
        std::fs::write(dir.path().join(".devcontainer.json"), "{}").unwrap();
        assert_eq!(
            find(dir.path()),
            Some(dir.path().join(".devcontainer.json"))
        );
        std::fs::create_dir_all(dir.path().join(".devcontainer/b")).unwrap();
        std::fs::write(dir.path().join(".devcontainer/b/devcontainer.json"), "{}").unwrap();
        assert_eq!(
            find(dir.path()),
            Some(dir.path().join(".devcontainer.json"))
        );
        std::fs::remove_file(dir.path().join(".devcontainer.json")).unwrap();
        assert_eq!(
            find(dir.path()),
            Some(dir.path().join(".devcontainer/b/devcontainer.json"))
        );
        std::fs::write(dir.path().join(".devcontainer/devcontainer.json"), "{}").unwrap();
        assert_eq!(
            find(dir.path()),
            Some(dir.path().join(".devcontainer/devcontainer.json"))
        );
    }

    #[test]
    fn the_name_given_in_run_args_is_the_one_used() {
        let path = Path::new("/w/shop/.devcontainer.json");
        let named = parse(
            "{\"image\": \"alpine:3\", \"runArgs\": [\"--name\", \"mine\", \"--init\"]}",
            path,
        )
        .unwrap();
        assert_eq!(named.container(), "mine");
        let steps = up(&named, Existing::No, false).unwrap();
        let Step::Docker(run) = steps.last().unwrap() else {
            panic!("a docker step")
        };
        assert_eq!(run.iter().filter(|a| *a == "--name").count(), 1);
        let eq = parse("{\"image\": \"a\", \"runArgs\": [\"--name=other\"]}", path).unwrap();
        assert_eq!(eq.container(), "other");
        let plain = parse("{\"image\": \"a\"}", path).unwrap();
        assert!(plain.container().starts_with("ardoise-dev-"));
    }
}
