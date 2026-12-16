//! What the plugin does beyond the lists and the basic verbs: the ports of
//! a container in the browser, the database containers, a scan of an image,
//! the profiles of Compose, the contexts and the builders, new files, going
//! to what a file defines, the dev container of a project, and the problems
//! of the Docker files shown in the editor.

use std::path::{Path, PathBuf};

use ardoise_plugin::lint::Diagnostic;
use rust_i18n::t;
use serde_json::Value;

use crate::actions::{confirm, open, open_dialog, switch_context, Object};
use crate::buildx;
use crate::commands::{self, words, Compose, Form};
use crate::ctx::Ctx;
use crate::db::{self, Dialect};
use crate::devcontainer::{self, Existing};
use crate::dockerfile::{self, Kind};
use crate::engine::{Container, DockerContext};
use crate::ports;
use crate::state::*;
use crate::{composefile, dockerlint, templates};

/// A word of the plugin, by a key made on the way.
fn word(key: &str) -> String {
    t!(key).into_owned()
}

// ── Containers ─────────────────────────────────────────────────────────

/// Where the engine of the context in use runs, as a browser says it.
pub fn engine_host(app: &App) -> String {
    let chosen = app.cli.context.as_deref();
    let endpoint = app
        .data
        .contexts
        .iter()
        .find(|c| match chosen {
            Some(name) => c.name == name,
            None => c.current,
        })
        .map(|c| c.docker_endpoint.as_str())
        .unwrap_or_default();
    ports::access_host(endpoint)
}

/// The ports of a container a browser can open: (host port, address).
pub fn web_ports(container: &Container, host: &str) -> Vec<(u16, String)> {
    ports::published(&container.ports)
        .into_iter()
        .filter(|p| p.web())
        .map(|p| (p.host_port, p.url(host)))
        .collect()
}

/// A verb of a container that is not one of the basic ones; false if it
/// is not one of these either.
pub fn container_verb(ctx: &Ctx, c: &Container, verb: &str) -> bool {
    let host = engine_host(&ctx.lock());
    if let Some(port) = verb.strip_prefix("open.") {
        match web_ports(c, &host)
            .into_iter()
            .find(|(p, _)| port == p.to_string())
        {
            Some((_, url)) => ctx.host.open_url(url),
            None => ctx.host.error(t!("docker.gone")),
        }
        return true;
    }
    match verb {
        "copy_url" => match web_ports(c, &host).first() {
            Some((_, url)) => {
                ctx.host.copy(url.clone());
                ctx.host.notify(t!("docker.url_copied", url = url.as_str()));
            }
            None => ctx.host.error(t!("docker.no_port")),
        },
        "changes" => open(ctx, &Object::Container(c.id.clone()), "changes"),
        "rename" => {
            let name = c.name.clone();
            open_dialog(ctx, DialogKind::Rename(c.id.clone()), |f| {
                f.set("name", name)
            });
        }
        "update" => open_dialog(ctx, DialogKind::Update(c.id.clone()), |_| {}),
        "export" => {
            if let Ok(Some(path)) = ctx.host.pick_save_path(format!("{}.tar", c.name)) {
                let path = path.to_string_lossy().into_owned();
                ctx.job(
                    format!("{} {}", t!("docker.export"), c.name),
                    vec![words(&["export", "-o", &path, &c.id])],
                );
            }
        }
        "db_url" | "db_env" | "db_shell" => database(ctx, c.clone(), verb.to_string()),
        _ => return false,
    }
    true
}

