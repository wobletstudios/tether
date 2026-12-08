//! Cuts the instances a patch adds into segments small enough for Studio to deserialize and
//! parent in a frame or two, so that adding a large subtree does not freeze it, and stitches the
//! segments Studio uploads, cut the same way, back into one dom.

use crate::binary::{self, Read};
use crate::core::tree::{Id, Tree};
use crate::wire::{self, Delivery};
use rayon::prelude::*;
use rbx_dom_weak::types::Ref;
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::collections::{HashMap, HashSet};

const HOLDER_CLASS: &str = "Folder";

/// The most instances a segment holds. Studio took about 2.5 ms to deserialize and 4.6 ms to
/// parent each thousand instances of AnimeExpeditions's place.
pub const MOST_INSTANCES: usize = 8000;

/// One root of a segment: an instance with everything below it, or the instance alone when its
/// subtree is larger than a segment and its children follow as pieces of their own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub id: Id,
    pub alone: bool,
}

/// Splits each root whose subtree holds more than `most` instances into the root alone and the
/// pieces of its children, then packs the pieces in order into segments of at most `most`
/// instances. A root alone always comes before its children.
pub fn cut(tree: &Tree, roots: &[Id], most: usize) -> Vec<Vec<Piece>> {
    let mut pieces = Vec::new();
    for &root in roots {
        let sizes = sizes(tree, root);
        split(tree, root, &sizes, most, &mut pieces);
    }

    let mut segments: Vec<Vec<Piece>> = Vec::new();
    let mut held = 0;
    for Sized { piece, size } in pieces {
        match segments.last_mut() {
            Some(segment) if held + size <= most => segment.push(piece),
            _ => {
                segments.push(vec![piece]);
                held = 0;
            }
        }
        held += size;
    }
    segments
}

/// The instances of a delivery read into one dom, each top-level piece under its parent when
/// that is another of the delivery's instances and under the dom's root otherwise.
pub struct Stitched {
    pub read: Read,
    /// The instance at each position.
    pub at: Vec<Ref>,
    /// The top-level instance each piece placed, in the order the delivery lists them.
    pub pieces: Vec<Ref>,
}

/// Reads each segment of a delivery, on every core, and finds the instance at each position: a
/// piece fills the positions from its own on with everything below it in the order walked,
/// skipping the positions other pieces fill. A piece at a position in `alone` is one instance
/// whatever came below it. Refuses a delivery whose pieces leave a position unfilled or fill one
/// twice, which is how an instance Studio left out of a segment shows.
pub fn stitched(
    payload: &[u8],
    delivery: &Delivery,
    alone: &HashSet<usize>,
) -> Result<Stitched, String> {
    let mut slices = Vec::with_capacity(delivery.segments.len());
    let mut from = 0;
    for &length in &delivery.segments {
        let bytes = payload
            .get(from..from + length)
            .ok_or("the plugin listed segments longer than what it sent")?;
        from += length;
        slices.push(bytes);
    }
    if from != payload.len() {
        return Err("the plugin listed different segments than it sent".to_string());
    }
    let parts: Vec<Read> = slices
        .par_iter()
        .map(|bytes| binary::read(bytes))
        .collect::<Result<_, String>>()?;

    let mut whole = Read {
        dom: WeakDom::new(InstanceBuilder::new(HOLDER_CLASS)),
        lost: Vec::new(),
    };
    let top = whole.dom.root_ref();
    let mut nodes: Vec<Ref> = Vec::new();
    for mut part in parts {
        for root in part.dom.root().children().to_vec() {
            part.dom.transfer(root, &mut whole.dom, top);
            nodes.push(root);
        }
        whole.lost.extend(part.lost);
    }
    if nodes.len() != delivery.pieces.len() {
        return Err("the plugin listed different pieces than it sent".to_string());
    }

    let at = positions(&whole.dom, &nodes, delivery, alone)?;
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_key(|&index| delivery.pieces[index].at);
    let mut given: HashSet<Ref> = HashSet::new();
    let mut out_of_order: Vec<Ref> = Vec::new();
    for index in order {
        let piece = delivery.pieces[index];
        let parent = match wire::position_of(piece.under) {
            None => top,
            Some(under) if under < piece.at => at[under],
            Some(_) => return Err("the plugin put a piece under one walked after it".to_string()),
        };
        let had_children = whole
            .dom
            .get_by_ref(parent)
            .is_some_and(|parent| !parent.children().is_empty());
        if parent != top && given.insert(parent) && had_children {
            out_of_order.push(parent);
        }
        whole.dom.transfer_within(nodes[index], parent);
    }
    if !out_of_order.is_empty() {
        let position: HashMap<Ref, usize> = at
            .iter()
            .enumerate()
            .map(|(position, &node)| (node, position))
            .collect();
        for parent in out_of_order {
            let mut children = whole
                .dom
                .get_by_ref(parent)
                .map(|parent| parent.children().to_vec())
                .unwrap_or_default();
            children.sort_by_key(|child| position.get(child).copied());
            for child in children {
                whole.dom.transfer_within(child, parent);
            }
        }
    }
    Ok(Stitched {
        read: whole,
        at,
        pieces: nodes,
    })
}

