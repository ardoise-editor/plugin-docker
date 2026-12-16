//! Preferences › Plugins › Docker: numbers chosen in a list. What is
//! changed waits for Apply when the editor keeps the changes waiting, and
//! is kept in the data folder.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use ardoise_plugin::ui::*;

/// A setting: a number chosen among `values`.
pub struct Spec {
    pub id: &'static str,
    pub title: (&'static str, &'static str),
    pub help: (&'static str, &'static str),
    pub values: &'static [u64],
    /// What follows the number, in English and in French.
    pub unit: (&'static str, &'static str),
    /// What the number 0 is called, when it means something (empty: it is a
    /// number like the others).
    pub zero: (&'static str, &'static str),
    pub default: u64,
}

pub const SPECS: [Spec; 3] = [
    Spec {
        id: "short_secs",
        title: ("Wait for a command", "Attente d'une commande"),
        help: (
            "How long a docker command (a list, an inspection) may take before it is given up, so a daemon that hangs does not hang the plugin.",
            "Combien de temps une commande docker (une liste, une inspection) peut durer avant d'être abandonnée, pour qu'un démon bloqué ne bloque pas le plugin.",
        ),
        values: &[10, 30, 60, 120, 300],
        unit: ("seconds", "secondes"),
        zero: ("", ""),
        default: 30,
    },
    Spec {
        id: "long_minutes",
        title: ("Wait for a long operation", "Attente d'une opération longue"),
        help: (
            "How long a removal, a stop or a cleanup of a big engine may take before it is given up.",
            "Combien de temps une suppression, un arrêt ou un nettoyage d'un gros moteur peut durer avant d'être abandonné.",
        ),
        values: &[5, 15, 30, 60],
        unit: ("minutes", "minutes"),
        zero: ("", ""),
        default: 15,
    },
    Spec {
        id: "stats_secs",
        title: ("Live statistics", "Statistiques en direct"),
        help: (
            "How often the CPU and the memory of the running containers are measured, for the panel and the statistics tab. Measuring only goes on while one of them is open.",
            "À quelle fréquence le CPU et la mémoire des conteneurs qui tournent sont mesurés, pour le panneau et l'onglet des statistiques. La mesure ne se fait que si l'un des deux est ouvert.",
        ),
        values: &[0, 2, 3, 5, 10, 30],
        unit: ("seconds", "secondes"),
        zero: ("Off", "Désactivées"),
        default: 5,
    },
];

const COUNT: usize = SPECS.len();

const NOTHING: u64 = u64::MAX;
static NOW: [AtomicU64; COUNT] = [const { AtomicU64::new(NOTHING) }; COUNT];

/// How often the containers are measured (none: not at all).
pub fn stats_interval() -> Option<std::time::Duration> {
    match value(2) {
        0 => None,
        secs => Some(std::time::Duration::from_secs(secs)),
    }
}

/// What the setting number `i` is now (its default until it is read).
pub fn value(i: usize) -> u64 {
    match NOW[i].load(Ordering::Relaxed) {
        NOTHING => SPECS[i].default,
        v => v,
    }
}

fn label(spec: &Spec, value: u64, french: bool) -> String {
    let zero = if french { spec.zero.1 } else { spec.zero.0 };
    if value == 0 && !zero.is_empty() {
        return zero.to_string();
    }
    let unit = if french { spec.unit.1 } else { spec.unit.0 };
    if unit.is_empty() {
        value.to_string()
    } else {
        format!("{value} {unit}")
    }
}

/// The settings page: what is kept, and what waits.
pub struct Page {
    pub french: bool,
    pub waits: bool,
    kept: [u64; COUNT],
    draft: [u64; COUNT],
}

impl Default for Page {
    fn default() -> Self {
        let defaults = SPECS.map(|s| s.default);
        Page {
            french: false,
            waits: false,
            kept: defaults,
            draft: defaults,
        }
    }
}

