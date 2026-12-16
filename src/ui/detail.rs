//! The tab of a container, an image, a volume or a network.

use ardoise_plugin::ui::*;
use rust_i18n::t;
use serde_json::Value;

use super::{error_line, format, heading, labelled, muted, picto, table};
use crate::engine::{short, Health};
use crate::state::{App, Asking, ContainerView, FilesView, ImageView, ObjectKind, ObjectView};

fn str_at<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or("")
}

/// The words of a list of the inspect (`Cmd`, `Entrypoint`).
fn joined(value: &Value, pointer: &str) -> String {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

fn strings(value: &Value, pointer: &str) -> Vec<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Pairs, one a line, the keys aligned and the values in code.
fn facts(id: &str, rows: Vec<(String, String)>) -> Node {
    let lines = rows.len();
    let mut listing = grid(
        id,
        [("docker.key", 170.0), ("docker.value", 300.0)].map(|(name, width)| GridColumn {
            name: t!(name).into_owned(),
            width: Some(width),
            ..GridColumn::default()
        }),
        rows.into_iter().map(|(k, v)| GridRow {
            cells: vec![
                GridCell {
                    text: k,
                    ..GridCell::default()
                },
                GridCell {
                    text: v,
                    ..GridCell::default()
                },
            ],
            ..GridRow::default()
        }),
    );
    listing.columns[1].mono = true;
    listing.plain = true;
    // Inside a scrolled page a grid has no room of its own to take.
    Node::from(listing).height((lines + 1) as f32 * 27.0 + 14.0)
}

/// A small table of the information, as high as its rows.
fn small_table(id: &str, titles: &[String], rows: &[Vec<String>]) -> Node {
    Node::from(table(id, titles, rows)).height((rows.len() + 1) as f32 * 27.0 + 14.0)
}

/// A block of the information: its title in small capitals, then what it holds.
fn block(title: String, body: Node) -> Node {
    column([text(title).style(TextStyle::Caption), body]).spacing(6.0)
}

fn pair(key: &str, value: impl Into<String>) -> Option<(String, String)> {
    let value = value.into();
    (!value.is_empty()).then(|| (t!(key).into_owned(), value))
}

/// The ports of a container: what a browser reaches on this machine, and
/// what stays inside.
fn ports_block(inspect: &Value, running: bool, host: &str) -> Option<Node> {
    let map = inspect.pointer("/NetworkSettings/Ports")?.as_object()?;
    let mut rows = Vec::new();
    let mut open = Vec::new();
    for (inside, outside) in map {
        let bound: Vec<String> = outside
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| str_at(b, "/HostPort").to_string())
            .filter(|p| !p.is_empty())
            .collect();
        if bound.is_empty() {
            rows.push(vec![String::new(), inside.clone()]);
        }
        for port in bound {
            if running {
                open.push(port.clone());
            }
            rows.push(vec![port, inside.clone()]);
        }
    }
    if rows.is_empty() {
        return None;
    }
    rows.dedup();
    let titles = [
        t!("docker.host_port").into_owned(),
        t!("docker.container_port").into_owned(),
    ];
    let mut nodes = vec![small_table("ports", &titles, &rows)];
    open.dedup();
    if let Some(port) = open.first() {
        nodes.push(
            button(
                t!("docker.open_url", url = format!("http://{host}:{port}")),
                format!("ct.open.{port}"),
            )
            .icon("external-link")
            .with_label(),
        );
    }
    Some(block(
        t!("docker.ports").into_owned(),
        column(nodes).spacing(6.0),
    ))
}

/// `scheme://user:password@host`: a value that holds a password.
fn has_password(value: &str) -> bool {
    value
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('@'))
        .is_some_and(|(userinfo, _)| userinfo.contains(':') && !userinfo.contains('/'))
}

/// The environment, the values of the secrets hidden until asked for.
fn environment_block(inspect: &Value, reveal: bool) -> Option<Node> {
    let env = strings(inspect, "/Config/Env");
    if env.is_empty() {
        return None;
    }
    let mut rows = Vec::new();
    let mut hidden = false;
    for line in &env {
        let (key, value) = line.split_once('=').unwrap_or((line, ""));
        // A secret by its name, or a URL with a password in it.
        let secret =
            !value.is_empty() && (crate::dockerlint::looks_secret(key) || has_password(value));
        hidden |= secret;
        rows.push((
            key.to_string(),
            if secret && !reveal {
                "•••••".to_string()
            } else {
                value.to_string()
            },
        ));
    }
    let mut nodes = vec![facts("env", rows)];
    if hidden {
        nodes.push(
            button(
                if reveal {
                    t!("docker.hide")
                } else {
                    t!("docker.show")
                },
                "env.reveal",
            )
            .icon(if reveal { "eye-off" } else { "eye" })
            .with_label(),
        );
    }
    Some(block(
        format!("{} · {}", t!("docker.environment"), env.len()),
        column(nodes).spacing(6.0),
    ))
}