/// The database of a container, asked of its image and its variables.
fn database(ctx: &Ctx, container: Container, verb: String) {
    let (ctx, cli) = (ctx.clone(), ctx.cli());
    let host = engine_host(&ctx.lock());
    std::thread::spawn(move || {
        let done = || -> Result<(), String> {
            let dialect = Dialect::of_image(&container.image).ok_or_else(|| {
                t!("docker.db_unknown", image = container.image.as_str()).to_string()
            })?;
            let out = cli.run(&["container", "inspect", &container.id])?;
            let list: Vec<Value> = serde_json::from_str(&out).map_err(|e| e.to_string())?;
            let server = db::server(dialect, &db::env_of(list.first().unwrap_or(&Value::Null)));
            if verb == "db_shell" {
                let program = match dialect {
                    Dialect::Postgres => "psql",
                    Dialect::Mysql => "mysql",
                };
                ctx.console(
                    format!("{program} {}", container.name),
                    server.shell(&container.id),
                    None,
                );
                return Ok(());
            }
            let published = db::host_port(&container.ports, dialect.port())
                .ok_or_else(|| t!("docker.db_not_published", port = dialect.port()).to_string())?;
            if verb == "db_url" {
                ctx.host.copy(server.url(&host, published.host_port));
                ctx.host.notify(t!("docker.db_url_copied"));
                return Ok(());
            }
            let Some(path) = ctx
                .host
                .pick_save_path(".env".to_string())
                .map_err(|e| e.message)?
            else {
                return Ok(());
            };
            std::fs::write(&path, server.env_file(&host, published.host_port))
                .map_err(|e| e.to_string())?;
            ctx.host
                .notify(t!("docker.db_env_saved", path = path.display().to_string()));
            Ok(())
        };
        if let Err(e) = done() {
            ctx.host.error(e);
        }
    });
}

// ── Images ─────────────────────────────────────────────────────────────

/// Whether a program of this machine can be found.
pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .any(|dir| dir.join(program).is_file())
}

/// A scan of an image for known vulnerabilities, by Docker Scout, or by
/// Trivy when Scout is not there.
pub fn scan(ctx: &Ctx, reference: String) {
    let (ctx, cli) = (ctx.clone(), ctx.cli());
    std::thread::spawn(move || {
        let title = format!("{} {reference}", t!("docker.scan"));
        if cli.run(&["scout", "version"]).is_ok() {
            ctx.console_chain(
                title,
                vec![
                    words(&["scout", "quickview", &reference]),
                    words(&[
                        "scout",
                        "cves",
                        "--only-severity",
                        "critical,high",
                        &reference,
                    ]),
                ],
                None,
            );
        } else if on_path("trivy") {
            ctx.console_host(
                title,
                "trivy",
                words(&["image", "--severity", "HIGH,CRITICAL", &reference]),
                None,
            );
        } else {
            ctx.host.error(t!("docker.no_scanner"));
        }
    });
}

// ── Compose profiles ───────────────────────────────────────────────────

/// What a project is known by in the profiles kept: its first file, else
/// its name.
pub fn profile_key(compose: &Compose) -> String {
    compose
        .files
        .first()
        .map(|f| f.to_string_lossy().into_owned())
        .or_else(|| compose.project.clone())
        .unwrap_or_default()
}

/// The profiles chosen for a project are given to it.
pub fn with_profiles(ctx: &Ctx, mut compose: Compose) -> Compose {
    compose.profiles = ctx
        .lock()
        .profiles
        .get(&profile_key(&compose))
        .cloned()
        .unwrap_or_default();
    compose
}

pub fn save_profiles(app: &App) {
    if let Ok(json) = serde_json::to_string(&app.profiles) {
        let _ = std::fs::write(app.data_dir.join("profiles.json"), json);
    }
}

