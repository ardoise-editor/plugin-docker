//! The mistakes of a Dockerfile that its text shows by itself: the rules
//! hadolint is best known for, the ones with a plain answer, and what the
//! file defines (its stages and arguments) to go to.

use ardoise_plugin::lint::{Diagnostic, Edit, Fix, Severity};
use rust_i18n::t;

const INSTRUCTIONS: &[&str] = &[
    "FROM",
    "RUN",
    "CMD",
    "LABEL",
    "MAINTAINER",
    "EXPOSE",
    "ENV",
    "ADD",
    "COPY",
    "ENTRYPOINT",
    "VOLUME",
    "USER",
    "WORKDIR",
    "ARG",
    "ONBUILD",
    "STOPSIGNAL",
    "HEALTHCHECK",
    "SHELL",
];

/// An instruction as the build reads it: lines joined at their `\`.
#[derive(Debug, Clone)]
struct Instruction {
    line: usize,
    last: usize,
    keyword: String,
    /// The column of the keyword.
    col: usize,
    /// What follows the keyword, the lines joined by a space.
    args: String,
}

/// The escape character: a backtick when a directive says so.
fn escape_of(text: &str) -> char {
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with('#') {
            break;
        }
        let body = line.trim_start_matches('#').trim();
        if let Some(value) = body.strip_prefix("escape") {
            if let Some(value) = value.trim_start().strip_prefix('=') {
                return if value.trim() == "`" { '`' } else { '\\' };
            }
        }
    }
    '\\'
}

fn parse(text: &str) -> Vec<Instruction> {
    let escape = escape_of(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        let body = raw.trim_start();
        if body.is_empty() || body.starts_with('#') {
            i += 1;
            continue;
        }
        let col = raw.len() - body.len();
        let start = i;
        let mut joined = String::new();
        let mut current = body.trim_end().to_string();
        loop {
            let continued = current.ends_with(escape);
            if continued {
                current.pop();
            }
            joined.push_str(current.trim_end());
            joined.push(' ');
            if !continued {
                break;
            }
            i += 1;
            // Comments and empty lines inside the instruction are skipped.
            while i < lines.len() && {
                let l = lines[i].trim();
                l.is_empty() || l.starts_with('#')
            } {
                i += 1;
            }
            match lines.get(i) {
                Some(next) => current = next.trim().to_string(),
                None => break,
            }
        }
        let joined = joined.trim().to_string();
        let (keyword, args) = joined
            .split_once(char::is_whitespace)
            .map_or((joined.as_str(), ""), |(k, a)| (k, a.trim()));
        // A here-document runs to its end word.
        let mut last = i.min(lines.len() - 1);
        if let Some(at) = args.find("<<") {
            let word: String = args[at + 2..]
                .trim_start_matches('-')
                .trim_start_matches(['"', '\''])
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !word.is_empty() {
                let mut j = i + 1;
                while j < lines.len() && lines[j].trim() != word {
                    j += 1;
                }
                i = j;
                last = j.min(lines.len() - 1);
            }
        }
        found.push(Instruction {
            line: start,
            last,
            keyword: keyword.to_string(),
            col,
            args: args.to_string(),
        });
        i += 1;
    }
    found
}

/// A thing the file defines: the name of a stage, or an argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub name: String,
    /// `stage` or `arg`.
    pub kind: &'static str,
    pub line: usize,
}

/// The arguments and the named stages, by line.
pub fn definitions(text: &str) -> Vec<Definition> {
    let mut found = Vec::new();
    for ins in parse(text) {
        let keyword = ins.keyword.to_ascii_uppercase();
        let words: Vec<&str> = ins.args.split_whitespace().collect();
        match keyword.as_str() {
            "FROM" => {
                if let Some(name) = words
                    .windows(2)
                    .find(|w| w[0].eq_ignore_ascii_case("as"))
                    .map(|w| w[1])
                {
                    found.push(Definition {
                        name: name.to_string(),
                        kind: "stage",
                        line: ins.line,
                    });
                }
            }
            "ARG" => {
                for word in words {
                    let name = word.split('=').next().unwrap_or(word);
                    found.push(Definition {
                        name: name.to_string(),
                        kind: "arg",
                        line: ins.line,
                    });
                }
            }
            _ => {}
        }
    }
    found
}

