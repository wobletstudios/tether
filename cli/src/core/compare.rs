use super::tree::{Added, Fragment, Id, Patch, Set, Tree, Updated};
use super::values;
use crate::reflection;
use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{Instance, Ustr};
use std::collections::{HashMap, VecDeque};

#[derive(Debug, Default, PartialEq)]
pub struct Difference {
    pub pairs: Vec<Pair>,
    pub missing: Vec<Id>,
    pub extra: Vec<Extra>,
    pub differing: Vec<Differing>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pair {
    pub id: Id,
    pub node: Ref,
}

pub struct Anchored {
    pub id: Id,
    pub roots: Vec<Ref>,
}

pub struct Compared {
    pub difference: Difference,
    pub left_alone: Vec<Ref>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extra {
    pub parent: Id,
    pub root: Ref,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Differing {
    pub id: Id,
    pub node: Ref,
    pub name: bool,
    pub properties: Vec<Ustr>,
}

enum Target {
    Nothing,
    Tree(Id),
    Unpaired,
}

pub fn compare(tree: &Tree, id: Id, fragment: &Fragment, node: Ref) -> Difference {
    let mut difference = Difference::default();
    let (Some(instance), Some(described)) = (tree.instance(id), fragment.dom.get_by_ref(node))
    else {
        return difference;
    };
    if instance.class != described.class {
        difference.missing.push(id);
        difference
            .extra
            .extend(tree.parent(id).map(|parent| Extra { parent, root: node }));
        return difference;
    }
    pair_below(
        tree,
        fragment,
        VecDeque::from([Pair { id, node }]),
        &mut difference,
    );
    compare_properties(tree, fragment, &mut difference);
    difference
}

pub fn compare_anchors(tree: &Tree, fragment: &Fragment, anchored: &[Anchored]) -> Compared {
    let mut difference = Difference::default();
    for anchor in anchored {
        let mut waiting = VecDeque::new();
        pair_siblings(
            tree,
            fragment,
            anchor.id,
            &loose_children(tree, anchor.id),
            &anchor.roots,
            &mut waiting,
            &mut difference,
        );
        pair_below(tree, fragment, waiting, &mut difference);
    }
    compare_properties(tree, fragment, &mut difference);
    let mut left_alone = Vec::new();
    difference.extra.retain(|extra| {
        let kept = tree.is_open(extra.parent);
        if kept {
            left_alone.push(extra.root);
        }
        !kept
    });
    Compared {
        difference,
        left_alone,
    }
}

pub fn is_fixed(tree: &Tree, id: Id) -> bool {
    tree.instance(id)
        .is_some_and(|instance| reflection::is_fixed_in_place(&instance.class))
}

pub fn loose_children(tree: &Tree, anchor: Id) -> Vec<Id> {
    tree.children(anchor)
        .into_iter()
        .filter(|&child| !is_fixed(tree, child))
        .collect()
}

pub fn compare_alone(tree: &Tree, pairs: Vec<Pair>, fragment: &Fragment) -> Difference {
    let mut difference = Difference {
        pairs,
        ..Difference::default()
    };
    compare_properties(tree, fragment, &mut difference);
    difference
}

fn pair_below(
    tree: &Tree,
    fragment: &Fragment,
    mut waiting: VecDeque<Pair>,
    difference: &mut Difference,
) {
    while let Some(pair) = waiting.pop_front() {
        difference.pairs.push(pair);
        let Some(described) = fragment.dom.get_by_ref(pair.node) else {
            continue;
        };
        pair_siblings(
            tree,
            fragment,
            pair.id,
            &tree.children(pair.id),
            described.children(),
            &mut waiting,
            difference,
        );
    }
}

fn pair_siblings(
    tree: &Tree,
    fragment: &Fragment,
    parent: Id,
    children: &[Id],
    nodes: &[Ref],
    waiting: &mut VecDeque<Pair>,
    difference: &mut Difference,
) {
    let mut unclaimed: HashMap<(&str, Ustr), VecDeque<Id>> = HashMap::new();
    for &child in children {
        if let Some(instance) = tree.instance(child) {
            unclaimed
                .entry((instance.name.as_str(), instance.class))
                .or_default()
                .push_back(child);
        }
    }
    for &node in nodes {
        let Some(instance) = fragment.dom.get_by_ref(node) else {
            continue;
        };
        let claimed = unclaimed
            .get_mut(&(instance.name.as_str(), instance.class))
            .and_then(VecDeque::pop_front);
        match claimed {
            Some(id) => waiting.push_back(Pair { id, node }),
            None => difference.extra.push(Extra { parent, root: node }),
        }
    }
    let still_unclaimed = |child: &&Id| unclaimed.values().any(|waiting| waiting.contains(child));
    difference
        .missing
        .extend(children.iter().filter(still_unclaimed));
}

fn compare_properties(tree: &Tree, fragment: &Fragment, difference: &mut Difference) {
    let paired: HashMap<Ref, Id> = difference
        .pairs
        .iter()
        .map(|pair| (pair.node, pair.id))
        .collect();
    for pair in &difference.pairs {
        let (Some(instance), Some(described)) =
            (tree.instance(pair.id), fragment.dom.get_by_ref(pair.node))
        else {
            continue;
        };
        let name = instance.name != described.name;
        let unknown = Unknown {
            tree: tree.unknown(pair.id),
            fragment: fragment.unknown.get(&pair.node).map_or(&[], Vec::as_slice),
        };
        let properties = properties(tree, instance, fragment, described, &paired, &unknown);
        if name || !properties.is_empty() {
            difference.differing.push(Differing {
                id: pair.id,
                node: pair.node,
                name,
                properties,
            });
        }
    }
}

struct Unknown<'a> {
    tree: &'a [Ustr],
    fragment: &'a [Ustr],
}

fn properties(
    tree: &Tree,
    instance: &Instance,
    fragment: &Fragment,
    described: &Instance,
    paired: &HashMap<Ref, Id>,
    unknown: &Unknown,
) -> Vec<Ustr> {
    let class = instance.class.as_str();
    let mut differing = Vec::new();
    let names = instance.properties.keys().chain(
        described
            .properties
            .keys()
            .filter(|name| !instance.properties.contains_key(*name)),
    );
    for &name in names {
        if unknown.tree.contains(&name) || unknown.fragment.contains(&name) {
            continue;
        }
        let ours = instance.properties.get(&name);
        let theirs = described.properties.get(&name);
        let same = match (ours, theirs) {
            (Some(Variant::Ref(ours)), Some(Variant::Ref(theirs))) => {
                match (tree.id_of(*ours), target(tree, fragment, paired, *theirs)) {
                    (None, Target::Nothing) => true,
                    (Some(ours), Target::Tree(theirs)) => ours == theirs,
                    _ => false,
                }
            }
            (Some(Variant::Ref(only)), None) | (None, Some(Variant::Ref(only))) => {
                tree.id_of(*only).is_none() && fragment.dom.get_by_ref(*only).is_none()
            }
            _ => values::agree(class, &name, ours, theirs),
        };
        if !same {
            differing.push(name);
        }
    }
    differing.sort_unstable();
    differing
}

fn target(tree: &Tree, fragment: &Fragment, paired: &HashMap<Ref, Id>, pointed: Ref) -> Target {
    if let Some(&id) = paired.get(&pointed) {
        return Target::Tree(id);
    }
    if let Some(id) = tree.id_of(pointed) {
        return Target::Tree(id);
    }
    if fragment.dom.get_by_ref(pointed).is_some() {
        return Target::Unpaired;
    }
    Target::Nothing
}

impl Difference {
    /// Tells whether nothing is missing, extra or differing.
    pub fn is_empty(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty() && self.differing.is_empty()
    }

