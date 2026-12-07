//! Matches what a Studio window walked when joining with the tree, place by place in each walk.
//!
//! The plugin walks every root under each fixed instance and sends only its shape: how many
//! children each instance has, in pre-order. A place tether built has the tree's shape, so each
//! place in the walk is the tree's instance at the same place. Where an instance's children
//! number differently, the instance is still matched, but what lies below it is not: Studio is
//! asked to send it, and it is compared with the tree's children by content.

use crate::core::compare::loose_children;
use crate::core::tree::{Fragment, Id, Tree};
use crate::wire;
use rbx_dom_weak::types::Ref;

pub struct Matching {
    pub anchors: Vec<Matched>,
    pub differing: Vec<Differing>,
}

/// The tree's id for each place in the walk of each root under a fixed instance Studio has.
/// A place Studio is asked to send has none.
pub struct Matched {
    pub id: Id,
    pub roots: Vec<Vec<Option<Id>>>,
}

/// An instance whose children differ between Studio and the tree, with the places in Studio's
/// walks that hold them: every root of a fixed instance, or what lies below an instance in one
/// root's walk.
#[derive(Debug, Clone, PartialEq)]
pub struct Differing {
    pub id: Id,
    pub anchor: Id,
    pub spans: Vec<Span>,
}

/// The places from `from` up to `to` in the walk of one root under a fixed instance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub root: usize,
    pub from: usize,
    pub to: usize,
}

/// Matches each fixed instance's walked roots with the tree, or says why the walk cannot be read.
/// A fixed instance whose roots differ from the tree's is left unmatched whole.
pub fn matched(tree: &Tree, asked: &[Id], uploaded: &[wire::Uploaded]) -> Result<Matching, String> {
    let mut matching = unmatched(asked, uploaded)?;
    let wholes = std::mem::take(&mut matching.differing);
    for (matched, whole) in matching.anchors.iter_mut().zip(wholes) {
        let Some((uploaded, children)) = of(uploaded, matched.id)
            .and_then(|uploaded| Some((uploaded, claimed(tree, matched.id, uploaded)?)))
        else {
            matching.differing.push(whole);
            continue;
        };
        for (root, (listed, child)) in uploaded.roots.iter().zip(children).enumerate() {
            let ids = tree.subtree(child);
            let walks = Walks {
                ids: &ids,
                tree: &of_tree(tree, &ids),
                studio: &listed.shape,
            };
            let mut below = Vec::new();
            walks.align(0, 0, &mut matched.roots[root], &mut below, root);
            matching
                .differing
                .extend(below.into_iter().map(|(id, span)| Differing {
                    id,
                    anchor: matched.id,
                    spans: vec![span],
                }));
        }
    }
    Ok(matching)
}

/// Leaves every walked root unmatched, so that Studio is asked to send all of each fixed instance
/// it has, or says why the walk cannot be read.
pub fn unmatched(asked: &[Id], uploaded: &[wire::Uploaded]) -> Result<Matching, String> {
    let mut matching = Matching {
        anchors: Vec::new(),
        differing: Vec::new(),
    };
    for &anchor in asked {
        let Some(uploaded) = of(uploaded, anchor).filter(|uploaded| uploaded.found) else {
            continue;
        };
        if uploaded
            .roots
            .iter()
            .any(|listed| end_of(&listed.shape, 0) != Some(listed.shape.len()))
        {
            return Err("the plugin sent a walk that is not whole".to_string());
        }
        matching.anchors.push(Matched {
            id: anchor,
            roots: uploaded
                .roots
                .iter()
                .map(|listed| vec![None; listed.shape.len()])
                .collect(),
        });
        matching.differing.push(Differing {
            id: anchor,
            anchor,
            spans: uploaded
                .roots
                .iter()
                .enumerate()
                .map(|(root, listed)| Span {
                    root,
                    from: 0,
                    to: listed.shape.len(),
                })
                .collect(),
        });
    }
    Ok(matching)
}

fn of(uploaded: &[wire::Uploaded], anchor: Id) -> Option<&wire::Uploaded> {
    uploaded.iter().find(|uploaded| uploaded.id == anchor)
}

/// Gives the tree's root for each root Studio listed under a fixed instance, by name and class,
/// or none when the two do not hold the same roots.
fn claimed(tree: &Tree, anchor: Id, uploaded: &wire::Uploaded) -> Option<Vec<Id>> {
    let mut unclaimed = loose_children(tree, anchor);
    if uploaded.roots.len() != unclaimed.len() {
        return None;
    }
    uploaded
        .roots
        .iter()
        .map(|listed| {
            let at = unclaimed.iter().position(|&child| {
                tree.instance(child).is_some_and(|instance| {
                    instance.name == listed.name && instance.class.as_str() == listed.class
                })
            })?;
            Some(unclaimed.remove(at))
        })
        .collect()
}

/// One root walked twice, in pre-order: by the tree and by Studio.
struct Walks<'a> {
    ids: &'a [Id],
    tree: &'a [u32],
    studio: &'a [u32],
}

