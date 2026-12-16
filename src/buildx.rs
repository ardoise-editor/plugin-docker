//! Builders (`docker buildx`) and bake files: what is listed, and the
//! commands made from what the user chose.

use std::path::Path;

use serde::Deserialize;

use crate::commands::{words, Form};
use crate::engine::{name_arg, split_words};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Builder {
    pub name: String,
    pub driver: String,
    pub current: bool,
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Node {
    pub status: String,
    pub platforms: Vec<String>,
    pub error: String,
}

impl Builder {
    /// `running`, `inactive`, `error`…: the worst of its nodes.
    pub fn status(&self) -> String {
        if self.nodes.iter().any(|n| !n.error.is_empty()) {
            return "error".into();
        }
        self.nodes
            .first()
            .map(|n| n.status.to_lowercase())
            .unwrap_or_default()
    }

    pub fn platforms(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .nodes
            .iter()
            .flat_map(|n| n.platforms.iter().cloned())
            .collect();
        all.sort();
        all.dedup();
        all
    }

    /// The one every install has and cannot lose.
    pub fn builtin(&self) -> bool {
        self.name == "default" || self.name.starts_with("desktop-")
    }
}

/// The builders of `docker buildx ls --format json` (one object a line).
pub fn parse_builders(out: &str) -> Vec<Builder> {
    out.lines()
        .filter_map(|l| serde_json::from_str::<Builder>(l).ok())
        .filter(|b| !b.name.is_empty())
        .collect()
}

/// The targets `docker buildx bake --list=targets` prints, after its
/// titles: `name<TAB>description`.
pub fn parse_targets(out: &str) -> Vec<String> {
    out.lines()
        .skip(1)
        .filter_map(|l| l.split('\t').next())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// `docker buildx create` from its dialog.
pub fn create(form: &Form) -> Result<Vec<String>, String> {
    let mut args = words(&["buildx", "create", "--name"]);
    args.push(name_arg(form.get("name"))?.to_string());
    let driver = form.get("driver");
    if !driver.is_empty() {
        args.push("--driver".into());
        args.push(name_arg(driver)?.to_string());
    }
    let platforms = split_words(form.get("platforms"))?.join(",");
    if !platforms.is_empty() {
        args.push("--platform".into());
        args.push(name_arg(&platforms)?.to_string());
    }
    if form.on("use") {
        args.push("--use".into());
    }
    if form.on("bootstrap") {
        args.push("--bootstrap".into());
    }
    Ok(args)
}

/// `docker buildx bake`, to be run in the folder of the file.
pub fn bake(form: &Form) -> Result<Vec<String>, String> {
    let mut args = words(&["buildx", "bake"]);
    let file = form.get("file");
    if !file.is_empty() {
        args.push("-f".into());
        args.push(file.to_string());
    }
    let builder = form.get("builder");
    if !builder.is_empty() {
        args.push("--builder".into());
        args.push(name_arg(builder)?.to_string());
    }
    for value in split_words(form.get("set"))? {
        args.push("--set".into());
        args.push(value);
    }
    for (flag, on) in [
        ("--no-cache", form.on("no_cache")),
        ("--pull", form.on("pull")),
        ("--load", form.on("load")),
        ("--push", form.on("push")),
        ("--print", form.on("print")),
    ] {
        if on {
            args.push(flag.into());
        }
    }
    args.extend(split_words(form.get("options"))?);
    for target in split_words(form.get("target"))? {
        args.push(name_arg(&target)?.to_string());
    }
    Ok(args)
}

/// Whether a file is a bake definition.
pub fn is_bake(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ["docker-bake", "docker-compose-bake"].iter().any(|base| {
        name.strip_prefix(base)
            .is_some_and(|rest| rest.ends_with(".hcl") || rest.ends_with(".json"))
    })
}

/// The targets of a bake file by their lines (from 0): `target "app" {`,
/// `group "default" {`.
pub fn targets_in(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .enumerate()
        .filter_map(|(line, content)| {
            let body = content.trim_start();
            let rest = body
                .strip_prefix("target")
                .or_else(|| body.strip_prefix("group"))?;
            if !rest.starts_with(char::is_whitespace) {
                return None;
            }
            let name = rest.trim_start().trim_start_matches('"');
            let name: String = name
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                .collect();
            (!name.is_empty()).then_some((line, name))
        })
        .collect()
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
    fn the_builders_come_with_their_status_and_platforms() {
        let out = concat!(
            r#"{"Name":"default","Driver":"docker","Current":true,"Nodes":[{"Status":"running","Platforms":["linux/amd64","linux/386"]}]}"#,
            "\n",
            r#"{"Name":"remote","Driver":"docker-container","Nodes":[{"Status":"inactive","Error":"refused"}]}"#,
            "\n"
        );
        let builders = parse_builders(out);
        assert_eq!(builders.len(), 2);
        assert!(builders[0].current && builders[0].builtin());
        assert_eq!(builders[0].status(), "running");
        assert_eq!(builders[0].platforms(), ["linux/386", "linux/amd64"]);
        assert_eq!(builders[1].status(), "error");
        assert!(!builders[1].builtin());
    }

    #[test]
    fn the_targets_come_after_the_titles() {
        assert_eq!(
            parse_targets("TARGET\tDESCRIPTION\napp\t\ndefault\tapp, web\n\nweb\t\n"),
            ["app", "default", "web"]
        );
        assert!(parse_targets("").is_empty());
    }

    #[test]
    fn a_builder_is_made_from_its_dialog() {
        let f = form(
            &[
                ("name", "multi"),
                ("driver", "docker-container"),
                ("platforms", "linux/amd64 linux/arm64"),
            ],
            &["use"],
        );
        assert_eq!(
            create(&f).unwrap().join(" "),
            "buildx create --name multi --driver docker-container --platform linux/amd64,linux/arm64 --use"
        );
        assert!(create(&form(&[("name", "-x")], &[])).is_err());
        assert!(create(&Form::default()).is_err());
    }

    #[test]
    fn a_bake_names_its_file_its_targets_and_what_it_changes() {
        let f = form(
            &[
                ("file", "/p/docker-bake.hcl"),
                ("builder", "multi"),
                ("set", "*.platform=linux/arm64 app.tags=a:1"),
                ("target", "app web"),
            ],
            &["push", "no_cache"],
        );
        assert_eq!(
            bake(&f).unwrap().join("|"),
            "buildx|bake|-f|/p/docker-bake.hcl|--builder|multi|--set|*.platform=linux/arm64|--set|app.tags=a:1|--no-cache|--push|app|web"
        );
        assert!(bake(&form(&[("target", "--push")], &[])).is_err());
    }

    #[test]
    fn bake_files_are_known_and_their_targets_found() {
        assert!(is_bake(Path::new("/a/docker-bake.hcl")));
        assert!(is_bake(Path::new("docker-bake.override.json")));
        assert!(!is_bake(Path::new("bake.hcl")));
        let text = "variable \"T\" {}\ngroup \"default\" {\n}\n  target \"app\" {\n}\ntargets = []\ntarget web {\n}\n";
        assert_eq!(
            targets_in(text),
            [
                (1, "default".to_string()),
                (3, "app".into()),
                (6, "web".into())
            ]
        );
    }
}
