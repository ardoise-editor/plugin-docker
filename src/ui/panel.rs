//! The panel on the left (the tree of what the engine holds, as the
//! Services window of an IDE) and the console at the bottom.

use ardoise_plugin::ui::*;
use rust_i18n::t;

use super::{error_line, format, labelled, muted, picto};
use crate::db::Dialect;
use crate::devcontainer::Existing;
use crate::dockerfile::{Kind, What};
use crate::engine::{short, Container, Health, Image};
use crate::state::App;

fn menu(key: &str, action: &str) -> MenuItem {
    MenuItem::new(t!(key), action)
}

/// An entry with its picto.
fn with(key: &str, action: &str, icon: &str) -> MenuItem {
    menu(key, action).icon(icon)
}

/// An entry that destroys: red, and last of its group.
fn destroy(key: &str, action: &str, icon: &str) -> MenuItem {
    menu(key, action).icon(icon).danger()
}

/// Groups of entries with a line between them: an empty group is left
/// out, so no line comes first, last or twice.
fn groups(parts: Vec<Vec<MenuItem>>) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for part in parts.into_iter().filter(|p| !p.is_empty()) {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        items.extend(part);
    }
    items
}

/// What can be done to a container, as it stands. `host` is where the
/// engine is, for the addresses of its ports.
fn container_menu(c: &Container, host: &str) -> Vec<MenuItem> {
    let (running, paused) = (c.running(), c.paused());
    let open = with("docker.details", "open", "table-2");
    let logs = with("docker.logs", "ct.logs", "file-text");
    let files = with("docker.files", "ct.files", "folder");
    let (start, control) = if running {
        (
            vec![
                open,
                logs,
                with("docker.shell", "ct.shell", "terminal"),
                with("docker.shell_root", "ct.shell_root", "terminal"),
                with("docker.exec", "ct.exec", "chevrons-up-down"),
                with("docker.attach", "ct.attach", "link"),
            ],
            vec![
                with("docker.stop", "ct.stop", "square"),
                with("docker.restart", "ct.restart", "rotate-ccw"),
                menu("docker.pause", "ct.pause"),
                destroy("docker.kill", "ct.kill", "x"),
            ],
        )
    } else if paused {
        (
            vec![open, logs],
            vec![
                with("docker.unpause", "ct.unpause", "play"),
                with("docker.stop", "ct.stop", "square"),
            ],
        )
    } else {
        (
            vec![open, with("docker.start", "ct.start", "play"), logs],
            Vec::new(),
        )
    };
    // The ports a browser can open, and what a database offers.
    let mut reach = Vec::new();
    let web = crate::features::web_ports(c, host);
    for (port, _) in &web {
        reach.push(
            MenuItem::new(
                t!("docker.open_port", port = port.to_string()),
                format!("ct.open.{port}"),
            )
            .icon("external-link"),
        );
    }
    if !web.is_empty() {
        reach.push(with("docker.copy_url", "ct.copy_url", "copy"));
    }
    if Dialect::of_image(&c.image).is_some() {
        reach.extend([
            with("docker.db_shell", "ct.db_shell", "database").enabled(running),
            with("docker.db_url", "ct.db_url", "link"),
            with("docker.db_env", "ct.db_env", "save"),
        ]);
    }
    groups(vec![
        start,
        vec![files],
        control,
        reach,
        vec![
            with("docker.changes", "ct.changes", "file-diff"),
            with("docker.rename", "ct.rename", "pencil"),
            with("docker.update", "ct.update", "sliders-horizontal"),
            with("docker.commit", "ct.commit", "archive"),
            with("docker.export", "ct.export", "upload"),
            with("docker.copy_id", "ct.copy_id", "copy"),
        ],
        vec![destroy("docker.remove", "ct.remove", "trash-2")],
    ])
}