pub fn open_profiles(ctx: &Ctx, compose: Compose) {
    let chosen = ctx
        .lock()
        .profiles
        .get(&profile_key(&compose))
        .cloned()
        .unwrap_or_default();
    open_dialog(ctx, DialogKind::Profiles(compose.clone()), |form| {
        for profile in &chosen {
            form.flag(&format!("profile:{profile}"), true);
        }
    });
    let (ctx, cli) = (ctx.clone(), ctx.cli());
    std::thread::spawn(move || {
        let mut args = compose.base();
        args.extend(words(&["config", "--profiles"]));
        let dir = compose.dir.clone().or_else(|| {
            compose
                .files
                .first()
                .and_then(|f| f.parent())
                .map(Path::to_path_buf)
        });
        let asked = match &dir {
            Some(dir) if dir.is_dir() => cli.run_in(dir, &args),
            _ => cli.run(&args),
        };
        let found: Vec<String> = match asked {
            Ok(out) => out
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect(),
            // The project can't be read by Compose: its text says what it can.
            Err(_) => compose
                .files
                .iter()
                .filter_map(|f| std::fs::read_to_string(f).ok())
                .flat_map(|text| composefile::profiles(&text))
                .collect(),
        };
        let mut found = found;
        found.sort();
        found.dedup();
        if let Some(View::Dialog(dialog)) = ctx.lock().views.get_mut("dlg-profiles") {
            // What was chosen and is not offered stays to be edited.
            let others: Vec<&String> = chosen.iter().filter(|c| !found.contains(c)).collect();
            if !others.is_empty() {
                dialog.form.set(
                    "profiles",
                    others
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                for other in &others {
                    dialog.form.flag(&format!("profile:{other}"), false);
                }
            }
            dialog.choices = found;
        }
        ctx.draw_view("dlg-profiles");
    });
}

// ── Contexts and builders ──────────────────────────────────────────────

pub fn context_action(ctx: &Ctx, verb: &str, name: &str) {
    match verb {
        "use" => switch_context(ctx, name.to_string()),
        "remove" => {
            if !confirm(ctx, t!("docker.confirm_remove_context", name = name)) {
                return;
            }
            // The panel looks at another engine before this one is gone.
            if ctx.lock().cli.context.as_deref() == Some(name) {
                switch_context(ctx, "default".into());
            }
            ctx.job_global(
                format!("{} {name}", t!("docker.remove")),
                vec![words(&["context", "rm", name])],
            );
        }
        _ => {}
    }
}

pub fn can_remove_context(context: &DockerContext) -> bool {
    context.name != "default"
}

pub fn builder_action(ctx: &Ctx, verb: &str, name: &str) {
    let title = |key: &str| format!("{} {name}", t!(key));
    match verb {
        "use" => ctx.job(title("docker.use"), vec![words(&["buildx", "use", name])]),
        "inspect" => ctx.console(
            title("docker.inspect"),
            words(&["buildx", "inspect", "--bootstrap", name]),
            None,
        ),
        "prune" => {
            if confirm(ctx, t!("docker.confirm_builder_prune", name = name)) {
                ctx.job(
                    title("docker.cleanup"),
                    vec![words(&["buildx", "prune", "-f", "--builder", name])],
                );
            }
        }
        "remove" if confirm(ctx, t!("docker.confirm_remove", name = name)) => {
            ctx.job(title("docker.remove"), vec![words(&["buildx", "rm", name])]);
        }
        _ => {}
    }
    // The list changes with these.
    ctx.load_builders();
}

/// The dialog of a bake file; with its targets listed.
pub fn open_bake(ctx: &Ctx, file: Option<PathBuf>) {
    let file = file.or_else(|| {
        ctx.lock()
            .workspace
            .iter()
            .flat_map(|w| ["docker-bake.hcl", "docker-bake.json"].map(|n| w.join(n)))
            .find(|f| f.is_file())
    });
    let shown = file.clone().unwrap_or_default();
    open_dialog(ctx, DialogKind::Bake(shown.clone()), |form| {
        form.set("file", shown.to_string_lossy());
    });
    ctx.load_builders();
    load_targets(ctx);
}

/// The targets of the bake file typed in the dialog.
pub fn load_targets(ctx: &Ctx) {
    let id = "dlg-bake";
    let file = match ctx.lock().views.get(id) {
        Some(View::Dialog(d)) => d.form.get("file").to_string(),
        _ => return,
    };
    let (ctx, cli) = (ctx.clone(), ctx.cli());
    std::thread::spawn(move || {
        let path = PathBuf::from(&file);
        let listed = match path.parent().filter(|_| path.is_file()) {
            Some(dir) => cli
                .run_in(dir, &["buildx", "bake", "-f", &file, "--list=targets"])
                .map(|o| buildx::parse_targets(&o)),
            None => Err(t!("docker.no_bake_file").to_string()),
        };
        if let Some(View::Dialog(dialog)) = ctx.lock().views.get_mut(id) {
            match listed {
                Ok(targets) => {
                    dialog.choices = targets;
                    dialog.error.clear();
                }
                Err(e) => {
                    dialog.choices.clear();
                    dialog.error = e;
                }
            }
        }
        ctx.draw_view(id);
    });
}

// ── New files ──────────────────────────────────────────────────────────

/// The kinds of file the dialog makes, as its choices word them.
pub const NEW_KINDS: [&str; 4] = ["dockerfile", "compose", "ignore", "init"];

pub fn kind_label(kind: &str) -> String {
    word(&format!("docker.new_kind_{kind}"))
}

/// The kind of the choice made (its words), by id.
pub fn kind_of(label: &str) -> &'static str {
    NEW_KINDS
        .into_iter()
        .find(|k| kind_label(k) == label)
        .unwrap_or("dockerfile")
}

