//! The bookkeeping of a window's join: which fixed instances it walks, what each place in its walk
//! turns out to be, and the ids it is told to bind them to.

use crate::binary;
use crate::core::compare::{Anchored, Difference, Differing, is_fixed};
use crate::core::texture_pack;
use crate::core::tree::{Fragment, Id, Tree};
use crate::reflection;
use crate::server::outgoing::{Sent, SentUpdate};
use crate::server::segments;
use crate::server::shape::{self, Matching};
use crate::wire;
use rbx_dom_weak::Ustr;
use rbx_dom_weak::types::{Ref, Variant};
use std::collections::{HashMap, HashSet};

/// What a joining window walked, each place in it known, kept until the window is told what to
/// bind.
pub struct Walked {
    pub anchors: Vec<WalkedAnchor>,
    pub paired: HashMap<Ref, Id>,
    pub left_alone: HashSet<Ref>,
    pub then_the_files: Option<Box<Sent>>,
}

pub struct WalkedAnchor {
    id: Id,
    roots: Vec<Vec<Place>>,
}

/// A place in a joining window's walk: matched with the tree by shape, or read from what Studio
/// sent.
#[derive(Clone, Copy)]
enum Place {
    Matched(Id),
    Read(Ref),
}

/// Lists the fixed instances a joining window walks, each with the path that finds it in a place
/// and the names of the children tether syncs below it.
pub fn anchors(tree: &Tree) -> Vec<wire::Anchor> {
    let mut anchors = Vec::new();
    let mut waiting: Vec<(Id, Vec<wire::Step>)> = tree
        .root()
        .filter(|&root| is_fixed(tree, root))
        .map(|root| (root, Vec::new()))
        .into_iter()
        .collect();
    while let Some((id, path)) = waiting.pop() {
        let mut names = Vec::new();
        let mut terrain = false;
        for child in tree.children(id).into_iter().rev() {
            let Some(instance) = tree.instance(child) else {
                continue;
            };
            if is_fixed(tree, child) {
                let mut below: Vec<wire::Step> = path
                    .iter()
                    .map(|step| wire::Step {
                        name: step.name.clone(),
                        class: step.class.clone(),
                    })
                    .collect();
                below.push(wire::Step {
                    name: instance.name.clone(),
                    class: instance.class.to_string(),
                });
                waiting.push((child, below));
            } else {
                terrain |= instance.class == reflection::TERRAIN;
                names.push(instance.name.clone());
            }
        }
        names.reverse();
        anchors.push(wire::Anchor {
            id,
            path,
            open: tree.is_open(id),
            names,
            terrain,
        });
    }
    anchors
}

/// The fixed instances' own properties, sent at the end of a join since nothing else sends them.
pub fn of_anchors(tree: &Tree, anchors: &[Id]) -> Vec<SentUpdate> {
    anchors
        .iter()
        .filter_map(|&id| {
            let properties: Vec<Ustr> = tree.instance(id)?.properties.keys().copied().collect();
            (!properties.is_empty()).then_some(SentUpdate {
                id,
                renamed: false,
                properties,
            })
        })
        .collect()
}

/// Takes out of a difference what the files never win. That is what concerns an instance they
/// hold no record of yet, such as a terrain or a `StarterPlayerScripts` Studio provides, since
/// Studio's is the only copy of it, and a texture pack Studio made from the maps the files hold.
pub fn studios_part(
    difference: &mut Difference,
    tree: &Tree,
    fragment: &Fragment,
    is_unrecorded: &dyn Fn(Id) -> bool,
) -> Difference {
    let inside = |id: Id| std::iter::successors(Some(id), |&at| tree.parent(at)).any(is_unrecorded);
    let mut part = Difference {
        pairs: difference.pairs.clone(),
        ..Difference::default()
    };
    let (taken, kept) = std::mem::take(&mut difference.missing)
        .into_iter()
        .partition(|&id| inside(id));
    part.missing = taken;
    difference.missing = kept;
    let (taken, kept) = std::mem::take(&mut difference.extra)
        .into_iter()
        .partition(|extra| inside(extra.parent));
    part.extra = taken;
    difference.extra = kept;
    let (taken, kept) = std::mem::take(&mut difference.differing)
        .into_iter()
        .partition(|differing| inside(differing.id));
    part.differing = taken;
    difference.differing = kept;
    part.differing
        .extend(texture_packs(&mut difference.differing, tree, fragment));
    difference
        .differing
        .retain(|differing| differing.name || !differing.properties.is_empty());
    part
}

/// Takes out of what differs each texture pack Studio made from the same maps the tree holds.
fn texture_packs(differing: &mut [Differing], tree: &Tree, fragment: &Fragment) -> Vec<Differing> {
    let mut packs = Vec::new();
    for differing in differing {
        let (Some(ours), Some(theirs)) = (
            tree.instance(differing.id),
            fragment.dom.get_by_ref(differing.node),
        ) else {
            continue;
        };
        if !texture_pack::have_the_same_maps(ours, theirs) {
            continue;
        }
        let (taken, kept) = std::mem::take(&mut differing.properties)
            .into_iter()
            .partition::<Vec<Ustr>, _>(|property| texture_pack::is_one(&ours.class, property));
        differing.properties = kept;
        if !taken.is_empty() {
            packs.push(Differing {
                id: differing.id,
                node: differing.node,
                name: false,
                properties: taken,
            });
        }
    }
    packs
}