/// The distance between two words (for a typo).
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (previous + usize::from(ca != cb))
                .min(row[j] + 1)
                .min(above + 1);
            previous = above;
        }
    }
    row[b.len()]
}

struct Lines<'a> {
    text: Vec<&'a str>,
}

impl Lines<'_> {
    /// Where a word is in the lines of an instruction: (line, column).
    fn find(&self, ins: &Instruction, needle: &str) -> Option<(usize, usize)> {
        (ins.line..=ins.last).find_map(|l| {
            self.text
                .get(l)
                .and_then(|raw| raw.find(needle))
                .map(|c| (l, c))
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn say(
    out: &mut Vec<Diagnostic>,
    line: usize,
    col: usize,
    len: usize,
    severity: Severity,
    code: &str,
    message: String,
    fixes: Vec<Fix>,
) {
    out.push(Diagnostic {
        line,
        col,
        end_line: line,
        end_col: col + len,
        severity,
        message,
        code: Some(code.to_string()),
        source: "Docker".into(),
        fixes,
    });
}

fn replacing(line: usize, col: usize, len: usize, with: &str, title: String, safe: bool) -> Fix {
    Fix {
        title,
        edits: vec![Edit {
            line,
            col,
            end_line: line,
            end_col: col + len,
            text: with.to_string(),
        }],
        safe,
    }
}

/// Whether a word of a shell line is the program of a command: after the
/// start of the line or a `&&`, `;`, `|`, `||`.
fn runs(command: &str, program: &str) -> bool {
    command
        .split(['&', ';', '|', '(', '`'])
        .any(|part| part.split_whitespace().next() == Some(program))
}

/// The `RUN` line of a shell form: without its options (`--mount=…`).
fn shell_of(args: &str) -> String {
    let mut rest = args.trim_start();
    while rest.starts_with("--") {
        rest = rest
            .split_once(char::is_whitespace)
            .map_or("", |(_, tail)| tail.trim_start());
    }
    rest.to_string()
}

pub fn looks_secret(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    // `DB_PASSWORD_FILE` points at a secret, `TOKEN_SIZE` is a number.
    if [
        "_FILE", "_PATH", "_DIR", "_SIZE", "_LENGTH", "_URL", "_NAME", "_TTL",
    ]
    .iter()
    .any(|end| name.ends_with(end))
    {
        return false;
    }
    [
        "PASSWORD",
        "PASSWD",
        "SECRET",
        "TOKEN",
        "API_KEY",
        "APIKEY",
        "PRIVATE_KEY",
    ]
    .iter()
    .any(|w| name.contains(w))
}

pub fn lint(text: &str) -> Vec<Diagnostic> {
    let all = parse(text);
    let lines = Lines {
        text: text.lines().collect(),
    };
    let mut out = Vec::new();
    // The stages seen so far, by name; those that come later.
    let stage_names: Vec<(String, usize)> = definitions(text)
        .into_iter()
        .filter(|d| d.kind == "stage")
        .map(|d| (d.name.to_lowercase(), d.line))
        .collect();
    let mut stage = 0usize;
    let mut seen_from = false;
    let mut seen_names: Vec<String> = Vec::new();
    // In the stage being read: the CMD and ENTRYPOINT before the last.
    let mut commands: Vec<&Instruction> = Vec::new();
    let mut entrypoints: Vec<&Instruction> = Vec::new();
    let mut last_user: Option<&Instruction> = None;
    let flush = |commands: &mut Vec<&Instruction>,
                 entrypoints: &mut Vec<&Instruction>,
                 out: &mut Vec<Diagnostic>| {
        for (list, key) in [(&*commands, "CMD"), (&*entrypoints, "ENTRYPOINT")] {
            for earlier in list.iter().take(list.len().saturating_sub(1)) {
                say(
                    out,
                    earlier.line,
                    earlier.col,
                    key.len(),
                    Severity::Warning,
                    "multiple-commands",
                    t!("docker.lint_multiple", keyword = key).into_owned(),
                    Vec::new(),
                );
            }
        }
        commands.clear();
        entrypoints.clear();
    };

    for ins in &all {
        let keyword = ins.keyword.to_ascii_uppercase();
        let kw_len = ins.keyword.len();
        if !INSTRUCTIONS.contains(&keyword.as_str()) {
            let nearest = INSTRUCTIONS
                .iter()
                .min_by_key(|k| distance(k, &keyword))
                .filter(|k| distance(k, &keyword) <= 2);
            let fixes = nearest
                .map(|k| {
                    vec![replacing(
                        ins.line,
                        ins.col,
                        kw_len,
                        k,
                        t!("docker.lint_replace_with", word = *k).into_owned(),
                        false,
                    )]
                })
                .unwrap_or_default();
            say(
                &mut out,
                ins.line,
                ins.col,
                kw_len,
                Severity::Error,
                "unknown-instruction",
                t!("docker.lint_unknown", word = ins.keyword).into_owned(),
                fixes,
            );
            continue;
        }
        let words: Vec<&str> = ins.args.split_whitespace().collect();
        if keyword == "FROM" {
            flush(&mut commands, &mut entrypoints, &mut out);
            if seen_from {
                stage += 1;
            }
            seen_from = true;
            last_user = None;
            let image = words.iter().find(|w| !w.starts_with("--")).copied();
            let alias = words
                .windows(2)
                .find(|w| w[0].eq_ignore_ascii_case("as"))
                .map(|w| w[1].to_lowercase());
            if let Some(alias) = &alias {
                if seen_names.contains(alias) {
                    let (l, c) = lines
                        .find(ins, words[words.len() - 1])
                        .unwrap_or((ins.line, ins.col));
                    say(
                        &mut out,
                        l,
                        c,
                        alias.len(),
                        Severity::Error,
                        "duplicate-stage",
                        t!("docker.lint_duplicate_stage", name = alias.as_str()).into_owned(),
                        Vec::new(),
                    );
                }
                seen_names.push(alias.clone());
            }
            if let Some(image) = image {
                let earlier = seen_names.iter().any(|n| n.eq_ignore_ascii_case(image));
                let name = image.split('@').next().unwrap_or(image);
                let tag = name
                    .rsplit_once(':')
                    .filter(|(_, t)| !t.contains('/'))
                    .map(|(_, t)| t);
                let pinned = image.contains('@') || tag.is_some_and(|t| t != "latest");
                if !earlier && !image.contains('$') && image != "scratch" && !pinned {
                    let (l, c) = lines.find(ins, image).unwrap_or((ins.line, ins.col));
                    say(
                        &mut out,
                        l,
                        c,
                        image.len(),
                        Severity::Warning,
                        "unpinned-image",
                        t!("docker.lint_unpinned", image = image).into_owned(),
                        Vec::new(),
                    );
                }
            }
            continue;
        }
        if !seen_from && keyword != "ARG" {
            say(
                &mut out,
                ins.line,
                ins.col,
                kw_len,
                Severity::Error,
                "from-first",
                t!("docker.lint_from_first").into_owned(),
                Vec::new(),
            );
            continue;
        }
        match keyword.as_str() {
            "RUN" => {
                let mut command = shell_of(&ins.args);
                // `RUN <<EOF`: the body is a script of the shell. With
                // another interpreter in front (`RUN python3 <<EOF`) it
                // is not, and is left alone.
                if command.starts_with("<<") {
                    command = lines
                        .text
                        .get(ins.line + 1..ins.last)
                        .unwrap_or_default()
                        .iter()
                        .map(|l| l.trim())
                        .filter(|l| !l.is_empty() && !l.starts_with('#'))
                        .collect::<Vec<_>>()
                        .join(" ; ");
                }
                if runs(&command, "sudo") {
                    let (l, c) = lines.find(ins, "sudo").unwrap_or((ins.line, ins.col));
                    say(
                        &mut out,
                        l,
                        c,
                        4,
                        Severity::Warning,
                        "sudo",
                        t!("docker.lint_sudo").into_owned(),
                        Vec::new(),
                    );
                }
                if runs(&command, "cd") {
                    let (l, c) = lines.find(ins, "cd ").unwrap_or((ins.line, ins.col));
                    say(
                        &mut out,
                        l,
                        c,
                        2,
                        Severity::Info,
                        "cd-in-run",
                        t!("docker.lint_cd").into_owned(),
                        Vec::new(),
                    );
                }
                for tool in ["apt-get", "apt"] {
                    let install = format!("{tool} install");
                    if command.contains(&install) {
                        let at = lines.find(ins, &install);
                        if let Some((l, c)) = at {
                            let after = c + install.len();
                            let unattended = words.iter().any(|w| {
                                matches!(*w, "-y" | "--yes" | "-qq" | "--assume-yes")
                                    || (w.starts_with('-')
                                        && !w.starts_with("--")
                                        && w.contains('y'))
                            });
                            if !unattended {
                                say(
                                    &mut out,
                                    l,
                                    c,
                                    install.len(),
                                    Severity::Error,
                                    "apt-yes",
                                    t!("docker.lint_apt_yes").into_owned(),
                                    vec![replacing(
                                        l,
                                        after,
                                        0,
                                        " -y",
                                        t!("docker.lint_add_option", option = "-y").into_owned(),
                                        false,
                                    )],
                                );
                            }
                            if !command.contains("--no-install-recommends") {
                                say(
                                    &mut out,
                                    l,
                                    c,
                                    install.len(),
                                    Severity::Info,
                                    "apt-recommends",
                                    t!("docker.lint_apt_recommends").into_owned(),
                                    vec![replacing(
                                        l,
                                        after,
                                        0,
                                        " --no-install-recommends",
                                        t!(
                                            "docker.lint_add_option",
                                            option = "--no-install-recommends"
                                        )
                                        .into_owned(),
                                        false,
                                    )],
                                );
                            }
                            if !command.contains("/var/lib/apt/lists") && tool == "apt-get" {
                                say(
                                    &mut out,
                                    l,
                                    c,
                                    install.len(),
                                    Severity::Info,
                                    "apt-lists",
                                    t!("docker.lint_apt_lists").into_owned(),
                                    Vec::new(),
                                );
                            }
                        }
                    }
                    if command.contains(&format!("{tool} update")) && !command.contains(&install) {
                        let (l, c) = lines
                            .find(ins, &format!("{tool} update"))
                            .unwrap_or((ins.line, ins.col));
                        say(
                            &mut out,
                            l,
                            c,
                            tool.len() + 7,
                            Severity::Warning,
                            "apt-update-alone",
                            t!("docker.lint_apt_update").into_owned(),
                            Vec::new(),
                        );
                    }
                }
                if command.contains("apk add") && !command.contains("--no-cache") {
                    if let Some((l, c)) = lines.find(ins, "apk add") {
                        say(
                            &mut out,
                            l,
                            c,
                            7,
                            Severity::Info,
                            "apk-cache",
                            t!("docker.lint_apk").into_owned(),
                            vec![replacing(
                                l,
                                c + 7,
                                0,
                                " --no-cache",
                                t!("docker.lint_add_option", option = "--no-cache").into_owned(),
                                false,
                            )],
                        );
                    }
                }
                if (command.contains("pip install") || command.contains("pip3 install"))
                    && !command.contains("--no-cache-dir")
                {
                    if let Some((l, c)) = lines.find(ins, "install") {
                        say(
                            &mut out,
                            l,
                            c,
                            7,
                            Severity::Info,
                            "pip-cache",
                            t!("docker.lint_pip").into_owned(),
                            vec![replacing(
                                l,
                                c + 7,
                                0,
                                " --no-cache-dir",
                                t!("docker.lint_add_option", option = "--no-cache-dir")
                                    .into_owned(),
                                false,
                            )],
                        );
                    }
                }
            }
            "ADD" | "COPY" => {
                let paths: Vec<&str> = words
                    .iter()
                    .filter(|w| !w.starts_with("--"))
                    .copied()
                    .collect();
                let heredoc = ins.args.contains("<<");
                if paths.len() < 2 && !heredoc && !ins.args.trim_start().starts_with('[') {
                    say(
                        &mut out,
                        ins.line,
                        ins.col,
                        kw_len,
                        Severity::Error,
                        "copy-arguments",
                        t!("docker.lint_copy_args", keyword = keyword.as_str()).into_owned(),
                        Vec::new(),
                    );
                }
                if keyword == "COPY" {
                    if let Some(from) = words.iter().find_map(|w| w.strip_prefix("--from=")) {
                        let lower = from.to_lowercase();
                        let earlier = seen_names.contains(&lower);
                        let index = from.parse::<usize>().ok();
                        let later = stage_names
                            .iter()
                            .any(|(n, l)| *n == lower && *l > ins.line);
                        let (l, c) = lines
                            .find(ins, &format!("--from={from}"))
                            .unwrap_or((ins.line, ins.col));
                        if later {
                            say(
                                &mut out,
                                l,
                                c,
                                from.len() + 7,
                                Severity::Error,
                                "stage-after",
                                t!("docker.lint_stage_after", name = from).into_owned(),
                                Vec::new(),
                            );
                        } else if index.is_some_and(|i| i >= stage) {
                            say(
                                &mut out,
                                l,
                                c,
                                from.len() + 7,
                                Severity::Error,
                                "stage-index",
                                t!("docker.lint_stage_index", index = from).into_owned(),
                                Vec::new(),
                            );
                        } else if index.is_none()
                            && !earlier
                            && !from.contains(['/', ':', '.', '$', '@'])
                        {
                            say(
                                &mut out,
                                l,
                                c,
                                from.len() + 7,
                                Severity::Warning,
                                "unknown-stage",
                                t!("docker.lint_unknown_stage", name = from).into_owned(),
                                Vec::new(),
                            );
                        }
                    }
                }
                if keyword == "ADD"
                    && !words
                        .iter()
                        .any(|w| w.starts_with("--checksum") || w.starts_with("--keep-git-dir"))
                {
                    let source = paths.first().copied().unwrap_or_default();
                    let remote = ["http://", "https://", "git@", "git://", "ftp://"]
                        .iter()
                        .any(|p| source.starts_with(p));
                    let archive = [
                        ".tar", ".tgz", ".tar.gz", ".tar.bz2", ".tbz2", ".tar.xz", ".txz",
                        ".tar.zst",
                    ]
                    .iter()
                    .any(|e| source.to_lowercase().ends_with(e));
                    if !remote && !archive && !source.contains('$') && !heredoc {
                        say(
                            &mut out,
                            ins.line,
                            ins.col,
                            kw_len,
                            Severity::Warning,
                            "add-instead-of-copy",
                            t!("docker.lint_add").into_owned(),
                            vec![replacing(
                                ins.line,
                                ins.col,
                                3,
                                "COPY",
                                t!("docker.lint_replace_with", word = "COPY").into_owned(),
                                true,
                            )],
                        );
                    }
                }
            }
            "WORKDIR" => {
                let path = ins.args.trim().trim_matches(['"', '\'']);
                let windows = path.chars().nth(1) == Some(':');
                if !path.is_empty() && !path.starts_with(['/', '$']) && !windows {
                    let (l, c) = lines.find(ins, path).unwrap_or((ins.line, ins.col));
                    say(
                        &mut out,
                        l,
                        c,
                        path.len(),
                        Severity::Warning,
                        "workdir-relative",
                        t!("docker.lint_workdir").into_owned(),
                        Vec::new(),
                    );
                }
            }
            "MAINTAINER" => {
                let who = ins.args.trim().trim_matches(['"', '\'']);
                say(
                    &mut out,
                    ins.line,
                    ins.col,
                    kw_len,
                    Severity::Info,
                    "maintainer",
                    t!("docker.lint_maintainer").into_owned(),
                    vec![Fix {
                        title: t!("docker.lint_use_label").into_owned(),
                        edits: vec![Edit {
                            line: ins.line,
                            col: ins.col,
                            end_line: ins.last,
                            end_col: lines.text.get(ins.last).map_or(0, |l| l.len()),
                            text: format!(
                                "LABEL org.opencontainers.image.authors=\"{}\"",
                                who.replace('"', "\\\"")
                            ),
                        }],
                        safe: false,
                    }],
                );
            }
            "EXPOSE" => {
                for word in &words {
                    let (port, proto) = word.split_once('/').unwrap_or((word, "tcp"));
                    let numbers = port
                        .split('-')
                        .all(|n| n.parse::<u32>().is_ok_and(|n| n <= 65535));
                    let known =
                        word.contains('$') || (numbers && matches!(proto, "tcp" | "udp" | "sctp"));
                    if !known {
                        let (l, c) = lines.find(ins, word).unwrap_or((ins.line, ins.col));
                        say(
                            &mut out,
                            l,
                            c,
                            word.len(),
                            Severity::Error,
                            "expose-invalid",
                            t!("docker.lint_expose", port = *word).into_owned(),
                            Vec::new(),
                        );
                    }
                }
            }
            "ENV" | "ARG" => {
                for word in &words {
                    if let Some((name, value)) = word.split_once('=') {
                        let value = value.trim_matches(['"', '\'']);
                        if looks_secret(name) && !value.is_empty() && !value.starts_with('$') {
                            let (l, c) = lines.find(ins, word).unwrap_or((ins.line, ins.col));
                            say(
                                &mut out,
                                l,
                                c,
                                word.len(),
                                Severity::Warning,
                                "secret-in-image",
                                t!("docker.lint_secret", name = name).into_owned(),
                                Vec::new(),
                            );
                        }
                    }
                    // The old form of ENV has one name only.
                    if keyword == "ENV" && !word.contains('=') {
                        break;
                    }
                }
            }
            "CMD" => commands.push(ins),
            "ENTRYPOINT" => entrypoints.push(ins),
            "USER" => last_user = Some(ins),
            _ => {}
        }
        if keyword == "USER" {
            continue;
        }
    }
    flush(&mut commands, &mut entrypoints, &mut out);
    if let Some(user) = last_user {
        let who = user.args.split(':').next().unwrap_or_default().trim();
        if who == "root" || who == "0" {
            say(
                &mut out,
                user.line,
                user.col,
                user.keyword.len(),
                Severity::Warning,
                "user-root",
                t!("docker.lint_user_root").into_owned(),
                Vec::new(),
            );
        }
    }
    out.sort_by_key(|d| (d.line, d.col));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(text: &str) -> Vec<(usize, String)> {
        lint(text)
            .into_iter()
            .map(|d| (d.line, d.code.unwrap()))
            .collect()
    }

    #[test]
    fn a_clean_file_is_clean() {
        let text = "# syntax=docker/dockerfile:1\nFROM rust:1.90 AS build\nWORKDIR /src\nCOPY . .\nRUN cargo build --release\n\nFROM debian:12-slim\nRUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \\\n && rm -rf /var/lib/apt/lists/*\nCOPY --from=build /src/target/release/app /usr/bin/app\nEXPOSE 8080 53/udp 9000-9010\nUSER nobody\nCMD [\"app\"]\n";
        assert_eq!(codes(text), []);
    }

    #[test]
    fn instructions_in_the_wrong_place_or_unknown() {
        let found = lint("RUN echo\nFORM debian:12\nRUNN x\n");
        let said: Vec<(usize, &str)> = found
            .iter()
            .map(|d| (d.line, d.code.as_deref().unwrap()))
            .collect();
        assert_eq!(
            said,
            [
                (0, "from-first"),
                (1, "unknown-instruction"),
                (2, "unknown-instruction")
            ]
        );
        assert_eq!(found[1].fixes[0].edits[0].text, "FROM");
        assert_eq!(found[2].fixes[0].edits[0].text, "RUN");
        // An ARG may come before the first FROM.
        assert_eq!(codes("ARG V=1\nFROM a:${V}\n"), []);
        assert!(lint("FROM x:1\nQQQQQQ y\n")[0].fixes.is_empty());
    }

    #[test]
    fn an_image_without_a_version_is_told() {
        let c = codes("FROM node\nFROM node:latest AS b\nFROM b\nFROM scratch\nFROM node:20@sha256:abc\nFROM $BASE\nFROM x:1\n");
        assert_eq!(
            c,
            [
                (0, "unpinned-image".to_string()),
                (1, "unpinned-image".into())
            ]
        );
        let d = &lint("FROM node:latest\n")[0];
        assert_eq!((d.col, d.end_col), (5, 16));
    }

    #[test]
    fn stages_are_named_once_and_copied_from_what_exists() {
        let c = codes(
            "FROM a:1 AS one\nFROM b:1 AS one\nFROM c:1\nCOPY --from=one /a /b\nCOPY --from=two /a /b\nCOPY --from=nginx:1 /a /b\nCOPY --from=0 /a /b\nCOPY --from=5 /a /b\nCOPY --from=late /a /b\nFROM d:1 AS late\n",
        );
        assert_eq!(
            c,
            [
                (1, "duplicate-stage".to_string()),
                (4, "unknown-stage".into()),
                (7, "stage-index".into()),
                (8, "stage-after".into()),
            ]
        );
    }

    #[test]
    fn apt_apk_and_pip_without_the_usual_options() {
        let text = "FROM debian:12\nRUN apt-get update\nRUN apt-get update && apt-get install curl\nRUN apk add git\nRUN pip install flask\n";
        let found = lint(text);
        let said: Vec<(usize, &str)> = found
            .iter()
            .map(|d| (d.line, d.code.as_deref().unwrap()))
            .collect();
        assert_eq!(
            said,
            [
                (1, "apt-update-alone"),
                (2, "apt-yes"),
                (2, "apt-recommends"),
                (2, "apt-lists"),
                (3, "apk-cache"),
                (4, "pip-cache"),
            ]
        );
        let yes = found
            .iter()
            .find(|d| d.code.as_deref() == Some("apt-yes"))
            .unwrap();
        let edit = &yes.fixes[0].edits[0];
        let line = text.lines().nth(2).unwrap();
        let mut fixed = line.to_string();
        fixed.insert_str(edit.col, &edit.text);
        assert_eq!(fixed, "RUN apt-get update && apt-get install -y curl");
        assert_eq!(codes("FROM a:1\nRUN apt-get install -qq x --no-install-recommends && rm -rf /var/lib/apt/lists/*\n"), []);
        assert_eq!(codes("FROM a:1\nRUN apt-get install -yq x --no-install-recommends && rm -rf /var/lib/apt/lists/*\n"), []);
    }

    #[test]
    fn add_is_copy_unless_it_fetches_or_unpacks() {
        let c = codes("FROM a:1\nADD . /app\nADD https://x.io/f /f\nADD a.tar.gz /a\nADD --checksum=sha256:1 x /x\nCOPY only\nADD $SRC /x\n");
        assert_eq!(
            c,
            [
                (1, "add-instead-of-copy".to_string()),
                (5, "copy-arguments".into())
            ]
        );
        let d = &lint("FROM a:1\nADD . /app\n")[0];
        assert!(d.fixes[0].safe);
        assert_eq!(d.fixes[0].edits[0].text, "COPY");
    }

    #[test]
    fn small_mistakes_with_a_plain_answer() {
        let c = codes("FROM a:1\nRUN cd /x && make\nRUN sudo make\nWORKDIR app\nWORKDIR /ok\nWORKDIR $HOME\nEXPOSE 80 99999 http\nMAINTAINER me <m@x.io>\nENV DB_PASSWORD=hunter2 NAME=x\nARG TOKEN\nENV API_TOKEN=$TOKEN\n");
        assert_eq!(
            c,
            [
                (1, "cd-in-run".to_string()),
                (2, "sudo".into()),
                (3, "workdir-relative".into()),
                (6, "expose-invalid".into()),
                (6, "expose-invalid".into()),
                (7, "maintainer".into()),
                (8, "secret-in-image".into()),
            ]
        );
    }

    #[test]
    fn only_the_last_cmd_counts_and_the_last_user_is_not_root() {
        let c = codes("FROM a:1\nCMD a\nCMD b\nENTRYPOINT x\nENTRYPOINT y\nFROM b:1\nCMD c\nUSER app\nUSER root\n");
        assert_eq!(
            c,
            [
                (1, "multiple-commands".to_string()),
                (3, "multiple-commands".into()),
                (8, "user-root".into()),
            ]
        );
        assert_eq!(codes("FROM a:1\nUSER root\nUSER 1000:1000\n"), []);
    }

    #[test]
    fn a_continued_instruction_is_one_and_a_heredoc_is_left_alone() {
        let text = "FROM a:1\nRUN echo a \\\n  # a comment\n  && sudo b\nRUN python3 <<EOF\nsudo x\nADD y\nEOF\nCOPY a b\n";
        let found = codes(text);
        assert_eq!(found, [(3, "sudo".to_string())]);
        let d = &lint(text)[0];
        assert_eq!(&text.lines().nth(d.line).unwrap()[d.col..d.end_col], "sudo");
    }

    #[test]
    fn the_script_of_a_shell_heredoc_is_read() {
        let text = "FROM a:1\nRUN <<EOF\nset -e\nsudo make\napt-get install curl\nEOF\n";
        let found = codes(text);
        assert!(found.contains(&(3, "sudo".to_string())), "{found:?}");
        assert!(found.iter().any(|(_, c)| c == "apt-yes"), "{found:?}");
    }

    #[test]
    fn a_backtick_may_be_the_escape() {
        let text = "# escape=`\nFROM a:1\nRUN echo a `\n  && sudo b\n";
        assert_eq!(codes(text), [(3, "sudo".to_string())]);
    }

    #[test]
    fn the_stages_and_arguments_are_defined_by_line() {
        let found: Vec<(String, &str, usize)> =
            definitions("ARG V=1 W\nFROM a:${V} AS build\nFROM b\nFROM c AS final\n")
                .into_iter()
                .map(|d| (d.name, d.kind, d.line))
                .collect();
        assert_eq!(
            found,
            [
                ("V".to_string(), "arg", 0),
                ("W".into(), "arg", 0),
                ("build".into(), "stage", 1),
                ("final".into(), "stage", 3),
            ]
        );
    }

    #[test]
    fn typos_are_close_words() {
        assert_eq!(distance("FORM", "FROM"), 2);
        assert_eq!(distance("RUN", "RUN"), 0);
        assert!(distance("ZZZZ", "FROM") > 2);
    }

    #[test]
    fn a_name_that_points_at_a_secret_is_not_one() {
        assert!(looks_secret("DB_PASSWORD"));
        assert!(!looks_secret("DB_PASSWORD_FILE"));
        assert!(!looks_secret("TOKEN_SIZE"));
    }
}
