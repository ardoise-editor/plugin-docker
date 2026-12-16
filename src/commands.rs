//! The `docker` commands made from what the user chose: the arguments only,
//! so that they can be checked without an engine.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::engine::{name_arg, split_words};

pub fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| w.to_string()).collect()
}

/// A shell in a container: `bash` if it has one, else `sh`.
pub fn shell(container: &str, root: bool) -> Vec<String> {
    let mut args = words(&["exec", "-it"]);
    if root {
        args.extend(words(&["-u", "0"]));
    }
    args.extend(words(&[
        container,
        "sh",
        "-c",
        "command -v bash >/dev/null 2>&1 && exec bash || exec sh",
    ]));
    args
}

/// The fields and the boxes of a dialog.
#[derive(Debug, Clone, Default)]
pub struct Form {
    pub fields: BTreeMap<String, String>,
    pub flags: BTreeSet<String>,
}

impl Form {
    pub fn get(&self, id: &str) -> &str {
        self.fields.get(id).map_or("", |v| v.trim())
    }

    pub fn on(&self, id: &str) -> bool {
        self.flags.contains(id)
    }

    pub fn set(&mut self, id: &str, value: impl Into<String>) {
        self.fields.insert(id.to_string(), value.into());
    }

    pub fn flag(&mut self, id: &str, on: bool) {
        if on {
            self.flags.insert(id.to_string());
        } else {
            self.flags.remove(id);
        }
    }
}

/// `docker run` (or `create`) from the dialog of a new container.
pub fn run_container(form: &Form, create: bool) -> Result<Vec<String>, String> {
    let image = name_arg(form.get("image"))?.to_string();
    let mut args = words(&[if create { "create" } else { "run" }]);
    let interactive = form.on("interactive");
    if interactive {
        args.push("-it".into());
    } else if !create && form.on("detach") {
        args.push("-d".into());
    }
    if form.on("rm") {
        args.push("--rm".into());
    }
    if form.on("publish_all") {
        args.push("-P".into());
    }
    for (field, flag) in [
        ("name", "--name"),
        ("network", "--network"),
        ("restart", "--restart"),
        ("workdir", "--workdir"),
        ("user", "--user"),
    ] {
        let value = form.get(field);
        if !value.is_empty() {
            args.push(flag.into());
            args.push(name_arg(value)?.to_string());
        }
    }
    for (field, flag) in [("ports", "-p"), ("volumes", "-v"), ("env", "-e")] {
        for value in split_words(form.get(field))? {
            args.push(flag.into());
            args.push(value);
        }
    }
    let env_file = form.get("env_file");
    if !env_file.is_empty() {
        args.push("--env-file".into());
        args.push(env_file.to_string());
    }
    args.extend(split_words(form.get("options"))?);
    args.push(image);
    args.extend(split_words(form.get("command"))?);
    Ok(args)
}

/// `docker build` from its dialog.
pub fn build(form: &Form) -> Result<Vec<String>, String> {
    let mut args = words(&["build"]);
    let file = form.get("file");
    if !file.is_empty() {
        args.push("-f".into());
        args.push(file.to_string());
    }
    for tag in split_words(form.get("tag"))? {
        args.push("-t".into());
        args.push(tag);
    }
    let target = form.get("target");
    if !target.is_empty() {
        args.push("--target".into());
        args.push(name_arg(target)?.to_string());
    }
    let platform = form.get("platform");
    if !platform.is_empty() {
        args.push("--platform".into());
        args.push(name_arg(platform)?.to_string());
    }
    for value in split_words(form.get("build_args"))? {
        args.push("--build-arg".into());
        args.push(value);
    }
    let builder = form.get("builder");
    if !builder.is_empty() {
        args.push("--builder".into());
        args.push(name_arg(builder)?.to_string());
    }
    for (field, flag) in [
        ("secret", "--secret"),
        ("ssh", "--ssh"),
        ("cache_from", "--cache-from"),
        ("cache_to", "--cache-to"),
    ] {
        for value in split_words(form.get(field))? {
            args.push(flag.into());
            args.push(value);
        }
    }
    for (flag, on) in [
        ("--no-cache", form.on("no_cache")),
        ("--pull", form.on("pull")),
        ("--push", form.on("push")),
        ("--load", form.on("load")),
    ] {
        if on {
            args.push(flag.into());
        }
    }
    if form.on("push") && form.on("load") {
        return Err(rust_i18n::t!("docker.push_and_load").to_string());
    }
    if form.on("plain") {
        args.extend(words(&["--progress", "plain"]));
    }
    args.extend(split_words(form.get("options"))?);
    args.push(name_arg(form.get("context"))?.to_string());
    Ok(args)
}

