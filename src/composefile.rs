//! What can be known of a compose file from its text alone, as it is typed
//! (and so, maybe, not valid): where the cursor is in the YAML, what may be
//! written there, the services, networks and volumes it defines, and the
//! mistakes that are plain without running `docker compose`.
//!
//! Compose files are YAML written as blocks, one key a line: this reads
//! them by their indentation, as `dockerfile::services` does, and leaves
//! what is cleverer (anchors, flow style) to `docker compose config`.

use std::collections::BTreeSet;
use std::path::Path;

use ardoise_plugin::lint::{Diagnostic, Edit, Fix, Severity};
use ardoise_plugin::protocol::{CompletionItem, Completions};
use rust_i18n::t;

// ── Lines ──────────────────────────────────────────────────────────────

/// One line of the file, read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row<'a> {
    line: usize,
    /// The column of the `-` or of the key.
    indent: usize,
    dash: bool,
    /// The column the key (or the value of an item) starts at.
    at: usize,
    key: Option<&'a str>,
    /// What follows the colon (or the dash), without its comment.
    value: &'a str,
}

/// Without a comment: ` #` starts one outside quotes.
fn uncommented(text: &str) -> &str {
    let mut quote = None;
    let mut before = ' ';
    for (i, c) in text.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' && before.is_whitespace() => return text[..i].trim_end(),
            None => {}
        }
        before = c;
    }
    text.trim_end()
}

/// The key a text starts with, and what follows its colon.
fn split_key(text: &str) -> Option<(&str, &str)> {
    let first = text.chars().next()?;
    if matches!(first, '"' | '\'') {
        let close = text[1..].find(first)? + 1;
        let rest = text[close + 1..].strip_prefix(':')?;
        if !(rest.is_empty() || rest.starts_with(' ')) {
            return None;
        }
        return Some((&text[1..close], rest.trim_start()));
    }
    if matches!(
        first,
        '[' | '{' | '&' | '*' | '!' | '|' | '>' | '%' | '@' | '`'
    ) {
        return None;
    }
    let mut from = 0;
    while let Some(i) = text[from..].find(':') {
        let at = from + i;
        let rest = &text[at + 1..];
        if rest.is_empty() || rest.starts_with(' ') {
            let key = &text[..at];
            return (!key.is_empty() && !key.contains(char::is_whitespace))
                .then_some((key, rest.trim_start()));
        }
        from = at + 1;
    }
    None
}

fn read(text: &str) -> Vec<Row<'_>> {
    text.lines()
        .enumerate()
        .filter_map(|(line, raw)| {
            let body = raw.trim_start_matches(' ');
            if body.is_empty() || body.starts_with('#') || body.trim() == "---" {
                return None;
            }
            let indent = raw.len() - body.len();
            let body = uncommented(body);
            let (dash, inner, at) = match body.strip_prefix('-') {
                Some(rest) if rest.is_empty() || rest.starts_with(' ') => {
                    let inner = rest.trim_start();
                    (true, inner, indent + 1 + (rest.len() - inner.len()))
                }
                _ => (false, body, indent),
            };
            let (key, value) = match split_key(inner) {
                Some((key, value)) => (Some(key), value),
                None => (None, inner),
            };
            Some(Row {
                line,
                indent,
                dash,
                at,
                key,
                value,
            })
        })
        .collect()
}

/// The keys the lines above leave open, as the parents of a line at this
/// place: (the column of the key, the key).
fn open_keys(rows: &[Row], indent: usize, dash: bool) -> Vec<(usize, String)> {
    let mut stack: Vec<(usize, String)> = Vec::new();
    for row in rows {
        // A `-` may sit at the column of the key it belongs to.
        if row.dash {
            stack.retain(|(c, _)| *c <= row.indent);
        } else {
            stack.retain(|(c, _)| *c < row.indent);
        }
        if let Some(key) = row.key {
            stack.retain(|(c, _)| *c < row.at);
            stack.push((row.at, key.to_string()));
        }
    }
    if dash {
        stack.retain(|(c, _)| *c <= indent);
    } else {
        stack.retain(|(c, _)| *c < indent);
    }
    stack
}

// ── What the cursor is at ──────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    /// A key being written.
    Key,
    /// An entry of a list, its first word being written.
    Item,
    /// The value of this key.
    Value(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cursor {
    /// The keys the line is inside of.
    path: Vec<String>,
    place: Place,
    /// What is typed of the word.
    partial: String,
}

fn cursor(before: &str) -> Cursor {
    let (earlier, line) = before.rsplit_once('\n').unwrap_or(("", before));
    let rows = read(earlier);
    let indent = line.len() - line.trim_start_matches(' ').len();
    let body = &line[indent..];
    let (dash, inner, at) = match body.strip_prefix('-') {
        Some(rest) if rest.is_empty() || rest.starts_with(' ') => {
            let inner = rest.trim_start();
            (true, inner, indent + 1 + (rest.len() - inner.len()))
        }
        _ => (false, body, indent),
    };
    let tail = |keys: Vec<(usize, String)>| keys.into_iter().map(|(_, k)| k).collect::<Vec<_>>();
    if let Some((key, value)) = split_key(inner) {
        // The key is complete: its value is being written.
        let mut parents = open_keys(&rows, at, false);
        if dash {
            parents = open_keys(&rows, indent, true);
        }
        return Cursor {
            path: tail(parents),
            place: Place::Value(key.to_string()),
            partial: value.to_string(),
        };
    }
    let parents = open_keys(&rows, if dash { indent } else { at }, dash);
    Cursor {
        path: tail(parents),
        place: if dash { Place::Item } else { Place::Key },
        partial: inner.to_string(),
    }
}

// ── What the file defines ──────────────────────────────────────────────

/// A thing the file defines, with its line (from 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub name: String,
    /// `services`, `networks`, `volumes`, `secrets` or `configs`.
    pub kind: &'static str,
    pub line: usize,
}

const TOP: [&str; 5] = ["services", "networks", "volumes", "secrets", "configs"];

