//! The measures of `docker stats`, kept a while to be drawn as curves.

use std::collections::{BTreeMap, VecDeque};

use serde::Deserialize;

/// How many measures of a container are kept.
pub const KEPT: usize = 90;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sample {
    /// Percent of one CPU (it may go over 100 on several).
    pub cpu: f64,
    /// Percent of the memory of the machine (or of the container's limit).
    pub mem: f64,
    pub mem_usage: String,
    pub net: String,
    pub block: String,
    pub pids: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct Line {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "CPUPerc")]
    cpu: String,
    mem_perc: String,
    mem_usage: String,
    #[serde(rename = "NetIO")]
    net: String,
    #[serde(rename = "BlockIO")]
    block: String,
    #[serde(rename = "PIDs")]
    pids: String,
}

/// The format the command is asked in.
pub const FORMAT: &str = "{{json .}}";

fn percent(text: &str) -> f64 {
    text.trim().trim_end_matches('%').parse().unwrap_or(0.0)
}

/// What a `docker stats --no-stream` printed: the short id and the measure
/// of each container.
pub fn parse(out: &str) -> Vec<(String, Sample)> {
    out.lines()
        .filter_map(|l| serde_json::from_str::<Line>(l).ok())
        .filter(|l| !l.id.is_empty())
        .map(|l| {
            (
                l.id.chars().take(12).collect(),
                Sample {
                    cpu: percent(&l.cpu),
                    mem: percent(&l.mem_perc),
                    // `12MiB / 1.9GiB`: the first part says what is used.
                    mem_usage: l.mem_usage,
                    net: l.net,
                    block: l.block,
                    pids: l.pids,
                },
            )
        })
        .collect()
}

/// What the plugin knows of the engine's load.
#[derive(Debug, Default)]
pub struct Load {
    pub history: BTreeMap<String, VecDeque<Sample>>,
}

impl Load {
    /// Adds a round of measures; what is no longer measured is forgotten.
    pub fn add(&mut self, round: Vec<(String, Sample)>) {
        let alive: Vec<String> = round.iter().map(|(id, _)| id.clone()).collect();
        self.history.retain(|id, _| alive.contains(id));
        for (id, sample) in round {
            let list = self.history.entry(id).or_default();
            list.push_back(sample);
            while list.len() > KEPT {
                list.pop_front();
            }
        }
    }

    pub fn last(&self, id: &str) -> Option<&Sample> {
        self.history.get(id.get(..12).unwrap_or(id))?.back()
    }

    pub fn series(&self, id: &str) -> Vec<&Sample> {
        self.history
            .get(id.get(..12).unwrap_or(id))
            .map(|l| l.iter().collect())
            .unwrap_or_default()
    }
}

/// `12MiB / 1.9GiB` as the `12MiB` shown in a narrow row.
pub fn used(mem_usage: &str) -> &str {
    mem_usage.split('/').next().unwrap_or(mem_usage).trim()
}

/// The fonts of the drawings: the first the machine has. A drawing that
/// asks for `sans-serif` alone is left without any text where the machine
/// has no font of that name.
pub const FONT: &str =
    "Inter, Noto Sans, DejaVu Sans, Liberation Sans, Arial, Helvetica, sans-serif";

/// What a number says when it is a size (`4.5MiB`, `1kB`) in bytes.
pub fn bytes(text: &str) -> f64 {
    let text = text.trim();
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let factor = match unit.trim().to_ascii_lowercase().as_str() {
        "kb" => 1e3,
        "kib" => 1024.0,
        "mb" => 1e6,
        "mib" => 1024.0 * 1024.0,
        "gb" => 1e9,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        "tb" => 1e12,
        "tib" => 1024.0_f64.powi(4),
        _ => 1.0,
    };
    digits.parse::<f64>().unwrap_or(0.0) * factor
}