/// A Compose project, or one of its services.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Compose {
    pub files: Vec<PathBuf>,
    /// The profiles to start (`--profile`).
    pub profiles: Vec<String>,
    pub project: Option<String>,
    pub dir: Option<PathBuf>,
    pub service: Option<String>,
}

impl Compose {
    /// The verbs `docker compose` has here, with what comes before them.
    pub fn args(&self, verb: &str) -> Option<Vec<String>> {
        let tail: &[&str] = match verb {
            "up" => &["up", "-d"],
            "upbuild" => &["up", "-d", "--build"],
            "recreate" => &["up", "-d", "--force-recreate"],
            "watch" => &["watch"],
            "upwatch" => &["up", "--build", "--watch"],
            "down" => &["down"],
            "downv" => &["down", "--volumes"],
            "downall" => &["down", "--volumes", "--rmi", "local", "--remove-orphans"],
            "start" => &["start"],
            "stop" => &["stop"],
            "restart" => &["restart"],
            "pause" => &["pause"],
            "unpause" => &["unpause"],
            "logs" => &["logs", "-f", "--tail", "500"],
            "pull" => &["pull"],
            "build" => &["build"],
            "ps" => &["ps", "-a"],
            "config" => &["config"],
            _ => return None,
        };
        let mut args = self.base();
        args.extend(words(tail));
        // `config` is about the whole file.
        if let Some(service) = self.service.as_ref().filter(|_| verb != "config") {
            args.push(service.clone());
        }
        Some(args)
    }

    /// `compose` with the project and its files. A project whose files are
    /// gone is still known by its name.
    pub fn base(&self) -> Vec<String> {
        let mut args = words(&["compose"]);
        for profile in &self.profiles {
            args.extend(words(&["--profile", profile]));
        }
        if let Some(project) = &self.project {
            args.extend(words(&["-p", project]));
        }
        if !self.files.is_empty() && self.files.iter().all(|f| f.is_file()) {
            if let Some(dir) = &self.dir {
                args.push("--project-directory".into());
                args.push(dir.to_string_lossy().into_owned());
            }
            for file in &self.files {
                args.push("-f".into());
                args.push(file.to_string_lossy().into_owned());
            }
        }
        args
    }
}

/// `docker update` from its dialog: only what was filled in changes.
pub fn update(form: &Form, container: &str) -> Result<Vec<String>, String> {
    let mut args = words(&["update"]);
    for (field, flag) in [
        ("restart", "--restart"),
        ("memory", "--memory"),
        ("memory_swap", "--memory-swap"),
        ("cpus", "--cpus"),
        ("pids_limit", "--pids-limit"),
    ] {
        let value = form.get(field);
        if !value.is_empty() {
            args.push(flag.into());
            args.push(name_arg(value)?.to_string());
        }
    }
    if args.len() == 1 {
        return Err(rust_i18n::t!("docker.nothing_to_update").to_string());
    }
    args.push(container.to_string());
    Ok(args)
}

/// `docker context create` from its dialog.
pub fn context_create(form: &Form) -> Result<Vec<String>, String> {
    let name = name_arg(form.get("name"))?;
    let host = form.get("host");
    let known = ["unix://", "ssh://", "tcp://", "npipe://", "fd://"];
    if !known.iter().any(|scheme| host.starts_with(scheme)) || host.chars().any(char::is_whitespace)
    {
        return Err(rust_i18n::t!("docker.bad_endpoint", name = host).to_string());
    }
    let mut args = words(&["context", "create", name, "--docker"]);
    args.push(format!("host={host}"));
    let description = form.get("description");
    if !description.is_empty() {
        args.push("--description".into());
        args.push(description.to_string());
    }
    Ok(args)
}