impl Walks<'_> {
    /// Matches the instance at `t` in the tree's walk with the one at `s` in Studio's, then their
    /// children in order while both have as many. Below an instance whose children number
    /// differently nothing is matched, and the instance is noted with the span of Studio's walk
    /// that holds what lies below it. Gives the places just past both subtrees.
    fn align(
        &self,
        t: usize,
        s: usize,
        places: &mut [Option<Id>],
        below: &mut Vec<(Id, Span)>,
        root: usize,
    ) -> (usize, usize) {
        places[s] = Some(self.ids[t]);
        if self.tree[t] != self.studio[s] {
            let past_tree = end_of(self.tree, t).unwrap_or(self.tree.len());
            let past_studio = end_of(self.studio, s).unwrap_or(self.studio.len());
            below.push((
                self.ids[t],
                Span {
                    root,
                    from: s + 1,
                    to: past_studio,
                },
            ));
            return (past_tree, past_studio);
        }
        let mut next = (t + 1, s + 1);
        for _ in 0..self.studio[s] {
            next = self.align(next.0, next.1, places, below, root);
        }
        next
    }
}

/// The shapes of the subtrees that fill a span of a walk's shape, one after another.
pub fn subtrees(shape: &[u32], span: Span) -> Vec<&[u32]> {
    let mut subtrees = Vec::new();
    let mut next = span.from;
    while next < span.to {
        let past = end_of(shape, next).unwrap_or(shape.len()).min(span.to);
        subtrees.push(&shape[next..past]);
        next = past;
    }
    subtrees
}

/// Gives the place just past the subtree that starts at `place` in a pre-order walk's shape, or
/// none when the shape ends first.
fn end_of(shape: &[u32], place: usize) -> Option<usize> {
    let mut owed: usize = 1;
    let mut at = place;
    while owed > 0 {
        owed = owed - 1 + *shape.get(at)? as usize;
        at += 1;
    }
    Some(at)
}

/// The number of children of each instance in a walk of the tree.
fn of_tree(tree: &Tree, ids: &[Id]) -> Vec<u32> {
    ids.iter()
        .map(|&id| tree.children(id).len() as u32)
        .collect()
}

/// The number of children of each instance in a walk of what Studio serialized.
fn of_fragment(fragment: &Fragment, walk: &[Ref]) -> Vec<u32> {
    walk.iter()
        .filter_map(|&node| fragment.dom.get_by_ref(node))
        .map(|instance| instance.children().len() as u32)
        .collect()
}

/// Names the first instance where Studio's serialized subtree and the plugin's walk of it disagree
/// on the number of children, or gives none when the two have the same shape.
pub fn serialized_differently(fragment: &Fragment, walk: &[Ref], walked: &[u32]) -> Option<String> {
    const MOST_CHILDREN_NAMED: usize = 12;

    let serialized = of_fragment(fragment, walk);
    if serialized == walked {
        return None;
    }
    let named = |node: Ref| {
        fragment
            .dom
            .get_by_ref(node)
            .map(|instance| format!("{} ({})", instance.name, instance.class))
            .unwrap_or_default()
    };
    let Some(at) = serialized
        .iter()
        .zip(walked)
        .position(|(serialized, walked)| serialized != walked)
    else {
        return Some(format!(
            "{} as {} instances where the plugin walked {}",
            named(walk[0]),
            serialized.len(),
            walked.len()
        ));
    };
    let mut names: Vec<&str> = fragment
        .dom
        .ancestors_of(walk[at])
        .filter(|instance| instance.referent() != fragment.dom.root_ref())
        .map(|instance| instance.name.as_str())
        .collect();
    names.reverse();
    let instance = fragment.dom.get_by_ref(walk[at])?;
    let children: Vec<String> = instance
        .children()
        .iter()
        .take(MOST_CHILDREN_NAMED)
        .map(|&child| named(child))
        .collect();
    let more = instance.children().len().saturating_sub(children.len());
    Some(format!(
        "{} ({}) with {} children where the plugin walked {}. It serialized: {}{}",
        names.join("."),
        instance.class,
        serialized[at],
        walked[at],
        children.join(", "),
        if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aligned(ids: &[Id], tree: &[u32], studio: &[u32]) -> (Vec<Option<Id>>, Vec<(Id, Span)>) {
        let mut places = vec![None; studio.len()];
        let mut below = Vec::new();
        Walks { ids, tree, studio }.align(0, 0, &mut places, &mut below, 0);
        (places, below)
    }

    #[test]
    fn the_end_of_a_subtree_follows_its_children() {
        let shape = [2, 1, 0, 0];
        assert_eq!(end_of(&shape, 0), Some(4));
        assert_eq!(end_of(&shape, 1), Some(3));
        assert_eq!(end_of(&shape, 3), Some(4));
        assert_eq!(end_of(&[3, 0], 0), None);
    }

    #[test]
    fn a_walk_of_the_same_shape_matches_every_place() {
        let shape = [2, 1, 0, 0];
        let (places, spans) = aligned(&[10, 11, 12, 13], &shape, &shape);
        assert_eq!(places, [Some(10), Some(11), Some(12), Some(13)]);
        assert!(spans.is_empty());
    }

    #[test]
    fn an_extra_child_in_studio_leaves_only_what_is_below_its_parent_unmatched() {
        let (places, spans) = aligned(&[10, 11, 12, 13], &[2, 1, 0, 0], &[2, 2, 0, 0, 0]);
        assert_eq!(places, [Some(10), Some(11), None, None, Some(13)]);
        assert_eq!(
            spans,
            [(
                11,
                Span {
                    root: 0,
                    from: 2,
                    to: 4
                }
            )]
        );
    }

    #[test]
    fn a_span_is_filled_by_each_subtree_in_turn() {
        let shape = [2, 2, 1, 0, 0, 0];
        let span = Span {
            root: 0,
            from: 2,
            to: 5,
        };
        let filled: Vec<&[u32]> = vec![&[1, 0], &[0]];
        assert_eq!(subtrees(&shape, span), filled);
    }
}