/// The labels, those of Compose folded by their prefix in one line.
fn labels_block(inspect: &Value) -> Option<Node> {
    let map = inspect.pointer("/Config/Labels")?.as_object()?;
    if map.is_empty() {
        return None;
    }
    const FOLDED: &str = "com.docker.compose.";
    let folded = map.keys().filter(|k| k.starts_with(FOLDED)).count();
    let mut rows: Vec<(String, String)> = map
        .iter()
        .filter(|(k, _)| folded <= 3 || !k.starts_with(FOLDED))
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
        .collect();
    if folded > 3 {
        rows.insert(0, (format!("{FOLDED}* ({folded})"), String::new()));
    }
    Some(block(
        format!("{} · {}", t!("docker.labels"), map.len()),
        facts("labels", rows),
    ))
}

/// The information in two columns of cards.
fn two_columns(left: Vec<Node>, right: Vec<Node>) -> Node {
    let cards = |nodes: Vec<Node>| {
        column(nodes.into_iter().map(|n| card([n])).collect::<Vec<_>>()).spacing(8.0)
    };
    scroll(column([row([cards(left), cards(right)]).spacing(8.0)]))
}

fn container_info(app: &App, inspect: &Value, view: &ContainerView, running: bool) -> Node {
    let host = crate::features::engine_host(app);
    let general = facts(
        "general",
        [
            pair("docker.image", str_at(inspect, "/Config/Image")),
            pair("docker.status", str_at(inspect, "/State/Status")),
            pair("docker.health", str_at(inspect, "/State/Health/Status")),
            pair("docker.created", str_at(inspect, "/Created")),
            pair("docker.entrypoint", joined(inspect, "/Config/Entrypoint")),
            pair("docker.command", joined(inspect, "/Config/Cmd")),
            pair("docker.workdir", str_at(inspect, "/Config/WorkingDir")),
            pair("docker.user", str_at(inspect, "/Config/User")),
            pair(
                "docker.restart_policy",
                str_at(inspect, "/HostConfig/RestartPolicy/Name"),
            ),
        ]
        .into_iter()
        .flatten()
        .collect(),
    );
    let mut left = vec![block(t!("docker.general").into_owned(), general)];
    left.extend(ports_block(inspect, running, &host));
    let networks: Vec<Vec<String>> = inspect
        .pointer("/NetworkSettings/Networks")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(name, n)| {
                    vec![
                        name.clone(),
                        str_at(n, "/IPAddress").to_string(),
                        strings(n, "/Aliases").join(", "),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    if !networks.is_empty() {
        let titles = [
            t!("docker.network").into_owned(),
            t!("docker.ip_address").into_owned(),
            t!("docker.aliases").into_owned(),
        ];
        left.push(block(
            t!("docker.networks").into_owned(),
            small_table("networks", &titles, &networks),
        ));
    }
    let mounts: Vec<(String, String)> = inspect
        .pointer("/Mounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|m| {
            let from = match str_at(m, "/Name") {
                "" => str_at(m, "/Source"),
                name => name,
            };
            (from.to_string(), str_at(m, "/Destination").to_string())
        })
        .collect();
    if !mounts.is_empty() {
        left.push(block(
            t!("docker.volumes").into_owned(),
            facts("mounts", mounts),
        ));
    }
    let mut right = Vec::new();
    right.extend(environment_block(inspect, view.reveal));
    right.extend(labels_block(inspect));
    two_columns(left, right)
}

fn json_view(id: &str, value: &Value) -> Node {
    let pretty = serde_json::to_string_pretty(value).unwrap_or_default();
    editor(id, pretty, "json").read_only()
}

fn size_text(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["B", "kB", "MB", "GB"] {
        if size < 1000.0 {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{size:.1} {unit}")
            };
        }
        size /= 1000.0;
    }
    format!("{size:.1} TB")
}

