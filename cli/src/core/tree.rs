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
    next: Id,
}

pub struct Fragment {
    pub dom: WeakDom,
    pub unknown: HashMap<Ref, Vec<Ustr>>,
    pub open: HashSet<Ref>,
}

#[derive(Debug, Default)]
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
            next: HOLDER + 1,
        }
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

    pub fn apply(&mut self, patch: Patch, fragment: &mut Fragment) -> Applied {
        let mut applied = Applied::default();
        for added in patch.added {
            applied.added.extend(self.add(added, fragment));
        }
        for moved in patch.moved {
            applied.moved.extend(self.relocate(moved));
        }
        for id in patch.removed {
            applied.removed.extend(self.remove(id));
        }
        for updated in patch.updated {
            applied.updated.extend(self.update(updated));
        }
        applied
    }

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
            if fragment.open.remove(&referent) {
                self.open.insert(id);
            }
            let instance = self.dom.get_by_ref(referent)?;
            waiting.extend(instance.children().iter().rev());
        }
        Some(first)
    }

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

    fn remove(&mut self, id: Id) -> Option<Removed> {
        let parent = self.parent(id)?;
        let ids = self.subtree(id);
        let referent = self.referent(id)?;
        for gone in &ids {
            if let Some(referent) = self.referents.remove(gone) {
                self.ids.remove(&referent);
            }
            self.unknown.remove(gone);
            self.open.remove(gone);
        }
        self.dom.destroy(referent);
        Some(Removed { id, parent, ids })
    }

    fn update(&mut self, updated: Updated) -> Option<Changed> {
        if updated.id == HOLDER {
            return None;
        }
        let referent = self.referent(updated.id)?;
        if let Some(unknown) = updated.unknown {
            if unknown.is_empty() {
                self.unknown.remove(&updated.id);
            } else {
                self.unknown.insert(updated.id, unknown);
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
            .filter(|name| *name != instance.name)
            .map(|name| std::mem::replace(&mut instance.name, name));

        let mut properties = Vec::new();
        for set in updated.properties {
            if unknown.is_some_and(|unknown| unknown.contains(&set.property)) {
                continue;
            }
            let current = instance.properties.get(&set.property);
            match set.value {
                Some(value) => {
                    if current.is_some_and(|current| values::same(current, &value)) {
                        continue;
                    }
                    instance.properties.insert(set.property, value);
                }
                None => {
                    if instance.properties.remove(&set.property).is_none() {
                        continue;
                    }
                }
            }
            properties.push(set.property);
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

impl Fragment {
    pub fn empty() -> Fragment {
        Fragment::holding(WeakDom::new(InstanceBuilder::new(HOLDER_CLASS)))
    }

    pub fn holding(dom: WeakDom) -> Fragment {
        Fragment {
            dom,
            unknown: HashMap::new(),
            open: HashSet::new(),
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
}