/// The names under the top-level keys.
pub fn definitions(text: &str) -> Vec<Definition> {
    let rows = read(text);
    let mut found = Vec::new();
    let mut inside: Option<&'static str> = None;
    let mut depth = None;
    for row in &rows {
        if row.indent == 0 && !row.dash {
            inside = row.key.and_then(|k| TOP.iter().find(|t| **t == k).copied());
            depth = None;
            continue;
        }
        let Some(kind) = inside else { continue };
        let want = *depth.get_or_insert(row.indent);
        if row.indent == want && !row.dash {
            if let Some(key) = row.key {
                found.push(Definition {
                    name: key.to_string(),
                    kind,
                    line: row.line,
                });
            }
        }
    }
    found
}

fn names<'a, 'k>(defs: &'a [Definition], kind: &'k str) -> impl Iterator<Item = &'a str> + 'k
where
    'a: 'k,
{
    defs.iter()
        .filter(move |d| d.kind == kind)
        .map(|d| d.name.as_str())
}

/// The profiles services of the file are put in.
pub fn profiles(text: &str) -> BTreeSet<String> {
    let rows = read(text);
    let mut found = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        if row.key != Some("profiles") || row.dash {
            continue;
        }
        let clean = |s: &str| s.trim().trim_matches(['"', '\'']).to_string();
        if let Some(inline) = row
            .value
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
        {
            found.extend(inline.split(',').map(clean).filter(|p| !p.is_empty()));
            continue;
        }
        for item in rows[i + 1..]
            .iter()
            .take_while(|r| r.dash && r.indent >= row.indent)
        {
            if item.key.is_none() && !item.value.is_empty() {
                found.insert(clean(item.value));
            }
        }
    }
    found
}

/// The variables a `.env` file (the one beside the compose file) sets.
pub fn env_names(folder: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(folder.join(".env")) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let l = l.strip_prefix("export ").unwrap_or(l);
            let (key, _) = l.split_once('=')?;
            let key = key.trim();
            (!l.starts_with('#')
                && !key.is_empty()
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .then(|| key.to_string())
        })
        .collect()
}

// ── Completion ─────────────────────────────────────────────────────────

const TOP_KEYS: &[&str] = &[
    "name", "services", "networks", "volumes", "secrets", "configs", "include",
];

const SERVICE_KEYS: &[&str] = &[
    "image",
    "build",
    "command",
    "entrypoint",
    "container_name",
    "environment",
    "env_file",
    "ports",
    "expose",
    "volumes",
    "networks",
    "depends_on",
    "restart",
    "healthcheck",
    "deploy",
    "profiles",
    "develop",
    "labels",
    "logging",
    "user",
    "working_dir",
    "hostname",
    "domainname",
    "extra_hosts",
    "dns",
    "dns_search",
    "cap_add",
    "cap_drop",
    "privileged",
    "read_only",
    "tmpfs",
    "secrets",
    "configs",
    "platform",
    "pull_policy",
    "stop_grace_period",
    "stop_signal",
    "init",
    "tty",
    "stdin_open",
    "mem_limit",
    "memswap_limit",
    "cpus",
    "cpu_shares",
    "cpuset",
    "pids_limit",
    "shm_size",
    "ulimits",
    "sysctls",
    "devices",
    "device_cgroup_rules",
    "extends",
    "links",
    "external_links",
    "network_mode",
    "pid",
    "ipc",
    "cgroup",
    "security_opt",
    "group_add",
    "annotations",
    "attach",
    "scale",
    "runtime",
    "isolation",
    "mac_address",
    "userns_mode",
    "volumes_from",
    "post_start",
    "pre_stop",
    "gpus",
    "provider",
    "oom_kill_disable",
    "oom_score_adj",
    "storage_opt",
    "use_api_socket",
];

const BUILD_KEYS: &[&str] = &[
    "context",
    "dockerfile",
    "dockerfile_inline",
    "args",
    "target",
    "cache_from",
    "cache_to",
    "platforms",
    "secrets",
    "ssh",
    "labels",
    "network",
    "no_cache",
    "pull",
    "shm_size",
    "tags",
    "ulimits",
    "additional_contexts",
    "extra_hosts",
    "privileged",
    "isolation",
    "provenance",
    "sbom",
];

const HEALTH_KEYS: &[&str] = &[
    "test",
    "interval",
    "timeout",
    "retries",
    "start_period",
    "start_interval",
    "disable",
];

const DEPLOY_KEYS: &[&str] = &[
    "mode",
    "replicas",
    "resources",
    "restart_policy",
    "placement",
    "update_config",
    "rollback_config",
    "labels",
    "endpoint_mode",
];

const NETWORK_KEYS: &[&str] = &[
    "name",
    "driver",
    "driver_opts",
    "attachable",
    "enable_ipv4",
    "enable_ipv6",
    "external",
    "internal",
    "ipam",
    "labels",
];

const VOLUME_KEYS: &[&str] = &["name", "driver", "driver_opts", "external", "labels"];

const FILE_KEYS: &[&str] = &["file", "environment", "content", "external", "name"];

const CAPABILITIES: &[&str] = &[
    "ALL",
    "CHOWN",
    "DAC_OVERRIDE",
    "FOWNER",
    "KILL",
    "NET_ADMIN",
    "NET_BIND_SERVICE",
    "NET_RAW",
    "SETGID",
    "SETUID",
    "SYS_ADMIN",
    "SYS_NICE",
    "SYS_PTRACE",
    "SYS_TIME",
    "IPC_LOCK",
    "MKNOD",
];

const BOOLEANS: &[&str] = &[
    "privileged",
    "read_only",
    "tty",
    "stdin_open",
    "init",
    "attachable",
    "external",
    "internal",
    "enable_ipv6",
    "enable_ipv4",
    "required",
    "disable",
    "no_cache",
    "pull",
    "oom_kill_disable",
    "attach",
];

