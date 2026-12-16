//! A network and the containers on it, drawn as an SVG.

use serde_json::Value;

/// A container on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub ip: String,
    pub running: bool,
    /// The other networks it is on: it is what links them.
    pub also: Vec<String>,
}

/// The containers of a `docker network inspect`: (name, address).
pub fn members_of(inspect: &Value) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = inspect
        .pointer("/Containers")
        .and_then(Value::as_object)
        .map(|map| {
            map.values()
                .map(|c| {
                    let said = |key: &str| c[key].as_str().unwrap_or_default().to_string();
                    (said("Name"), said("IPv4Address"))
                })
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// The subnets of a network, as written in its inspect.
pub fn subnets_of(inspect: &Value) -> Vec<String> {
    inspect
        .pointer("/IPAM/Config")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|c| c["Subnet"].as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Cut to fit a box, with an ellipsis.
fn fit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

const BOX_W: f64 = 190.0;
const BOX_H: f64 = 50.0;
const GAP: f64 = 14.0;
const COLUMNS: usize = 3;

pub fn network(
    name: &str,
    driver: &str,
    subnets: &[String],
    members: &[Member],
    dark: bool,
) -> String {
    let (text, mute, line, back, ink, good, off, bridge) = if dark {
        (
            "#e6edf3", "#9aa4b0", "#5b6573", "#1f2630", "#6cb6ff", "#56d364", "#6e7681", "#d29922",
        )
    } else {
        (
            "#1f2328", "#59636e", "#9aa4b0", "#f3f5f7", "#1c6fd1", "#1a7f37", "#8c959f", "#9a6700",
        )
    };
    let columns = COLUMNS.min(members.len().max(1));
    let width = columns as f64 * (BOX_W + GAP) + GAP;
    let rows = members.len().div_ceil(COLUMNS);
    let top = 62.0;
    let height = top + 30.0 + rows.max(1) as f64 * (BOX_H + GAP + 12.0) + GAP;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="{font}" font-size="12">"#,
        font = crate::stats::FONT
    );
    // The network.
    let subnet = subnets.join(", ");
    svg.push_str(&format!(
        r#"<rect x="{GAP}" y="10" width="{w}" height="40" rx="8" fill="{ink}" fill-opacity="0.18" stroke="{ink}"/><text x="{tx}" y="28" fill="{text}" font-weight="bold">{}</text><text x="{tx}" y="43" fill="{mute}">{}</text>"#,
        escape(name),
        escape(&format!("{driver}{}{subnet}", if subnet.is_empty() { "" } else { " · " })),
        w = width - 2.0 * GAP,
        tx = GAP + 12.0,
    ));
    if members.is_empty() {
        svg.push_str("</svg>");
        return svg;
    }
    for (i, member) in members.iter().enumerate() {
        let (col, row) = (i % COLUMNS, i / COLUMNS);
        let x = GAP + col as f64 * (BOX_W + GAP);
        let y = top + 30.0 + row as f64 * (BOX_H + GAP + 12.0);
        let centre = x + BOX_W / 2.0;
        let (edge, dot) = if member.running {
            (line, good)
        } else {
            (line, off)
        };
        svg.push_str(&format!(
            r#"<line x1="{centre}" y1="50" x2="{centre}" y2="{y}" stroke="{edge}" stroke-dasharray="{}"/>"#,
            if member.running { "0" } else { "4 3" }
        ));
        svg.push_str(&format!(
            r#"<rect x="{x}" y="{y}" width="{BOX_W}" height="{BOX_H}" rx="6" fill="{back}" stroke="{}"/><circle cx="{}" cy="{}" r="4" fill="{dot}"/><text x="{}" y="{}" fill="{text}">{}</text><text x="{}" y="{}" fill="{mute}">{}</text>"#,
            if member.also.is_empty() { line } else { bridge },
            x + 12.0,
            y + 16.0,
            x + 22.0,
            y + 20.0,
            escape(&fit(&member.name, 24)),
            x + 12.0,
            y + 38.0,
            escape(&member.ip),
        ));
        if !member.also.is_empty() {
            svg.push_str(&format!(
                r#"<text x="{}" y="{}" fill="{bridge}" font-size="11">{}</text>"#,
                x + 4.0,
                y + BOX_H + 13.0,
                escape(&fit(&format!("↔ {}", member.also.join(", ")), 32)),
            ));
        }
    }
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_members_and_subnets_come_from_the_inspect() {
        let inspect = json!({
            "IPAM": {"Config": [{"Subnet": "172.20.0.0/16"}]},
            "Containers": {
                "b": {"Name": "web", "IPv4Address": "172.20.0.3/16"},
                "a": {"Name": "db", "IPv4Address": "172.20.0.2/16"},
            }
        });
        assert_eq!(subnets_of(&inspect), ["172.20.0.0/16"]);
        assert_eq!(
            members_of(&inspect),
            [
                ("db".to_string(), "172.20.0.2/16".to_string()),
                ("web".into(), "172.20.0.3/16".into())
            ]
        );
        assert!(members_of(&json!({})).is_empty());
    }

    #[test]
    fn a_drawing_names_each_container_and_the_networks_that_link() {
        let members = [
            Member {
                name: "web <1>".into(),
                ip: "10.0.0.2/24".into(),
                running: true,
                also: vec!["back".into()],
            },
            Member {
                name: "db".into(),
                ip: "10.0.0.3/24".into(),
                running: false,
                also: vec![],
            },
        ];
        for dark in [true, false] {
            let svg = network("front", "bridge", &["10.0.0.0/24".into()], &members, dark);
            assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
            assert!(svg.contains("web &lt;1&gt;") && svg.contains("↔ back"));
            assert!(svg.contains("10.0.0.0/24"));
        }
        let empty = network("none", "null", &[], &[], true);
        assert!(empty.ends_with("</svg>") && !empty.contains("<line"));
    }

    #[test]
    fn a_long_name_is_cut() {
        assert_eq!(fit("short", 10), "short");
        assert_eq!(fit("abcdefghij", 5), "abcd…");
    }
}
