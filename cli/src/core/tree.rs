//! The tree: the one copy of the project's instances, the ids it gives them, and patches applied to it.

use super::values;
use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{Instance, InstanceBuilder, Ustr, WeakDom};
use std::collections::{HashMap, HashSet};

pub type Id = u64;

pub const HOLDER: Id = 0;
const HOLDER_CLASS: &str = "Folder";

pub struct Tree {
    dom: WeakDom,
    ids: HashMap<Ref, Id>,
    referents: HashMap<Id, Ref>,
    unknown: HashMap<Id, Vec<Ustr>>,
    open: HashSet<Id>,
    referrers: HashMap<Ref, HashSet<(Ref, Ustr)>>,
    next: Id,
}

pub struct Fragment {
    pub dom: WeakDom,
    pub unknown: HashMap<Ref, Vec<Ustr>>,
    /// The open nodes, when the fragment was read from the files. Studio and a place file have no
    /// way to mark one, so a fragment from them holds `None` and leaves the tree's marks alone.
    pub open: Option<HashSet<Ref>>,
}

#[derive(Debug, Default, Clone)]
pub struct Patch {
    pub added: Vec<Added>,
    pub moved: Vec<Moved>,
    pub removed: Vec<Id>,
    pub updated: Vec<Updated>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Added {
    pub parent: Id,
    pub root: Ref,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moved {
    pub id: Id,
    pub parent: Parent,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Parent {
    Known(Id),
    Added(Ref),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Updated {
    pub id: Id,
    pub name: Option<String>,
    pub properties: Vec<Set>,
    pub unknown: Option<Vec<Ustr>>,
    pub open: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Set {
    pub property: Ustr,
    pub value: Option<Variant>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Applied {
    pub added: Vec<Id>,
    pub moved: Vec<Relocated>,
    pub removed: Vec<Removed>,
    pub updated: Vec<Changed>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Relocated {
    pub id: Id,
    pub from: Id,
    pub to: Id,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Removed {
    pub id: Id,
    pub parent: Id,
    pub ids: Vec<Id>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Changed {
    pub id: Id,
    pub renamed_from: Option<String>,
    pub properties: Vec<Ustr>,
}

impl Tree {
    pub fn new() -> Tree {
        let dom = WeakDom::new(InstanceBuilder::new(HOLDER_CLASS));
        let holder = dom.root_ref();
        Tree {
            dom,
            ids: HashMap::from([(holder, HOLDER)]),
            referents: HashMap::from([(HOLDER, holder)]),
            unknown: HashMap::new(),
            open: HashSet::new(),
            referrers: HashMap::new(),
            next: HOLDER + 1,
        }
    }

    /// Lists every reference in the tree to an instance, as the referring instance and property.
    pub fn referrers(&self, id: Id) -> Vec<(Id, Ustr)> {
        let Some(target) = self.referent(id) else {
            return Vec::new();
        };
        self.referrers
            .get(&target)
            .into_iter()
            .flatten()
            .filter_map(|&(referrer, property)| Some((self.id_of(referrer)?, property)))
            .collect()
    }

    pub fn dom(&self) -> &WeakDom {
        &self.dom
    }

    pub fn root(&self) -> Option<Id> {
        self.children(HOLDER).first().copied()
    }

    pub fn holds(&self, id: Id) -> bool {
        self.referents.contains_key(&id)
    }

    pub fn instance(&self, id: Id) -> Option<&Instance> {
        if id == HOLDER {
            return None;
        }
        self.dom.get_by_ref(*self.referents.get(&id)?)
    }

    pub fn referent(&self, id: Id) -> Option<Ref> {
        self.referents.get(&id).copied()
    }

    pub fn id_of(&self, referent: Ref) -> Option<Id> {
        self.ids.get(&referent).copied()
    }

    pub fn parent(&self, id: Id) -> Option<Id> {
        self.id_of(self.instance(id)?.parent())
    }

    pub fn children(&self, id: Id) -> Vec<Id> {
        let Some(instance) = self
            .referents
            .get(&id)
            .and_then(|&referent| self.dom.get_by_ref(referent))
        else {
            return Vec::new();
        };
        instance
            .children()
            .iter()
            .filter_map(|&child| self.id_of(child))
            .collect()
    }

    pub fn subtree(&self, id: Id) -> Vec<Id> {
        let mut ids = Vec::new();
        let mut waiting = vec![id];
        while let Some(next) = waiting.pop() {
            ids.push(next);
            waiting.extend(self.children(next).into_iter().rev());
        }
        ids
    }

    pub fn is_within(&self, id: Id, ancestor: Id) -> bool {
        std::iter::successors(Some(id), |&at| self.parent(at)).any(|at| at == ancestor)
    }

    pub fn unknown(&self, id: Id) -> &[Ustr] {
        self.unknown.get(&id).map_or(&[], Vec::as_slice)
    }

    pub fn is_open(&self, id: Id) -> bool {
        self.open.contains(&id)
    }

    pub fn path(&self, id: Id) -> String {
        let mut names: Vec<&str> = std::iter::successors(Some(id), |&at| self.parent(at))
            .filter_map(|at| self.instance(at))
            .map(|instance| instance.name.as_str())
            .collect();
        names.reverse();
        names.join(".")
    }

    pub fn names_below_root(&self, id: Id) -> Vec<&str> {
        let mut names: Vec<&str> = std::iter::successors(Some(id), |&at| self.parent(at))
            .filter(|&at| Some(at) != self.root())
            .filter_map(|at| self.instance(at))
            .map(|instance| instance.name.as_str())
            .collect();
        names.reverse();
        names
    }

    /// Carries out a patch and reports what changed. A window sends where each instance ended
    /// up, in no order, so one step can wait on another of the same patch (a child and its parent
    /// swapped); the steps that changed nothing are tried again until a pass changes nothing.
    pub fn apply(&mut self, patch: Patch, fragment: &mut Fragment) -> Applied {
        let mut applied = Applied::default();
        let mut waiting = patch;
        loop {
            let pass = self.pass(&mut waiting, fragment);
            if pass.is_empty() {
                return applied;
            }
            applied.added.extend(pass.added);
            applied.moved.extend(pass.moved);
            applied.removed.extend(pass.removed);
            applied.updated.extend(pass.updated);
        }
    }

    /// Carries out each step of `waiting` once, additions first, then moves, removals and
    /// updates, and keeps in `waiting` only the steps that changed nothing.
    fn pass(&mut self, waiting: &mut Patch, fragment: &mut Fragment) -> Applied {
        let mut applied = Applied::default();
        waiting
            .added
            .retain(|&added| match self.add(added, fragment) {
                Some(id) => {
                    applied.added.push(id);
                    false
                }
                None => true,
            });
        waiting.moved.retain(|&moved| match self.relocate(moved) {
            Some(relocated) => {
                applied.moved.push(relocated);
                false
            }
            None => true,
        });
        waiting.removed.retain(|&id| match self.remove(id) {
            Some(removed) => {
                applied.removed.push(removed);
                false
            }
            None => true,
        });
        waiting
            .updated
            .retain(|updated| match self.update(updated) {
                Some(changed) => {
                    applied.updated.push(changed);
                    false
                }
                None => true,
            });
        applied
    }

    /// Moves one subtree out of the fragment under its parent, giving each instance an id.
    fn add(&mut self, added: Added, fragment: &mut Fragment) -> Option<Id> {
        let parent = self.referent(added.parent)?;
        fragment.dom.get_by_ref(added.root)?;
        if added.root == fragment.dom.root_ref() {
            return None;
        }
        fragment.dom.transfer(added.root, &mut self.dom, parent);

        let first = self.next;
        let mut waiting = vec![added.root];
        while let Some(referent) = waiting.pop() {
            let id = self.next;
            self.next += 1;
            self.ids.insert(referent, id);
            self.referents.insert(id, referent);
            if let Some(unknown) = fragment.unknown.remove(&referent) {
                self.unknown.insert(id, unknown);
            }
            if fragment
                .open
                .as_mut()
                .is_some_and(|open| open.remove(&referent))
            {
                self.open.insert(id);
            }
            let instance = self.dom.get_by_ref(referent)?;
            waiting.extend(instance.children().iter().rev());
            let pointing: Vec<(Ustr, Ref)> = references(instance).collect();
            for (property, target) in pointing {
                self.point(referent, property, target);
            }
        }
        Some(first)
    }

    /// Records that a property of one instance refers to another.
    fn point(&mut self, referrer: Ref, property: Ustr, target: Ref) {
        self.referrers
            .entry(target)
            .or_default()
            .insert((referrer, property));
    }

    /// Forgets that a property of one instance refers to another.
    fn unpoint(&mut self, referrer: Ref, property: Ustr, target: Ref) {
        if let Some(pointing) = self.referrers.get_mut(&target) {
            pointing.remove(&(referrer, property));
            if pointing.is_empty() {
                self.referrers.remove(&target);
            }
        }
    }

    /// Moves one instance under its new parent, unless it is already there or the parent lies within it.
    fn relocate(&mut self, moved: Moved) -> Option<Relocated> {
        let to = match moved.parent {
            Parent::Known(id) => id,
            Parent::Added(referent) => self.id_of(referent)?,
        };
        let from = self.parent(moved.id)?;
        if from == to || self.is_within(to, moved.id) {
            return None;
        }
        let referent = self.referent(moved.id)?;
        self.dom.transfer_within(referent, self.referent(to)?);
        Some(Relocated {
            id: moved.id,
            from,
            to,
        })
    }

    /// Removes an instance and everything below it, forgetting their ids.
    fn remove(&mut self, id: Id) -> Option<Removed> {
        let parent = self.parent(id)?;
        let ids = self.subtree(id);
        let referent = self.referent(id)?;
        for gone in &ids {
            if let Some(referent) = self.referents.remove(gone) {
                self.ids.remove(&referent);
                let pointing: Vec<(Ustr, Ref)> = self
                    .dom
                    .get_by_ref(referent)
                    .into_iter()
                    .flat_map(references)
                    .collect();
                for (property, target) in pointing {
                    self.unpoint(referent, property, target);
                }
                self.referrers.remove(&referent);
            }
            self.unknown.remove(gone);
            self.open.remove(gone);
        }
        self.dom.destroy(referent);
        Some(Removed { id, parent, ids })
    }

    /// Renames an instance and sets its properties, reporting only what really changed.
    fn update(&mut self, updated: &Updated) -> Option<Changed> {
        if updated.id == HOLDER {
            return None;
        }
        let referent = self.referent(updated.id)?;
        if let Some(unknown) = &updated.unknown {
            if unknown.is_empty() {
                self.unknown.remove(&updated.id);
            } else {
                self.unknown.insert(updated.id, unknown.clone());
            }
        }
        match updated.open {
            Some(true) => {
                self.open.insert(updated.id);
            }
            Some(false) => {
                self.open.remove(&updated.id);
            }
            None => {}
        }
        let unknown = self.unknown.get(&updated.id);
        let instance = self.dom.get_by_ref_mut(referent)?;

        let renamed_from = updated
            .name
            .as_ref()
            .filter(|name| **name != instance.name)
            .map(|name| std::mem::replace(&mut instance.name, name.clone()));

        let mut properties = Vec::new();
        let mut repointed: Vec<(Ustr, Option<Ref>, Option<Ref>)> = Vec::new();
        for set in &updated.properties {
            if unknown.is_some_and(|unknown| unknown.contains(&set.property)) {
                continue;
            }
            let current = instance.properties.get(&set.property);
            let before = current.and_then(target_of);
            match &set.value {
                Some(value) => {
                    if current.is_some_and(|current| values::same(current, value)) {
                        continue;
                    }
                    instance.properties.insert(set.property, value.clone());
                }
                None => {
                    if instance.properties.remove(&set.property).is_none() {
                        continue;
                    }
                }
            }
            let after = set.value.as_ref().and_then(target_of);
            if before.is_some() || after.is_some() {
                repointed.push((set.property, before, after));
            }
            properties.push(set.property);
        }
        for (property, before, after) in repointed {
            if let Some(before) = before {
                self.unpoint(referent, property, before);
            }
            if let Some(after) = after {
                self.point(referent, property, after);
            }
        }

        if renamed_from.is_none() && properties.is_empty() {
            return None;
        }
        Some(Changed {
            id: updated.id,
            renamed_from,
            properties,
        })
    }
}

/// The instance a value refers to, when it is a reference to one.
fn target_of(value: &Variant) -> Option<Ref> {
    match value {
        Variant::Ref(target) if target.is_some() => Some(*target),
        _ => None,
    }
}

/// Every reference an instance holds, as the property and the instance it refers to.
fn references(instance: &Instance) -> impl Iterator<Item = (Ustr, Ref)> + '_ {
    instance
        .properties
        .iter()
        .filter_map(|(property, value)| Some((*property, target_of(value)?)))
}

impl Fragment {
    pub fn empty() -> Fragment {
        Fragment::holding(WeakDom::new(InstanceBuilder::new(HOLDER_CLASS)))
    }

    pub fn holding(dom: WeakDom) -> Fragment {
        Fragment {
            dom,
            unknown: HashMap::new(),
            open: None,
        }
    }

    #[cfg(test)]
    pub fn of(root: InstanceBuilder) -> Fragment {
        let mut fragment = Fragment::empty();
        fragment.add(root);
        fragment
    }

    pub fn add(&mut self, root: InstanceBuilder) -> Ref {
        let holder = self.dom.root_ref();
        self.dom.insert(holder, root)
    }

    pub fn roots(&self) -> Vec<Ref> {
        self.dom.root().children().to_vec()
    }

    pub fn subtree(&self, root: Ref) -> Vec<Ref> {
        let mut referents = Vec::new();
        let mut waiting = vec![root];
        while let Some(next) = waiting.pop() {
            let Some(instance) = self.dom.get_by_ref(next) else {
                continue;
            };
            referents.push(next);
            waiting.extend(instance.children().iter().rev());
        }
        referents
    }
}

impl Applied {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.moved.is_empty()
            && self.removed.is_empty()
            && self.updated.is_empty()
    }
}

impl Updated {
    pub fn of(id: Id) -> Updated {
        Updated {
            id,
            name: None,
            properties: Vec::new(),
            unknown: None,
            open: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.properties.is_empty()
            && self.unknown.is_none()
            && self.open.is_none()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn grown(root: InstanceBuilder) -> Tree {
        let mut tree = Tree::new();
        let mut fragment = Fragment::of(root);
        let root = fragment.roots()[0];
        tree.apply(
            Patch {
                added: vec![Added {
                    parent: HOLDER,
                    root,
                }],
                ..Patch::default()
            },
            &mut fragment,
        );
        tree
    }

    pub fn named(tree: &Tree, path: &str) -> Id {
        let mut at = HOLDER;
        for name in path.split('.') {
            at = tree
                .children(at)
                .into_iter()
                .find(|&child| tree.instance(child).unwrap().name == name)
                .unwrap_or_else(|| panic!("nothing is named {name} in {path}"));
        }
        at
    }

    fn town() -> Tree {
        grown(
            InstanceBuilder::new("Folder")
                .with_name("Town")
                .with_child(
                    InstanceBuilder::new("Model")
                        .with_name("House")
                        .with_child(InstanceBuilder::new("Part").with_name("Door"))
                        .with_child(InstanceBuilder::new("Part").with_name("Roof")),
                )
                .with_child(InstanceBuilder::new("Folder").with_name("Yard")),
        )
    }

    fn set(id: Id, property: &str, value: Option<Variant>) -> Patch {
        Patch {
            updated: vec![Updated {
                properties: vec![Set {
                    property: property.into(),
                    value,
                }],
                ..Updated::of(id)
            }],
            ..Patch::default()
        }
    }

    #[test]
    fn a_subtree_gets_ids_that_count_up_in_reading_order() {
        let tree = town();

        let town = tree.root().unwrap();

        assert_eq!(tree.subtree(town), [1, 2, 3, 4, 5]);
        assert_eq!(
            tree.path(named(&tree, "Town.House.Roof")),
            "Town.House.Roof"
        );
        assert_eq!(tree.parent(town), Some(HOLDER));
    }

    #[test]
    fn adding_under_an_instance_that_is_not_there_does_nothing() {
        let mut tree = town();
        let mut fragment = Fragment::of(InstanceBuilder::new("Part"));
        let root = fragment.roots()[0];

        let applied = tree.apply(
            Patch {
                added: vec![Added { parent: 99, root }],
                ..Patch::default()
            },
            &mut fragment,
        );

        assert!(applied.is_empty());
        assert_eq!(fragment.roots(), [root]);
    }

    #[test]
    fn removing_takes_the_whole_subtree_and_says_which_ids_went() {
        let mut tree = town();
        let house = named(&tree, "Town.House");

        let applied = tree.apply(
            Patch {
                removed: vec![house, house],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );

        assert_eq!(
            applied.removed,
            [Removed {
                id: house,
                parent: 1,
                ids: vec![2, 3, 4]
            }]
        );
        assert!(tree.instance(3).is_none());
        assert_eq!(tree.subtree(1), [1, 5]);
    }

    #[test]
    fn setting_a_property_to_what_it_already_is_changes_nothing() {
        let mut tree = town();
        let door = named(&tree, "Town.House.Door");
        let anchored = || set(door, "Anchored", Some(Variant::Bool(true)));

        let first = tree.apply(anchored(), &mut Fragment::empty());
        let second = tree.apply(anchored(), &mut Fragment::empty());

        assert_eq!(first.updated[0].properties, [Ustr::from("Anchored")]);
        assert!(second.is_empty());
    }

    #[test]
    fn unsetting_a_property_removes_it_once() {
        let mut tree = town();
        let door = named(&tree, "Town.House.Door");
        tree.apply(
            set(door, "Anchored", Some(Variant::Bool(true))),
            &mut Fragment::empty(),
        );

        let first = tree.apply(set(door, "Anchored", None), &mut Fragment::empty());
        let second = tree.apply(set(door, "Anchored", None), &mut Fragment::empty());

        assert_eq!(first.updated.len(), 1);
        assert!(second.is_empty());
        assert!(tree.instance(door).unwrap().properties.is_empty());
    }

    #[test]
    fn a_rename_remembers_the_name_it_replaced() {
        let mut tree = town();
        let door = named(&tree, "Town.House.Door");

        let applied = tree.apply(
            Patch {
                updated: vec![Updated {
                    name: Some("Gate".to_string()),
                    ..Updated::of(door)
                }],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );

        assert_eq!(applied.updated[0].renamed_from.as_deref(), Some("Door"));
        assert_eq!(tree.instance(door).unwrap().name, "Gate");
    }

    #[test]
    fn a_move_keeps_ids_and_refuses_to_put_an_instance_inside_itself() {
        let mut tree = town();
        let house = named(&tree, "Town.House");
        let door = named(&tree, "Town.House.Door");
        let yard = named(&tree, "Town.Yard");
        let moved = |id, parent| Patch {
            moved: vec![Moved {
                id,
                parent: Parent::Known(parent),
            }],
            ..Patch::default()
        };

        let applied = tree.apply(moved(door, yard), &mut Fragment::empty());
        let inside_itself = tree.apply(
            moved(house, named(&tree, "Town.House.Roof")),
            &mut Fragment::empty(),
        );
        let nowhere = tree.apply(moved(door, yard), &mut Fragment::empty());

        assert_eq!(
            applied.moved,
            [Relocated {
                id: door,
                from: house,
                to: yard
            }]
        );
        assert_eq!(tree.path(door), "Town.Yard.Door");
        assert!(inside_itself.is_empty());
        assert!(nowhere.is_empty());
    }

    #[test]
    fn an_instance_can_move_under_one_added_in_the_same_patch() {
        let mut tree = town();
        let door = named(&tree, "Town.House.Door");
        let mut fragment = Fragment::of(InstanceBuilder::new("Model").with_name("Group"));
        let group = fragment.roots()[0];

        let applied = tree.apply(
            Patch {
                added: vec![Added {
                    parent: named(&tree, "Town"),
                    root: group,
                }],
                moved: vec![Moved {
                    id: door,
                    parent: Parent::Added(group),
                }],
                ..Patch::default()
            },
            &mut fragment,
        );

        assert_eq!(applied.added.len(), 1);
        assert_eq!(tree.path(door), "Town.Group.Door");
    }

    #[test]
    fn a_ref_to_an_added_instance_still_points_at_it_in_the_tree() {
        let mut tree = town();
        let mut fragment = Fragment::of(InstanceBuilder::new("Part").with_name("Handle"));
        let handle = fragment.roots()[0];
        let house = named(&tree, "Town.House");
        let mut patch = set(house, "PrimaryPart", Some(Variant::Ref(handle)));
        patch.added.push(Added {
            parent: house,
            root: handle,
        });

        tree.apply(patch, &mut fragment);

        let pointed = tree.instance(house).unwrap().properties[&Ustr::from("PrimaryPart")].clone();
        assert_eq!(pointed, Variant::Ref(handle));
        assert_eq!(tree.id_of(handle), Some(named(&tree, "Town.House.Handle")));
    }

    /// Finds every reference to an instance by walking the whole tree, as the index should.
    fn scanned(tree: &Tree, target: Id) -> Vec<(Id, Ustr)> {
        let mut found: Vec<(Id, Ustr)> = tree
            .subtree(tree.root().unwrap())
            .into_iter()
            .flat_map(|id| {
                references(tree.instance(id).unwrap())
                    .filter(|&(_, pointed)| tree.id_of(pointed) == Some(target))
                    .map(move |(property, _)| (id, property))
                    .collect::<Vec<_>>()
            })
            .collect();
        found.sort();
        found
    }

    fn indexed(tree: &Tree, target: Id) -> Vec<(Id, Ustr)> {
        let mut found = tree.referrers(target);
        found.sort();
        found
    }

    #[test]
    fn the_referrers_of_an_instance_follow_every_change_to_the_tree() {
        let mut tree = town();
        let house = named(&tree, "Town.House");
        let door = named(&tree, "Town.House.Door");
        let roof = named(&tree, "Town.House.Roof");
        let door_ref = tree.referent(door).unwrap();
        let roof_ref = tree.referent(roof).unwrap();

        let mut fragment = Fragment::of(
            InstanceBuilder::new("Weld")
                .with_name("Hinge")
                .with_property("Part0", Variant::Ref(door_ref))
                .with_property("Part1", Variant::Ref(roof_ref)),
        );
        let hinge = fragment.roots()[0];
        let mut patch = set(house, "PrimaryPart", Some(Variant::Ref(door_ref)));
        patch.added.push(Added {
            parent: house,
            root: hinge,
        });
        tree.apply(patch, &mut fragment);
        let hinge = named(&tree, "Town.House.Hinge");
        assert_eq!(
            indexed(&tree, door),
            [(house, "PrimaryPart".into()), (hinge, "Part0".into())]
        );
        assert_eq!(indexed(&tree, door), scanned(&tree, door));
        assert_eq!(indexed(&tree, roof), scanned(&tree, roof));

        tree.apply(
            set(house, "PrimaryPart", Some(Variant::Ref(roof_ref))),
            &mut Fragment::empty(),
        );
        assert_eq!(indexed(&tree, door), scanned(&tree, door));
        assert_eq!(indexed(&tree, roof), scanned(&tree, roof));

        tree.apply(set(hinge, "Part1", None), &mut Fragment::empty());
        assert_eq!(indexed(&tree, roof), [(house, "PrimaryPart".into())]);
        assert_eq!(indexed(&tree, roof), scanned(&tree, roof));

        tree.apply(
            Patch {
                removed: vec![hinge],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );
        assert_eq!(indexed(&tree, door), []);
        assert_eq!(indexed(&tree, door), scanned(&tree, door));

        tree.apply(
            Patch {
                removed: vec![roof],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );
        assert!(tree.referrers.is_empty());
    }

    #[test]
    fn a_property_that_could_not_be_read_is_never_set() {
        let mut tree = town();
        let door = named(&tree, "Town.House.Door");
        tree.apply(
            Patch {
                updated: vec![Updated {
                    unknown: Some(vec!["Locked".into()]),
                    ..Updated::of(door)
                }],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );

        let applied = tree.apply(
            set(door, "Locked", Some(Variant::Bool(true))),
            &mut Fragment::empty(),
        );

        assert!(applied.is_empty());
        assert_eq!(tree.unknown(door), [Ustr::from("Locked")]);
    }

    #[test]
    fn what_a_fragment_could_not_read_follows_its_instance_into_the_tree() {
        let mut tree = town();
        let mut fragment = Fragment::of(InstanceBuilder::new("Part").with_name("Odd"));
        let odd = fragment.roots()[0];
        fragment.unknown.insert(odd, vec!["Shape".into()]);

        let applied = tree.apply(
            Patch {
                added: vec![Added {
                    parent: named(&tree, "Town"),
                    root: odd,
                }],
                ..Patch::default()
            },
            &mut fragment,
        );

        assert_eq!(tree.unknown(applied.added[0]), [Ustr::from("Shape")]);
    }

    /// A tree of a `Root` folder and instances `N1..=Nn`, where `parents[i - 1]` is the index of
    /// `Ni`'s parent (0 for `Root`). Returns the tree and the id of each index, `Root` first.
    fn forest(parents: &[usize]) -> (Tree, Vec<Id>) {
        fn built(index: usize, parents: &[usize]) -> InstanceBuilder {
            let name = if index == 0 {
                "Root".to_string()
            } else {
                format!("N{index}")
            };
            let children = (1..=parents.len())
                .filter(|&child| parents[child - 1] == index)
                .map(|child| built(child, parents));
            InstanceBuilder::new("Folder")
                .with_name(name)
                .with_children(children)
        }
        let tree = grown(built(0, parents));
        let root = tree.root().unwrap();
        let mut ids = vec![root];
        for index in 1..=parents.len() {
            let id = tree
                .subtree(root)
                .into_iter()
                .find(|&id| tree.instance(id).unwrap().name == format!("N{index}"))
                .unwrap();
            ids.push(id);
        }
        (tree, ids)
    }

    /// Moves each `(index, new parent index)` of a tree made by `forest`.
    fn moving(ids: &[Id], moves: &[(usize, usize)]) -> Patch {
        Patch {
            moved: moves
                .iter()
                .map(|&(index, to)| Moved {
                    id: ids[index],
                    parent: Parent::Known(ids[to]),
                })
                .collect(),
            ..Patch::default()
        }
    }

    /// The parent index of each of `N1..=Nn`, read back from the tree.
    fn parents_of(tree: &Tree, ids: &[Id]) -> Vec<usize> {
        ids[1..]
            .iter()
            .map(|&id| {
                let parent = tree.parent(id).unwrap();
                ids.iter().position(|&known| known == parent).unwrap()
            })
            .collect()
    }

    /// Whether every one of `N1..=Nn` reaches `Root` by following `parents`.
    fn is_acyclic(parents: &[usize]) -> bool {
        (1..=parents.len()).all(|start| {
            let mut at = start;
            for _ in 0..=parents.len() {
                if at == 0 {
                    return true;
                }
                at = parents[at - 1];
            }
            false
        })
    }

    /// Every ordering of `items`.
    fn orderings(items: &[(usize, usize)]) -> Vec<Vec<(usize, usize)>> {
        if items.len() <= 1 {
            return vec![items.to_vec()];
        }
        let mut found = Vec::new();
        for first in 0..items.len() {
            let mut rest = items.to_vec();
            let taken = rest.remove(first);
            for mut ordering in orderings(&rest) {
                ordering.insert(0, taken);
                found.push(ordering);
            }
        }
        found
    }

    #[test]
    fn a_child_and_its_parent_swap_places_whichever_move_comes_first() {
        for child_first in [true, false] {
            let (mut tree, ids) = forest(&[0, 1]);
            let moves = if child_first {
                [(2, 0), (1, 2)]
            } else {
                [(1, 2), (2, 0)]
            };

            let applied = tree.apply(moving(&ids, &moves), &mut Fragment::empty());

            assert_eq!(parents_of(&tree, &ids), [2, 0]);
            assert_eq!(
                applied.moved,
                [
                    Relocated {
                        id: ids[2],
                        from: ids[1],
                        to: ids[0],
                    },
                    Relocated {
                        id: ids[1],
                        from: ids[0],
                        to: ids[2],
                    },
                ]
            );
        }
    }

    #[test]
    fn a_chain_turned_upside_down_lands_whatever_the_order() {
        let (mut tree, ids) = forest(&[0, 1, 2, 3, 4]);
        let upside_down: Vec<(usize, usize)> = (1..=5)
            .map(|index| (index, if index == 5 { 0 } else { index + 1 }))
            .collect();

        let applied = tree.apply(moving(&ids, &upside_down), &mut Fragment::empty());

        assert_eq!(parents_of(&tree, &ids), [2, 3, 4, 5, 0]);
        assert_eq!(applied.moved.len(), 5);
    }

    #[test]
    fn moves_that_would_form_a_loop_leave_the_tree_whole() {
        let (mut tree, ids) = forest(&[0, 0]);

        let applied = tree.apply(moving(&ids, &[(1, 2), (2, 1)]), &mut Fragment::empty());

        assert_eq!(parents_of(&tree, &ids), [2, 0]);
        assert_eq!(applied.moved.len(), 1);
    }

    #[test]
    fn every_set_of_moves_in_every_order_reaches_the_tree_it_describes() {
        for size in 1..=3 {
            let mut starts: Vec<Vec<usize>> = vec![Vec::new()];
            for _ in 0..size {
                starts = starts
                    .into_iter()
                    .flat_map(|start| {
                        (0..=size).map(move |parent| [start.clone(), vec![parent]].concat())
                    })
                    .collect();
            }
            starts.retain(|start| {
                start
                    .iter()
                    .enumerate()
                    .all(|(at, &parent)| parent != at + 1)
                    && is_acyclic(start)
            });
            let mut move_sets: Vec<Vec<(usize, usize)>> = vec![Vec::new()];
            for index in 1..=size {
                move_sets = move_sets
                    .into_iter()
                    .flat_map(|moves| {
                        let unmoved = moves.clone();
                        (0..=size)
                            .map(move |to| [moves.clone(), vec![(index, to)]].concat())
                            .chain([unmoved])
                    })
                    .collect();
            }

            for start in &starts {
                for moves in &move_sets {
                    let mut described = start.clone();
                    for &(index, to) in moves {
                        described[index - 1] = to;
                    }
                    for ordering in orderings(moves) {
                        let (mut tree, ids) = forest(start);

                        let applied = tree.apply(moving(&ids, &ordering), &mut Fragment::empty());

                        let after = parents_of(&tree, &ids);
                        let case = format!("start {start:?}, moves {ordering:?}, after {after:?}");
                        assert!(is_acyclic(&after), "{case}");
                        if is_acyclic(&described) {
                            assert_eq!(after, described, "{case}");
                        }
                        for index in 1..=size {
                            let target = moves.iter().find(|&&(moved, _)| moved == index);
                            let kept = after[index - 1] == start[index - 1];
                            let landed = target.is_some_and(|&(_, to)| after[index - 1] == to);
                            assert!(kept || landed, "{case}");
                        }
                        for relocated in &applied.moved {
                            assert_eq!(tree.parent(relocated.id), Some(relocated.to), "{case}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn steps_that_change_nothing_are_tried_again_and_each_change_is_reported_once() {
        let (mut tree, ids) = forest(&[0, 1]);
        let mut fragment = Fragment::of(InstanceBuilder::new("Part").with_name("Lamp"));
        let lamp = fragment.roots()[0];
        let mut patch = moving(&ids, &[(1, 2), (2, 0)]);
        patch.added = vec![Added {
            parent: 999,
            root: lamp,
        }];
        patch.removed = vec![999];
        patch.updated = vec![
            Updated {
                properties: vec![Set {
                    property: "Locked".into(),
                    value: Some(Variant::Bool(true)),
                }],
                ..Updated::of(ids[2])
            },
            Updated {
                properties: vec![Set {
                    property: "Locked".into(),
                    value: None,
                }],
                ..Updated::of(ids[1])
            },
        ];

        let applied = tree.apply(patch, &mut fragment);

        assert_eq!(parents_of(&tree, &ids), [2, 0]);
        assert_eq!(applied.moved.len(), 2);
        assert!(applied.added.is_empty() && applied.removed.is_empty());
        assert_eq!(
            applied.updated,
            [Changed {
                id: ids[2],
                renamed_from: None,
                properties: vec!["Locked".into()],
            }]
        );
    }
}