fn items(list: &[&str]) -> Vec<CompletionItem> {
    list.iter()
        .map(|s| CompletionItem {
            label: s.to_string(),
            ..CompletionItem::default()
        })
        .collect()
}

fn described(names: impl IntoIterator<Item = String>, detail: &str) -> Vec<CompletionItem> {
    names
        .into_iter()
        .map(|label| CompletionItem {
            label,
            insert: None,
            detail: detail.to_string(),
        })
        .collect()
}

/// A key to be written: it is followed by its colon.
fn keys(list: &[&str]) -> Vec<CompletionItem> {
    list.iter()
        .map(|k| CompletionItem {
            label: k.to_string(),
            insert: Some(format!("{k}:")),
            detail: String::new(),
        })
        .collect()
}

/// The keys of a mapping that are not yet written in it.
fn unwritten(text: &str, path: &[String], list: &[&'static str]) -> Vec<&'static str> {
    let rows = read(text);
    let mut written = BTreeSet::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    for row in &rows {
        if row.dash {
            stack.retain(|(c, _)| *c <= row.indent);
        } else {
            stack.retain(|(c, _)| *c < row.indent);
        }
        if let Some(key) = row.key {
            stack.retain(|(c, _)| *c < row.at);
            let parents: Vec<&String> = stack.iter().map(|(_, k)| k).collect();
            if parents.len() == path.len() && parents.iter().zip(path).all(|(a, b)| *a == b) {
                written.insert(key.to_string());
            }
            stack.push((row.at, key.to_string()));
        }
    }
    list.iter()
        .filter(|k| !written.contains(**k))
        .copied()
        .collect()
}

/// The service a path is inside of.
fn service_of(path: &[String]) -> Option<&str> {
    match path {
        [top, service, ..] if top == "services" => Some(service),
        _ => None,
    }
}

fn values_of(key: &str, path: &[String]) -> Option<Vec<&'static str>> {
    let under = |name: &str| path.last().is_some_and(|p| p == name);
    Some(match key {
        "restart" => vec!["no", "always", "on-failure", "unless-stopped"],
        "pull_policy" => vec!["always", "never", "missing", "build", "daily", "weekly"],
        "network_mode" => vec!["host", "bridge", "none", "service:", "container:"],
        "condition" if under("restart_policy") => vec!["none", "on-failure", "any"],
        "condition" => vec![
            "service_started",
            "service_healthy",
            "service_completed_successfully",
        ],
        "action" => vec!["sync", "rebuild", "restart", "sync+restart", "sync+exec"],
        "driver" if under("logging") => vec![
            "json-file",
            "local",
            "syslog",
            "journald",
            "gelf",
            "fluentd",
            "awslogs",
            "splunk",
            "none",
        ],
        "driver" if path.first().is_some_and(|p| p == "networks") => {
            vec!["bridge", "overlay", "host", "macvlan", "ipvlan", "none"]
        }
        "driver" => vec!["local"],
        "platform" => vec!["linux/amd64", "linux/arm64", "linux/arm/v7"],
        "mode" if under("deploy") => vec!["replicated", "global"],
        "mode" => vec!["host", "ingress"],
        "protocol" => vec!["tcp", "udp"],
        "type" => vec!["volume", "bind", "tmpfs", "npipe", "cluster"],
        "cgroup" => vec!["host", "private"],
        "ipc" => vec!["host", "shareable", "none"],
        "pid" => vec!["host"],
        "stop_signal" => vec!["SIGTERM", "SIGINT", "SIGQUIT", "SIGKILL", "SIGHUP"],
        "orders" | "order" => vec!["stop-first", "start-first"],
        k if BOOLEANS.contains(&k) => vec!["true", "false"],
        _ => return None,
    })
}

/// What may be written at the cursor of a compose file. `images` are the
/// references of the engine's images, `folder` is where the file is.
pub fn complete(text: &str, offset: usize, images: &[String], folder: &Path) -> Completions {
    let at = text
        .char_indices()
        .nth(offset)
        .map_or(text.len(), |(i, _)| i);
    let before = &text[..at];
    let line = before.rsplit('\n').next().unwrap_or_default();
    if line.trim_start().starts_with('#') {
        return Completions::default();
    }
    let cur = cursor(before);
    let partial = cur.partial.trim_start_matches(['"', '\'']);
    let from_of = |tail: &str| offset - tail.chars().count();
    let done = |items: Vec<CompletionItem>, tail: &str| Completions {
        items,
        from: Some(from_of(tail)),
    };

    // A variable, wherever it is: those of the `.env` beside the file.
    if let Some(i) = partial.rfind('$') {
        let tail = &partial[i..];
        let braced = tail.starts_with("${");
        let name = tail.trim_start_matches(['$', '{']);
        if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            let mut vars = env_names(folder);
            vars.push("COMPOSE_PROJECT_NAME".into());
            vars.dedup();
            let found = vars.into_iter().map(|v| CompletionItem {
                label: if braced {
                    format!("${{{v}}}")
                } else {
                    format!("${v}")
                },
                insert: None,
                detail: ".env".into(),
            });
            return done(found.collect(), tail);
        }
    }

    let defs = definitions(text);
    let me = service_of(&cur.path).map(str::to_string);
    let others = |me: &Option<String>| -> Vec<String> {
        names(&defs, "services")
            .filter(|s| Some(*s) != me.as_deref())
            .map(str::to_string)
            .collect()
    };
    let last = cur.path.last().map(String::as_str);
    let depth = cur.path.len();
    let service_level = depth == 2 && cur.path[0] == "services";
    let in_service = |name: &str| depth == 3 && cur.path[0] == "services" && last == Some(name);

    let found: Vec<CompletionItem> = match &cur.place {
        Place::Value(key) => match key.as_str() {
            "image" if service_level => described(
                images.iter().cloned().chain(
                    ["alpine", "nginx", "postgres", "redis", "node", "python"].map(String::from),
                ),
                "image",
            ),
            "service" if last == Some("extends") => described(others(&me), "service"),
            "dockerfile" if last == Some("build") => described(
                std::fs::read_dir(folder)
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .filter(|n| n.to_ascii_lowercase().contains("dockerfile"))
                    .collect::<Vec<_>>(),
                "Dockerfile",
            ),
            "env_file" => described(
                std::fs::read_dir(folder)
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .filter(|n| n.starts_with(".env"))
                    .collect::<Vec<_>>(),
                "env",
            ),
            key => match values_of(key, &cur.path) {
                Some(values) => items(&values),
                None => Vec::new(),
            },
        },
        Place::Item => match last {
            Some("depends_on") | Some("links") | Some("volumes_from") => {
                described(others(&me), "service")
            }
            Some("networks") if service_level_of(&cur.path, 3) => described(
                names(&defs, "networks")
                    .map(str::to_string)
                    .chain(["default".to_string()]),
                "network",
            ),
            Some("volumes") if service_level_of(&cur.path, 3) => names(&defs, "volumes")
                .map(|v| CompletionItem {
                    label: v.to_string(),
                    insert: Some(format!("{v}:")),
                    detail: "volume".into(),
                })
                .collect(),
            Some("secrets") if service_level_of(&cur.path, 3) => {
                described(names(&defs, "secrets").map(str::to_string), "secret")
            }
            Some("configs") if service_level_of(&cur.path, 3) => {
                described(names(&defs, "configs").map(str::to_string), "config")
            }
            Some("profiles") => described(profiles(text), "profile"),
            Some("cap_add") | Some("cap_drop") => items(CAPABILITIES),
            Some("security_opt") => items(&[
                "no-new-privileges:true",
                "seccomp:unconfined",
                "apparmor:unconfined",
            ]),
            Some("watch") => keys(&unwritten(
                text,
                &cur.path,
                &[
                    "path",
                    "action",
                    "target",
                    "ignore",
                    "include",
                    "exec",
                    "initial_sync",
                ],
            )),
            Some("config") if cur.path.iter().any(|p| p == "ipam") => {
                keys(&["subnet", "ip_range", "gateway", "aux_addresses"])
            }
            Some("volumes") | Some("ports") if depth == 3 => keys(&unwritten(
                text,
                &cur.path,
                if last == Some("ports") {
                    &[
                        "target",
                        "published",
                        "host_ip",
                        "protocol",
                        "mode",
                        "name",
                        "app_protocol",
                    ]
                } else {
                    &[
                        "type",
                        "source",
                        "target",
                        "read_only",
                        "bind",
                        "volume",
                        "tmpfs",
                    ]
                },
            )),
            _ => Vec::new(),
        },
        Place::Key => key_candidates(text, &cur.path, &defs, &me, &in_service, service_level),
    };
    done(found, partial)
}

