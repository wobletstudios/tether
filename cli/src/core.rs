//! The core: the tree, the journal of what changed it, and `accept`, the one way it changes.

pub mod compare;
pub mod journal;
pub mod texture_pack;
pub mod tree;
pub mod values;

use journal::{Journal, Origin, Revision};
use rbx_dom_weak::types::Ref;
use std::collections::HashSet;
use tree::{Applied, Fragment, HOLDER, Id, Parent, Patch, Tree};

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
    Addition { root: Ref, name: String },
    Missing { id: Id },
}

impl Core {
    /// Makes a core with an empty tree and journal.
    pub fn new(authority: Authority) -> Core {
        Core {
            tree: Tree::new(),
            journal: Journal::new(),
            authority,
        }
    }

    /// Applies the steps of a patch that did not lose a conflict since `base`, records what
    /// changed, and names every step whose outcome the tree does not show afterwards.
    pub fn accept(
        &mut self,
        origin: Origin,
        base: Revision,
        patch: Patch,
        fragment: &mut Fragment,
    ) -> Accepted {
        let allowed = self.allowed(origin, base, &patch);
        let applied = self.tree.apply(allowed, fragment);
        let rejected = self.unmet(&patch, &applied, fragment);
        let revision = (!applied.is_empty()).then(|| self.journal.record(origin, applied.clone()));
        Accepted {
            revision,
            applied,
            rejected,
        }
    }

    /// The patch without the renames, sets and removals that another origin overrode since `base`,
    /// unless this origin has the authority.
    fn allowed(&self, origin: Origin, base: Revision, patch: &Patch) -> Patch {
        let mut allowed = patch.clone();
        if self.wins(origin) {
            return allowed;
        }
        allowed.updated.retain_mut(|updated| {
            if updated.name.is_some() && self.journal.renamed_since(base, origin, updated.id) {
                updated.name = None;
            }
            updated.properties.retain(|set| {
                !self
                    .journal
                    .set_since(base, origin, updated.id, set.property.as_str())
            });
            !updated.is_empty()
        });
        allowed
            .removed
            .retain(|&id| !self.journal.touched_since(base, origin, &self.tree, id));
        allowed
    }

    /// Every step of `patch` whose outcome the tree does not show now that `applied` is done.
    /// A step on an instance that is gone is `Missing`, unless this patch removed it.
    fn unmet(&self, patch: &Patch, applied: &Applied, fragment: &Fragment) -> Vec<Rejected> {
        let tree = &self.tree;
        let removed_here: HashSet<Id> = applied
            .removed
            .iter()
            .flat_map(|removed| removed.ids.iter().copied())
            .collect();
        let missing = |id: Id| (!removed_here.contains(&id)).then_some(Rejected::Missing { id });
        let mut rejected = Vec::new();

        for added in &patch.added {
            if tree.id_of(added.root).is_none() {
                rejected.push(Rejected::Addition {
                    root: added.root,
                    name: fragment
                        .dom
                        .get_by_ref(added.root)
                        .map(|instance| instance.name.clone())
                        .unwrap_or_default(),
                });
            }
        }

        for moved in &patch.moved {
            if tree.instance(moved.id).is_none() {
                rejected.extend(missing(moved.id));
                continue;
            }
            let to = match moved.parent {
                Parent::Known(id) => Some(id),
                Parent::Added(referent) => tree.id_of(referent),
            };
            if tree.parent(moved.id) != to {
                rejected.push(Rejected::Move { id: moved.id });
            }
        }

        for &id in &patch.removed {
            if id != HOLDER && tree.holds(id) {
                rejected.push(Rejected::Removal { id });
            }
        }

        for updated in &patch.updated {
            let Some(instance) = tree.instance(updated.id) else {
                rejected.extend(missing(updated.id));
                continue;
            };
            if updated
                .name
                .as_ref()
                .is_some_and(|name| *name != instance.name)
            {
                rejected.push(Rejected::Rename { id: updated.id });
            }
            let unknown = tree.unknown(updated.id);
            for set in &updated.properties {
                if unknown.contains(&set.property) {
                    continue;
                }
                let stored = instance.properties.get(&set.property);
                let shown = match &set.value {
                    Some(value) => stored.is_some_and(|stored| values::same(stored, value)),
                    None => stored.is_none(),
                };
                if !shown {
                    rejected.push(Rejected::Set {
                        id: updated.id,
                        property: set.property.to_string(),
                    });
                }
            }
        }

        rejected
    }

    /// Whether changes from this origin stand over another origin's changes to the same thing.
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
    use tree::tests::named;
    use tree::{Added, Moved, Set, Updated};

    const STUDIO: Origin = Origin::Client(7);