/// The models of a kind: (id, words).
pub fn models(kind: &str) -> Vec<(&'static str, String)> {
    let list: &[templates::Template] = match kind {
        "dockerfile" => templates::DOCKERFILES,
        "compose" => templates::COMPOSES,
        _ => &[],
    };
    list.iter()
        .map(|(id, _)| (*id, word(&format!("docker.tpl_{id}"))))
        .collect()
}

/// What a kind of file is called by default.
pub fn default_name(kind: &str) -> &'static str {
    match kind {
        "compose" => "compose.yaml",
        "ignore" => ".dockerignore",
        _ => "Dockerfile",
    }
}

pub fn open_new_file(ctx: &Ctx) {
    let folder = {
        let app = ctx.lock();
        app.file
            .as_ref()
            .and_then(|f| f.path.parent().map(Path::to_path_buf))
            .or_else(|| app.workspace.first().cloned())
    };
    open_dialog(ctx, DialogKind::NewFile, |form| {
        form.set("kind", kind_label("dockerfile"));
        if let Some((_, label)) = models("dockerfile").first() {
            form.set("template", label.clone());
        }
        if let Some(folder) = folder {
            form.set("folder", folder.to_string_lossy());
        }
    });
}

/// Makes the file the dialog describes (or runs `docker init`).
fn make_file(ctx: &Ctx, form: &Form) -> Result<(), String> {
    let kind = kind_of(form.get("kind"));
    let folder = PathBuf::from(form.get("folder"));
    if !folder.is_dir() {
        return Err(t!("docker.bad_folder", name = form.get("folder")).to_string());
    }
    if kind == "init" {
        ctx.console("docker init".into(), words(&["init"]), Some(&folder));
        return Ok(());
    }
    let name = match form.get("name") {
        "" => default_name(kind),
        name => name,
    };
    if name.contains(['/', '\\']) || name.starts_with('-') {
        return Err(t!("docker.bad_name", name = name).to_string());
    }
    let path = folder.join(name);
    if path.exists() {
        return Err(t!("docker.file_exists", path = path.display().to_string()).to_string());
    }
    let list = match kind {
        "compose" => templates::COMPOSES,
        "ignore" => templates::IGNORES,
        _ => templates::DOCKERFILES,
    };
    let picked = form.get("template");
    let text = models(kind)
        .into_iter()
        .find(|(_, label)| label == picked)
        .and_then(|(id, _)| list.iter().find(|(i, _)| *i == id))
        .or_else(|| list.first())
        .map(|(_, text)| *text)
        .unwrap_or_default();
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    ctx.host.open_file(&path, None).map_err(|e| e.message)?;
    Ok(())
}

// ── Going to what a file defines ───────────────────────────────────────

/// What a Docker file defines: (line from 0, what it is called).
pub fn definitions_of(path: &Path) -> Vec<(usize, String)> {
    let Some(kind) = dockerfile::kind(path) else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    match kind {
        Kind::Dockerfile => dockerlint::definitions(&text)
            .into_iter()
            .map(|d| {
                (
                    d.line,
                    format!("{} · {}", word(&format!("docker.def_{}", d.kind)), d.name),
                )
            })
            .collect(),
        Kind::Compose => composefile::definitions(&text)
            .into_iter()
            .map(|d| {
                (
                    d.line,
                    format!("{} · {}", word(&format!("docker.def_{}", d.kind)), d.name),
                )
            })
            .collect(),
        Kind::Bake => buildx::targets_in(&text)
            .into_iter()
            .map(|(line, name)| (line, format!("{} · {name}", t!("docker.def_target"))))
            .collect(),
        Kind::DevContainer => Vec::new(),
    }
}

pub fn open_goto(ctx: &Ctx, path: &Path) {
    let found = definitions_of(path);
    if found.is_empty() {
        ctx.host.error(t!("docker.nothing_defined"));
        return;
    }
    open_dialog(ctx, DialogKind::Goto(path.to_path_buf()), |_| {});
    if let Some(View::Dialog(dialog)) = ctx.lock().views.get_mut("dlg-goto") {
        dialog.choices = found
            .into_iter()
            .map(|(line, label)| format!("{line}\t{label}"))
            .collect();
    }
    ctx.draw_view("dlg-goto");
}

// ── The dev container of the project ───────────────────────────────────