/// Whether the path is `services > name > key` (or deeper by `depth`).
fn service_level_of(path: &[String], depth: usize) -> bool {
    path.len() == depth && path[0] == "services"
}

fn key_candidates(
    text: &str,
    path: &[String],
    defs: &[Definition],
    me: &Option<String>,
    in_service: &dyn Fn(&str) -> bool,
    service_level: bool,
) -> Vec<CompletionItem> {
    let last = path.last().map(String::as_str);
    let depth = path.len();
    let more = |list: &[&'static str]| keys(&unwritten(text, path, list));
    if depth == 0 {
        return more(TOP_KEYS);
    }
    if service_level {
        return more(SERVICE_KEYS);
    }
    if in_service("build") {
        return more(BUILD_KEYS);
    }
    if in_service("healthcheck") {
        return more(HEALTH_KEYS);
    }
    if in_service("deploy") {
        return more(DEPLOY_KEYS);
    }
    if in_service("logging") {
        return more(&["driver", "options"]);
    }
    if in_service("extends") {
        return more(&["file", "service"]);
    }
    if in_service("develop") {
        return more(&["watch"]);
    }
    if in_service("depends_on") || in_service("networks") {
        let list: Vec<String> = if last == Some("networks") {
            names(defs, "networks")
                .map(str::to_string)
                .chain(["default".to_string()])
                .collect()
        } else {
            names(defs, "services")
                .filter(|s| Some(*s) != me.as_deref())
                .map(str::to_string)
                .collect()
        };
        return list
            .into_iter()
            .map(|name| CompletionItem {
                insert: Some(format!("{name}:")),
                detail: if last == Some("networks") {
                    "network"
                } else {
                    "service"
                }
                .into(),
                label: name,
            })
            .collect();
    }
    if depth == 4 && path[0] == "services" {
        match (path[2].as_str(), last) {
            ("depends_on", _) => return more(&["condition", "restart", "required"]),
            ("networks", _) => {
                return more(&[
                    "aliases",
                    "ipv4_address",
                    "ipv6_address",
                    "priority",
                    "mac_address",
                    "link_local_ips",
                    "driver_opts",
                ])
            }
            ("deploy", Some("resources")) => return more(&["limits", "reservations"]),
            ("deploy", Some("restart_policy")) => {
                return more(&["condition", "delay", "max_attempts", "window"])
            }
            ("deploy", Some("placement")) => {
                return more(&["constraints", "preferences", "max_replicas_per_node"])
            }
            ("deploy", Some("update_config" | "rollback_config")) => {
                return more(&[
                    "parallelism",
                    "delay",
                    "failure_action",
                    "monitor",
                    "max_failure_ratio",
                    "order",
                ])
            }
            ("develop", Some("watch")) => {
                return more(&["path", "action", "target", "ignore", "include", "exec"])
            }
            _ => {}
        }
    }
    if depth == 5 && path[0] == "services" && path[2] == "deploy" && path[3] == "resources" {
        return more(&["cpus", "memory", "pids", "devices"]);
    }
    if depth == 2 {
        match path[0].as_str() {
            "networks" => return more(NETWORK_KEYS),
            "volumes" => return more(VOLUME_KEYS),
            "secrets" | "configs" => return more(FILE_KEYS),
            _ => {}
        }
    }
    if path.first().is_some_and(|p| p == "networks") && last == Some("ipam") {
        return more(&["driver", "config", "options"]);
    }
    Vec::new()
}

// ── What is plainly wrong ──────────────────────────────────────────────

fn problem(
    line: usize,
    col: usize,
    end: usize,
    severity: Severity,
    code: &str,
    message: String,
    fixes: Vec<Fix>,
) -> Diagnostic {
    Diagnostic {
        line,
        col,
        end_line: line,
        end_col: end,
        severity,
        message,
        code: Some(code.to_string()),
        source: "Docker".into(),
        fixes,
    }
}

/// The words the value of a name is made of: its first word.
fn word(value: &str) -> &str {
    value.trim().trim_matches(['"', '\''])
}

/// The variables of a text that nothing sets and nothing defaults:
/// (name, byte column). `$$` is a dollar.
fn unset_variables(line: &str, is_set: &dyn Fn(&str) -> bool) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            i += 1;
            continue;
        }
        if bytes.get(i + 1) == Some(&b'$') {
            i += 2;
            continue;
        }
        let braced = bytes.get(i + 1) == Some(&b'{');
        let start = i + if braced { 2 } else { 1 };
        let mut end = start;
        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        let name = &line[start..end];
        let valid = !name.is_empty() && !name.as_bytes()[0].is_ascii_digit();
        // `${NAME}` alone has no default; `${NAME:-x}` and the like do.
        let plain = !braced || bytes.get(end) == Some(&b'}');
        if valid && plain && !is_set(name) {
            found.push((name.to_string(), i));
        }
        i = end.max(i + 1);
    }
    found
}

