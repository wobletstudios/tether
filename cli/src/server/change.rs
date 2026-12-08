//! Reads a change a live Studio window sent into a proposal for the core: the instances it
//! copied, compared with the tree's, and what it removed, moved and added.

use crate::binary;
use crate::core::compare::{self, Pair};
use crate::core::tree::{Added, Fragment, Id, Moved, Parent, Patch, Tree};
use crate::server::client::{Proposal, Proposed, Receipt};
use crate::wire;
use rbx_dom_weak::types::{Ref, Variant};
use std::collections::HashMap;

/// Reads a window's change into what it proposes to the tree, giving the instances it added the
/// provisional ids the window named them by.
pub fn proposal(change: wire::Change, payload: &[u8], tree: &Tree) -> Result<Proposal, String> {
    let mut fragment = if payload.is_empty() {
        Fragment::empty()
    } else {
        binary::fragment(binary::read(payload)?)
    };
    let nodes = fragment.roots();
    if nodes.len() != change.copies.len() {
        return Err("the plugin listed a different number of copies than it sent".to_string());
    }

    let proposed: HashMap<i64, Ref> = change
        .copies
        .iter()
        .zip(&nodes)
        .filter(|(copy, _)| copy.id < 0)
        .map(|(copy, &node)| (copy.id, node))
        .collect();
    let pointed = |target: i64| -> Ref {
        if target > 0 {
            tree.referent(target as Id).unwrap_or_else(Ref::none)
        } else {
            proposed.get(&target).copied().unwrap_or_else(Ref::none)
        }
    };

    let mut patch = Patch::default();
    let mut pairs = Vec::new();
    for (copy, &node) in change.copies.iter().zip(&nodes) {
        if let Some(instance) = fragment.dom.get_by_ref_mut(node) {
            for (property, target) in &copy.refs {
                instance
                    .properties
                    .insert(property.as_str().into(), Variant::Ref(pointed(*target)));
            }
        }
        match (copy.id > 0, copy.parent) {
            (true, _) => pairs.push(Pair {
                id: copy.id as Id,
                node,
            }),
            (false, Some(parent)) if parent > 0 => patch.added.push(Added {
                parent: parent as Id,
                root: node,
            }),
            (false, Some(parent)) => {
                if let Some(&parent) = proposed.get(&parent) {
                    fragment.dom.transfer_within(node, parent);
                }
            }
            (false, None) => {}
        }
    }
    pairs.retain(|pair| tree.holds(pair.id));

    let difference = compare::compare_alone(tree, pairs, &fragment);
    patch.updated = difference.toward_tree(tree, &mut fragment).updated;
    patch.removed = change
        .removed
        .iter()
        .filter(|&&id| id > 0)
        .map(|&id| id as Id)
        .collect();
    patch.moved = change
        .moved
        .iter()
        .filter(|&&(id, _)| id > 0)
        .filter_map(|&(id, parent)| {
            Some(Moved {
                id: id as Id,
                parent: if parent > 0 {
                    Parent::Known(parent as Id)
                } else {
                    Parent::Added(*proposed.get(&parent)?)
                },
            })
        })
        .collect();

    Ok(Proposal {
        base: change.base,
        patch,
        fragment,
        receipt: Receipt::Live(Proposed {
            seq: change.seq,
            ids: proposed.into_iter().collect(),
        }),
    })
}