/// Reads the configuration of the first folder that has one.
pub fn refresh_dev(ctx: &Ctx) {
    let folders = ctx.lock().workspace.clone();
    let found = folders
        .iter()
        .find_map(|root| devcontainer::find(root))
        .map(|path| {
            std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|text| devcontainer::parse(&text, &path))
        });
    ctx.lock().dev = found;
    ctx.draw_panel();
}

/// Whether the container of a configuration exists, and runs.
pub fn dev_state(app: &App, config: &devcontainer::Config) -> Existing {
    let root = config.root.to_string_lossy();
    let found = app.data.containers.iter().find(|c| match &config.compose {
        Some((_, service)) => c.project == config.project() && &c.service == service,
        None => c.dev == root || c.name == config.container(),
    });
    match found {
        Some(c) if c.running() => Existing::Running,
        Some(_) => Existing::Stopped,
        None => Existing::No,
    }
}

pub fn dev_action(ctx: &Ctx, verb: &str) {
    let config = match ctx.lock().dev.clone() {
        Some(Ok(config)) => config,
        Some(Err(e)) => return ctx.host.error(t!("docker.dev_invalid", error = e)),
        None => return ctx.host.error(t!("docker.no_dev")),
    };
    let existing = dev_state(&ctx.lock(), &config);
    let title = |key: &str| format!("{} {}", t!(key), config.name);
    match verb {
        "up" | "rebuild" => {
            let fresh = verb == "rebuild";
            // `initializeCommand` runs on this machine, with what the file
            // of the project says: nothing runs unless it is read first.
            if !config.initialize.is_empty() {
                let lines: Vec<String> = config
                    .initialize
                    .iter()
                    .map(|c| match c {
                        devcontainer::Command::Shell(line) => line.clone(),
                        devcontainer::Command::Program(words) => words.join(" "),
                    })
                    .collect();
                if !confirm(
                    ctx,
                    t!("docker.dev_confirm_host", commands = lines.join("\n")),
                ) {
                    return;
                }
            }
            if !config.left_out().is_empty() && on_path("devcontainer") {
                ctx.console_host(
                    title("docker.dev_up"),
                    "devcontainer",
                    devcontainer::cli_up(&config, fresh)[1..].to_vec(),
                    Some(&config.root),
                );
                return;
            }
            if !config.left_out().is_empty() {
                ctx.host.notify(t!(
                    "docker.dev_features_left_out",
                    names = config.left_out().join(", ")
                ));
            }
            match devcontainer::up(&config, existing, fresh) {
                Ok(steps) => {
                    let script = devcontainer::script(&ctx.cli(), &steps);
                    ctx.console_script(title("docker.dev_up"), &script, Some(&config.root));
                }
                Err(e) => ctx.host.error(e),
            }
        }
        "shell" => {
            if existing == Existing::Running {
                ctx.console(
                    title("docker.shell"),
                    devcontainer::shell(&config),
                    Some(&config.root),
                );
            } else {
                ctx.host.error(t!("docker.dev_not_running"));
            }
        }
        "stop" | "remove" => {
            if existing == Existing::No {
                return ctx.host.error(t!("docker.dev_not_running"));
            }
            let remove = verb == "remove";
            if remove
                && !confirm(
                    ctx,
                    t!("docker.confirm_remove", name = config.name.as_str()),
                )
            {
                return;
            }
            ctx.job(
                title(if remove {
                    "docker.remove"
                } else {
                    "docker.stop"
                }),
                vec![devcontainer::stop(&config, remove)],
            );
        }
        "open" => {
            if let Err(e) = ctx.host.open_file(&config.path, None) {
                ctx.host.error(e.message);
            }
        }
        _ => {}
    }
}

// ── The problems of the Docker files ───────────────────────────────────

