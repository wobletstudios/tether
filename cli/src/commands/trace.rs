//! Prints what a serve session does, one line per event, when `TETHER_TRACE` is set.

use crate::core::Rejected;
use crate::core::tree::{Fragment, Parent, Patch, Tree};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const VARIABLE: &str = "TETHER_TRACE";

/// Returns when tracing started, or None when it is off.
fn started() -> Option<Instant> {
    static STARTED: OnceLock<Option<Instant>> = OnceLock::new();
    *STARTED.get_or_init(|| std::env::var_os(VARIABLE).map(|_| Instant::now()))
}

/// Prints one trace line, built only when tracing is on, with the seconds since tracing started
/// and the wall clock, so that it lines up with what Studio measured.
pub fn line(text: impl FnOnce() -> String) {
    if let Some(started) = started() {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64());
        eprintln!(
            "trace {:>9.3} @{wall:.3} {}",
            started.elapsed().as_secs_f64(),
            text()
        );
    }
}

/// Prints each change a patch proposes, before the core accepts it.
pub fn patch(from: &str, patch: &Patch, fragment: &Fragment, tree: &Tree) {
    if started().is_none() {
        return;
    }
    for added in &patch.added {
        let count = fragment.dom.descendants_of(added.root).count();
        let name = fragment
            .dom
            .get_by_ref(added.root)
            .map_or_else(String::new, |instance| {
                format!("{} ({})", instance.name, instance.class)
            });
        line(|| {
            format!(
                "{from} adds {}.{name}, {count} instances",
                tree.path(added.parent)
            )
        });
    }
    for &id in &patch.removed {
        let count = tree.subtree(id).len();
        line(|| format!("{from} removes {}, {count} instances", tree.path(id)));
    }
    for moved in &patch.moved {
        let to = match moved.parent {
            Parent::Known(parent) => tree.path(parent),
            Parent::Added(_) => "an added instance".to_string(),
        };
        line(|| format!("{from} moves {} under {to}", tree.path(moved.id)));
    }
    for updated in &patch.updated {
        let properties: Vec<&str> = updated
            .properties
            .iter()
            .map(|set| set.property.as_str())
            .collect();
        let renamed = updated
            .name
            .as_ref()
            .map_or_else(String::new, |name| format!(" renamed to {name}"));
        line(|| {
            format!(
                "{from} updates {}{renamed} [{}]",
                tree.path(updated.id),
                properties.join(", ")
            )
        });
    }
}

/// Prints each change the core or the files refused.
pub fn rejected(from: &str, rejected: &[Rejected], tree: &Tree) {
    for refused in rejected {
        line(|| match refused {
            Rejected::Set { id, property } => {
                format!("{from} refused: set {}.{property}", tree.path(*id))
            }
            Rejected::Rename { id } => format!("{from} refused: rename {}", tree.path(*id)),
            Rejected::Removal { id } => format!("{from} refused: remove {}", tree.path(*id)),
            Rejected::Move { id } => format!("{from} refused: move {}", tree.path(*id)),
            Rejected::Addition { name, .. } => format!("{from} refused: add {name}"),
            Rejected::Missing { id } => format!("{from} refused: {id} is missing"),
        });
    }
}