/// The files of a container, or of a volume (whose helper runs as root).
fn files(view: &FilesView, running: bool, volume: bool) -> Node {
    let mut path_row = vec![
        picto("docker.parent_folder", "fs.up", "\u{f062}"),
        picto("docker.refresh", "fs.refresh", "refresh-cw"),
        input(
            "fs.path",
            view.typed.as_ref().unwrap_or(&view.path),
            t!("docker.path"),
        )
        .on_submit("fs.go"),
    ];
    if !volume {
        path_row.push(checkbox("fs.root", t!("docker.as_root"), view.root));
    }
    let mut nodes = vec![row(path_row).spacing(4.0)];
    let picked = view.selection.is_some() && !view.entries.is_empty();
    let on = |node: Node, yes: bool| node.enabled(yes);
    nodes.push(
        row([
            on(
                labelled("docker.new_file", "fs.new_file", "file-plus"),
                running,
            ),
            on(
                labelled("docker.new_folder", "fs.new_folder", "folder-plus"),
                running,
            ),
            labelled("docker.upload_file", "fs.upload_file", "import"),
            labelled("docker.upload_path", "fs.upload_path", "folder-open"),
            fill(),
            on(picto("docker.edit", "fs.edit", "pencil"), picked && running),
            on(picto("docker.download", "fs.download", "download"), picked),
            on(
                picto("docker.rename", "fs.rename", "\u{f246}"),
                picked && running,
            ),
            on(
                picto("docker.delete", "fs.delete", "trash-2"),
                picked && running,
            ),
        ])
        .spacing(4.0),
    );
    if let Some((asking, value)) = &view.asking {
        let label = match asking {
            Asking::File => t!("docker.ask_file"),
            Asking::Folder => t!("docker.ask_folder"),
            Asking::Rename(old) => t!("docker.ask_rename", name = old),
            Asking::Upload => t!("docker.ask_upload"),
        };
        nodes.push(
            row([
                text(label),
                input("fs.name", value, "").on_submit("fs.ok"),
                button(t!("docker.ok"), "fs.ok").button_style(ButtonStyle::Primary),
                button(t!("docker.cancel"), "fs.cancel"),
            ])
            .spacing(4.0),
        );
    }
    nodes.extend(error_line(&view.error));
    if view.loading {
        nodes.push(muted(t!("docker.loading")));
    } else if !running {
        nodes.push(muted(t!("docker.files_stopped")));
    } else {
        let titles = [
            t!("docker.name").into_owned(),
            t!("docker.size").into_owned(),
            t!("docker.rights").into_owned(),
            t!("docker.owner").into_owned(),
        ];
        let rows: Vec<Vec<String>> = view
            .entries
            .iter()
            .map(|e| {
                let mark = match (e.folder, e.link) {
                    (true, _) => "/",
                    (false, true) => " ↪",
                    _ => "",
                };
                vec![
                    format!("{}{mark}", e.name),
                    if e.folder {
                        String::new()
                    } else {
                        size_text(e.size)
                    },
                    e.mode.clone(),
                    e.owner.clone(),
                ]
            })
            .collect();
        let mut listing = table("files", &titles, &rows);
        listing.selection = view.selection;
        listing.menu = vec![
            MenuItem::new(t!("docker.open_entry"), "fs.open").key("Enter"),
            MenuItem::new(t!("docker.download"), "fs.download"),
            MenuItem::new(t!("docker.rename"), "fs.rename").key("F2"),
            MenuItem::new(t!("docker.copy_path"), "fs.copy_path"),
            MenuItem::new(t!("docker.delete"), "fs.delete"),
        ];
        nodes.push(listing.into());
    }
    column(nodes).spacing(6.0)
}

/// A card of the statistics: its title, the value now, a line of
/// context and the curve of the last minutes.
fn stat_card(title: String, value: String, hint: String, curve: String) -> Node {
    card([
        text(title).style(TextStyle::Caption),
        text(value).style(TextStyle::Heading),
        muted(hint),
        ardoise_plugin::ui::image(curve),
    ])
    .spacing(4.0)
}