/// Says to the editor what is wrong in a file (that is saved): at once what
/// its text shows, then what `docker compose config` finds.
pub fn diagnose(ctx: &Ctx, path: &Path, kind: Kind) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let folder = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let own: Vec<Diagnostic> = match kind {
        Kind::Dockerfile => dockerlint::lint(&text),
        Kind::Compose => composefile::lint(&text, &folder),
        Kind::DevContainer => devcontainer_problem(&text).into_iter().collect(),
        Kind::Bake => Vec::new(),
    };
    ctx.host.publish_diagnostics(path, own.clone());
    keep_problems(ctx, path, &own);
    if kind != Kind::Compose {
        return;
    }
    let (ctx, cli, path) = (ctx.clone(), ctx.cli(), path.to_path_buf());
    std::thread::spawn(move || {
        let compose = crate::actions::compose_file(&path, None);
        let mut args = compose.base();
        args.extend(words(&["config", "-q"]));
        if let Err(error) = cli.run_in(&folder, &args) {
            // Found since: the file is not the one that was read.
            if let Some(problem) = composefile::config_problem(&error, &text) {
                let mut all = own;
                all.push(problem);
                all.sort_by_key(|d| (d.line, d.col));
                ctx.host.publish_diagnostics(&path, all.clone());
                keep_problems(&ctx, &path, &all);
            }
        }
    });
}

/// What the panel says of the problems of a file.
fn keep_problems(ctx: &Ctx, path: &Path, found: &[Diagnostic]) {
    let list = found
        .iter()
        .filter(|d| d.severity >= ardoise_plugin::lint::Severity::Warning)
        .map(|d| Problem {
            line: d.line + 1,
            message: d.message.clone(),
            error: d.severity == ardoise_plugin::lint::Severity::Error,
        })
        .collect();
    ctx.lock().problems.insert(path.to_path_buf(), list);
    ctx.draw_panel();
}

/// Asks Compose whether a file is valid, and says so.
pub fn check(ctx: &Ctx, path: &Path) {
    let (ctx, cli, path) = (ctx.clone(), ctx.cli(), path.to_path_buf());
    std::thread::spawn(move || {
        let compose = crate::actions::compose_file(&path, None);
        let mut args = compose.base();
        args.extend(words(&["config", "-q"]));
        let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        match cli.run_in(&dir, &args) {
            Ok(_) => ctx.host.notify(t!("docker.compose_valid")),
            Err(e) => ctx.host.error(e),
        }
    });
}

/// A `devcontainer.json` that can't be read, where it says so.
fn devcontainer_problem(text: &str) -> Option<Diagnostic> {
    let error = serde_json::from_str::<Value>(&devcontainer::strip_jsonc(text)).err()?;
    let line = error.line().saturating_sub(1);
    let width = text.lines().nth(line).map_or(0, str::len);
    Some(Diagnostic {
        line,
        col: error.column().saturating_sub(1).min(width),
        end_line: line,
        end_col: width,
        severity: ardoise_plugin::lint::Severity::Error,
        message: error.to_string(),
        code: Some("json".into()),
        source: "Dev Container".into(),
        fixes: Vec::new(),
    })
}

// ── What the dialogs of this file do ───────────────────────────────────