/// Gives the instance at each position of a delivery whose pieces are the top-level `nodes`.
fn positions(
    dom: &WeakDom,
    nodes: &[Ref],
    delivery: &Delivery,
    alone: &HashSet<usize>,
) -> Result<Vec<Ref>, String> {
    const UNFILLED: &str = "Studio serialized fewer instances than the plugin walked";
    const TWICE: &str = "Studio serialized more instances than the plugin walked";

    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_key(|&index| delivery.pieces[index].at);
    let mut starting = order.into_iter().peekable();
    let mut at: Vec<Ref> = Vec::with_capacity(delivery.count);
    let mut open: Vec<std::vec::IntoIter<Ref>> = Vec::new();
    loop {
        let position = at.len();
        if let Some(index) = starting.next_if(|&index| delivery.pieces[index].at == position) {
            let below = if alone.contains(&position) {
                vec![nodes[index]]
            } else {
                subtree(dom, nodes[index])
            };
            open.push(below.into_iter());
        } else if starting
            .peek()
            .is_some_and(|&index| delivery.pieces[index].at < position)
        {
            return Err(TWICE.to_string());
        }
        match open.last_mut().map(Iterator::next) {
            Some(Some(node)) => at.push(node),
            Some(None) => {
                open.pop();
            }
            None if starting.peek().is_some() => return Err(UNFILLED.to_string()),
            None => break,
        }
    }
    match at.len().cmp(&delivery.count) {
        std::cmp::Ordering::Less => Err(UNFILLED.to_string()),
        std::cmp::Ordering::Greater => Err(TWICE.to_string()),
        std::cmp::Ordering::Equal => Ok(at),
    }
}

/// Lists `root` and everything below it, a parent before its children.
fn subtree(dom: &WeakDom, root: Ref) -> Vec<Ref> {
    let mut listed = Vec::new();
    let mut waiting = vec![root];
    while let Some(node) = waiting.pop() {
        listed.push(node);
        if let Some(instance) = dom.get_by_ref(node) {
            waiting.extend(instance.children().iter().rev());
        }
    }
    listed
}

struct Sized {
    piece: Piece,
    size: usize,
}

/// Counts the instances in the subtree of every instance below and including `root`.
fn sizes(tree: &Tree, root: Id) -> HashMap<Id, usize> {
    let mut sizes = HashMap::new();
    for id in tree.subtree(root).into_iter().rev() {
        let below: usize = tree
            .children(id)
            .iter()
            .map(|child| sizes.get(child).copied().unwrap_or(0))
            .sum();
        sizes.insert(id, below + 1);
    }
    sizes
}