/// The boxes of the cleanup, in the order they run: containers first (they
/// hold the rest).
pub const CLEANUPS: &[&str] = &[
    "stopped",
    "dangling",
    "all_images",
    "networks",
    "anonymous_volumes",
    "all_volumes",
    "cache",
    "all_cache",
];

/// The `prune` commands of the boxes ticked. `until` (`24h`) spares what is
/// newer; the volumes have no such filter, so they are left out of it.
pub fn cleanup(form: &Form) -> Result<Vec<Vec<String>>, String> {
    let until = form.get("until");
    if !until.is_empty() {
        name_arg(until)?;
    }
    let filtered = |list: &[&str]| {
        let mut args = words(list);
        if !until.is_empty() {
            args.push("--filter".into());
            args.push(format!("until={until}"));
        }
        args
    };
    let mut commands = Vec::new();
    if form.on("stopped") {
        commands.push(filtered(&["container", "prune", "-f"]));
    }
    if form.on("all_images") {
        commands.push(filtered(&["image", "prune", "-f", "-a"]));
    } else if form.on("dangling") {
        commands.push(filtered(&["image", "prune", "-f"]));
    }
    if form.on("networks") {
        commands.push(filtered(&["network", "prune", "-f"]));
    }
    if form.on("all_volumes") {
        commands.push(words(&["volume", "prune", "-f", "-a"]));
    } else if form.on("anonymous_volumes") {
        commands.push(words(&["volume", "prune", "-f"]));
    }
    if form.on("all_cache") {
        commands.push(filtered(&["builder", "prune", "-f", "-a"]));
    } else if form.on("cache") {
        commands.push(filtered(&["builder", "prune", "-f"]));
    }
    Ok(commands)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(fields: &[(&str, &str)], flags: &[&str]) -> Form {
        let mut f = Form::default();
        for (k, v) in fields {
            f.set(k, *v);
        }
        for flag in flags {
            f.flag(flag, true);
        }
        f
    }

    #[test]
    fn a_new_container_takes_what_the_dialog_says() {
        let f = form(
            &[
                ("image", "nginx:1"),
                ("name", "web"),
                ("ports", "8080:80 443:443"),
                ("env", "A=1 \"B=two words\""),
                ("command", "nginx -g 'daemon off;'"),
            ],
            &["detach", "rm"],
        );
        assert_eq!(
            run_container(&f, false).unwrap().join("|"),
            "run|-d|--rm|--name|web|-p|8080:80|-p|443:443|-e|A=1|-e|B=two words|nginx:1|nginx|-g|daemon off;"
        );
        assert_eq!(run_container(&f, true).unwrap()[..2], ["create", "--rm"]);
        assert!(run_container(&form(&[("image", "--privileged")], &[]), false).is_err());
        assert!(run_container(&Form::default(), false).is_err());
        assert!(run_container(&form(&[("image", "a"), ("name", "-x")], &[]), false).is_err());
    }

    #[test]
    fn a_build_takes_its_context_last() {
        let f = form(
            &[
                ("file", "/p/Dockerfile"),
                ("tag", "a:1"),
                ("target", "prod"),
                ("context", "/p"),
            ],
            &["no_cache"],
        );
        assert_eq!(
            build(&f).unwrap(),
            [
                "build",
                "-f",
                "/p/Dockerfile",
                "-t",
                "a:1",
                "--target",
                "prod",
                "--no-cache",
                "/p"
            ]
        );
        assert!(build(&Form::default()).is_err());
    }

    #[test]
    fn a_build_may_name_its_builder_secrets_caches_and_where_it_goes() {
        let f = form(
            &[
                ("file", "/p/Dockerfile"),
                ("tag", "a:1"),
                ("context", "/p"),
                ("platform", "linux/amd64,linux/arm64"),
                ("builder", "multi"),
                ("secret", "id=npm,src=.npmrc"),
                ("ssh", "default"),
                ("cache_from", "type=registry,ref=a:cache"),
                ("cache_to", "type=inline"),
            ],
            &["push", "plain"],
        );
        assert_eq!(
            build(&f).unwrap().join("|"),
            "build|-f|/p/Dockerfile|-t|a:1|--platform|linux/amd64,linux/arm64|--builder|multi|--secret|id=npm,src=.npmrc|--ssh|default|--cache-from|type=registry,ref=a:cache|--cache-to|type=inline|--push|--progress|plain|/p"
        );
        let both = form(&[("context", "/p")], &["push", "load"]);
        assert!(build(&both).is_err());
        assert!(build(&form(&[("builder", "-x"), ("context", "/p")], &[])).is_err());
    }

    #[test]
    fn an_update_changes_only_what_was_filled_in() {
        let f = form(
            &[
                ("restart", "unless-stopped"),
                ("memory", "512m"),
                ("cpus", "1.5"),
            ],
            &[],
        );
        assert_eq!(
            update(&f, "web").unwrap().join("|"),
            "update|--restart|unless-stopped|--memory|512m|--cpus|1.5|web"
        );
        assert!(update(&Form::default(), "web").is_err());
        assert!(update(&form(&[("memory", "--x")], &[]), "web").is_err());
    }

    #[test]
    fn a_context_needs_a_name_and_an_endpoint_of_a_known_kind() {
        let f = form(
            &[
                ("name", "prod"),
                ("host", "ssh://me@server.example"),
                ("description", "The server"),
            ],
            &[],
        );
        assert_eq!(
            context_create(&f).unwrap().join("|"),
            "context|create|prod|--docker|host=ssh://me@server.example|--description|The server"
        );
        for (name, host) in [
            ("p", "server"),
            ("p", "ssh://a b"),
            ("-x", "tcp://h:1"),
            ("", "tcp://h:1"),
        ] {
            let f = form(&[("name", name), ("host", host)], &[]);
            assert!(context_create(&f).is_err(), "{name} {host}");
        }
    }

    #[test]
    fn profiles_and_watch_come_with_compose() {
        let c = Compose {
            profiles: vec!["debug".into(), "tools".into()],
            project: Some("p".into()),
            service: Some("web".into()),
            ..Compose::default()
        };
        assert_eq!(
            c.args("watch").unwrap().join("|"),
            "compose|--profile|debug|--profile|tools|-p|p|watch|web"
        );
        assert_eq!(
            c.args("upwatch").unwrap()[7..],
            ["up", "--build", "--watch", "web"]
        );
    }

    #[test]
    fn compose_is_told_the_project_its_files_and_the_service() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("compose.yml");
        std::fs::write(&file, "services:\n").unwrap();
        let mut c = Compose {
            files: vec![file.clone()],
            service: Some("web".into()),
            ..Compose::default()
        };
        let file_text = file.to_string_lossy().into_owned();
        assert_eq!(
            c.args("up").unwrap(),
            ["compose", "-f", &file_text, "up", "-d", "web"]
        );
        assert_eq!(c.args("config").unwrap().last().unwrap(), "config");
        assert!(c.args("nothing").is_none());
        c.project = Some("p".into());
        c.files = vec![PathBuf::from("/gone/compose.yml")];
        assert_eq!(
            c.args("stop").unwrap(),
            ["compose", "-p", "p", "stop", "web"]
        );
    }

    #[test]
    fn the_cleanup_runs_only_what_is_ticked_containers_first() {
        assert!(cleanup(&Form::default()).unwrap().is_empty());
        let f = form(
            &[("until", "24h")],
            &["cache", "anonymous_volumes", "dangling", "stopped"],
        );
        let lines: Vec<String> = cleanup(&f).unwrap().iter().map(|c| c.join(" ")).collect();
        assert_eq!(
            lines,
            [
                "container prune -f --filter until=24h",
                "image prune -f --filter until=24h",
                "volume prune -f",
                "builder prune -f --filter until=24h",
            ]
        );
        let all = form(&[], CLEANUPS);
        let lines: Vec<String> = cleanup(&all).unwrap().iter().map(|c| c.join(" ")).collect();
        assert_eq!(lines.len(), 5, "the wider box takes the narrower one in");
        assert!(lines.contains(&"volume prune -f -a".to_string()));
        assert!(cleanup(&form(&[("until", "-x")], &["stopped"])).is_err());
    }
}