/// Gives each place in a joining window's walk what it is: the tree's instance it was matched
/// with, or the instance Studio sent for it.
pub fn placed(
    matching: Matching,
    mut read: HashMap<(Id, usize), Vec<Option<Ref>>>,
) -> Result<Vec<WalkedAnchor>, String> {
    matching
        .anchors
        .into_iter()
        .map(|matched| {
            let roots = matched
                .roots
                .into_iter()
                .enumerate()
                .map(|(root, places)| {
                    let sent = read.remove(&(matched.id, root)).unwrap_or_default();
                    places
                        .into_iter()
                        .enumerate()
                        .map(|(at, id)| match (id, sent.get(at).copied().flatten()) {
                            (Some(id), _) => Ok(Place::Matched(id)),
                            (None, Some(node)) => Ok(Place::Read(node)),
                            (None, None) => {
                                Err("the plugin sent fewer instances than it was asked for"
                                    .to_string())
                            }
                        })
                        .collect::<Result<Vec<Place>, String>>()
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(WalkedAnchor {
                id: matched.id,
                roots,
            })
        })
        .collect()
}

/// Gives the id each place in a joining window's walk is bound to: `unplaced` for an instance
/// Studio sent that the tree has no place for.
pub fn bound(walked: &Walked, tree: &Tree, unplaced: i64) -> Vec<wire::Bound> {
    walked
        .anchors
        .iter()
        .map(|anchor| wire::Bound {
            id: anchor.id,
            roots: anchor
                .roots
                .iter()
                .map(|walk| {
                    let ids: Vec<i64> = walk
                        .iter()
                        .map(|&place| match place {
                            Place::Matched(id) => id as i64,
                            Place::Read(node) if walked.left_alone.contains(&node) => {
                                wire::LEAVE_ALONE
                            }
                            Place::Read(node) => walked
                                .paired
                                .get(&node)
                                .copied()
                                .or_else(|| tree.id_of(node))
                                .map_or(unplaced, |id| id as i64),
                        })
                        .collect();
                    wire::runs(&ids)
                })
                .collect(),
        })
        .collect()
}

/// What Studio uploaded of a join: the instances, references put back, each differing
/// instance's roots among them, and which walked place each one fills.
pub struct Arrived {
    pub fragment: Fragment,
    pub anchored: Vec<Anchored>,
    pub read: HashMap<(Id, usize), Vec<Option<Ref>>>,
}

/// Reads what Studio uploaded for the spans `matching` asked for, checking that each subtree has
/// the shape the window walked, and points the references Studio sent apart at their targets.
pub fn arrived(
    matching: &Matching,
    uploaded: &[wire::Uploaded],
    upload: &wire::Fetched,
    payload: &[u8],
    tree: &Tree,
) -> Result<Arrived, String> {
    let stitched = segments::stitched(payload, &upload.delivery, &HashSet::new())?;
    let sent: Vec<Ref> = stitched.at;
    let mut fragment = binary::fragment(stitched.read);

    let mut nodes = fragment.roots().into_iter();
    let mut read: HashMap<(Id, usize), Vec<Option<Ref>>> = HashMap::new();
    let mut anchored = Vec::new();
    for differing in &matching.differing {
        let mut roots = Vec::new();
        for span in &differing.spans {
            let shape = uploaded
                .iter()
                .find(|uploaded| uploaded.id == differing.anchor)
                .and_then(|uploaded| uploaded.roots.get(span.root))
                .map(|listed| listed.shape.as_slice())
                .unwrap_or_default();
            let places = read
                .entry((differing.anchor, span.root))
                .or_insert_with(|| vec![None; shape.len()]);
            let mut place = span.from;
            for walked in shape::subtrees(shape, *span) {
                let node = nodes
                    .next()
                    .ok_or("the plugin sent fewer instances than it was asked for")?;
                let walk = fragment.subtree(node);
                if let Some(difference) = shape::serialized_differently(&fragment, &walk, walked) {
                    return Err(format!(
                        "Studio serialized {}.{difference}",
                        tree.path(differing.id)
                    ));
                }
                for &node in &walk {
                    places[place] = Some(node);
                    place += 1;
                }
                roots.push(node);
            }
        }
        anchored.push(Anchored {
            id: differing.id,
            roots,
        });
    }
    if nodes.next().is_some() {
        return Err("the plugin sent more instances than it was asked for".to_string());
    }
    let delivered = |address: wire::Address| wire::position_of(address).and_then(|at| sent.get(at));
    for reference in &upload.delivery.refs {
        if let (Some(&node), Some(&target)) = (delivered(reference.from), delivered(reference.to))
            && let Some(instance) = fragment.dom.get_by_ref_mut(node)
        {
            instance
                .properties
                .insert(reference.property.as_str().into(), Variant::Ref(target));
        }
    }
    for outward in &upload.outward {
        let target = matching
            .anchors
            .iter()
            .find(|matched| matched.id == outward.anchor)
            .and_then(|matched| *matched.roots.get(outward.root)?.get(outward.place)?)
            .and_then(|id| tree.referent(id));
        if let (Some(&node), Some(target)) = (sent.get(outward.at), target)
            && let Some(instance) = fragment.dom.get_by_ref_mut(node)
        {
            instance
                .properties
                .insert(outward.property.as_str().into(), Variant::Ref(target));
        }
    }
    Ok(Arrived {
        fragment,
        anchored,
        read,
    })
}
