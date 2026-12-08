//! Reads a change a live Studio window sent into a proposal for the core: the instances it
//! copied, compared with the tree's, and what it removed, moved and added.

use crate::binary;
use crate::core::compare::{self, Pair};
use crate::core::tree::{Added, Id, Moved, Parent, Patch, Tree};
use crate::server::client::{Proposal, Proposed, Receipt};
use crate::server::segments;
use crate::wire::{self, Address};
use rbx_dom_weak::types::{Ref, Variant};
use std::collections::HashSet;

/// Reads a window's change into what it proposes to the tree: each piece of its delivery under
/// an instance the tree holds is added there, and each carrier is compared with the instance it
/// is a copy of.
pub fn proposal(change: wire::Change, payload: &[u8], tree: &Tree) -> Result<Proposal, String> {
    let carriers: HashSet<usize> = change
        .updated
        .iter()
        .map(|carried| carried.carrier)
        .collect();
    let stitched = segments::stitched(payload, &change.delivery, &carriers)?;
    let at = stitched.at;
    let mut fragment = binary::fragment(stitched.read);
    let pointed = |address: Address| -> Option<Ref> {
        match wire::position_of(address) {
            Some(position) => at.get(position).copied(),
            None => tree.referent(Id::try_from(address).ok()?),
        }
    };

    for reference in &change.delivery.refs {
        let from = wire::position_of(reference.from).and_then(|position| at.get(position));
        if let Some(instance) = from.and_then(|&node| fragment.dom.get_by_ref_mut(node)) {
            instance.properties.insert(
                reference.property.as_str().into(),
                Variant::Ref(pointed(reference.to).unwrap_or_else(Ref::none)),
            );
        }
    }

    let mut patch = Patch::default();
    for (piece, &root) in change.delivery.pieces.iter().zip(&stitched.pieces) {
        if let Ok(parent) = Id::try_from(piece.under)
            && parent > 0
        {
            patch.added.push(Added { parent, root });
        }
    }
    let pairs: Vec<Pair> = change
        .updated
        .iter()
        .filter(|carried| tree.holds(carried.id))
        .filter_map(|carried| {
            Some(Pair {
                id: carried.id,
                node: *at.get(carried.carrier)?,
            })
        })
        .collect();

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
                parent: match wire::position_of(parent) {
                    Some(position) => Parent::Added(*at.get(position)?),
                    None => Parent::Known(Id::try_from(parent).ok()?),
                },
            })
        })
        .collect();

    let carried: Vec<bool> = (0..at.len())
        .map(|position| carriers.contains(&position))
        .collect();
    Ok(Proposal {
        base: change.base,
        patch,
        fragment,
        receipt: Receipt::Live(Proposed {
            seq: change.seq,
            at: at
                .into_iter()
                .zip(carried)
                .map(|(node, carried)| (!carried).then_some(node))
                .collect(),
        }),
    })
}
