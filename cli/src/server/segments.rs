//! Cuts the instances a patch adds into segments small enough for Studio to deserialize and
//! parent in a frame or two, so that adding a large subtree does not freeze it, and stitches the
//! segments Studio uploads, cut the same way, back into one dom.

use crate::binary::{self, Read};
use crate::core::tree::{Id, Tree};
use crate::wire::Placed;
use rbx_dom_weak::types::Ref;
use std::collections::HashMap;

/// The most instances a segment holds. Studio took about 2.5 ms to deserialize and 4.6 ms to
/// parent each thousand instances of AnimeExpeditions's place.
pub const MOST_INSTANCES: usize = 1000;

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

/// Reads each segment of an upload and puts its top-level instances back in the order and under
/// the parents they were walked in, which a segment's order need not follow. With no segments
/// the payload is read as one.
pub fn stitched(payload: &[u8], lengths: &[usize], pieces: &[Placed]) -> Result<Read, String> {
    if lengths.is_empty() {
        return binary::read(payload);
    }
    let mut whole: Option<Read> = None;
    let mut nodes: Vec<Ref> = Vec::new();
    let mut at = 0;
    for &length in lengths {
        let bytes = payload
            .get(at..at + length)
            .ok_or("the plugin listed segments longer than what it sent")?;
        at += length;
        let mut part = binary::read(bytes)?;
        let roots = part.dom.root().children().to_vec();
        match &mut whole {
            None => whole = Some(part),
            Some(whole) => {
                let holder = whole.dom.root_ref();
                for &root in &roots {
                    part.dom.transfer(root, &mut whole.dom, holder);
                }
                whole.lost.extend(part.lost);
            }
        }
        nodes.extend(roots);
    }
    if at != payload.len() || nodes.len() != pieces.len() {
        return Err("the plugin listed different segments than it sent".to_string());
    }
    let mut whole = whole.ok_or("the plugin listed no segments")?;

    let by_place: HashMap<usize, Ref> = pieces
        .iter()
        .zip(&nodes)
        .map(|(piece, &node)| (piece.at, node))
        .collect();
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by_key(|&index| pieces[index].at);
    let top = whole.dom.root_ref();
    for index in order {
        let piece = &pieces[index];
        let parent = match usize::try_from(piece.under) {
            Err(_) => top,
            Ok(under) if under < piece.at => *by_place
                .get(&under)
                .ok_or("the plugin put a piece under one it did not send")?,
            Ok(_) => return Err("the plugin put a piece under one walked after it".to_string()),
        };
        whole.dom.transfer_within(nodes[index], parent);
    }
    Ok(whole)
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

    fn placed(at: usize, under: i64) -> Placed {
        Placed { at, under }
    }

    fn written(roots: Vec<InstanceBuilder>) -> Vec<u8> {
        let dom = WeakDom::new(InstanceBuilder::new("Folder").with_children(roots));
        binary::write(&dom, dom.root().children(), Packing::Plain).unwrap()
    }

    #[test]
    fn stitching_puts_each_piece_under_its_parent_in_the_order_walked() {
        let first = written(vec![folder("Big", vec![]), folder("Top", vec![])]);
        let second = written(vec![folder("Left", leaves(2)), folder("Right", vec![])]);

        let read = stitched(
            &[first.as_slice(), second.as_slice()].concat(),
            &[first.len(), second.len()],
            &[placed(0, -1), placed(6, -1), placed(4, 0), placed(1, 0)],
        )
        .unwrap();

        let names = |parent: Ref| -> Vec<String> {
            read.dom
                .get_by_ref(parent)
                .unwrap()
                .children()
                .iter()
                .map(|&child| read.dom.get_by_ref(child).unwrap().name.clone())
                .collect()
        };
        let top = read.dom.root_ref();
        assert_eq!(names(top), ["Big", "Top"]);
        let big = read.dom.root().children()[0];
        assert_eq!(names(big), ["Right", "Left"]);
    }

    #[test]
    fn stitching_refuses_pieces_that_do_not_match_the_segments() {
        let first = written(vec![folder("Big", vec![])]);

        let twice = [first.as_slice(), first.as_slice()].concat();
        let lengths = [first.len(), first.len()];
        assert!(stitched(&first, &[first.len()], &[placed(0, -1), placed(1, 0)]).is_err());
        assert!(stitched(&first, &[first.len() + 1], &[placed(0, -1)]).is_err());
        assert!(stitched(&twice, &lengths, &[placed(0, 1), placed(1, -1)]).is_err());
        assert!(stitched(&twice, &lengths, &[placed(0, -1), placed(2, 1)]).is_err());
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
