pub mod compare;
pub mod journal;
pub mod tree;
pub mod values;

use journal::{Journal, Origin, Revision};
use tree::{Applied, Fragment, Id, Parent, Patch, Tree};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Authority {
    Studio,
    Files,
}

pub struct Core {
    pub tree: Tree,
    pub journal: Journal,
    pub authority: Authority,
}

#[derive(Debug, Default, PartialEq)]
pub struct Accepted {
    pub revision: Option<Revision>,
    pub applied: Applied,
    pub rejected: Vec<Rejected>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Rejected {
    Set { id: Id, property: String },
    Rename { id: Id },
    Removal { id: Id },
    Move { id: Id },
    Missing { id: Id },
}

impl Core {
    pub fn new(authority: Authority) -> Core {
        Core {
            tree: Tree::new(),
            journal: Journal::new(),
            authority,
        }
    }

    pub fn accept(
        &mut self,
        origin: Origin,
        base: Revision,
        mut patch: Patch,
        fragment: &mut Fragment,
    ) -> Accepted {
        let rejected = self.settle(origin, base, &mut patch);
        let applied = self.tree.apply(patch, fragment);
        let revision = (!applied.is_empty()).then(|| self.journal.record(origin, applied.clone()));
        Accepted {
            revision,
            applied,
            rejected,
        }
    }

    fn settle(&self, origin: Origin, base: Revision, patch: &mut Patch) -> Vec<Rejected> {
        let mut rejected = Vec::new();
        let wins = self.wins(origin);

        patch.updated.retain_mut(|updated| {
            if self.tree.instance(updated.id).is_none() {
                rejected.push(Rejected::Missing { id: updated.id });
                return false;
            }
            if wins {
                return true;
            }
            if updated.name.is_some() && self.journal.renamed_since(base, origin, updated.id) {
                rejected.push(Rejected::Rename { id: updated.id });
                updated.name = None;
            }
            updated.properties.retain(|set| {
                let lost = self
                    .journal
                    .set_since(base, origin, updated.id, set.property.as_str());
                if lost {
                    rejected.push(Rejected::Set {
                        id: updated.id,
                        property: set.property.to_string(),
                    });
                }
                !lost
            });
            !updated.is_empty()
        });

        patch.removed.retain(|&id| {
            if self.tree.instance(id).is_none() {
                return false;
            }
            let lost = !wins && self.journal.touched_since(base, origin, &self.tree, id);
            if lost {
                rejected.push(Rejected::Removal { id });
            }
            !lost
        });

        patch.moved.retain(|moved| {
            let parent_is_there = match moved.parent {
                Parent::Known(parent) => self.tree.holds(parent),
                Parent::Added(_) => true,
            };
            let present = self.tree.instance(moved.id).is_some() && parent_is_there;
            if !present {
                rejected.push(Rejected::Missing { id: moved.id });
            }
            present
        });

        patch.added.retain(|added| self.tree.holds(added.parent));
        rejected
    }

