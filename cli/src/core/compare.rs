use super::texture_pack;
use super::tree::{Added, Fragment, Id, Patch, Set, Tree, Updated};
use super::values;
use crate::reflection;
use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{Instance, Ustr};
use std::collections::{HashMap, HashSet, VecDeque};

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
    let mut groups: HashMap<(&str, Ustr), Group> = HashMap::new();
    for &child in children {
        if let Some(instance) = tree.instance(child) {
            groups
                .entry((instance.name.as_str(), instance.class))
                .or_default()
                .children
                .push(child);
        }
    }
    for &node in nodes {
        if let Some(instance) = fragment.dom.get_by_ref(node) {
            groups
                .entry((instance.name.as_str(), instance.class))
                .or_default()
                .nodes
                .push(node);
        }
    }
    let claimed: HashMap<Ref, Id> = groups
        .values()
        .flat_map(|group| matched(tree, fragment, group))
        .collect();
    for &node in nodes {
        if fragment.dom.get_by_ref(node).is_none() {
            continue;
        }
        match claimed.get(&node) {
            Some(&id) => waiting.push_back(Pair { id, node }),
            None => difference.extra.push(Extra { parent, root: node }),
        }
    }
    let taken: HashSet<Id> = claimed.values().copied().collect();
    difference.missing.extend(
        children
            .iter()
            .filter(|&&child| tree.instance(child).is_some() && !taken.contains(&child)),
    );
}

#[derive(Default)]
struct Group {
    children: Vec<Id>,
    nodes: Vec<Ref>,
}

/// Pairs siblings that share a name and class by what they hold, not by their order, which
/// tether does not keep: the files number such siblings in the order they were first written,
/// and a place need not list them in that order. Each child and node at the same place in their
/// order are paired when alike, so siblings already in order cost one comparison each; the rest
/// pair from the most alike down, order breaking ties.
fn matched(tree: &Tree, fragment: &Fragment, group: &Group) -> Vec<(Ref, Id)> {
    if let ([child], [node]) = (group.children.as_slice(), group.nodes.as_slice()) {
        return vec![(*node, *child)];
    }
    let mut pairs = Vec::new();
    let mut children = Vec::new();
    let mut nodes = Vec::new();
    for at in 0..group.children.len().max(group.nodes.len()) {
        match (group.children.get(at), group.nodes.get(at)) {
            (Some(&child), Some(&node))
                if unlike_properties(tree, child, fragment, node) == 0
                    && unlike_shapes(
                        &shape_in_tree(tree, child),
                        &shape_in_fragment(fragment, node),
                    ) == 0 =>
            {
                pairs.push((node, child));
            }
            (child, node) => {
                children.extend(child);
                nodes.extend(node);
            }
        }
    }
    if children.is_empty() || nodes.is_empty() {
        return pairs;
    }
    let child_shapes: Vec<_> = children
        .iter()
        .map(|&child| shape_in_tree(tree, child))
        .collect();
    let node_shapes: Vec<_> = nodes
        .iter()
        .map(|&node| shape_in_fragment(fragment, node))
        .collect();
    let mut scored = Vec::with_capacity(children.len() * nodes.len());
    for (c, &child) in children.iter().enumerate() {
        for (n, &node) in nodes.iter().enumerate() {
            let unlikeness = unlike_properties(tree, child, fragment, node)
                + unlike_shapes(&child_shapes[c], &node_shapes[n]);
            scored.push((unlikeness, c, n));
        }
    }
    scored.sort_unstable();
    let mut child_taken = vec![false; children.len()];
    let mut node_taken = vec![false; nodes.len()];
    for (_, c, n) in scored {
        if !child_taken[c] && !node_taken[n] {
            child_taken[c] = true;
            node_taken[n] = true;
            pairs.push((nodes[n], children[c]));
        }
    }
    pairs
}

/// How many of the properties either side holds disagree, leaving out references, which cannot
/// be compared before their targets are paired, texture packs, which Studio may remake, and
/// properties either side could not read.
fn unlike_properties(tree: &Tree, id: Id, fragment: &Fragment, node: Ref) -> usize {
    let (Some(instance), Some(described)) = (tree.instance(id), fragment.dom.get_by_ref(node))
    else {
        return 0;
    };
    let class = instance.class.as_str();
    let unknown = Unknown {
        tree: tree.unknown(id),
        fragment: fragment.unknown.get(&node).map_or(&[], Vec::as_slice),
    };
    instance
        .properties
        .keys()
        .chain(
            described
                .properties
                .keys()
                .filter(|name| !instance.properties.contains_key(*name)),
        )
        .filter(|name| !unknown.tree.contains(name) && !unknown.fragment.contains(name))
        .filter(|name| !texture_pack::is_one(class, name))
        .filter(|&name| {
            let ours = instance.properties.get(name);
            let theirs = described.properties.get(name);
            let a_ref = |value: Option<&Variant>| matches!(value, Some(Variant::Ref(_)));
            !a_ref(ours) && !a_ref(theirs) && !values::agree(class, name, ours, theirs)
        })
        .count()
}