/// What the container uses now, and how it went the last minutes.
fn stats_tab(app: &App, id: &str, running: bool) -> Node {
    if !running {
        return muted(t!("docker.not_running"));
    }
    if crate::settings::stats_interval().is_none() {
        return muted(t!("docker.stats_off"));
    }
    let series = app.load.series(id);
    let Some(last) = series.last() else {
        return muted(t!("docker.loading"));
    };
    let both = |text: &str| -> (String, String) {
        let (a, b) = text.split_once('/').unwrap_or((text, ""));
        (format::size(a), format::size(b))
    };
    let dark = app.dark;
    let (rx, tx) = both(&last.net);
    let (read, written) = both(&last.block);
    let limit = last.mem_usage.split_once('/').map_or("", |(_, l)| l.trim());
    let cpu: Vec<f64> = series.iter().map(|s| s.cpu).collect();
    let mem: Vec<f64> = series.iter().map(|s| s.mem).collect();
    let net: Vec<f64> = series
        .iter()
        .map(|s| s.net.split('/').map(crate::stats::bytes).sum())
        .collect();
    let block: Vec<f64> = series
        .iter()
        .map(|s| s.block.split('/').map(crate::stats::bytes).sum())
        .collect();
    let pids: Vec<f64> = series
        .iter()
        .map(|s| s.pids.trim().parse().unwrap_or(0.0))
        .collect();
    let curve = |values: &[f64], top: f64, ink: &str| crate::stats::curve(values, top, ink, dark);
    let first = row([
        stat_card(
            t!("docker.cpu").into_owned(),
            format::percent(last.cpu),
            t!("docker.cpu_hint").into_owned(),
            curve(&cpu, 100.0, "#6cb6ff"),
        ),
        stat_card(
            t!("docker.memory").into_owned(),
            format::size(crate::stats::used(&last.mem_usage)),
            t!(
                "docker.of_limit",
                percent = format::percent(last.mem),
                limit = format::size(limit)
            )
            .into_owned(),
            curve(&mem, 5.0, "#7ee787"),
        ),
        stat_card(
            t!("docker.network_io").into_owned(),
            format!("{rx} ↓ · {tx} ↑"),
            t!("docker.cumulative").into_owned(),
            curve(&net, 1.0, "#d2a8ff"),
        ),
    ])
    .spacing(8.0);
    let second = row([
        stat_card(
            t!("docker.block_io").into_owned(),
            t!("docker.read_written", read = read, written = written).into_owned(),
            t!("docker.cumulative").into_owned(),
            curve(&block, 1.0, "#ffb86c"),
        ),
        stat_card(
            t!("docker.pids").into_owned(),
            last.pids.clone(),
            String::new(),
            curve(&pids, 1.0, "#9aa4b0"),
        ),
    ])
    .spacing(8.0);
    scroll(column([first, second]).spacing(8.0))
}