/// The main button of the dialogs that are made here. `None`: not one of
/// them.
pub fn submit(
    ctx: &Ctx,
    id: &str,
    action: &str,
    kind: &DialogKind,
    form: &Form,
) -> Option<Result<bool, String>> {
    let done = |result: Result<(), String>| Some(result.map(|()| true));
    match kind {
        DialogKind::Rename(container) => {
            let name = match crate::engine::name_arg(form.get("name")) {
                Ok(name) => name.to_string(),
                Err(e) => return Some(Err(e)),
            };
            ctx.job(
                format!("{} {name}", t!("docker.rename")),
                vec![words(&["rename", container, &name])],
            );
            Some(Ok(true))
        }
        DialogKind::Update(container) => done(commands::update(form, container).map(|args| {
            ctx.job(t!("docker.update").to_string(), vec![args]);
        })),
        DialogKind::Profiles(compose) => {
            let mut chosen: Vec<String> = form
                .flags
                .iter()
                .filter_map(|f| f.strip_prefix("profile:"))
                .map(str::to_string)
                .collect();
            chosen.extend(form.get("profiles").split_whitespace().map(str::to_string));
            chosen.sort();
            chosen.dedup();
            if let Some(bad) = chosen.iter().find(|p| p.starts_with('-')) {
                return Some(Err(t!("docker.bad_name", name = bad.as_str()).to_string()));
            }
            let mut app = ctx.lock();
            let key = profile_key(compose);
            if chosen.is_empty() {
                app.profiles.remove(&key);
            } else {
                app.profiles.insert(key, chosen.clone());
            }
            save_profiles(&app);
            drop(app);
            ctx.host.notify(if chosen.is_empty() {
                t!("docker.profiles_none").to_string()
            } else {
                t!("docker.profiles_set", names = chosen.join(", ")).to_string()
            });
            Some(Ok(true))
        }
        DialogKind::Context => done(commands::context_create(form).map(|args| {
            let name = form.get("name");
            ctx.job_global(format!("{} {name}", t!("docker.new_context")), vec![args]);
        })),
        DialogKind::Builder => done(buildx::create(form).map(|args| {
            ctx.job(
                format!("{} {}", t!("docker.new_builder"), form.get("name")),
                vec![args],
            );
            ctx.load_builders();
        })),
        DialogKind::Bake(file) => done((|| {
            let args = buildx::bake(form)?;
            let dir = PathBuf::from(form.get("file"))
                .parent()
                .map(Path::to_path_buf)
                .or_else(|| file.parent().map(Path::to_path_buf));
            ctx.console(
                format!("bake {}", form.get("target")),
                args,
                dir.as_deref().filter(|d| d.is_dir()),
            );
            Ok(())
        })()),
        DialogKind::NewFile => done(make_file(ctx, form)),
        DialogKind::Goto(_) => {
            let _ = (id, action);
            Some(Ok(false))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kinds_of_new_files_are_found_by_their_words() {
        for kind in NEW_KINDS {
            assert_eq!(kind_of(&kind_label(kind)), kind);
        }
        assert_eq!(kind_of("anything else"), "dockerfile");
        assert_eq!(models("dockerfile").len(), templates::DOCKERFILES.len());
        assert_eq!(models("compose").len(), templates::COMPOSES.len());
        assert!(models("init").is_empty());
        assert_eq!(default_name("compose"), "compose.yaml");
    }

    #[test]
    fn the_ports_to_open_come_with_the_host_of_the_engine() {
        let c = Container {
            ports: "0.0.0.0:8080->80/tcp, 0.0.0.0:8443->443/tcp, 0.0.0.0:53->53/udp".into(),
            ..Container::default()
        };
        assert_eq!(
            web_ports(&c, "box.example"),
            [
                (8080, "http://box.example:8080".to_string()),
                (8443, "https://box.example:8443".into())
            ]
        );
        let mut app = App::new();
        app.data.contexts = vec![
            DockerContext {
                name: "default".into(),
                current: true,
                docker_endpoint: "unix:///var/run/docker.sock".into(),
                ..DockerContext::default()
            },
            DockerContext {
                name: "prod".into(),
                docker_endpoint: "ssh://me@prod.example".into(),
                ..DockerContext::default()
            },
        ];
        assert_eq!(engine_host(&app), "localhost");
        app.cli.context = Some("prod".into());
        assert_eq!(engine_host(&app), "prod.example");
    }

    #[test]
    fn a_project_is_known_by_its_first_file_for_its_profiles() {
        let by_file = Compose {
            files: vec!["/a/compose.yml".into(), "/a/over.yml".into()],
            project: Some("a".into()),
            ..Compose::default()
        };
        assert_eq!(profile_key(&by_file), "/a/compose.yml");
        let by_name = Compose {
            project: Some("shop".into()),
            ..Compose::default()
        };
        assert_eq!(profile_key(&by_name), "shop");
    }

    #[test]
    fn a_dev_container_is_found_among_the_containers() {
        let config = devcontainer::parse(
            "{\"image\": \"alpine:3\"}",
            Path::new("/w/shop/.devcontainer.json"),
        )
        .unwrap();
        let mut app = App::new();
        assert_eq!(dev_state(&app, &config), Existing::No);
        app.data.containers.push(Container {
            name: "other".into(),
            dev: "/w/shop".into(),
            state: "exited".into(),
            ..Container::default()
        });
        assert_eq!(dev_state(&app, &config), Existing::Stopped);
        app.data.containers[0].state = "running".into();
        assert_eq!(dev_state(&app, &config), Existing::Running);
    }

    #[test]
    fn a_dev_container_that_is_not_json_is_told_at_its_line() {
        let found = devcontainer_problem("{\n  \"image\": \"x\",\n  \"name\" \"y\"\n}").unwrap();
        assert_eq!(found.line, 2);
        assert!(devcontainer_problem("{ // c\n \"image\": \"x\", }").is_none());
    }

    #[test]
    fn a_program_is_found_on_the_path() {
        assert!(on_path("sh"));
        assert!(!on_path("ardoise-no-such-program"));
    }
}