    pub fn toward_tree(&self, tree: &Tree, fragment: &mut Fragment) -> Patch {
        let paired: HashMap<Ref, Ref> = self
            .pairs
            .iter()
            .filter_map(|pair| Some((pair.node, tree.referent(pair.id)?)))
            .collect();
        let in_the_tree = |value: &Variant| match value {
            Variant::Ref(pointed) => Variant::Ref(*paired.get(pointed).unwrap_or(pointed)),
            other => other.clone(),
        };

        let mut patch = Patch {
            removed: self.missing.clone(),
            ..Patch::default()
        };
        for extra in &self.extra {
            for referent in fragment.subtree(extra.root) {
                let Some(instance) = fragment.dom.get_by_ref_mut(referent) else {
                    continue;
                };
                for value in instance.properties.values_mut() {
                    if let Variant::Ref(pointed) = value
                        && let Some(&ours) = paired.get(pointed)
                    {
                        *pointed = ours;
                    }
                }
            }
            patch.added.push(Added {
                parent: extra.parent,
                root: extra.root,
            });
        }

        let mut updated: HashMap<Id, Updated> = HashMap::new();
        for differing in &self.differing {
            let Some(described) = fragment.dom.get_by_ref(differing.node) else {
                continue;
            };
            let entry = updated
                .entry(differing.id)
                .or_insert_with(|| Updated::of(differing.id));
            if differing.name {
                entry.name = Some(described.name.clone());
            }
            entry.properties = differing
                .properties
                .iter()
                .map(|&property| Set {
                    property,
                    value: described.properties.get(&property).map(in_the_tree),
                })
                .collect();
        }
        for pair in &self.pairs {
            let theirs = fragment
                .unknown
                .get(&pair.node)
                .map_or(&[][..], Vec::as_slice);
            if tree.unknown(pair.id) != theirs {
                updated
                    .entry(pair.id)
                    .or_insert_with(|| Updated::of(pair.id))
                    .unknown = Some(theirs.to_vec());
            }
            let Some(open) = &fragment.open else {
                continue;
            };
            let open = open.contains(&pair.node);
            if tree.is_open(pair.id) != open {
                updated
                    .entry(pair.id)
                    .or_insert_with(|| Updated::of(pair.id))
                    .open = Some(open);
            }
        }
        patch.updated = self
            .pairs
            .iter()
            .filter_map(|pair| updated.remove(&pair.id))
            .collect();
        patch
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tree::tests::{grown, named};
    use rbx_dom_weak::InstanceBuilder;
    use rbx_dom_weak::types::Vector3;
    use std::collections::HashSet;

    fn house() -> InstanceBuilder {
        InstanceBuilder::new("Model")
            .with_name("House")
            .with_child(
                InstanceBuilder::new("Part")
                    .with_name("Door")
                    .with_property("Anchored", true),
            )
            .with_child(InstanceBuilder::new("Part").with_name("Roof"))
    }

    fn against(tree: &Tree, fragment: &Fragment) -> Difference {
        compare(tree, tree.root().unwrap(), fragment, fragment.roots()[0])
    }

    fn settled(tree: &mut Tree, fragment: &mut Fragment) {
        let difference = against(tree, fragment);
        let patch = difference.toward_tree(tree, fragment);
        tree.apply(patch, fragment);
    }

    #[test]
    fn a_tree_and_its_own_description_do_not_differ() {
        let tree = grown(house());

        let difference = against(&tree, &Fragment::of(house()));

        assert!(difference.is_empty(), "{difference:?}");
        assert_eq!(difference.pairs.len(), 3);
    }

    #[test]
    fn only_a_fragment_from_the_files_changes_which_nodes_are_open() {
        let mut tree = grown(house());
        let home = tree.root().unwrap();
        let mut from_the_files = Fragment::of(house());
        from_the_files.open = Some(HashSet::from([from_the_files.roots()[0]]));
        settled(&mut tree, &mut from_the_files);
        assert!(tree.is_open(home));

        let mut from_studio = Fragment::of(house());
        settled(&mut tree, &mut from_studio);
        assert!(tree.is_open(home));

        let mut from_the_files = Fragment::of(house());
        from_the_files.open = Some(HashSet::new());
        settled(&mut tree, &mut from_the_files);
        assert!(!tree.is_open(home));
    }

    #[test]
    fn a_property_at_its_default_is_the_same_as_one_left_out() {
        let tree = grown(InstanceBuilder::new("Part").with_property("Anchored", false));

        let difference = against(&tree, &Fragment::of(InstanceBuilder::new("Part")));

        assert!(difference.is_empty(), "{difference:?}");
    }

    #[test]
    fn a_changed_property_and_a_changed_name_are_found_on_their_instance() {
        let tree = grown(house());
        let described = Fragment::of(
            InstanceBuilder::new("Model")
                .with_name("Home")
                .with_child(
                    InstanceBuilder::new("Part")
                        .with_name("Door")
                        .with_property("Size", Vector3::new(1.0, 2.0, 3.0)),
                )
                .with_child(InstanceBuilder::new("Part").with_name("Roof")),
        );

        let difference = against(&tree, &described);

        assert_eq!(difference.differing.len(), 2);
        assert!(difference.differing[0].name);
        assert_eq!(
            difference.differing[1].properties,
            [Ustr::from("Anchored"), Ustr::from("Size")]
        );
    }

    #[test]
    fn children_pair_by_name_and_class_whatever_their_order() {
        let tree = grown(house());
        let described = Fragment::of(
            InstanceBuilder::new("Model")
                .with_name("House")
                .with_child(InstanceBuilder::new("Part").with_name("Roof"))
                .with_child(InstanceBuilder::new("WedgePart").with_name("Door"))
                .with_child(
                    InstanceBuilder::new("Part")
                        .with_name("Door")
                        .with_property("Anchored", true),
                ),
        );

        let difference = against(&tree, &described);

        assert!(difference.missing.is_empty());
        assert_eq!(difference.extra.len(), 1);
        assert!(difference.differing.is_empty());
    }

    #[test]
    fn siblings_with_one_name_pair_in_the_order_they_appear() {
        let twins = |first: bool, second: bool| {
            InstanceBuilder::new("Folder")
                .with_child(InstanceBuilder::new("Part").with_property("Anchored", first))
                .with_child(InstanceBuilder::new("Part").with_property("Anchored", second))
                .with_child(InstanceBuilder::new("Part").with_property("Anchored", true))
        };
        let tree = grown(twins(true, false));

        let difference = against(&tree, &Fragment::of(twins(true, true)));

        assert_eq!(difference.differing.len(), 1);
        assert_eq!(difference.differing[0].id, tree.children(1)[1]);
    }

    #[test]
    fn roots_of_different_classes_are_one_missing_and_one_extra() {
        let tree = grown(house());

        let difference = against(&tree, &Fragment::of(InstanceBuilder::new("Folder")));

        assert_eq!(difference.missing, [1]);
        assert_eq!(difference.extra.len(), 1);
        assert!(difference.pairs.is_empty());
    }

    #[test]
    fn a_property_neither_side_could_read_is_not_compared() {
        let mut tree = grown(house());
        let mut described = Fragment::of(house());
        let door = described.subtree(described.roots()[0])[1];
        described
            .dom
            .get_by_ref_mut(door)
            .unwrap()
            .properties
            .remove(&Ustr::from("Anchored"));
        described.unknown.insert(door, vec!["Anchored".into()]);

        let difference = against(&tree, &described);
        settled(&mut tree, &mut described);

        assert!(difference.is_empty(), "{difference:?}");
        assert_eq!(
            tree.unknown(named(&tree, "House.Door")),
            [Ustr::from("Anchored")]
        );
    }

    #[test]
    fn what_the_engine_fills_in_is_not_a_difference_when_one_side_lacks_it() {
        let tree = grown(InstanceBuilder::new("Model"));
        let described = Fragment::of(
            InstanceBuilder::new("Model").with_property("WorldPivotData", Variant::Bool(true)),
        );

        assert!(against(&tree, &described).is_empty());
    }

    #[test]
    fn refs_are_the_same_when_they_point_at_paired_instances() {
        let pointing = || {
            let door = InstanceBuilder::new("Part").with_name("Door");
            let pointed = door.referent();
            InstanceBuilder::new("Model")
                .with_name("House")
                .with_property("PrimaryPart", pointed)
                .with_child(door)
                .with_child(InstanceBuilder::new("Part").with_name("Roof"))
        };
        let tree = grown(pointing());
        let mut elsewhere = Fragment::of(pointing());
        let root = elsewhere.roots()[0];
        let roof = elsewhere.subtree(root)[2];

        let same = against(&tree, &elsewhere);
        elsewhere
            .dom
            .get_by_ref_mut(root)
            .unwrap()
            .properties
            .insert("PrimaryPart".into(), Variant::Ref(roof));
        let moved = against(&tree, &elsewhere);

        assert!(same.is_empty(), "{same:?}");
        assert_eq!(moved.differing[0].properties, [Ustr::from("PrimaryPart")]);
    }

    #[test]
    fn a_ref_into_another_anchor_is_the_same_when_it_points_at_the_paired_instance() {
        let place = || {
            let target = InstanceBuilder::new("Folder").with_name("Target");
            let pointed = target.referent();
            InstanceBuilder::new("Folder")
                .with_name("game")
                .with_child(
                    InstanceBuilder::new("Folder")
                        .with_name("First")
                        .with_child(
                            InstanceBuilder::new("ObjectValue")
                                .with_name("Pointer")
                                .with_property("Value", pointed),
                        ),
                )
                .with_child(
                    InstanceBuilder::new("Folder")
                        .with_name("Second")
                        .with_child(target),
                )
        };
        let tree = grown(place());
        let described = Fragment::of(place());
        let nodes = described.subtree(described.roots()[0]);
        let anchored = [
            Anchored {
                id: named(&tree, "game.First"),
                roots: vec![nodes[2]],
            },
            Anchored {
                id: named(&tree, "game.Second"),
                roots: vec![nodes[4]],
            },
        ];

        let compared = compare_anchors(&tree, &described, &anchored);

        assert!(compared.difference.is_empty(), "{:?}", compared.difference);
    }

    #[test]
    fn an_anchors_children_pair_against_the_roots_studio_sent() {
        let tree = grown(house());
        let house = named(&tree, "House");
        let door = named(&tree, "House.Door");
        let roof = named(&tree, "House.Roof");
        let described = Fragment::of(
            InstanceBuilder::new("Folder")
                .with_child(InstanceBuilder::new("Part").with_name("Door"))
                .with_child(InstanceBuilder::new("Part").with_name("Window")),
        );
        let nodes = described.subtree(described.roots()[0])[1..].to_vec();
        let anchored = [Anchored {
            id: house,
            roots: nodes.clone(),
        }];

        let difference = compare_anchors(&tree, &described, &anchored).difference;

        assert_eq!(
            difference.pairs,
            [Pair {
                id: door,
                node: nodes[0]
            }]
        );
        assert_eq!(difference.missing, [roof]);
        assert_eq!(
            difference.extra,
            [Extra {
                parent: house,
                root: nodes[1]
            }]
        );
        assert_eq!(difference.differing[0].properties, [Ustr::from("Anchored")]);
    }

    #[test]
    fn a_pair_compared_alone_ignores_its_children() {
        let tree = grown(house());
        let described = Fragment::of(InstanceBuilder::new("Model").with_name("Home"));

        let difference = compare_alone(
            &tree,
            vec![Pair {
                id: 1,
                node: described.roots()[0],
            }],
            &described,
        );

        assert!(difference.missing.is_empty());
        assert_eq!(difference.differing.len(), 1);
        assert!(difference.differing[0].name);
    }

    #[test]
    fn applying_a_difference_leaves_none() {
        let mut tree = grown(house());
        let chimney = InstanceBuilder::new("Part").with_name("Chimney");
        let pointed = chimney.referent();
        let mut described = Fragment::of(
            InstanceBuilder::new("Model")
                .with_name("Home")
                .with_property("PrimaryPart", pointed)
                .with_child(
                    InstanceBuilder::new("Part")
                        .with_name("Roof")
                        .with_property("Size", Vector3::new(9.0, 1.0, 9.0))
                        .with_child(chimney),
                ),
        );

        settled(&mut tree, &mut described);
        let described_again = Fragment::of(
            InstanceBuilder::new("Model").with_name("Home").with_child(
                InstanceBuilder::new("Part")
                    .with_name("Roof")
                    .with_property("Size", Vector3::new(9.0, 1.0, 9.0))
                    .with_child(InstanceBuilder::new("Part").with_name("Chimney")),
            ),
        );
        let difference = against(&tree, &described_again);

        assert!(difference.missing.is_empty());
        assert!(difference.extra.is_empty());
        assert_eq!(difference.differing.len(), 1);
        assert_eq!(
            difference.differing[0].properties,
            [Ustr::from("PrimaryPart")]
        );
        let chimney = named(&tree, "Home.Roof.Chimney");
        let home = tree.instance(tree.root().unwrap()).unwrap();
        assert_eq!(
            home.properties[&Ustr::from("PrimaryPart")],
            Variant::Ref(tree.referent(chimney).unwrap())
        );
    }
}