    /// A core whose tree is a `Root` folder holding one part, `Brick`.
    fn core(authority: Authority) -> Core {
        core_of(
            authority,
            InstanceBuilder::new("Folder")
                .with_name("Root")
                .with_child(InstanceBuilder::new("Part").with_name("Brick")),
        )
    }

    /// A core whose tree is `root`, read from the files.
    fn core_of(authority: Authority, root: InstanceBuilder) -> Core {
        let mut core = Core::new(authority);
        let mut fragment = Fragment::of(root);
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

    /// A core whose tree is `Root > A > B` and `Root > C`, all folders.
    fn nested(authority: Authority) -> Core {
        core_of(
            authority,
            InstanceBuilder::new("Folder")
                .with_name("Root")
                .with_child(
                    InstanceBuilder::new("Folder")
                        .with_name("A")
                        .with_child(InstanceBuilder::new("Folder").with_name("B")),
                )
                .with_child(InstanceBuilder::new("Folder").with_name("C")),
        )
    }

    /// A patch moving each `(id, new parent)`.
    fn moving(moves: &[(Id, Id)]) -> Patch {
        Patch {
            moved: moves
                .iter()
                .map(|&(id, parent)| Moved {
                    id,
                    parent: Parent::Known(parent),
                })
                .collect(),
            ..Patch::default()
        }
    }

    /// A patch removing `ids`.
    fn removing(ids: &[Id]) -> Patch {
        Patch {
            removed: ids.to_vec(),
            ..Patch::default()
        }
    }

    #[test]
    fn a_set_that_lost_is_not_rejected_when_the_tree_already_holds_its_value() {
        let mut core = core(Authority::Files);
        let brick = brick(&core);
        let base = core.journal.revision();
        core.accept(
            Origin::Files,
            base,
            anchored(brick, true),
            &mut Fragment::empty(),
        );

        let accepted = core.accept(STUDIO, base, anchored(brick, true), &mut Fragment::empty());

        assert_eq!(accepted.rejected, []);
        assert_eq!(accepted.revision, None);
    }

    #[test]
    fn a_rename_that_lost_is_rejected() {
        let mut core = core(Authority::Files);
        let brick = brick(&core);
        let base = core.journal.revision();
        let renamed = |name: &str| Patch {
            updated: vec![Updated {
                name: Some(name.to_string()),
                ..Updated::of(brick)
            }],
            ..Patch::default()
        };
        core.accept(
            Origin::Files,
            base,
            renamed("Floor"),
            &mut Fragment::empty(),
        );

        let accepted = core.accept(STUDIO, base, renamed("Wall"), &mut Fragment::empty());

        assert_eq!(accepted.rejected, [Rejected::Rename { id: brick }]);
        assert_eq!(core.tree.instance(brick).unwrap().name, "Floor");
    }

    #[test]
    fn a_step_whose_outcome_is_already_there_is_not_rejected() {
        let mut core = nested(Authority::Files);
        let a = named(&core.tree, "Root.A");
        let root = named(&core.tree, "Root");
        let float = |value: f32| Patch {
            updated: vec![Updated {
                properties: vec![Set {
                    property: "Transparency".into(),
                    value: Some(Variant::Float32(value)),
                }],
                ..Updated::of(a)
            }],
            ..Patch::default()
        };
        core.accept(
            Origin::Files,
            core.journal.revision(),
            float(0.5),
            &mut Fragment::empty(),
        );
        let base = core.journal.revision();

        for patch in [
            float(0.500_000_1),
            moving(&[(a, root)]),
            removing(&[999]),
            removing(&[HOLDER]),
        ] {
            let accepted = core.accept(STUDIO, base, patch, &mut Fragment::empty());

            assert_eq!(accepted.rejected, []);
            assert_eq!(accepted.revision, None);
        }
    }

    #[test]
    fn moves_that_block_each_other_all_land_without_a_rejection() {
        let mut core = nested(Authority::Studio);
        let [root, a, b] = ["Root", "Root.A", "Root.A.B"].map(|path| named(&core.tree, path));

        let accepted = core.accept(
            STUDIO,
            core.journal.revision(),
            moving(&[(a, b), (b, root)]),
            &mut Fragment::empty(),
        );

        assert_eq!(accepted.rejected, []);
        assert_eq!(core.tree.parent(b), Some(root));
        assert_eq!(core.tree.parent(a), Some(b));
    }

    #[test]
    fn a_move_another_origin_has_made_impossible_is_rejected() {
        let mut core = nested(Authority::Studio);
        let [a, c] = ["Root.A", "Root.C"].map(|path| named(&core.tree, path));
        let base = core.journal.revision();
        core.accept(
            Origin::Files,
            base,
            moving(&[(c, a)]),
            &mut Fragment::empty(),
        );

        let accepted = core.accept(STUDIO, base, moving(&[(a, c)]), &mut Fragment::empty());

        assert_eq!(accepted.rejected, [Rejected::Move { id: a }]);
        assert_eq!(core.tree.parent(c), Some(a));
    }

    #[test]
    fn a_move_under_an_instance_that_is_gone_is_rejected() {
        let mut core = nested(Authority::Studio);
        let [root, a, c] = ["Root", "Root.A", "Root.C"].map(|path| named(&core.tree, path));
        let base = core.journal.revision();
        core.accept(Origin::Files, base, removing(&[c]), &mut Fragment::empty());

        let accepted = core.accept(STUDIO, base, moving(&[(a, c)]), &mut Fragment::empty());

        assert_eq!(accepted.rejected, [Rejected::Move { id: a }]);
        assert_eq!(core.tree.parent(a), Some(root));
    }

    #[test]
    fn an_addition_under_an_instance_that_is_gone_is_rejected_by_name() {
        let mut core = nested(Authority::Studio);
        let c = named(&core.tree, "Root.C");
        let base = core.journal.revision();
        core.accept(Origin::Files, base, removing(&[c]), &mut Fragment::empty());
        let mut fragment = Fragment::of(InstanceBuilder::new("Part").with_name("Lamp"));
        let lamp = fragment.roots()[0];

        let accepted = core.accept(
            STUDIO,
            base,
            Patch {
                added: vec![Added {
                    parent: c,
                    root: lamp,
                }],
                ..Patch::default()
            },
            &mut fragment,
        );

        assert_eq!(
            accepted.rejected,
            [Rejected::Addition {
                root: lamp,
                name: "Lamp".to_string(),
            }]
        );
        assert_eq!(accepted.revision, None);
    }

    #[test]
    fn a_step_on_an_instance_the_same_patch_removes_is_not_rejected() {
        let mut core = nested(Authority::Studio);
        let [root, a, b] = ["Root", "Root.A", "Root.A.B"].map(|path| named(&core.tree, path));
        let mut patch = moving(&[(b, root)]);
        patch.removed = vec![a, b];
        patch.updated = anchored(b, true).updated;

        let accepted = core.accept(
            STUDIO,
            core.journal.revision(),
            patch,
            &mut Fragment::empty(),
        );

        assert_eq!(accepted.rejected, []);
        assert!(!core.tree.holds(a) && !core.tree.holds(b));
    }

    #[test]
    fn a_set_naming_a_property_that_could_not_be_read_is_not_rejected() {
        let mut core = core(Authority::Studio);
        let brick = brick(&core);
        let mut unread = Updated::of(brick);
        unread.unknown = Some(vec!["Anchored".into()]);
        core.accept(
            Origin::Files,
            core.journal.revision(),
            Patch {
                updated: vec![unread],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );

        let accepted = core.accept(
            STUDIO,
            core.journal.revision(),
            anchored(brick, true),
            &mut Fragment::empty(),
        );

        assert_eq!(accepted.rejected, []);
        assert_eq!(is_anchored(&core), None);
    }

    #[test]
    fn thousands_of_moves_and_removals_from_a_window_are_all_taken() {
        const MANY: usize = 5_000;
        for authority in [Authority::Studio, Authority::Files] {
            let mut core =
                core_of(
                    authority,
                    InstanceBuilder::new("Folder")
                        .with_name("Root")
                        .with_child(
                            InstanceBuilder::new("Folder")
                                .with_name("From")
                                .with_children((0..2 * MANY).map(|n| {
                                    InstanceBuilder::new("Part").with_name(format!("P{n}"))
                                })),
                        )
                        .with_child(InstanceBuilder::new("Folder").with_name("To"))
                        .with_child(InstanceBuilder::new("Part").with_name("Elsewhere")),
                );
            let [from, to, elsewhere] =
                ["Root.From", "Root.To", "Root.Elsewhere"].map(|path| named(&core.tree, path));
            let parts = core.tree.children(from);
            let base = core.journal.revision();
            core.accept(
                Origin::Files,
                base,
                anchored(elsewhere, true),
                &mut Fragment::empty(),
            );
            let mut patch = moving(
                &parts[..MANY]
                    .iter()
                    .map(|&part| (part, to))
                    .collect::<Vec<_>>(),
            );
            patch.removed = parts[MANY..].to_vec();

            let accepted = core.accept(STUDIO, base, patch, &mut Fragment::empty());

            assert_eq!(accepted.rejected, []);
            assert_eq!(core.tree.children(to).len(), MANY);
            assert!(core.tree.children(from).is_empty());
        }
    }
}