/// A network and the containers on it.
fn network_graph(app: &App, view: &ObjectView) -> Node {
    let Some(inspect) = &view.inspect else {
        return muted(t!("docker.loading"));
    };
    let members: Vec<crate::graph::Member> = crate::graph::members_of(inspect)
        .into_iter()
        .map(|(name, ip)| {
            let listed = app.data.containers.iter().find(|c| c.name == name);
            crate::graph::Member {
                running: listed.is_some_and(|c| c.running()),
                also: listed
                    .map(|c| {
                        c.networks
                            .split(',')
                            .map(str::trim)
                            .filter(|n| !n.is_empty() && *n != view.name)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                name,
                ip,
            }
        })
        .collect();
    if members.is_empty() {
        return muted(t!("docker.network_empty"));
    }
    scroll(ardoise_plugin::ui::image(crate::graph::network(
        &view.name,
        str_at(inspect, "/Driver"),
        &crate::graph::subnets_of(inspect),
        &members,
        app.dark,
    )))
}

/// The state of a container as a mark and a word at the head of its tab.
fn state_dot(running: bool, paused: bool) -> &'static str {
    if running {
        "●"
    } else if paused {
        "‖"
    } else {
        "○"
    }
}

/// `Up 20 minutes (healthy)` as `Up 20 minutes`: the health has its own pill.
fn uptime(status: &str) -> String {
    ["(healthy)", "(unhealthy)", "(health: starting)"]
        .iter()
        .fold(status.to_string(), |text, health| text.replace(health, ""))
        .trim()
        .to_string()
}

pub fn container(app: &App, view: &ContainerView) -> Node {
    let listed = app.data.container(&view.id);
    let running = listed.is_some_and(|c| c.running());
    let paused = listed.is_some_and(|c| c.paused());
    let mut nodes = vec![tabs(
        "detail.tab",
        [
            item("info", t!("docker.information")),
            item("files", t!("docker.files")),
            item("top", t!("docker.processes")),
            item("stats", t!("docker.statistics")),
            item("changes", t!("docker.changes")),
            item("inspect", t!("docker.inspect")),
        ],
    )
    .selected(&view.tab)];
    let Some(listed) = listed else {
        nodes.push(muted(t!("docker.gone")));
        return column(nodes).spacing(8.0).padding(10.0);
    };
    let mut head = vec![
        text("").icon(if listed.health() == Health::Unhealthy {
            "⬤"
        } else {
            state_dot(running, paused)
        }),
        heading(&listed.name),
        text(short(&listed.id)).style(TextStyle::Mono),
        muted(uptime(&listed.status)),
    ];
    match listed.health() {
        Health::Unhealthy => head.push(badge(t!("docker.unhealthy"), Tone::Danger)),
        Health::Starting => head.push(badge(t!("docker.health_starting"), Tone::Warn)),
        Health::Healthy => head.push(badge(t!("docker.healthy"), Tone::Good)),
        Health::None => {}
    }
    nodes.push(row(head).spacing(8.0));
    let item = |key: &str, action: &str, icon: &str| MenuItem::new(t!(key), action).icon(icon);
    let mut actions = Vec::new();
    if running {
        actions.extend([
            labelled("docker.stop", "ct.stop", "square"),
            labelled("docker.restart", "ct.restart", "rotate-ccw"),
            labelled("docker.logs", "ct.logs", "file-text"),
            button(t!("docker.shell"), "ct.shell")
                .icon("terminal")
                .with_label()
                .dropdown([
                    item("docker.shell", "ct.shell", "terminal"),
                    item("docker.shell_root", "ct.shell_root", "terminal"),
                    item("docker.exec", "ct.exec", "chevrons-up-down"),
                    item("docker.attach", "ct.attach", "link"),
                ]),
            button(t!("docker.more_short"), "")
                .icon("chevrons-up-down")
                .with_label()
                .dropdown([
                    MenuItem::new(t!("docker.pause"), "ct.pause"),
                    item("docker.changes", "ct.changes", "file-diff"),
                    item("docker.rename", "ct.rename", "pencil"),
                    item("docker.update", "ct.update", "sliders-horizontal"),
                    item("docker.commit", "ct.commit", "archive"),
                    item("docker.export", "ct.export", "upload"),
                    item("docker.copy_id", "ct.copy_id", "copy"),
                    MenuItem::separator(),
                    item("docker.kill", "ct.kill", "x").danger(),
                ]),
        ]);
    } else if paused {
        actions.extend([
            labelled("docker.unpause", "ct.unpause", "play"),
            labelled("docker.logs", "ct.logs", "file-text"),
        ]);
    } else {
        actions.extend([
            labelled("docker.start", "ct.start", "play").button_style(ButtonStyle::Primary),
            labelled("docker.logs", "ct.logs", "file-text"),
            button(t!("docker.more_short"), "")
                .icon("chevrons-up-down")
                .with_label()
                .dropdown([
                    item("docker.changes", "ct.changes", "file-diff"),
                    item("docker.rename", "ct.rename", "pencil"),
                    item("docker.update", "ct.update", "sliders-horizontal"),
                    item("docker.commit", "ct.commit", "archive"),
                    item("docker.export", "ct.export", "upload"),
                    item("docker.copy_id", "ct.copy_id", "copy"),
                ]),
        ]);
    }
    actions.extend([fill(), picto("docker.remove", "ct.remove", "trash-2")]);
    nodes.push(row(actions).spacing(6.0));
    // The ports a browser can open.
    let host = crate::features::engine_host(app);
    let web = crate::features::web_ports(listed, &host);
    if running && !web.is_empty() && view.tab != "info" {
        nodes.push(
            row(web.iter().map(|(port, url)| {
                button(
                    t!("docker.open_url", url = url.as_str()),
                    format!("ct.open.{port}"),
                )
                .icon("external-link")
                .with_label()
            }))
            .spacing(4.0),
        );
    }
    nodes.extend(error_line(&view.error));
    nodes.push(match view.tab.as_str() {
        "files" => files(&view.files, running, false),
        "stats" => stats_tab(app, &view.id, running),
        "top" | "changes" => match &view.table {
            Some((titles, rows)) if view.tab == "changes" => changes(titles, rows),
            Some((titles, rows)) => column([
                row([picto("docker.refresh", "detail.refresh", "refresh-cw")]),
                table("table", titles, rows).into(),
            ]),
            None if running || view.tab == "changes" => muted(t!("docker.loading")),
            None => muted(t!("docker.not_running")),
        },
        tab => match &view.inspect {
            Some(inspect) if tab == "inspect" => json_view("inspect", inspect),
            Some(inspect) => container_info(app, inspect, view, running),
            None => muted(t!("docker.loading")),
        },
    });
    column(nodes).spacing(8.0).padding(10.0)
}

/// What changed in the container, each line with its kind as a pill.
fn changes(titles: &[String], rows: &[Vec<String>]) -> Node {
    let _ = titles;
    let lines: Vec<Node> = rows
        .iter()
        .map(|r| {
            let kind = r.first().map(String::as_str).unwrap_or("");
            let (tone, word) = match kind {
                "A" => (Tone::Good, "A"),
                "D" => (Tone::Danger, "D"),
                _ => (Tone::Warn, "C"),
            };
            row([
                badge(word, tone),
                text(r.get(1).cloned().unwrap_or_default()).style(TextStyle::Mono),
            ])
            .spacing(8.0)
        })
        .collect();
    if lines.is_empty() {
        return muted(t!("docker.no_changes"));
    }
    scroll(column(lines).spacing(4.0))
}

pub fn image(app: &App, view: &ImageView) -> Node {
    let mut nodes = vec![tabs(
        "detail.tab",
        [
            item("info", t!("docker.information")),
            item("layers", t!("docker.layers")),
            item("inspect", t!("docker.inspect")),
        ],
    )
    .selected(&view.tab)];
    let names: Vec<String> = app
        .data
        .images
        .iter()
        .filter(|i| short(&i.id) == short(&view.id))
        .map(|i| i.reference())
        .collect();
    if names.is_empty() {
        nodes.push(muted(t!("docker.gone")));
        return column(nodes).spacing(8.0).padding(10.0);
    }
    let users = app
        .data
        .containers
        .iter()
        .filter(|c| names.contains(&c.image))
        .count();
    let mut head = vec![
        text("").icon("package"),
        heading(names.join(", ")),
        text(short(&view.id)).style(TextStyle::Mono),
    ];
    if users > 0 {
        head.push(badge(t!("docker.used_by", count = users), Tone::Quiet));
    }
    nodes.push(row(head).spacing(8.0));
    let item = |key: &str, action: &str, icon: &str| MenuItem::new(t!(key), action).icon(icon);
    nodes.push(
        row([
            labelled("docker.run_image_short", "im.run", "play").button_style(ButtonStyle::Primary),
            labelled("docker.tag", "im.tag", "tag"),
            button(t!("docker.more_short"), "")
                .icon("chevrons-up-down")
                .with_label()
                .dropdown([
                    item("docker.push", "im.push", "upload"),
                    item("docker.save_image", "im.save", "archive"),
                    item("docker.layers", "im.layers", "layers"),
                    item("docker.scan", "im.scan", "shield-check"),
                    item("docker.copy_id", "im.copy_id", "copy"),
                ]),
            fill(),
            picto("docker.remove", "im.remove", "trash-2"),
        ])
        .spacing(6.0),
    );
    nodes.extend(error_line(&view.error));
    nodes.push(match view.tab.as_str() {
        "layers" => match &view.table {
            Some((titles, rows)) => table("table", titles, rows).into(),
            None => muted(t!("docker.loading")),
        },
        tab => match &view.inspect {
            Some(inspect) if tab == "inspect" => json_view("inspect", inspect),
            Some(inspect) => {
                let size = inspect.pointer("/Size").and_then(Value::as_u64);
                let general = facts(
                    "general",
                    [
                        pair("docker.created", str_at(inspect, "/Created")),
                        pair(
                            "docker.size",
                            size.map(|b| format::size(&format!("{:.1}MB", b as f64 / 1e6)))
                                .unwrap_or_default(),
                        ),
                        pair(
                            "docker.platform",
                            format!(
                                "{}/{}",
                                str_at(inspect, "/Os"),
                                str_at(inspect, "/Architecture")
                            ),
                        ),
                        pair("docker.entrypoint", joined(inspect, "/Config/Entrypoint")),
                        pair("docker.command", joined(inspect, "/Config/Cmd")),
                        pair("docker.workdir", str_at(inspect, "/Config/WorkingDir")),
                        pair("docker.user", str_at(inspect, "/Config/User")),
                    ]
                    .into_iter()
                    .flatten()
                    .collect(),
                );
                let mut left = vec![block(t!("docker.general").into_owned(), general)];
                let ports: Vec<Vec<String>> = inspect
                    .pointer("/Config/ExposedPorts")
                    .and_then(Value::as_object)
                    .map(|m| m.keys().map(|k| vec![k.clone()]).collect())
                    .unwrap_or_default();
                if !ports.is_empty() {
                    left.push(block(
                        t!("docker.exposed_ports").into_owned(),
                        small_table("ports", &[t!("docker.port").into_owned()], &ports),
                    ));
                }
                let mut right = Vec::new();
                right.extend(environment_block(inspect, true));
                right.extend(labels_block(inspect));
                two_columns(left, right)
            }
            None => muted(t!("docker.loading")),
        },
    });
    column(nodes).spacing(8.0).padding(10.0)
}

/// A volume or a network: its inspect, and what can be done to it.
pub fn object(app: &App, view: &ObjectView) -> Node {
    let mut head = vec![
        text("").icon(match view.kind {
            ObjectKind::Volume => "database",
            ObjectKind::Network => "link",
        }),
        heading(&view.name),
    ];
    if let Some(inspect) = &view.inspect {
        head.push(badge(str_at(inspect, "/Driver"), Tone::Quiet));
        if view.kind == ObjectKind::Network {
            for subnet in crate::graph::subnets_of(inspect) {
                head.push(badge(subnet, Tone::Quiet));
            }
        }
    }
    let mut nodes = vec![row(head).spacing(8.0)];
    match view.kind {
        ObjectKind::Volume => {
            nodes.insert(
                0,
                tabs(
                    "detail.tab",
                    [
                        item("files", t!("docker.files")),
                        item("inspect", t!("docker.inspect")),
                    ],
                )
                .selected(&view.tab),
            );
            nodes.push(row([
                fill(),
                picto("docker.remove", "vo.remove", "trash-2"),
            ]));
            if view.tab == "files" {
                nodes.push(muted(t!("docker.volume_helper")));
                nodes.extend(error_line(&view.error));
                nodes.push(files(&view.files, true, true));
                return column(nodes).spacing(8.0).padding(10.0);
            }
        }
        ObjectKind::Network => {
            nodes.insert(
                0,
                tabs(
                    "detail.tab",
                    [
                        item("graph", t!("docker.graph")),
                        item("inspect", t!("docker.inspect")),
                    ],
                )
                .selected(&view.tab),
            );
            let builtin = app
                .data
                .networks
                .iter()
                .any(|n| n.name == view.name && n.builtin());
            nodes.push(
                row([
                    select(
                        "ne.pick",
                        app.data.containers.iter().map(|c| c.name.clone()),
                        view.picked.clone(),
                    )
                    .placeholder(t!("docker.pick_container")),
                    labelled("docker.connect", "ne.connect", "link").enabled(view.picked.is_some()),
                    labelled("docker.disconnect", "ne.disconnect", "x")
                        .enabled(view.picked.is_some()),
                    fill(),
                    picto("docker.remove", "ne.remove", "trash-2").enabled(!builtin),
                ])
                .spacing(6.0),
            );
        }
    }
    nodes.extend(error_line(&view.error));
    nodes.push(if view.kind == ObjectKind::Network && view.tab == "graph" {
        network_graph(app, view)
    } else {
        match &view.inspect {
            Some(inspect) => json_view("inspect", inspect),
            None => muted(t!("docker.loading")),
        }
    });
    column(nodes).spacing(8.0).padding(10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_with_a_password_is_a_secret() {
        assert!(has_password("postgres://app:s3cret@db:5432/app"));
        assert!(!has_password("redis://cache:6379"));
        assert!(!has_password("https://example.com/a@b"));
        assert!(!has_password("plain"));
    }

    #[test]
    fn the_status_loses_its_health_in_parentheses() {
        assert_eq!(uptime("Up 20 minutes (healthy)"), "Up 20 minutes");
        assert_eq!(uptime("Exited (0) 2 hours ago"), "Exited (0) 2 hours ago");
    }
}
