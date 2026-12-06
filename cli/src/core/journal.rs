use super::tree::{Applied, Id, Tree};
use std::collections::VecDeque;

pub type Revision = u64;

const MOST_ENTRIES_KEPT: usize = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    Files,
    Client(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub revision: Revision,
    pub origin: Origin,
    pub applied: Applied,
}

pub struct Journal {
    entries: VecDeque<Entry>,
    revision: Revision,
}

impl Journal {
    pub fn new() -> Journal {
        Journal {
            entries: VecDeque::new(),
            revision: 0,
        }
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }

    pub fn record(&mut self, origin: Origin, applied: Applied) -> Revision {
        self.revision += 1;
        self.entries.push_back(Entry {
            revision: self.revision,
            origin,
            applied,
        });
        if self.entries.len() > MOST_ENTRIES_KEPT {
            self.entries.pop_front();
        }
        self.revision
    }

    pub fn latest(&self) -> Option<&Entry> {
        self.entries.back()
    }

    pub fn since(&self, base: Revision) -> Option<Vec<&Entry>> {
        let oldest_kept = self
            .entries
            .front()
            .map_or(self.revision + 1, |entry| entry.revision);
        if base + 1 < oldest_kept {
            return None;
        }
        Some(
            self.entries
                .iter()
                .filter(|entry| entry.revision > base)
                .collect(),
        )
    }

    pub fn set_since(&self, base: Revision, origin: Origin, id: Id, property: &str) -> bool {
        self.by_others_since(base, origin, |applied| {
            applied.updated.iter().any(|changed| {
                changed.id == id && changed.properties.iter().any(|name| name == property)
            })
        })
    }

    pub fn renamed_since(&self, base: Revision, origin: Origin, id: Id) -> bool {
        self.by_others_since(base, origin, |applied| {
            applied
                .updated
                .iter()
                .any(|changed| changed.id == id && changed.renamed_from.is_some())
        })
    }

    pub fn touched_since(&self, base: Revision, origin: Origin, tree: &Tree, id: Id) -> bool {
        self.by_others_since(base, origin, |applied| {
            let within = |other: Id| tree.is_within(other, id);
            applied.updated.iter().any(|changed| within(changed.id))
                || applied.added.iter().any(|&added| within(added))
                || applied.moved.iter().any(|moved| within(moved.id))
        })
    }

    fn by_others_since(
        &self,
        base: Revision,
        origin: Origin,
        touches: impl Fn(&Applied) -> bool,
    ) -> bool {
        if base >= self.revision {
            return false;
        }
        let oldest_kept = self
            .entries
            .front()
            .map_or(self.revision, |entry| entry.revision);
        if base + 1 < oldest_kept {
            return true;
        }
        self.entries
            .iter()
            .rev()
            .take_while(|entry| entry.revision > base)
            .any(|entry| entry.origin != origin && touches(&entry.applied))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tree::Changed;

    fn set(id: Id, property: &str) -> Applied {
        Applied {
            updated: vec![Changed {
                id,
                renamed_from: None,
                properties: vec![property.into()],
            }],
            ..Applied::default()
        }
    }

    #[test]
    fn each_record_takes_the_next_revision() {
        let mut journal = Journal::new();

        assert_eq!(journal.record(Origin::Files, set(1, "Anchored")), 1);
        assert_eq!(journal.record(Origin::Files, set(1, "Anchored")), 2);
        assert_eq!(journal.latest().unwrap().revision, 2);
    }

    #[test]
    fn only_another_sides_later_change_to_the_same_property_overlaps() {
        let mut journal = Journal::new();
        journal.record(Origin::Client(1), set(1, "Anchored"));
        journal.record(Origin::Files, set(1, "Locked"));

        assert!(journal.set_since(0, Origin::Files, 1, "Anchored"));
        assert!(!journal.set_since(1, Origin::Files, 1, "Anchored"));
        assert!(!journal.set_since(0, Origin::Client(1), 1, "Anchored"));
        assert!(!journal.set_since(0, Origin::Files, 1, "Locked"));
        assert!(!journal.set_since(0, Origin::Files, 2, "Anchored"));
        assert!(journal.set_since(0, Origin::Client(2), 1, "Anchored"));
    }

    #[test]
    fn entries_since_a_revision_come_back_oldest_first() {
        let mut journal = Journal::new();
        journal.record(Origin::Files, set(1, "Anchored"));
        journal.record(Origin::Files, set(2, "Anchored"));
        journal.record(Origin::Files, set(3, "Anchored"));

        let revisions = |base| -> Vec<Revision> {
            journal
                .since(base)
                .unwrap()
                .iter()
                .map(|entry| entry.revision)
                .collect()
        };
        assert_eq!(revisions(1), [2, 3]);
        assert_eq!(revisions(3), Vec::<Revision>::new());
        assert_eq!(revisions(0), [1, 2, 3]);
    }

    #[test]
    fn a_base_older_than_anything_kept_overlaps_with_everything() {
        let mut journal = Journal::new();
        for _ in 0..MOST_ENTRIES_KEPT + 2 {
            journal.record(Origin::Files, set(1, "Anchored"));
        }

        assert!(journal.set_since(0, Origin::Client(1), 9, "Size"));
        assert!(journal.since(0).is_none());
        assert!(!journal.set_since(journal.revision(), Origin::Client(1), 9, "Size"));
    }
}