/// The mistakes of a compose file that its text shows by itself.
pub fn lint(text: &str, folder: &Path) -> Vec<Diagnostic> {
    let rows = read(text);
    let defs = definitions(text);
    let known_env: BTreeSet<String> = env_names(folder).into_iter().collect();
    let is_set = |name: &str| {
        known_env.contains(name)
            || std::env::var_os(name).is_some()
            || name == "COMPOSE_PROJECT_NAME"
    };
    let mut found = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    // What an included file defines can't be seen from here.
    let includes = rows
        .iter()
        .any(|r| r.indent == 0 && r.key == Some("include"));

    for (n, row) in rows.iter().enumerate() {
        let raw = lines.get(row.line).copied().unwrap_or_default();
        // The key is written, `version: "3"` is obsolete.
        if row.indent == 0 && row.key == Some("version") {
            found.push(problem(
                row.line,
                row.at,
                raw.len(),
                Severity::Info,
                "obsolete-version",
                t!("docker.lint_version").into_owned(),
                vec![Fix {
                    title: t!("docker.lint_remove_line").into_owned(),
                    edits: vec![Edit {
                        line: row.line,
                        col: 0,
                        end_line: row.line + 1,
                        end_col: 0,
                        text: String::new(),
                    }],
                    safe: true,
                }],
            ));
        }
        // Where the line is: services > name > key.
        let parents: Vec<String> = open_keys(&rows[..n], row.at, row.dash)
            .into_iter()
            .map(|(_, k)| k)
            .collect();
        let service_key = match parents.as_slice() {
            [top, _, key] if top == "services" => Some(key.as_str()),
            _ => None,
        };
        let entry = if row.key.is_none() {
            Some(word(row.value))
        } else {
            None
        };
        // What a service refers to.
        let referring_from = |kind: &str, name: &str, from: usize, found: &mut Vec<Diagnostic>| {
            if includes
                || name.is_empty()
                || name.contains('$')
                || names(&defs, kind).any(|d| d == name)
            {
                return;
            }
            let col = raw
                .get(from..)
                .and_then(|r| r.find(name))
                .map_or(row.at, |c| c + from);
            found.push(problem(
                row.line,
                col,
                col + name.len(),
                Severity::Error,
                &format!("undefined-{kind}"),
                t!(&format!("docker.lint_undefined_{kind}"), name = name).into_owned(),
                Vec::new(),
            ));
        };
        let referring = |kind: &str, name: &str, found: &mut Vec<Diagnostic>| {
            referring_from(kind, name, 0, found)
        };
        // `networks: [a, b]`: the same as a list of lines.
        if let (true, Some(key), Some(open)) = (
            parents.len() == 2 && parents[0] == "services",
            row.key,
            row.value.trim().strip_prefix('['),
        ) {
            let kind = match key {
                "depends_on" => Some("services"),
                "networks" => Some("networks"),
                "secrets" | "configs" => Some(key),
                _ => None,
            };
            let from = raw.find('[').map_or(0, |c| c + 1);
            if let Some(kind) = kind {
                let inside = open.split(']').next().unwrap_or_default();
                let mut at = from;
                for item in inside.split(',') {
                    let name = item.trim().trim_matches(['"', '\'']);
                    if !name.is_empty() {
                        referring_from(kind, name, at, &mut found);
                    }
                    at += item.len() + 1;
                }
            }
        }
        match (service_key, &parents[..]) {
            (Some("depends_on"), _) => {
                // A list item, or a key of the mapping form.
                let name = entry.or(row.key).unwrap_or_default();
                let mine = parents.get(1).map(String::as_str);
                let direct = row.key.is_none() || {
                    // A key right under `depends_on` (not `condition:`).
                    !["condition", "restart", "required"].contains(&name)
                };
                if direct && Some(name) != mine {
                    referring("services", name, &mut found);
                } else if direct && Some(name) == mine {
                    let col = raw.find(name).unwrap_or(row.at);
                    found.push(problem(
                        row.line,
                        col,
                        col + name.len(),
                        Severity::Error,
                        "self-dependency",
                        t!("docker.lint_self_dependency", name = name).into_owned(),
                        Vec::new(),
                    ));
                }
            }
            (Some("networks"), _) => {
                let name = entry.or(row.key).unwrap_or_default();
                if name != "default"
                    && (row.key.is_none() || row.key.is_some() && row.value.is_empty())
                {
                    referring("networks", name, &mut found);
                }
            }
            (Some("secrets" | "configs"), _) => {
                if let Some(name) = entry {
                    let kind = service_key.unwrap_or("secrets");
                    referring(kind, name, &mut found);
                }
            }
            (Some("volumes"), _) => {
                // `name:/path`: a named volume, which must be defined.
                if let Some(item) = entry {
                    if let Some((name, _)) = item.split_once(':') {
                        let named = name
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphanumeric())
                            && name
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
                        if named {
                            referring("volumes", name, &mut found);
                        }
                    }
                }
            }
            (Some("ports"), _) => {
                // `22:22` is a number in base 60 in YAML 1.1.
                let item = row.value.trim();
                if row.key.is_none() && !item.starts_with(['"', '\'']) {
                    let mut parts = item.split(':');
                    let small = |p: Option<&str>| {
                        p.and_then(|p| p.parse::<u32>().ok())
                            .is_some_and(|n| n < 60)
                    };
                    let (a, b, rest) = (parts.next(), parts.next(), parts.next());
                    if small(a) && small(b) && rest.is_none() {
                        let col = raw.find(item).unwrap_or(row.at);
                        found.push(problem(
                            row.line,
                            col,
                            col + item.len(),
                            Severity::Warning,
                            "unquoted-port",
                            t!("docker.lint_unquoted_port").into_owned(),
                            vec![Fix {
                                title: t!("docker.lint_quote").into_owned(),
                                edits: vec![Edit {
                                    line: row.line,
                                    col,
                                    end_line: row.line,
                                    end_col: col + item.len(),
                                    text: format!("\"{item}\""),
                                }],
                                safe: true,
                            }],
                        ));
                    }
                }
            }
            _ => {}
        }
        if service_key.is_none() && row.key == Some("image") && parents.len() == 2 {
            let image = word(row.value);
            if image.ends_with(":latest") {
                let col = raw.rfind(image).unwrap_or(row.at);
                found.push(problem(
                    row.line,
                    col,
                    col + image.len(),
                    Severity::Hint,
                    "latest",
                    t!("docker.lint_latest").into_owned(),
                    Vec::new(),
                ));
            }
        }
    }
    // The variables nothing sets.
    for (line, raw) in lines.iter().enumerate() {
        let content = uncommented(raw);
        for (name, col) in unset_variables(content, &is_set) {
            found.push(problem(
                line,
                col,
                col + 1 + name.len(),
                Severity::Warning,
                "unset-variable",
                t!("docker.lint_unset_variable", name = name).into_owned(),
                Vec::new(),
            ));
        }
    }
    found.sort_by_key(|d| (d.line, d.col));
    found
}