fn compose_menu(whole: bool) -> Vec<MenuItem> {
    groups(vec![
        vec![
            with("docker.up", "cp.up", "play"),
            with("docker.up_build", "cp.upbuild", "zap"),
            with("docker.up_watch", "cp.upwatch", "eye"),
            with("docker.watch", "cp.watch", "eye"),
        ],
        vec![
            with("docker.recreate", "cp.recreate", "rotate-ccw"),
            with("docker.start", "cp.start", "play"),
            with("docker.stop", "cp.stop", "square"),
            with("docker.restart", "cp.restart", "rotate-ccw"),
        ],
        vec![
            with("docker.logs", "cp.logs", "file-text"),
            with("docker.build", "cp.build", "zap"),
            with("docker.pull", "cp.pull", "cloud-download"),
            with("docker.profiles", "cp.profiles", "tag"),
            if whole {
                with("docker.open_file", "cp.open_file", "file")
            } else {
                with("docker.scale", "cp.scale", "sliders-horizontal")
            },
        ],
        if whole {
            vec![
                with("docker.down", "cp.down", "square"),
                destroy("docker.down_volumes", "cp.downv", "trash-2"),
                destroy("docker.down_all", "cp.downall", "trash-2"),
            ]
        } else {
            vec![with("docker.down", "cp.down", "square")]
        },
    ])
}

/// The pill of a healthcheck that is not as it should be (a healthy one
/// says nothing: it is what is expected).
fn health_badge(row: TreeItem, health: Health) -> TreeItem {
    match health {
        Health::None | Health::Healthy => row,
        Health::Starting => row.badge(t!("docker.health_starting"), Tone::Warn),
        Health::Unhealthy => row.badge(t!("docker.unhealthy"), Tone::Danger),
    }
}

/// The worst health among containers.
fn worst(containers: &[&Container]) -> Health {
    containers
        .iter()
        .map(|c| c.health())
        .max()
        .unwrap_or(Health::None)
}

/// The mark of a state: full while it runs, a ring when it is stopped.
fn dot(running: bool, paused: bool) -> &'static str {
    if running {
        "●"
    } else if paused {
        "‖"
    } else {
        "○"
    }
}

fn container_row(app: &App, c: &Container, label: &str) -> TreeItem {
    // What it uses while it runs; else the image (the status and the ports
    // are in its tab, the panel is narrow).
    let detail = match app.load.last(&c.id).filter(|_| c.running()) {
        Some(s) => format!(
            "{} · {}",
            format::percent(s.cpu),
            format::size(crate::stats::used(&s.mem_usage))
        ),
        None => c.image.clone(),
    };
    let mut row = tree_item(format!("c:{}", c.id), label)
        .icon(if c.health() == Health::Unhealthy || c.state == "dead" {
            "⬤"
        } else {
            dot(c.running(), c.paused())
        })
        .detail(detail)
        .menu(container_menu(c, &crate::features::engine_host(app)));
    if c.running() {
        row = row.tools([
            with("docker.logs", "ct.logs", "file-text"),
            with("docker.shell", "ct.shell", "terminal"),
        ]);
    }
    health_badge(row, c.health())
}

/// The name of a registry as a short word: the host of an Amazon registry
/// is `ECR`, the others are shown as they are.
fn registry_label(host: &str) -> String {
    if host.contains(".ecr.") && host.ends_with("amazonaws.com") {
        "ECR".into()
    } else {
        host.to_string()
    }
}

/// `host/path/name` as (`host`, `path/name`): the first part is a host when
/// it has a dot or a colon, or is `localhost`.
fn split_repository(repository: &str) -> (&str, &str) {
    match repository.split_once('/') {
        Some((host, rest)) if host.contains(['.', ':']) || host == "localhost" => (host, rest),
        _ => ("", repository),
    }
}

