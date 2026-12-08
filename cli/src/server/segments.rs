//! Cuts the instances a patch adds into segments small enough for Studio to deserialize and
//! parent in a frame or two, so that adding a large subtree does not freeze it.

use crate::core::tree::{Id, Tree};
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
    use crate::core::tree::tests::{grown, named};
    use rbx_dom_weak::InstanceBuilder;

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