/// The names and classes of an instance's children in the tree, sorted.
fn shape_in_tree(tree: &Tree, id: Id) -> Vec<(&str, &str)> {
    let mut shape: Vec<_> = tree
        .children(id)
        .into_iter()
        .filter_map(|child| tree.instance(child))
        .map(|child| (child.name.as_str(), child.class.as_str()))
        .collect();
    shape.sort_unstable();
    shape
}

/// The names and classes of a node's children in the fragment, sorted.
fn shape_in_fragment(fragment: &Fragment, node: Ref) -> Vec<(&str, &str)> {
    let mut shape: Vec<_> = fragment
        .dom
        .get_by_ref(node)
        .map(|described| described.children())
        .unwrap_or_default()
        .iter()
        .filter_map(|&child| fragment.dom.get_by_ref(child))
        .map(|child| (child.name.as_str(), child.class.as_str()))
        .collect();
    shape.sort_unstable();
    shape
}

/// How many children one sorted shape has that the other lacks, counted on both sides.
fn unlike_shapes(one: &[(&str, &str)], other: &[(&str, &str)]) -> usize {
    let (mut i, mut j, mut unlike) = (0, 0, 0);
    while i < one.len() && j < other.len() {
        match one[i].cmp(&other[j]) {
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => {
                unlike += 1;
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                unlike += 1;
                j += 1;
            }
        }
    }
    unlike + (one.len() - i) + (other.len() - j)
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
            _ if texture_pack::is_one(class, &name) => texture_pack::stays(instance, described),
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
            let (Some(ours), Some(described)) = (
                tree.instance(differing.id),
                fragment.dom.get_by_ref(differing.node),
            ) else {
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
                    value: if texture_pack::is_one(&ours.class, &property) {
                        texture_pack::taken(ours, described).cloned()
                    } else {
                        described.properties.get(&property).map(in_the_tree)
                    },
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
    use crate::core::texture_pack::tests::material;
    use crate::core::tree::tests::{grown, named};
    use rbx_dom_weak::InstanceBuilder;
    use rbx_dom_weak::types::{Content, Vector3};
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
    fn a_material_whose_maps_changed_loses_a_pack_made_from_the_old_ones() {
        let mut tree = grown(material("map", "old"));

        settled(&mut tree, &mut Fragment::of(material("other", "old")));

        let brick = tree.instance(1).unwrap();
        assert_eq!(
            brick.properties.get(&"ColorMapContent".into()),
            Some(&Content::from_uri("other").into())
        );
        assert_eq!(brick.properties.get(&"TexturePackContent".into()), None);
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
    fn alike_siblings_with_one_name_pair_in_the_order_they_appear() {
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
    fn siblings_with_one_name_pair_with_the_one_most_like_them_whatever_their_order() {
        let parts = |transparencies: [f32; 3]| {
            transparencies.into_iter().fold(
                InstanceBuilder::new("Folder"),
                |folder, transparency| {
                    folder.with_child(
                        InstanceBuilder::new("Part").with_property("Transparency", transparency),
                    )
                },
            )
        };
        let tree = grown(parts([0.1, 0.2, 0.3]));

        let difference = against(&tree, &Fragment::of(parts([0.3, 0.25, 0.1])));

        assert_eq!(difference.differing.len(), 1);
        assert_eq!(difference.differing[0].id, tree.children(1)[1]);
        assert_eq!(difference.differing[0].properties, ["Transparency"]);
    }

    #[test]
    fn siblings_alike_in_properties_pair_by_their_children() {
        let model = |child: &str| {
            InstanceBuilder::new("Model").with_child(InstanceBuilder::new("Part").with_name(child))
        };
        let tree = grown(
            InstanceBuilder::new("Folder")
                .with_child(model("Wheel"))
                .with_child(model("Door")),
        );

        let difference = against(
            &tree,
            &Fragment::of(
                InstanceBuilder::new("Folder")
                    .with_child(model("Door"))
                    .with_child(model("Wheel")),
            ),
        );

        assert!(difference.differing.is_empty());
        assert!(difference.missing.is_empty());
        assert!(difference.extra.is_empty());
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