/// The images, kept by repository when several share one: the repository
/// is a row, its tags are the rows under it. Images with no name come last.
fn image_rows(
    app: &App,
    matches: &dyn Fn(&str) -> bool,
    open: &dyn Fn(&str) -> bool,
) -> Vec<TreeItem> {
    let mut by_repo: std::collections::BTreeMap<&str, Vec<&Image>> = Default::default();
    let mut nameless: Vec<&Image> = Vec::new();
    for i in &app.data.images {
        if !(matches(&i.reference()) || matches(&i.repository)) {
            continue;
        }
        if i.dangling() {
            nameless.push(i);
        } else {
            by_repo.entry(&i.repository).or_default().push(i);
        }
    }
    let menu_of = |i: &Image| {
        groups(vec![
            vec![
                with("docker.details", "open", "table-2"),
                with("docker.run_image", "im.run", "play"),
            ],
            vec![
                with("docker.layers", "im.layers", "layers"),
                with("docker.scan", "im.scan", "shield-check"),
            ],
            vec![
                with("docker.pull", "im.pull", "cloud-download").enabled(!i.dangling()),
                with("docker.push", "im.push", "upload").enabled(!i.dangling()),
                with("docker.tag", "im.tag", "tag"),
            ],
            vec![
                with("docker.save_image", "im.save", "archive"),
                with("docker.copy_id", "im.copy_id", "copy"),
            ],
            vec![
                destroy("docker.remove", "im.remove", "trash-2"),
                destroy("docker.force_remove", "im.force_remove", "x"),
            ],
        ])
    };
    let detail_of = |i: &Image| {
        format!(
            "{} · {}",
            format::size(&i.size),
            format::ago(&i.created_since)
        )
    };
    let mut rows = Vec::new();
    for (repository, images) in by_repo {
        let (host, name) = split_repository(repository);
        if images.len() == 1 {
            let i = images[0];
            // Without the host of its registry, which is too long to read.
            let label = format!("{name}:{}", i.tag);
            // A long name leaves no room for the age.
            let detail = if label.chars().count() > 26 {
                format::size(&i.size)
            } else {
                detail_of(i)
            };
            rows.push(
                tree_item(format!("i:{}", i.reference()), label)
                    .icon("package")
                    .detail(detail)
                    .menu(menu_of(i)),
            );
            continue;
        }
        let id = format!("ig:{repository}");
        let count = images.len().to_string();
        let detail = if host.is_empty() {
            count
        } else {
            format!("{count} · {}", registry_label(host))
        };
        rows.push(
            tree_item(&id, name)
                .icon("layers")
                .detail(detail)
                .expandable()
                .expanded(open(&id))
                .children(images.into_iter().map(|i| {
                    let label = if i.tag == "<none>" {
                        short(&i.id).to_string()
                    } else {
                        i.tag.clone()
                    };
                    tree_item(format!("i:{}", i.reference()), label)
                        .detail(detail_of(i))
                        .menu(menu_of(i))
                })),
        );
    }
    rows.extend(nameless.into_iter().map(|i| {
        tree_item(
            format!("i:{}", i.reference()),
            format!("{} {}", t!("docker.untagged"), short(&i.id)),
        )
        .icon("package")
        .detail(detail_of(i))
        .menu(menu_of(i))
    }));
    rows
}