    fn wins(&self, origin: Origin) -> bool {
        match origin {
            Origin::Files => self.authority == Authority::Files,
            Origin::Client(_) => self.authority == Authority::Studio,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::InstanceBuilder;
    use rbx_dom_weak::types::Variant;
    use tree::{Added, Set, Updated};

    const STUDIO: Origin = Origin::Client(7);

    fn core(authority: Authority) -> Core {
        let mut core = Core::new(authority);
        let mut fragment = Fragment::of(
            InstanceBuilder::new("Folder")
                .with_name("Root")
                .with_child(InstanceBuilder::new("Part").with_name("Brick")),
        );
        let root = fragment.roots()[0];
        core.accept(
            Origin::Files,
            0,
            Patch {
                added: vec![Added {
                    parent: tree::HOLDER,
                    root,
                }],
                ..Patch::default()
            },
            &mut fragment,
        );
        core
    }

    fn brick(core: &Core) -> Id {
        let root = core.tree.root().unwrap();
        core.tree.children(root)[0]
    }

    fn anchored(id: Id, value: bool) -> Patch {
        Patch {
            updated: vec![Updated {
                properties: vec![Set {
                    property: "Anchored".into(),
                    value: Some(Variant::Bool(value)),
                }],
                ..Updated::of(id)
            }],
            ..Patch::default()
        }
    }

    fn is_anchored(core: &Core) -> Option<&Variant> {
        core.tree
            .instance(brick(core))
            .unwrap()
            .properties
            .get(&"Anchored".into())
    }

    #[test]
    fn a_change_is_applied_and_recorded_with_its_origin() {
        let mut core = core(Authority::Studio);
        let brick = brick(&core);
        let before = core.journal.revision();

        let accepted = core.accept(
            STUDIO,
            before,
            anchored(brick, true),
            &mut Fragment::empty(),
        );

        assert_eq!(accepted.revision, Some(before + 1));
        assert_eq!(accepted.rejected, []);
        assert_eq!(is_anchored(&core), Some(&Variant::Bool(true)));
    }

    #[test]
    fn a_change_that_alters_nothing_is_not_recorded() {
        let mut core = core(Authority::Studio);
        let before = core.journal.revision();

        let accepted = core.accept(STUDIO, before, Patch::default(), &mut Fragment::empty());

        assert_eq!(accepted.revision, None);
        assert_eq!(core.journal.revision(), before);
    }

    #[test]
    fn when_both_sides_set_one_property_the_side_with_authority_stands() {
        for (authority, studio_stands) in [(Authority::Studio, true), (Authority::Files, false)] {
            let mut core = core(authority);
            let brick = brick(&core);
            let base = core.journal.revision();
            core.accept(
                Origin::Files,
                base,
                anchored(brick, false),
                &mut Fragment::empty(),
            );

            let accepted = core.accept(STUDIO, base, anchored(brick, true), &mut Fragment::empty());

            assert_eq!(is_anchored(&core), Some(&Variant::Bool(studio_stands)));
            assert_eq!(accepted.rejected.is_empty(), studio_stands);
        }
    }

    #[test]
    fn a_late_file_change_loses_to_studio_only_under_studio_authority() {
        for (authority, files_stand) in [(Authority::Studio, false), (Authority::Files, true)] {
            let mut core = core(authority);
            let brick = brick(&core);
            let base = core.journal.revision();
            core.accept(STUDIO, base, anchored(brick, true), &mut Fragment::empty());

            let accepted = core.accept(
                Origin::Files,
                base,
                anchored(brick, false),
                &mut Fragment::empty(),
            );

            assert_eq!(is_anchored(&core), Some(&Variant::Bool(!files_stand)));
            assert_eq!(
                accepted.rejected,
                if files_stand {
                    vec![]
                } else {
                    vec![Rejected::Set {
                        id: brick,
                        property: "Anchored".to_string(),
                    }]
                }
            );
        }
    }

    #[test]
    fn changes_to_different_properties_are_both_kept() {
        let mut core = core(Authority::Files);
        let brick = brick(&core);
        let base = core.journal.revision();
        core.accept(
            Origin::Files,
            base,
            anchored(brick, true),
            &mut Fragment::empty(),
        );
        let locked = Patch {
            updated: vec![Updated {
                properties: vec![Set {
                    property: "Locked".into(),
                    value: Some(Variant::Bool(true)),
                }],
                ..Updated::of(brick)
            }],
            ..Patch::default()
        };

        let accepted = core.accept(STUDIO, base, locked, &mut Fragment::empty());

        assert_eq!(accepted.rejected, []);
        let properties = &core.tree.instance(brick).unwrap().properties;
        assert_eq!(
            properties.get(&"Anchored".into()),
            Some(&Variant::Bool(true))
        );
        assert_eq!(properties.get(&"Locked".into()), Some(&Variant::Bool(true)));
    }

    #[test]
    fn a_change_based_on_the_latest_revision_never_conflicts() {
        let mut core = core(Authority::Files);
        let brick = brick(&core);
        core.accept(
            Origin::Files,
            core.journal.revision(),
            anchored(brick, false),
            &mut Fragment::empty(),
        );

        let accepted = core.accept(
            STUDIO,
            core.journal.revision(),
            anchored(brick, true),
            &mut Fragment::empty(),
        );

        assert_eq!(accepted.rejected, []);
        assert_eq!(is_anchored(&core), Some(&Variant::Bool(true)));
    }

    #[test]
    fn a_change_to_an_instance_that_is_gone_is_dropped_and_said() {
        let mut core = core(Authority::Studio);
        let brick = brick(&core);
        let base = core.journal.revision();
        core.accept(
            Origin::Files,
            base,
            Patch {
                removed: vec![brick],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );

        let accepted = core.accept(STUDIO, base, anchored(brick, true), &mut Fragment::empty());

        assert_eq!(accepted.rejected, [Rejected::Missing { id: brick }]);
        assert_eq!(accepted.revision, None);
    }

    #[test]
    fn a_removal_loses_to_a_newer_change_from_the_side_with_authority() {
        for (authority, removed) in [(Authority::Studio, false), (Authority::Files, true)] {
            let mut core = core(authority);
            let brick = brick(&core);
            let base = core.journal.revision();
            core.accept(STUDIO, base, anchored(brick, true), &mut Fragment::empty());

            let accepted = core.accept(
                Origin::Files,
                base,
                Patch {
                    removed: vec![brick],
                    ..Patch::default()
                },
                &mut Fragment::empty(),
            );

            assert_eq!(core.tree.instance(brick).is_none(), removed);
            assert_eq!(
                accepted.rejected,
                if removed {
                    vec![]
                } else {
                    vec![Rejected::Removal { id: brick }]
                }
            );
        }
    }

    #[test]
    fn two_windows_setting_one_property_keep_the_first_to_arrive() {
        let mut core = core(Authority::Studio);
        let brick = brick(&core);
        let base = core.journal.revision();
        core.accept(
            Origin::Client(1),
            base,
            anchored(brick, true),
            &mut Fragment::empty(),
        );

        let accepted = core.accept(
            Origin::Client(2),
            base,
            anchored(brick, false),
            &mut Fragment::empty(),
        );

        assert_eq!(is_anchored(&core), Some(&Variant::Bool(false)));
        assert_eq!(accepted.rejected, []);
    }
}