/// A curve as an SVG in the color `ink`, its scale going from 0 to `top`
/// at least. It says nothing: the card around it gives the title.
pub fn curve(values: &[f64], top: f64, ink: &str, dark: bool) -> String {
    const W: f64 = 420.0;
    const H: f64 = 70.0;
    let grid = if dark { "#ffffff22" } else { "#00000018" };
    let fill = format!("{ink}33");
    let top = values.iter().cloned().fold(top, f64::max).max(0.0001);
    let step = if values.len() > 1 {
        W / (KEPT as f64 - 1.0)
    } else {
        0.0
    };
    // The newest value is at the right edge.
    let offset = W - step * (values.len().saturating_sub(1)) as f64;
    let points: Vec<(f64, f64)> = values
        .iter()
        .enumerate()
        .map(|(i, v)| (offset + step * i as f64, H - 4.0 - (v / top) * (H - 12.0)))
        .collect();
    let line: Vec<String> = points
        .iter()
        .map(|(x, y)| format!("{x:.1},{y:.1}"))
        .collect();
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}" font-family="{FONT}" font-size="11"><line x1="0" y1="{b}" x2="{W}" y2="{b}" stroke="{grid}"/><line x1="0" y1="{m}" x2="{W}" y2="{m}" stroke="{grid}" stroke-dasharray="3 3"/>"#,
        b = H - 4.0,
        m = (H - 4.0 + 8.0) / 2.0,
    );
    if let (Some(first), Some(last)) = (points.first(), points.last()) {
        svg.push_str(&format!(
            r#"<polygon points="{},{} {} {},{}" fill="{fill}"/><polyline points="{}" fill="none" stroke="{ink}" stroke-width="1.6"/>"#,
            first.0,
            H - 4.0,
            line.join(" "),
            last.0,
            H - 4.0,
            line.join(" "),
        ));
    }
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = concat!(
        r#"{"BlockIO":"0B / 0B","CPUPerc":"1.50%","Container":"abc","ID":"abcdef0123456789","MemPerc":"0.25%","MemUsage":"4.5MiB / 1.9GiB","Name":"web","NetIO":"1kB / 2kB","PIDs":"3"}"#,
        "\n",
        r#"{"CPUPerc":"--","ID":"112233445566","MemPerc":"--"}"#,
        "\nnot json\n"
    );

    #[test]
    fn the_measures_are_read_by_container() {
        let round = parse(OUT);
        assert_eq!(round.len(), 2);
        assert_eq!(round[0].0, "abcdef012345");
        assert_eq!(round[0].1.cpu, 1.5);
        assert_eq!(round[0].1.mem, 0.25);
        assert_eq!(used(&round[0].1.mem_usage), "4.5MiB");
        // A container that says `--` is at zero, not an error.
        assert_eq!(round[1].1.cpu, 0.0);
    }

    #[test]
    fn only_the_last_measures_are_kept_of_the_containers_still_there() {
        let mut load = Load::default();
        for i in 0..(KEPT + 10) {
            load.add(vec![
                (
                    "aaaaaaaaaaaa".into(),
                    Sample {
                        cpu: i as f64,
                        ..Sample::default()
                    },
                ),
                ("bbbbbbbbbbbb".into(), Sample::default()),
            ]);
        }
        assert_eq!(load.series("aaaaaaaaaaaa").len(), KEPT);
        assert_eq!(
            load.last("aaaaaaaaaaaaffff").unwrap().cpu,
            (KEPT + 9) as f64
        );
        load.add(vec![("bbbbbbbbbbbb".into(), Sample::default())]);
        assert!(load.last("aaaaaaaaaaaa").is_none());
        assert_eq!(load.series("bbbbbbbbbbbb").len(), KEPT);
    }

    #[test]
    fn a_curve_is_an_svg_even_with_one_point_or_none() {
        for values in [vec![], vec![3.0], vec![1.0, 50.0, 20.0]] {
            let svg = curve(&values, 100.0, "#6cb6ff", true);
            assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        }
    }

    #[test]
    fn a_size_is_read_in_bytes() {
        assert_eq!(bytes("1kB"), 1000.0);
        assert_eq!(bytes("2MiB"), 2.0 * 1024.0 * 1024.0);
        assert_eq!(bytes("12"), 12.0);
        assert_eq!(bytes("--"), 0.0);
    }
}