/// The tree of what the engine holds, cut down by the filter.
fn engine_tree(app: &App) -> Node {
    let filter = app.filter.trim().to_lowercase();
    let filtering = !filter.is_empty();
    let matches = |text: &str| !filtering || text.to_lowercase().contains(&filter);
    let open = |id: &str| filtering || app.open.contains(id);
    // A group the filter leaves nothing in is not shown.
    let group = |id: &str,
                 key: &str,
                 count: String,
                 children: Vec<TreeItem>,
                 menu: Vec<MenuItem>|
     -> Option<TreeItem> {
        (!filtering || !children.is_empty()).then(|| {
            tree_item(id, t!(key))
                .strong()
                .detail(count)
                .expandable()
                .expanded(open(id))
                .menu(menu)
                .children(children)
        })
    };

    let projects: Vec<TreeItem> = app
        .data
        .projects()
        .into_iter()
        .filter_map(|(name, containers)| {
            let whole = matches(name);
            let running = containers.iter().filter(|c| c.running()).count();
            let total = containers.len();
            let mut services: std::collections::BTreeMap<&str, Vec<&Container>> =
                Default::default();
            for c in containers {
                if whole || matches(&c.name) || matches(&c.service) || matches(&c.image) {
                    services.entry(&c.service).or_default().push(c);
                }
            }
            if services.is_empty() {
                return None;
            }
            let id = format!("p:{name}");
            let rows = services.into_iter().map(|(service, containers)| {
                let id = format!("s:{name}/{service}");
                let up = containers.iter().filter(|c| c.running()).count();
                health_badge(
                    tree_item(&id, service)
                        .icon(dot(up > 0, false))
                        .detail(format!("{up}/{}", containers.len()))
                        .expandable()
                        .expanded(open(&id))
                        .menu(compose_menu(false))
                        .children(containers.iter().map(|c| container_row(app, c, &c.name))),
                    worst(&containers),
                )
            });
            Some(
                tree_item(&id, name)
                    .icon(dot(running > 0, false))
                    .detail(format!("{running}/{total}"))
                    .expandable()
                    .expanded(open(&id))
                    .menu(compose_menu(true))
                    .children(rows),
            )
        })
        .collect();

    let alone: Vec<&Container> = app
        .data
        .containers
        .iter()
        .filter(|c| c.project.is_empty())
        .collect();
    let alone_running = alone.iter().filter(|c| c.running()).count();
    let alone_total = alone.len();
    let containers: Vec<TreeItem> = alone
        .into_iter()
        .filter(|c| matches(&c.name) || matches(&c.image))
        .map(|c| container_row(app, c, &c.name))
        .collect();

    let images = image_rows(app, &matches, &open);

    let volumes: Vec<TreeItem> = app
        .data
        .volumes
        .iter()
        .filter(|v| matches(&v.name))
        .map(|v| {
            // A volume that has no name but its hash.
            let anonymous = v.name.len() == 64 && v.name.chars().all(|c| c.is_ascii_hexdigit());
            let label = if anonymous {
                format!("{}…", &v.name[..12])
            } else {
                v.name.clone()
            };
            tree_item(format!("v:{}", v.name), label)
                .detail(v.driver.clone())
                .menu(groups(vec![
                    vec![with("docker.browse", "open", "folder-open")],
                    vec![destroy("docker.remove", "vo.remove", "trash-2")],
                ]))
        })
        .collect();

    let networks: Vec<TreeItem> = app
        .data
        .networks
        .iter()
        .filter(|n| matches(&n.name))
        .map(|n| {
            tree_item(format!("n:{}", n.name), &n.name)
                .detail(format!("{} · {}", n.driver, n.scope))
                .menu(groups(vec![
                    vec![with("docker.details", "open", "table-2")],
                    vec![destroy("docker.remove", "ne.remove", "trash-2").enabled(!n.builtin())],
                ]))
        })
        .collect();

    let registries: Vec<TreeItem> = app
        .registry_hosts()
        .into_iter()
        .filter(|host| matches(host) || matches(&crate::actions::registry_name(host)))
        .map(|host| {
            let logged = app.data.logged_in.contains(&host);
            tree_item(format!("r:{host}"), crate::actions::registry_name(&host))
                .icon(dot(logged, false))
                .detail(if logged {
                    t!("docker.logged_in").into_owned()
                } else {
                    String::new()
                })
                .menu(groups(vec![
                    vec![with("docker.browse", "open", "folder-open")],
                    vec![
                        with("docker.login", "rg.login", "log-in"),
                        with("docker.logout", "rg.logout", "log-out").enabled(logged),
                    ],
                    vec![destroy("docker.forget", "rg.forget", "x")
                        .enabled(!logged && app.registries.contains(&host))],
                ]))
        })
        .collect();

    let builders: Vec<TreeItem> = app
        .data
        .builders
        .iter()
        .filter(|b| matches(&b.name))
        .map(|b| {
            let platforms = b.platforms();
            let row = tree_item(format!("b:{}", b.name), &b.name)
                .icon(dot(b.current, false))
                .detail(format!("{} · {}", b.driver, b.status()))
                .menu(groups(vec![
                    vec![with("docker.inspect", "bx.inspect", "info")],
                    vec![
                        with("docker.use", "bx.use", "check").enabled(!b.current),
                        with("docker.builder_prune", "bx.prune", "sparkles"),
                    ],
                    vec![destroy("docker.remove", "bx.remove", "trash-2").enabled(!b.builtin())],
                ]));
            // How many platforms it builds for, when it is more than one.
            if platforms.len() > 1 {
                row.badge(platforms.len().to_string(), Tone::Quiet)
            } else {
                row
            }
        })
        .collect();

    let in_use = app.cli.context.clone().or_else(|| {
        app.data
            .contexts
            .iter()
            .find(|c| c.current)
            .map(|c| c.name.clone())
    });
    let contexts: Vec<TreeItem> = app
        .data
        .contexts
        .iter()
        .filter(|c| matches(&c.name) || matches(&c.docker_endpoint))
        .map(|c| {
            tree_item(format!("x:{}", c.name), &c.name)
                .icon(dot(Some(&c.name) == in_use.as_ref(), false))
                .detail(c.docker_endpoint.clone())
                .menu(groups(vec![
                    vec![with("docker.use", "cx.use", "check")
                        .enabled(Some(&c.name) != in_use.as_ref())],
                    vec![destroy("docker.remove", "cx.remove", "trash-2")
                        .enabled(crate::features::can_remove_context(c))],
                ]))
        })
        .collect();

    let projects_count = app.data.projects().len().to_string();
    let rows: Vec<TreeItem> = [
        group(
            "g.compose",
            "docker.compose",
            projects_count,
            projects,
            Vec::new(),
        ),
        group(
            "g.containers",
            "docker.containers",
            format!("{alone_running}/{alone_total}"),
            containers,
            groups(vec![
                vec![with("docker.new_container", "ct.new", "plus")],
                vec![destroy("docker.prune_containers", "ct.prune", "trash-2")],
            ]),
        ),
        group(
            "g.images",
            "docker.images",
            app.data.images.len().to_string(),
            images,
            groups(vec![
                vec![
                    with("docker.pull_image", "im.pull_new", "cloud-download"),
                    with("docker.load_image", "im.load", "download"),
                ],
                vec![destroy("docker.prune_images", "im.prune", "trash-2")],
            ]),
        ),
        group(
            "g.volumes",
            "docker.volumes",
            app.data.volumes.len().to_string(),
            volumes,
            groups(vec![
                vec![with("docker.new_volume", "vo.new", "plus")],
                vec![destroy("docker.prune_volumes", "vo.prune", "trash-2")],
            ]),
        ),
        group(
            "g.networks",
            "docker.networks",
            app.data.networks.len().to_string(),
            networks,
            groups(vec![
                vec![with("docker.new_network", "ne.new", "plus")],
                vec![destroy("docker.prune_networks", "ne.prune", "trash-2")],
            ]),
        ),
        group(
            "g.registries",
            "docker.registries",
            app.registry_hosts().len().to_string(),
            registries,
            vec![with("docker.add_registry", "rg.add", "log-in")],
        ),
        group(
            "g.builders",
            "docker.builders",
            app.data.builders.len().to_string(),
            builders,
            vec![
                with("docker.new_builder", "bx.new", "plus"),
                with("docker.bake", "bx.bake", "play"),
            ],
        ),
        group(
            "g.contexts",
            "docker.contexts",
            app.data.contexts.len().to_string(),
            contexts,
            vec![with("docker.new_context", "cx.new", "plus")],
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    tree("tree", rows)
}

/// The kind of a Docker file, as a pill after its name.
fn kind_word(kind: Kind) -> String {
    match kind {
        Kind::Compose => t!("docker.kind_compose"),
        Kind::Dockerfile => t!("docker.kind_dockerfile"),
        Kind::Bake => t!("docker.kind_bake"),
        Kind::DevContainer => t!("docker.kind_devcontainer"),
    }
    .into_owned()
}

/// The problems of a file in a note: how many, and where.
fn problems_note(app: &App, path: &std::path::Path) -> Option<Node> {
    let found = app.problems.get(path).filter(|p| !p.is_empty())?;
    let title = if found.len() == 1 {
        t!("docker.problems_one")
    } else {
        t!("docker.problems_other", count = found.len())
    };
    let mut lines = vec![title.into_owned()];
    lines.extend(found.iter().take(5).map(|p| {
        t!(
            "docker.problem_line",
            line = p.line,
            message = p.message.as_str()
        )
        .into_owned()
    }));
    if found.len() > 5 {
        lines.push(t!("docker.problems_more", count = found.len() - 5).into_owned());
    }
    let tone = if found.iter().any(|p| p.error) {
        Tone::Danger
    } else {
        Tone::Warn
    };
    Some(notice(lines.join("\n"), tone))
}

/// The Docker file in front, as a card: its name and kind, its main
/// action, what goes wrong in it.
fn file_block(app: &App) -> Option<Node> {
    let file = app.file.as_ref()?;
    // A dev container has its own card, with its state.
    if file.kind == Kind::DevContainer {
        return None;
    }
    let name = file.path.file_name()?.to_string_lossy().into_owned();
    let mut rows = vec![row([
        text(name).style(TextStyle::Bold).icon("file"),
        badge(kind_word(file.kind), Tone::Quiet),
    ])
    .spacing(8.0)];
    match file.kind {
        Kind::Compose => {
            rows.push(
                row([
                    button(t!("docker.up"), "file.up")
                        .icon("play")
                        .with_label()
                        .button_style(ButtonStyle::Primary)
                        .dropdown([
                            with("docker.up_build", "file.upbuild", "zap"),
                            with("docker.up_watch", "file.upwatch", "eye"),
                            with("docker.watch", "file.watch", "eye"),
                            with("docker.recreate", "file.recreate", "rotate-ccw"),
                        ]),
                    button(t!("docker.down"), "file.down")
                        .icon("square")
                        .with_label()
                        .dropdown([
                            with("docker.down", "file.down", "square"),
                            destroy("docker.down_volumes", "file.downv", "trash-2"),
                            destroy("docker.down_all", "file.downall", "trash-2"),
                        ]),
                    picto("docker.check", "file.check", "shield-check"),
                    picto("docker.go_to", "file.goto", "list-tree"),
                    picto("docker.more", "file.more", "sliders-horizontal"),
                ])
                .spacing(6.0),
            );
            let services: Vec<TreeItem> = file
                .targets
                .iter()
                .filter_map(|t| match &t.what {
                    What::Service(name) => Some(
                        tree_item(t.line.to_string(), name.clone())
                            .icon("package")
                            .tools([with("docker.run_service", "svc.up", "play")]),
                    ),
                    _ => None,
                })
                .collect();
            if !services.is_empty() {
                rows.push(text(t!("docker.services_to_run")).style(TextStyle::Caption));
                rows.push(tree("file.services", services));
            }
        }
        Kind::Dockerfile => {
            rows.push(
                row([
                    button(t!("docker.build_run"), "file.build_run")
                        .icon("play")
                        .with_label()
                        .button_style(ButtonStyle::Primary)
                        .dropdown([
                            with("docker.build", "file.build", "zap"),
                            with(
                                "docker.build_options",
                                "file.build_options",
                                "sliders-horizontal",
                            ),
                        ]),
                    labelled("docker.build", "file.build", "zap"),
                    picto("docker.go_to", "file.goto", "list-tree"),
                ])
                .spacing(6.0),
            );
        }
        Kind::Bake => {
            rows.push(
                row([
                    labelled("docker.bake", "file.bake", "play").button_style(ButtonStyle::Primary),
                    picto("docker.more", "file.bake_options", "sliders-horizontal"),
                    picto("docker.go_to", "file.goto", "list-tree"),
                ])
                .spacing(6.0),
            );
        }
        Kind::DevContainer => {
            rows.push(
                row([
                    labelled("docker.dev_up", "file.up", "play").button_style(ButtonStyle::Primary),
                    picto("docker.more", "file.more", "sliders-horizontal"),
                ])
                .spacing(6.0),
            );
        }
    }
    rows.extend(problems_note(app, &file.path));
    Some(card(rows).spacing(8.0))
}

/// The dev container of the project, when it has one: its state in words,
/// and the one action that fits it.
fn dev_block(app: &App) -> Option<Node> {
    let config = match app.dev.as_ref()? {
        Ok(config) => config,
        Err(e) => {
            return Some(card([
                text(t!("docker.dev_container"))
                    .style(TextStyle::Bold)
                    .icon("package"),
                notice(e.clone(), Tone::Danger),
                picto("docker.dev_open", "dev.open", "file"),
            ]))
        }
    };
    let state = crate::features::dev_state(app, config);
    let (says, tone) = match state {
        Existing::Running => (t!("docker.dev_running"), Tone::Good),
        Existing::Stopped => (t!("docker.dev_stopped"), Tone::Warn),
        Existing::No => (t!("docker.dev_absent"), Tone::Quiet),
    };
    let main = if state == Existing::Running {
        button(t!("docker.dev_open_shell"), "dev.shell").icon("terminal")
    } else {
        button(t!("docker.dev_up"), "dev.up")
            .icon("play")
            .button_style(ButtonStyle::Primary)
    }
    .with_label()
    .dropdown([
        with("docker.dev_up", "dev.up", "play").enabled(state != Existing::Running),
        with("docker.dev_rebuild", "dev.rebuild", "rotate-ccw"),
        with("docker.stop", "dev.stop", "square").enabled(state == Existing::Running),
        destroy("docker.remove", "dev.remove", "trash-2").enabled(state != Existing::No),
    ]);
    Some(
        card([
            text(format!("{} · {}", t!("docker.dev_container"), config.name))
                .style(TextStyle::Bold)
                .icon("package"),
            row([
                badge(says.into_owned(), tone),
                fill(),
                main,
                picto("docker.dev_open", "dev.open", "file"),
            ])
            .spacing(8.0),
        ])
        .spacing(8.0),
    )
}

/// The top of the panel: the choice of engine when there are several, then
/// what refreshes, the console and the menu of what is new.
fn toolbar(app: &App) -> Node {
    let mut bar = Vec::new();
    // A choice only when there is one to make.
    if app.data.contexts.len() > 1 {
        let current = app.cli.context.clone().or_else(|| {
            app.data
                .contexts
                .iter()
                .find(|c| c.current)
                .map(|c| c.name.clone())
        });
        bar.push(select(
            "context",
            app.data.contexts.iter().map(|c| c.name.clone()),
            current,
        ));
    }
    bar.extend([
        fill(),
        picto("docker.refresh", "refresh", "refresh-cw"),
        picto("docker.console", "console", "terminal"),
        button(t!("docker.new_menu"), "")
            .icon("plus")
            .button_style(ButtonStyle::Primary)
            .dropdown(groups(vec![
                vec![
                    with("docker.new_container", "ct.new", "plus"),
                    with("docker.pull_image", "im.pull_new", "cloud-download"),
                    with("docker.new_volume", "vo.new", "database"),
                    with("docker.new_network", "ne.new", "link"),
                ],
                vec![
                    with("docker.new_file_title", "newfile", "file-plus"),
                    with("docker.add_registry", "rg.add", "log-in"),
                ],
                vec![with("docker.cleanup", "cleanup", "sparkles")],
            ])),
    ]);
    row(bar).spacing(4.0)
}

/// What the panel says while it has nothing to list.
fn empty_state() -> Node {
    column([
        space(24.0),
        muted(t!("docker.nothing_yet")),
        row([
            labelled("docker.new_container", "ct.new", "plus").button_style(ButtonStyle::Primary),
            labelled("docker.pull_image", "im.pull_new", "cloud-download"),
        ])
        .spacing(6.0),
    ])
    .spacing(10.0)
}

pub fn panel(app: &App) -> Node {
    let mut body = vec![toolbar(app)];
    if let Some(block) = file_block(app) {
        body.push(block);
    }
    if let Some(block) = dev_block(app) {
        body.push(block);
    }
    for busy in &app.busy {
        body.push(muted(format!("… {busy}")));
    }
    if error_line(&app.error).is_some() {
        body.push(
            column([
                text(t!("docker.not_answering"))
                    .style(TextStyle::Error)
                    .icon("triangle-alert"),
                muted(error_text(&app.error)),
                labelled("docker.retry", "refresh", "refresh-cw"),
            ])
            .spacing(6.0),
        );
    }
    if !app.loaded {
        if app.error.is_empty() {
            body.push(muted(format!("… {}", t!("docker.loading_docker"))));
        }
    } else {
        body.push(input("filter", &app.filter, t!("docker.filter")));
        let nothing = app.data.containers.is_empty()
            && app.data.images.is_empty()
            && app.data.volumes.is_empty();
        if nothing && app.filter.trim().is_empty() {
            body.push(empty_state());
        } else {
            body.push(scroll(engine_tree(app)));
        }
    }
    column(body).spacing(8.0).padding(6.0)
}

fn error_text(error: &str) -> String {
    error.trim().to_string()
}

pub fn console(app: &App) -> Node {
    let mut bar = Vec::new();
    for (i, tab) in app.consoles.iter().enumerate() {
        let title = match tab.session.code() {
            None => format!("● {}", tab.title),
            Some(0) => format!("✓ {}", tab.title),
            Some(code) => format!("✗ {} ({code})", tab.title),
        };
        bar.push(
            button(title, format!("tab:{i}")).button_style(if i == app.console {
                ButtonStyle::Outline
            } else {
                ButtonStyle::Ghost
            }),
        );
        bar.push(picto("docker.close", &format!("close:{i}"), "x"));
    }
    let mut body = vec![row(bar).spacing(4.0)];
    match app.consoles.get(app.console) {
        Some(tab) => {
            let screen = tab.session.with_screen(|s| {
                crate::snapshot::screen("screen", s, std::path::Path::new(""), "")
            });
            if let Some(screen) = screen {
                body.push(Node::Screen(Box::new(screen)));
            }
        }
        None => body.push(muted(t!("docker.console_empty"))),
    }
    column(body).spacing(4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(state: &str) -> Container {
        Container {
            id: "abcdef0123456789".into(),
            name: "web".into(),
            image: "nginx".into(),
            state: state.into(),
            ..Container::default()
        }
    }

    /// No line first, last or twice, and a red entry is the last of its group.
    fn well_made(items: &[MenuItem]) {
        assert!(!items.is_empty());
        assert!(!items[0].separator && !items[items.len() - 1].separator);
        for pair in items.windows(2) {
            assert!(!(pair[0].separator && pair[1].separator));
        }
        for (i, item) in items.iter().enumerate() {
            if item.danger && i + 1 < items.len() {
                assert!(
                    items[i + 1].separator || items[i + 1].danger,
                    "{} is red but not last of its group",
                    item.label
                );
            }
        }
    }

    #[test]
    fn the_menus_are_grouped_without_stray_lines() {
        for state in ["running", "exited", "paused"] {
            well_made(&container_menu(&container(state), "localhost"));
        }
        well_made(&compose_menu(true));
        well_made(&compose_menu(false));
    }

    #[test]
    fn a_stopped_container_cannot_be_stopped_nor_killed() {
        let actions: Vec<String> = container_menu(&container("exited"), "localhost")
            .into_iter()
            .map(|i| i.action)
            .collect();
        assert!(actions.contains(&"ct.start".to_string()));
        assert!(!actions.contains(&"ct.stop".to_string()));
        assert!(!actions.contains(&"ct.kill".to_string()));
    }

    #[test]
    fn a_registry_host_is_named_shortly() {
        assert_eq!(
            registry_label("029643847606.dkr.ecr.eu-west-1.amazonaws.com"),
            "ECR"
        );
        assert_eq!(registry_label("ghcr.io"), "ghcr.io");
        assert_eq!(split_repository("ghcr.io/me/app"), ("ghcr.io", "me/app"));
        assert_eq!(split_repository("me/app"), ("", "me/app"));
        assert_eq!(split_repository("localhost/app"), ("localhost", "app"));
    }

    #[test]
    fn a_health_pill_shows_only_what_is_wrong() {
        let plain = tree_item("c:1", "web");
        assert!(health_badge(plain.clone(), Health::Healthy).badge.is_none());
        assert!(health_badge(plain.clone(), Health::None).badge.is_none());
        assert!(health_badge(plain.clone(), Health::Unhealthy)
            .badge
            .is_some());
        assert!(health_badge(plain, Health::Starting).badge.is_some());
    }
}