impl Page {
    /// Reads what was kept in `dir`.
    pub fn load(&mut self, dir: &Path) {
        let read: std::collections::BTreeMap<String, u64> =
            std::fs::read_to_string(dir.join("limits.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
        for (i, spec) in SPECS.iter().enumerate() {
            self.kept[i] = read.get(spec.id).copied().unwrap_or(spec.default);
            NOW[i].store(self.kept[i], Ordering::Relaxed);
        }
        self.draft = self.kept;
    }

    pub fn view(&self) -> Node {
        let f = self.french;
        let mut parts: Vec<Node> = Vec::new();
        for (i, spec) in SPECS.iter().enumerate() {
            let (title, help_text) = if f {
                (spec.title.1, spec.help.1)
            } else {
                (spec.title.0, spec.help.0)
            };
            parts.push(
                row([text(title).style(TextStyle::Bold), help(title, help_text)]).spacing(8.0),
            );
            let mut values = spec.values.to_vec();
            if !values.contains(&self.draft[i]) {
                values.push(self.draft[i]);
            }
            parts.push(select(
                spec.id,
                values
                    .iter()
                    .map(|v| label(spec, *v, f))
                    .collect::<Vec<_>>(),
                Some(label(spec, self.draft[i], f)),
            ));
        }
        card(parts).spacing(10.0)
    }

    /// A choice was made; says whether it was one of the page's.
    pub fn event(&mut self, action: &str, picked: &str) -> bool {
        let f = self.french;
        for (i, spec) in SPECS.iter().enumerate() {
            if spec.id == action {
                let mut values = spec.values.to_vec();
                values.push(self.draft[i]);
                if let Some(v) = values.into_iter().find(|v| label(spec, *v, f) == picked) {
                    self.draft[i] = v;
                    return true;
                }
            }
        }
        false
    }

    /// How many settings are changed and not kept.
    pub fn pending(&self) -> usize {
        self.kept
            .iter()
            .zip(&self.draft)
            .filter(|(a, b)| a != b)
            .count()
    }

    /// The draft becomes what is kept, in the data folder too.
    pub fn keep(&mut self, dir: &Path) -> std::io::Result<()> {
        self.kept = self.draft;
        for (i, v) in self.kept.iter().enumerate() {
            NOW[i].store(*v, Ordering::Relaxed);
        }
        let map: std::collections::BTreeMap<&str, u64> = SPECS
            .iter()
            .zip(&self.kept)
            .map(|(s, v)| (s.id, *v))
            .collect();
        std::fs::write(
            dir.join("limits.json"),
            serde_json::to_string_pretty(&map).map_err(std::io::Error::other)?,
        )
    }

    pub fn cancel(&mut self) {
        self.draft = self.kept;
    }

    pub fn reset(&mut self) {
        self.draft = SPECS.map(|s| s.default);
    }
}

/// The tests that read or change the values go one at a time.
#[cfg(test)]
pub static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_default_is_among_its_values_and_says_what_it_is_in_both_languages() {
        for spec in &SPECS {
            assert!(spec.values.contains(&spec.default), "{}", spec.id);
            assert!(!spec.title.0.is_empty() && !spec.title.1.is_empty());
            assert!(!spec.help.0.is_empty() && !spec.help.1.is_empty());
        }
    }

    #[test]
    fn a_choice_waits_then_is_kept_read_back_or_given_up() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let mut page = Page::default();
        page.load(dir.path());
        let spec = &SPECS[0];
        let other = *spec.values.iter().find(|v| **v != spec.default).unwrap();
        assert!(page.event(spec.id, &label(spec, other, false)));
        assert!(!page.event("nothing", "x"));
        assert_eq!(page.pending(), 1);
        let shown = serde_json::to_string(&page.view()).unwrap();
        assert!(shown.contains(&label(spec, other, false)));
        assert_eq!(shown.matches("\"type\":\"help\"").count(), SPECS.len());
        page.cancel();
        assert_eq!(page.pending(), 0);
        page.event(spec.id, &label(spec, other, false));
        page.keep(dir.path()).unwrap();
        assert_eq!(page.pending(), 0);
        let mut again = Page::default();
        again.load(dir.path());
        assert_eq!(again.kept[0], other);
        assert_eq!(value(0), other);
        page.reset();
        assert_eq!(page.pending(), usize::from(other != spec.default));
        // Put back for the other tests of the plugin.
        page.keep(dir.path()).unwrap();
    }
}