/// Adds `id` whole when its subtree fits in a segment, and otherwise `id` alone followed by its
/// children split the same way.
fn split(tree: &Tree, id: Id, sizes: &HashMap<Id, usize>, most: usize, pieces: &mut Vec<Sized>) {
    let size = sizes.get(&id).copied().unwrap_or(1);
    if size <= most {
        pieces.push(Sized {
            piece: Piece { id, alone: false },
            size,
        });
        return;
    }
    pieces.push(Sized {
        piece: Piece { id, alone: true },
        size: 1,
    });
    for child in tree.children(id) {
        split(tree, child, sizes, most, pieces);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::Packing;
    use crate::core::tree::tests::{grown, named};
    use rbx_dom_weak::{InstanceBuilder, WeakDom};

    fn folder(name: &str, children: Vec<InstanceBuilder>) -> InstanceBuilder {
        InstanceBuilder::new("Folder")
            .with_name(name)
            .with_children(children)
    }

    fn leaves(count: usize) -> Vec<InstanceBuilder> {
        (0..count)
            .map(|index| InstanceBuilder::new("Part").with_name(format!("Leaf{index}")))
            .collect()
    }

    fn delivery(count: usize, segments: &[usize], pieces: &[(usize, i64)]) -> Delivery {
        Delivery {
            count,
            segments: segments.to_vec(),
            pieces: pieces
                .iter()
                .map(|&(at, under)| wire::Placed { at, under })
                .collect(),
            refs: Vec::new(),
        }
    }

    fn written(roots: Vec<InstanceBuilder>) -> Vec<u8> {
        let dom = WeakDom::new(InstanceBuilder::new("Folder").with_children(roots));
        binary::write(&dom, dom.root().children(), Packing::Plain).unwrap()
    }

    fn names(stitched: &Stitched, parent: Ref) -> Vec<String> {
        let dom = &stitched.read.dom;
        dom.get_by_ref(parent)
            .unwrap()
            .children()
            .iter()
            .map(|&child| dom.get_by_ref(child).unwrap().name.clone())
            .collect()
    }

    fn name_at(stitched: &Stitched, position: usize) -> &str {
        &stitched
            .read
            .dom
            .get_by_ref(stitched.at[position])
            .unwrap()
            .name
    }

    #[test]
    fn stitching_puts_each_piece_under_its_parent_in_the_order_walked() {
        let first = written(vec![folder("Big", vec![]), folder("Top", vec![])]);
        let second = written(vec![folder("Right", vec![]), folder("Left", leaves(2))]);

        let stitched = stitched(
            &[first.as_slice(), second.as_slice()].concat(),
            &delivery(
                6,
                &[first.len(), second.len()],
                &[(0, 0), (5, 0), (4, -1), (1, -1)],
            ),
            &HashSet::new(),
        )
        .unwrap();

        let top = stitched.read.dom.root_ref();
        assert_eq!(names(&stitched, top), ["Big", "Top"]);
        assert_eq!(names(&stitched, stitched.at[0]), ["Left", "Right"]);
        assert_eq!(name_at(&stitched, 3), "Leaf1");
        assert_eq!(name_at(&stitched, 4), "Right");
        assert_eq!(stitched.pieces[1], stitched.at[5]);
    }

    #[test]
    fn a_piece_sent_apart_from_the_subtree_around_it_takes_its_place_in_the_walk() {
        let bytes = written(vec![
            folder(
                "Model",
                vec![folder("Inside", leaves(1)), folder("Other", vec![])],
            ),
            folder("Weld", vec![]),
            folder("UnderWeld", vec![]),
        ]);

        let stitched = stitched(
            &bytes,
            &delivery(6, &[bytes.len()], &[(0, 0), (3, -1), (4, -4)]),
            &HashSet::new(),
        )
        .unwrap();

        assert_eq!(
            names(&stitched, stitched.at[0]),
            ["Inside", "Weld", "Other"]
        );
        assert_eq!(name_at(&stitched, 2), "Leaf0");
        assert_eq!(names(&stitched, stitched.at[3]), ["UnderWeld"]);
        assert_eq!(name_at(&stitched, 5), "Other");
    }

    #[test]
    fn a_piece_that_stands_alone_is_one_instance_whatever_came_below_it() {
        let bytes = written(vec![folder("Terrain", leaves(2)), folder("After", vec![])]);

        let stitched = stitched(
            &bytes,
            &delivery(2, &[bytes.len()], &[(0, 0), (1, 0)]),
            &HashSet::from([0]),
        )
        .unwrap();

        assert_eq!(name_at(&stitched, 1), "After");
    }

    #[test]
    fn stitching_refuses_pieces_that_do_not_match_the_segments() {
        let first = written(vec![folder("Big", vec![])]);
        let twice = [first.as_slice(), first.as_slice()].concat();
        let lengths = [first.len(), first.len()];
        let refused = |payload: &[u8], delivery: Delivery| {
            stitched(payload, &delivery, &HashSet::new()).is_err()
        };

        assert!(refused(
            &first,
            delivery(2, &[first.len()], &[(0, 0), (1, -1)])
        ));
        assert!(refused(&first, delivery(1, &[first.len() + 1], &[(0, 0)])));
        assert!(refused(&twice, delivery(2, &lengths, &[(0, -2), (1, 0)])));
        assert!(refused(&twice, delivery(3, &lengths, &[(0, 0), (2, -1)])));
        assert!(refused(&twice, delivery(2, &lengths, &[(0, 0), (0, 0)])));
        assert!(refused(&twice, delivery(3, &lengths, &[(0, 0), (1, 0)])));
    }

    #[test]
    fn an_instance_studio_left_out_of_a_piece_is_refused() {
        let bytes = written(vec![folder("Model", leaves(1)), folder("Next", vec![])]);

        let refused = stitched(
            &bytes,
            &delivery(4, &[bytes.len()], &[(0, 0), (3, 0)]),
            &HashSet::new(),
        );

        assert_eq!(
            refused.err().unwrap(),
            "Studio serialized fewer instances than the plugin walked"
        );
    }

    #[test]
    fn roots_that_fit_share_segments_in_order() {
        let tree = grown(folder(
            "game",
            vec![
                folder("One", leaves(2)),
                folder("Two", leaves(2)),
                folder("Three", leaves(2)),
            ],
        ));
        let one = named(&tree, "game.One");
        let two = named(&tree, "game.Two");
        let three = named(&tree, "game.Three");

        let segments = cut(&tree, &[one, two, three], 6);

        let whole = |id| Piece { id, alone: false };
        assert_eq!(segments, [vec![whole(one), whole(two)], vec![whole(three)]]);
    }

    #[test]
    fn a_root_larger_than_a_segment_goes_alone_before_its_children() {
        let tree = grown(folder(
            "game",
            vec![folder(
                "Big",
                vec![folder("Left", leaves(3)), folder("Right", leaves(3))],
            )],
        ));
        let big = named(&tree, "game.Big");
        let left = named(&tree, "game.Big.Left");
        let right = named(&tree, "game.Big.Right");

        let segments = cut(&tree, &[big], 5);

        assert_eq!(
            segments,
            [
                vec![
                    Piece {
                        id: big,
                        alone: true
                    },
                    Piece {
                        id: left,
                        alone: false
                    }
                ],
                vec![Piece {
                    id: right,
                    alone: false
                }],
            ]
        );
    }

    #[test]
    fn every_instance_is_in_exactly_one_piece() {
        let tree = grown(folder(
            "game",
            vec![folder(
                "Big",
                vec![
                    folder("Deep", vec![folder("Deeper", leaves(9))]),
                    folder("Side", leaves(4)),
                ],
            )],
        ));
        let big = named(&tree, "game.Big");

        let segments = cut(&tree, &[big], 3);

        let mut covered: Vec<Id> = segments
            .iter()
            .flatten()
            .flat_map(|piece| {
                if piece.alone {
                    vec![piece.id]
                } else {
                    tree.subtree(piece.id)
                }
            })
            .collect();
        covered.sort_unstable();
        let mut all = tree.subtree(big);
        all.sort_unstable();
        assert_eq!(covered, all);
        assert!(segments.iter().all(|segment| {
            segment
                .iter()
                .map(|piece| {
                    if piece.alone {
                        1
                    } else {
                        tree.subtree(piece.id).len()
                    }
                })
                .sum::<usize>()
                <= 3
        }));
    }
}