/// Where in the text the error of `docker compose config` points: the
/// line of the YAML it names, else the key of its path
/// (`services.web.ports`), else the service, else the first line.
pub fn config_problem(error: &str, text: &str) -> Option<Diagnostic> {
    let first = error.lines().map(str::trim).find(|l| !l.is_empty())?;
    let lines: Vec<&str> = text.lines().collect();
    let last = lines.len().saturating_sub(1);
    let rows = read(text);
    let defs = definitions(text);
    let service_line = |name: &str| {
        defs.iter()
            .find(|d| d.kind == "services" && d.name == name)
            .map(|d| d.line)
    };
    let mut message = first.to_string();
    let line = if let Some(rest) = first.strip_prefix("yaml: line ") {
        rest.split(':')
            .next()
            .and_then(|n| n.trim().parse::<usize>().ok())
            .map(|n| n.saturating_sub(1).min(last))
    } else if let Some(rest) = first.strip_prefix("validating ") {
        // `validating /path/compose.yml: services.web.ports must be a array`
        let after = rest.split_once(": ").map_or(rest, |(_, after)| after);
        message = after.to_string();
        let path = after.split_whitespace().next().unwrap_or_default();
        let mut parts = path.split('.');
        match (parts.next(), parts.next(), parts.next()) {
            (Some("services"), Some(service), key) => service_line(service).map(|at| {
                let key = key.filter(|k| !k.chars().all(|c| c.is_ascii_digit()));
                let owner = rows.iter().find(|r| r.line == at);
                match (key, owner) {
                    (Some(key), Some(owner)) => rows
                        .iter()
                        .filter(|r| r.line > at)
                        .take_while(|r| r.indent > owner.indent)
                        .find(|r| r.key == Some(key))
                        .map_or(at, |r| r.line),
                    _ => at,
                }
            }),
            (Some(top), Some(name), _) if TOP.contains(&top) => defs
                .iter()
                .find(|d| d.kind == top && d.name == name)
                .map(|d| d.line),
            _ => None,
        }
    } else if let Some(rest) = first.strip_prefix("service \"") {
        rest.split('"').next().and_then(service_line)
    } else {
        None
    };
    let line = line.unwrap_or(0).min(last);
    let width = lines.get(line).map_or(0, |l| l.len());
    let col = lines
        .get(line)
        .map_or(0, |l| l.len() - l.trim_start().len());
    Some(Diagnostic {
        line,
        col,
        end_line: line,
        end_col: width.max(col),
        severity: Severity::Error,
        message,
        code: Some("config".into()),
        source: "Docker Compose".into(),
        fixes: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "\
name: shop
services:
  web:
    image: nginx
    depends_on:
      - db
    networks:
      - front
    volumes:
      - data:/var/data
    profiles: [debug]
  db:
    image: postgres:17
    profiles:
      - tools
      - \"ops\"
    depends_on:
      cache:
        condition: service_started
networks:
  front: {}
volumes:
  data:
";

    fn at(marked: &str) -> (Vec<String>, String) {
        at_in(marked, Path::new("/nowhere"))
    }

    fn at_in(marked: &str, folder: &Path) -> (Vec<String>, String) {
        let cursor = marked.find('|').unwrap();
        let text = marked.replace('|', "");
        let offset = marked[..cursor].chars().count();
        let images = ["nginx:1.27".to_string()];
        let found = complete(&text, offset, &images, folder);
        let replaced = found.from.map_or(String::new(), |from| {
            text.chars().skip(from).take(offset - from).collect()
        });
        (found.items.into_iter().map(|i| i.label).collect(), replaced)
    }

    fn has(labels: &[String], label: &str) -> bool {
        labels.iter().any(|l| l == label)
    }

    #[test]
    fn the_definitions_are_the_names_under_the_top_keys() {
        let found: Vec<(String, &str, usize)> = definitions(FILE)
            .into_iter()
            .map(|d| (d.name, d.kind, d.line))
            .collect();
        assert_eq!(
            found,
            [
                ("web".to_string(), "services", 2),
                ("db".into(), "services", 11),
                ("front".into(), "networks", 20),
                ("data".into(), "volumes", 22),
            ]
        );
    }

    #[test]
    fn the_profiles_are_those_of_the_services() {
        let found: Vec<String> = profiles(FILE).into_iter().collect();
        assert_eq!(found, ["debug", "ops", "tools"]);
        assert!(profiles("services:\n  a:\n    image: x\n").is_empty());
    }

    #[test]
    fn the_cursor_knows_its_parents() {
        let c = cursor("services:\n  web:\n    ");
        assert_eq!(
            (c.path, c.place),
            (vec!["services".into(), "web".into()], Place::Key)
        );
        let c = cursor("services:\n  web:\n    restart: al");
        assert_eq!(c.place, Place::Value("restart".into()));
        assert_eq!(c.partial, "al");
        assert_eq!(c.path, ["services", "web"]);
        let c = cursor("services:\n  web:\n    depends_on:\n      - d");
        assert_eq!(c.place, Place::Item);
        assert_eq!(c.path, ["services", "web", "depends_on"]);
        // A `-` at the column of its key.
        let c = cursor("services:\n  web:\n    ports:\n    - ");
        assert_eq!(
            (c.path, c.place),
            (
                vec!["services".into(), "web".into(), "ports".into()],
                Place::Item
            )
        );
        let c = cursor("");
        assert_eq!((c.path.len(), c.place), (0, Place::Key));
    }

    #[test]
    fn the_keys_of_a_service_are_offered_but_not_twice() {
        let (labels, replaced) = at("services:\n  web:\n    image: nginx\n    re|");
        assert!(has(&labels, "restart") && has(&labels, "ports"));
        assert!(!has(&labels, "image"), "already written");
        assert_eq!(replaced, "re");
        let (labels, _) = at("|");
        assert!(has(&labels, "services") && has(&labels, "networks"));
        let (labels, _) = at("services:\n  web:\n    build:\n      |");
        assert!(has(&labels, "context") && has(&labels, "dockerfile"));
        let (labels, _) = at("services:\n  web:\n    healthcheck:\n      |");
        assert!(has(&labels, "interval"));
        let (labels, _) =
            at("services:\n  web:\n    deploy:\n      resources:\n        limits:\n          |");
        assert!(has(&labels, "memory"));
        let (labels, _) = at("networks:\n  front:\n    |");
        assert!(has(&labels, "driver") && has(&labels, "ipam"));
    }

    #[test]
    fn values_of_known_keys() {
        assert!(has(
            &at("services:\n  web:\n    restart: |").0,
            "unless-stopped"
        ));
        assert!(has(
            &at("services:\n  web:\n    pull_policy: n|").0,
            "never"
        ));
        assert!(has(&at("services:\n  web:\n    privileged: |").0, "true"));
        let (labels, replaced) = at("services:\n  web:\n    image: ng|");
        assert!(has(&labels, "nginx:1.27"));
        assert_eq!(replaced, "ng");
        assert!(has(
            &at("services:\n  web:\n    depends_on:\n      db:\n        condition: |").0,
            "service_healthy"
        ));
        assert!(has(
            &at("services:\n  web:\n    develop:\n      watch:\n        - action: |").0,
            "sync+restart"
        ));
        assert!(has(
            &at("services:\n  web:\n    logging:\n      driver: |").0,
            "json-file"
        ));
        assert!(has(&at("networks:\n  n:\n    driver: |").0, "bridge"));
        assert!(at("services:\n  web:\n    command: |").0.is_empty());
    }

    #[test]
    fn names_defined_elsewhere_in_the_file_are_offered_where_they_are_used() {
        let base = "services:\n  web:\n    image: a\n  db:\n    image: b\n    profiles: [dev]\n  cache:\n    image: c\nnetworks:\n  front: {}\nvolumes:\n  data:\n";
        // The marked lines go in the service `web`.
        let with =
            |inserted: &str| base.replace("    image: a\n", &format!("    image: a\n{inserted}"));
        let (labels, _) = at(&with("    depends_on:\n      - |\n"));
        assert!(has(&labels, "db") && has(&labels, "cache") && !has(&labels, "web"));
        let (labels, _) = at(&with("    networks:\n      - |\n"));
        assert!(has(&labels, "front") && has(&labels, "default"));
        let (labels, _) = at(&with("    depends_on:\n      |\n"));
        assert!(has(&labels, "db") && !has(&labels, "web"));
        let marked = with("    volumes:\n      - d|\n");
        let text = marked.replace('|', "");
        let offset = marked.find('|').unwrap();
        let found = complete(&text, offset, &[], Path::new("/nowhere"));
        let data = found.items.iter().find(|i| i.label == "data").unwrap();
        assert_eq!(data.insert.as_deref(), Some("data:"));
        let (labels, _) = at(&with("    profiles:\n      - |\n"));
        assert!(has(&labels, "dev"));
    }

    #[test]
    fn variables_come_from_the_env_file_beside_the_compose_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".env"), "# c\nPORT=80\nexport TAG=1\n").unwrap();
        let (labels, replaced) = at_in("services:\n  web:\n    image: x:${|", dir.path());
        assert!(has(&labels, "${PORT}") && has(&labels, "${TAG}"));
        assert_eq!(replaced, "${");
        let (labels, replaced) = at_in("services:\n  web:\n    ports:\n      - \"$P|", dir.path());
        assert!(has(&labels, "$PORT"));
        assert_eq!(replaced, "$P");
        assert_eq!(env_names(dir.path()), ["PORT", "TAG"]);
    }

    #[test]
    fn a_comment_has_no_completions() {
        assert!(at("services:\n  # rest|").0.is_empty());
    }

    #[test]
    fn what_a_service_refers_to_must_be_defined() {
        let text = "\
version: \"3.8\"
services:
  web:
    image: nginx:latest
    depends_on:
      - db
      - nope
    networks:
      - front
      - ghost
      - default
    volumes:
      - data:/d
      - lost:/l
      - ./src:/src
      - /abs:/abs
    secrets:
      - token
    ports:
      - 22:22
      - \"80:80\"
      - 8080:80
  db:
    image: postgres
    depends_on:
      web:
        condition: service_started
      db:
        condition: service_started
networks:
  front: {}
volumes:
  data:
";
        let found = lint(text, Path::new("/nowhere"));
        let mut said: Vec<(usize, String)> = found
            .iter()
            .map(|d| (d.line, d.code.clone().unwrap()))
            .collect();
        said.sort();
        assert_eq!(
            said,
            [
                (0, "obsolete-version".to_string()),
                (3, "latest".into()),
                (6, "undefined-services".into()),
                (9, "undefined-networks".into()),
                (13, "undefined-volumes".into()),
                (17, "undefined-secrets".into()),
                (19, "unquoted-port".into()),
                (27, "self-dependency".into()),
            ]
        );
        let port = found.iter().find(|d| d.line == 19).unwrap();
        assert_eq!(port.fixes[0].edits[0].text, "\"22:22\"");
        let version = found.iter().find(|d| d.line == 0).unwrap();
        assert!(version.fixes[0].safe);
    }

    #[test]
    fn a_good_file_has_nothing_to_say() {
        assert!(
            lint(FILE, Path::new("/nowhere"))
                .iter()
                .all(|d| d.code.as_deref() == Some("undefined-services")),
            "only `cache` is not defined in the sample"
        );
        let ok = "services:\n  a:\n    image: x:1\n    ports:\n      - \"1:1\"\n";
        assert!(lint(ok, Path::new("/nowhere")).is_empty());
    }

    #[test]
    fn a_variable_nothing_sets_is_told_unless_it_has_a_default() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".env"), "KNOWN=1\n").unwrap();
        let text = "services:\n  a:\n    image: x:${KNOWN}\n    command: echo $$HOME ${NOPE_1:-d} $ARDOISE_NOT_SET_XYZ ${ARDOISE_NOT_SET_ABC}\n    # $COMMENTED_OUT\n";
        let found = lint(text, dir.path());
        let names: Vec<&str> = found.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(found.len(), 2, "{names:?}");
        assert!(found
            .iter()
            .all(|d| d.code.as_deref() == Some("unset-variable")));
        assert!(found[0].message.contains("ARDOISE_NOT_SET_XYZ"));
        // The mark covers the dollar and the name.
        let line = text.lines().nth(3).unwrap();
        assert_eq!(
            &line[found[0].col..found[0].end_col],
            "$ARDOISE_NOT_SET_XYZ"
        );
    }

    #[test]
    fn the_error_of_compose_points_at_its_line_key_or_service() {
        let text = "services:\n  web:\n    image: nginx\n    ports: 80\n  db:\n    image: x\n";
        let at = |error: &str| config_problem(error, text).unwrap();
        // The key named in a schema error.
        let d = at("validating /p/compose.yml: services.web.ports must be a array");
        assert_eq!((d.line, d.col), (3, 4));
        assert_eq!(d.message, "services.web.ports must be a array");
        // A key the service doesn't have: the service.
        assert_eq!(at("validating /p/c.yml: services.db.ports.0 x").line, 4);
        assert_eq!(at("validating /p/c.yml: services.ghost.ports x").line, 0);
        // The YAML parser counts lines from 1, and may go past the end.
        assert_eq!(
            at("yaml: line 4: did not find expected node content").line,
            3
        );
        assert_eq!(at("yaml: line 99: mapping values are not allowed").line, 5);
        assert_eq!(
            at("service \"db\" refers to undefined network nope: invalid compose project").line,
            4
        );
        assert_eq!(at("something else\nmore").line, 0);
        assert!(config_problem("  \n", text).is_none());
        assert_eq!(at("x").source, "Docker Compose");
    }

    #[test]
    fn keys_and_comments_are_read_as_yaml_blocks_read_them() {
        assert_eq!(split_key("a: b"), Some(("a", "b")));
        assert_eq!(split_key("\"a b\": c"), Some(("a b", "c")));
        assert_eq!(split_key("8080:80"), None);
        assert_eq!(split_key("http://x"), None);
        assert_eq!(split_key("key:"), Some(("key", "")));
        assert_eq!(uncommented("a: \"x # y\" # c"), "a: \"x # y\"");
        assert_eq!(uncommented("a: b#c"), "a: b#c");
    }

    #[test]
    fn nothing_is_undefined_when_a_file_is_included() {
        let text = "include:\n  - other.yml\nservices:\n  web:\n    image: nginx:1\n    volumes:\n      - data:/d\n";
        assert!(lint(text, Path::new("/nonexistent")).is_empty());
    }

    #[test]
    fn lists_on_one_line_are_checked_too() {
        let text = "services:\n  web:\n    image: x:1\n    networks: [front, \"back\"]\n    depends_on: [db, web]\nnetworks:\n  front:\n";
        let found = lint(text, Path::new("/nonexistent"));
        let codes: Vec<_> = found
            .iter()
            .map(|d| (d.line, d.code.clone().unwrap_or_default()))
            .collect();
        assert_eq!(
            codes,
            [
                (3, "undefined-networks".to_string()),
                (4, "undefined-services".to_string())
            ]
        );
        // The squiggle sits under the name, not under the key.
        assert_eq!(
            found[0].col,
            text.lines().nth(3).unwrap().find("back").unwrap()
        );
    }
}
