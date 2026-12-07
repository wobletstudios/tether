use crate::binary::{self, Packing};
use crate::core::compare::{self, Anchored, Compared, Difference, Pair, is_fixed, loose_children};
use crate::core::journal::{Entry, Journal, Origin, Revision};
use crate::core::tree::{Added, Applied, Fragment, Id, Moved, Parent, Patch, Tree};
use crate::core::{Authority, Rejected};
use crate::reflection;
use crate::wire::{self, FromPlugin, ToPlugin};
use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{InstanceBuilder, Ustr, WeakDom};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;

const SOURCE: &str = "Source";
const TAGS: &str = "Tags";
const ATTRIBUTES: &str = "Attributes";
const HOLDER_CLASS: &str = "Folder";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    TwoWay,
    Files,
    Studio,
}

pub struct Built {
    pub key: String,
    pub revision: Revision,
    pub claimed: bool,
}

pub struct Setting<'a> {
    pub project: &'a str,
    pub mode: Mode,
    pub authority: Authority,
    pub built: Option<&'a mut Built>,
    pub another_is_live: bool,
    pub unrecorded: &'a dyn Fn(Id) -> bool,
}

pub struct Client {
    number: u32,
    outbox: Sender<Vec<u8>>,
    state: State,
    asked: Vec<Id>,
    built_at: Option<Revision>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Greeting,
    Walking,
    Uploading,
    Live,
}

pub struct Proposal {
    pub base: Revision,
    pub patch: Patch,
    pub fragment: Fragment,
    pub receipt: Receipt,
}

pub enum Receipt {
    First(Walked),
    Live(Proposed),
}

pub struct Walked {
    anchors: Vec<WalkedAnchor>,
    paired: HashMap<Ref, Id>,
    left_alone: HashSet<Ref>,
    then_the_files: Option<Box<Sent>>,
}

struct WalkedAnchor {
    id: Id,
    roots: Vec<Vec<Ref>>,
}

pub struct Proposed {
    seq: u64,
    ids: Vec<(i64, Ref)>,
}

#[derive(Default)]
struct Sent {
    added: Vec<Id>,
    removed: Vec<Id>,
    destroyed: Vec<i64>,
    moved: Vec<(Id, Id)>,
    updated: Vec<SentUpdate>,
}

struct SentUpdate {
    id: Id,
    renamed: bool,
    properties: Vec<Ustr>,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::TwoWay => "two-way",
            Mode::Files => "files",
            Mode::Studio => "studio",
        }
    }
}

impl Client {
    pub fn new(number: u32, outbox: Sender<Vec<u8>>) -> Client {
        Client {
            number,
            outbox,
            state: State::Greeting,
            asked: Vec::new(),
            built_at: None,
        }
    }

    pub fn origin(&self) -> Origin {
        Origin::Client(self.number)
    }

    pub fn is_live(&self) -> bool {
        self.state == State::Live
    }

    pub fn notice(&self, level: &'static str, text: String) {
        crate::commands::trace::line(|| {
            format!("notice to Studio {}: {level}: {text}", self.number)
        });
        self.send(&ToPlugin::Notice { level, text }, &[]);
    }

    pub fn received(
        &mut self,
        bytes: &[u8],
        tree: &Tree,
        journal: &Journal,
        setting: Setting,
    ) -> Result<Option<Proposal>, String> {
        let frame: wire::Frame<FromPlugin> = wire::decoded(bytes)?;
        if let FromPlugin::Hello { .. } | FromPlugin::Tree { .. } = &frame.header {
            crate::commands::trace::line(|| {
                format!(
                    "Studio {} sent {}, {} bytes",
                    self.number,
                    match frame.header {
                        FromPlugin::Hello { .. } => "hello",
                        _ => "its tree",
                    },
                    bytes.len()
                )
            });
        }
        match frame.header {
            FromPlugin::Hello {
                protocol, launch, ..
            } => {
                if protocol != wire::PROTOCOL {
                    return Err(format!(
                        "the plugin speaks protocol {protocol} and this tether speaks {}; run `tether plugin install`, then restart Studio",
                        wire::PROTOCOL
                    ));
                }
                self.send(
                    &ToPlugin::Welcome {
                        protocol: wire::PROTOCOL,
                        project: setting.project.to_string(),
                        session: self.number,
                        mode: setting.mode.name(),
                        refs: reflection::classes_with_references(),
                    },
                    &[],
                );
                self.built_at = match (launch, setting.built) {
                    (Some(key), Some(built)) if key == built.key && !built.claimed => {
                        built.claimed = true;
                        Some(built.revision)
                    }
                    _ => None,
                };
                self.pull(tree, self.built_at.is_none());
                Ok(None)
            }
            FromPlugin::Tree { anchors } if self.state == State::Walking => {
                let caught_up = self.built_at.and_then(|built_at| journal.since(built_at));
                match (bound_by_shape(tree, &self.asked, &anchors), caught_up) {
                    (Some(bound), Some(entries)) => {
                        self.send(
                            &ToPlugin::Bind {
                                revision: journal.revision(),
                                anchors: bound,
                            },
                            &[],
                        );
                        self.state = State::Live;
                        for missing in anchors.iter().filter(|anchor| !anchor.found) {
                            self.warn_it_is_not_synced(missing.id, tree);
                        }
                        for entry in entries {
                            self.forward(&entry.applied, entry.revision, tree);
                        }
                    }
                    _ => self.pull(tree, true),
                }
                Ok(None)
            }
            FromPlugin::Tree { anchors } if self.state == State::Uploading => {
                self.uploaded(&anchors, &frame.payload, tree, journal, &setting)
            }
            FromPlugin::Tree { .. } => Err("the plugin sent a tree nobody asked for".to_string()),
            FromPlugin::Change(change) => {
                crate::commands::trace::line(|| {
                    format!(
                        "Studio {} sent: {} removed, {:?} moved, {} copies",
                        self.number,
                        change.removed.len(),
                        change.moved,
                        change.copies.len()
                    )
                });
                if self.state != State::Live || setting.mode == Mode::Files {
                    return Ok(None);
                }
                changed(change, &frame.payload, tree).map(Some)
            }
            FromPlugin::Applied { .. } => Ok(None),
        }
    }

    /// Answers a window's change once the core has taken it: puts back in the window what the
    /// tree refused, destroys what it added that the tree could not take, and gives its new
    /// instances their ids.
    pub fn settled(&mut self, receipt: Receipt, tree: &Tree, rejected: &[Rejected], now: Revision) {
        let provisional: &[(i64, Ref)] = match &receipt {
            Receipt::Live(proposed) => &proposed.ids,
            Receipt::First(_) => &[],
        };
        let mut restored = Sent::default();
        let mut gone: Vec<&str> = Vec::new();
        for rejected in rejected {
            match rejected {
                Rejected::Set { id, property } => restored.updated.push(SentUpdate {
                    id: *id,
                    renamed: false,
                    properties: vec![property.as_str().into()],
                }),
                Rejected::Rename { id } => restored.updated.push(SentUpdate {
                    id: *id,
                    renamed: true,
                    properties: Vec::new(),
                }),
                Rejected::Removal { id } => restored.added.push(*id),
                Rejected::Move { id } => restored
                    .moved
                    .extend(tree.parent(*id).map(|parent| (*id, parent))),
                Rejected::Addition { root, name } => {
                    restored.destroyed.extend(
                        provisional
                            .iter()
                            .filter(|&&(_, node)| node == *root)
                            .map(|&(id, _)| id),
                    );
                    gone.push(name);
                }
                Rejected::Missing { .. } => {}
            }
        }
        match receipt {
            Receipt::First(walked) => {
                let unplaced = match walked.then_the_files {
                    Some(_) => wire::DESTROY,
                    None => wire::LEAVE_ALONE,
                };
                self.send(
                    &ToPlugin::Bind {
                        revision: now,
                        anchors: bound(&walked, tree, unplaced),
                    },
                    &[],
                );
                self.state = State::Live;
                restored.updated.extend(of_anchors(tree, &self.asked));
                if let Some(files) = walked.then_the_files {
                    restored.added.extend(files.added);
                    restored.updated.extend(files.updated);
                }
                self.patch(&restored, now, tree);
            }
            Receipt::Live(proposed) => {
                // The window finds what it added by provisional id only until `settled` arrives.
                self.patch(&restored, now, tree);
                let ids = proposed
                    .ids
                    .iter()
                    .map(|&(proposed, node)| (proposed, tree.id_of(node).unwrap_or(0)))
                    .collect();
                self.send(
                    &ToPlugin::Settled {
                        seq: proposed.seq,
                        ids,
                    },
                    &[],
                );
            }
        }
        for name in gone {
            self.notice(
                "warn",
                format!("{name} was added under an instance that is gone, so it was removed"),
            );
        }
    }

    pub fn entry(&mut self, entry: &Entry, tree: &Tree) {
        if self.state == State::Live && entry.origin != self.origin() {
            self.forward(&entry.applied, entry.revision, tree);
        }
    }

    fn forward(&self, applied: &Applied, revision: Revision, tree: &Tree) {
        let sent = Sent {
            added: applied.added.clone(),
            removed: applied.removed.iter().map(|removed| removed.id).collect(),
            destroyed: Vec::new(),
            moved: applied
                .moved
                .iter()
                .map(|moved| (moved.id, moved.to))
                .collect(),
            updated: applied
                .updated
                .iter()
                .map(|changed| SentUpdate {
                    id: changed.id,
                    renamed: changed.renamed_from.is_some(),
                    properties: changed.properties.clone(),
                })
                .collect(),
        };
        self.patch(&sent, revision, tree);
    }

    fn pull(&mut self, tree: &Tree, bytes: bool) {
        let anchors = anchors(tree);
        self.asked = anchors.iter().map(|anchor| anchor.id).collect();
        self.state = if bytes {
            State::Uploading
        } else {
            State::Walking
        };
        crate::commands::trace::line(|| format!("asked Studio {} for its tree", self.number));
        self.send(&ToPlugin::Pull { bytes, anchors }, &[]);
    }

    fn uploaded(
        &mut self,
        anchors: &[wire::Uploaded],
        payload: &[u8],
        tree: &Tree,
        journal: &Journal,
        setting: &Setting,
    ) -> Result<Option<Proposal>, String> {
        let mut fragment = if payload.is_empty() {
            Fragment::empty()
        } else {
            binary::fragment(binary::read(payload)?)
        };

        let mut nodes = fragment.roots().into_iter();
        let mut anchored = Vec::new();
        let mut walked = Walked {
            anchors: Vec::new(),
            paired: HashMap::new(),
            left_alone: HashSet::new(),
            then_the_files: None,
        };
        for uploaded in anchors {
            if !self.asked.contains(&uploaded.id) || !tree.holds(uploaded.id) {
                return Err("the plugin sent a part of the place nobody asked for".to_string());
            }
            let mut roots = Vec::new();
            for listed in &uploaded.roots {
                let node = nodes
                    .next()
                    .ok_or("the plugin listed more instances than it sent")?;
                let walk = fragment.subtree(node);
                if let Some(difference) = serialized_differently(&fragment, &walk, &listed.shape) {
                    return Err(format!(
                        "Studio serialized {}.{difference}",
                        tree.path(uploaded.id)
                    ));
                }
                roots.push(walk);
            }
            if !uploaded.found {
                self.warn_it_is_not_synced(uploaded.id, tree);
                continue;
            }
            anchored.push(Anchored {
                id: uploaded.id,
                roots: roots.iter().map(|walk| walk[0]).collect(),
            });
            walked.anchors.push(WalkedAnchor {
                id: uploaded.id,
                roots,
            });
        }

        let Compared {
            mut difference,
            left_alone,
        } = compare::compare_anchors(tree, &fragment, &anchored);
        for root in left_alone {
            walked.left_alone.extend(fragment.subtree(root));
        }
        walked.paired = difference
            .pairs
            .iter()
            .map(|pair| (pair.node, pair.id))
            .collect();

        let files_win = match setting.mode {
            Mode::Files => true,
            Mode::Studio => false,
            Mode::TwoWay => {
                self.built_at.is_some()
                    || setting.another_is_live
                    || setting.authority == Authority::Files
            }
        };
        if files_win {
            let unrecorded = unrecorded_part(&mut difference, tree, setting.unrecorded);
            let mut sent = Sent {
                added: difference.missing.clone(),
                ..Sent::default()
            };
            sent.updated
                .extend(difference.differing.iter().map(|differing| SentUpdate {
                    id: differing.id,
                    renamed: differing.name,
                    properties: differing.properties.clone(),
                }));
            if setting.mode == Mode::Files {
                for extra in &unrecorded.extra {
                    walked.left_alone.extend(fragment.subtree(extra.root));
                }
            } else if !unrecorded.is_empty() {
                walked.then_the_files = Some(Box::new(sent));
                return Ok(Some(Proposal {
                    base: journal.revision(),
                    patch: unrecorded.toward_tree(tree, &mut fragment),
                    fragment,
                    receipt: Receipt::First(walked),
                }));
            }
            self.send(
                &ToPlugin::Bind {
                    revision: journal.revision(),
                    anchors: bound(&walked, tree, wire::DESTROY),
                },
                &[],
            );
            self.state = State::Live;
            let mut updated = of_anchors(tree, &self.asked);
            updated.append(&mut sent.updated);
            sent.updated = updated;
            self.patch(&sent, journal.revision(), tree);
            return Ok(None);
        }

        Ok(Some(Proposal {
            base: journal.revision(),
            patch: difference.toward_tree(tree, &mut fragment),
            fragment,
            receipt: Receipt::First(walked),
        }))
    }

    /// Tells the window that a fixed instance the project names has no instance in its place.
    fn warn_it_is_not_synced(&self, anchor: Id, tree: &Tree) {
        self.notice(
            "warn",
            format!(
                "{} is not in this place, so it is not synced",
                tree.path(anchor)
            ),
        );
    }

    fn patch(&self, sent: &Sent, revision: Revision, tree: &Tree) {
        if let Some(outgoing) = outgoing(sent, revision, tree) {
            let _ = self.outbox.send(outgoing);
        }
    }

    fn send(&self, message: &ToPlugin, payload: &[u8]) {
        if let ToPlugin::Bind { .. } = message {
            crate::commands::trace::line(|| format!("told Studio {} to bind", self.number));
        }
        let _ = self.outbox.send(wire::encoded(message, payload));
    }
}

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

fn of_anchors(tree: &Tree, anchors: &[Id]) -> Vec<SentUpdate> {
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

fn shape_of(tree: &Tree, ids: &[Id]) -> Vec<u32> {
    ids.iter()
        .map(|&id| tree.children(id).len() as u32)
        .collect()
}

fn shape_of_fragment(fragment: &Fragment, walk: &[Ref]) -> Vec<u32> {
    walk.iter()
        .filter_map(|&node| fragment.dom.get_by_ref(node))
        .map(|instance| instance.children().len() as u32)
        .collect()
}

/// Names the first instance where Studio's serialized subtree and the plugin's walk of it disagree
/// on the number of children, or gives none when the two have the same shape.
fn serialized_differently(fragment: &Fragment, walk: &[Ref], walked: &[u32]) -> Option<String> {
    const MOST_CHILDREN_NAMED: usize = 12;

    let serialized = shape_of_fragment(fragment, walk);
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

fn bound_by_shape(
    tree: &Tree,
    asked: &[Id],
    uploaded: &[wire::Uploaded],
) -> Option<Vec<wire::Bound>> {
    let mut bound = Vec::new();
    for &anchor in asked {
        let uploaded = uploaded.iter().find(|uploaded| uploaded.id == anchor)?;
        if !uploaded.found {
            continue;
        }
        let mut unclaimed = loose_children(tree, anchor);
        if uploaded.roots.len() != unclaimed.len() {
            return None;
        }
        let mut roots = Vec::new();
        for listed in &uploaded.roots {
            let at = unclaimed.iter().position(|&child| {
                tree.instance(child).is_some_and(|instance| {
                    instance.name == listed.name && instance.class.as_str() == listed.class
                })
            })?;
            let ids = tree.subtree(unclaimed.remove(at));
            if shape_of(tree, &ids) != listed.shape {
                return None;
            }
            let ids: Vec<i64> = ids.into_iter().map(|id| id as i64).collect();
            roots.push(wire::runs(&ids));
        }
        bound.push(wire::Bound { id: anchor, roots });
    }
    Some(bound)
}

/// Takes out of a difference what concerns an instance the files hold no record of yet, such as
/// a terrain or a `StarterPlayerScripts` Studio provides: Studio's is the only copy of it, so the
/// files never win it.
fn unrecorded_part(
    difference: &mut Difference,
    tree: &Tree,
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
    part
}

fn bound(walked: &Walked, tree: &Tree, unplaced: i64) -> Vec<wire::Bound> {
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
                        .map(|node| {
                            if walked.left_alone.contains(node) {
                                return wire::LEAVE_ALONE;
                            }
                            walked
                                .paired
                                .get(node)
                                .copied()
                                .or_else(|| tree.id_of(*node))
                                .map_or(unplaced, |id| id as i64)
                        })
                        .collect();
                    wire::runs(&ids)
                })
                .collect(),
        })
        .collect()
}

fn changed(change: wire::Change, payload: &[u8], tree: &Tree) -> Result<Proposal, String> {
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

fn outgoing(sent: &Sent, revision: Revision, tree: &Tree) -> Option<Vec<u8>> {
    let mut patch = wire::Patch {
        revision,
        removed: sent
            .removed
            .iter()
            .map(|&id| id as i64)
            .chain(sent.destroyed.iter().copied())
            .collect(),
        moved: sent
            .moved
            .iter()
            .copied()
            .filter(|&(id, to)| tree.holds(id) && tree.holds(to))
            .collect(),
        ..wire::Patch::default()
    };

    let added: Vec<Id> = sent
        .added
        .iter()
        .copied()
        .filter(|&id| tree.instance(id).is_some())
        .collect();
    let mut within: HashSet<Id> = HashSet::new();
    for &id in &added {
        let ids = tree.subtree(id);
        within.extend(&ids);
        patch.added.push(wire::AddedOut {
            parent: tree.parent(id).unwrap_or_default(),
            ids: wire::runs(&ids.iter().map(|&id| id as i64).collect::<Vec<i64>>()),
        });
    }
    for &id in &within {
        let Some(instance) = tree.instance(id) else {
            continue;
        };
        for (property, value) in &instance.properties {
            if let Variant::Ref(target) = value
                && let Some(target) = tree.id_of(*target)
                && !within.contains(&target)
            {
                patch.refs.push((id, property.to_string(), target));
            }
        }
    }
    patch.refs.sort();

    let mut payload = WeakDom::new(InstanceBuilder::new(HOLDER_CLASS));
    let referents: Vec<Ref> = added.iter().filter_map(|&id| tree.referent(id)).collect();
    let mut roots = tree
        .dom()
        .clone_multiple_into_external(&referents, &mut payload);

    for update in &sent.updated {
        let Some(instance) = tree.instance(update.id) else {
            continue;
        };
        if within.contains(&update.id) {
            continue;
        }
        let class = instance.class.as_str();
        let mut out = wire::UpdatedOut {
            id: update.id,
            name: update.renamed.then(|| instance.name.clone()),
            ..wire::UpdatedOut::default()
        };
        for &property in &update.properties {
            let value = instance
                .properties
                .get(&property)
                .or_else(|| reflection::default_of(class, &property));
            let Some(value) = value else {
                continue;
            };
            let known = reflection::property(class, &property).is_some();
            match value {
                Variant::String(text) if property == SOURCE && reflection::is_script(class) => {
                    out.source = Some(text.clone());
                }
                Variant::Tags(tags) if property == TAGS => {
                    out.tags = Some(tags.iter().map(str::to_string).collect());
                }
                Variant::Attributes(attributes)
                    if property == ATTRIBUTES
                        && !reflection::is_fixed_in_place(class)
                        && !attributes
                            .iter()
                            .all(|(_, value)| wire::is_tagged_plainly(value)) =>
                {
                    out.carried.push(property.to_string());
                }
                Variant::Attributes(attributes) if property == ATTRIBUTES => {
                    out.attributes = Some(
                        attributes
                            .iter()
                            .filter(|(_, value)| wire::is_tagged_plainly(value))
                            .filter_map(|(name, value)| {
                                Some((name.clone(), serde_json::to_value(value).ok()?))
                            })
                            .collect(),
                    );
                }
                Variant::Ref(target) => {
                    let target = tree.id_of(*target).unwrap_or_default();
                    patch.refs.push((update.id, property.to_string(), target));
                }
                _ if known
                    && !reflection::scripts_can_write(class, &property)
                    && !reflection::is_fixed_in_place(class) =>
                {
                    out.replace = true;
                }
                value if wire::is_tagged_plainly(value) => {
                    if let Ok(tagged) = serde_json::to_value(value) {
                        out.values.insert(property.to_string(), tagged);
                    }
                }
                _ if !reflection::is_fixed_in_place(class) => {
                    out.carried.push(property.to_string());
                }
                _ => {}
            }
        }

        if out.replace || !out.carried.is_empty() {
            let copy = InstanceBuilder::new(instance.class)
                .with_name(instance.name.as_str())
                .with_properties(
                    instance
                        .properties
                        .iter()
                        .filter(|(_, value)| !matches!(value, Variant::Ref(_)))
                        .map(|(name, value)| (*name, value.clone())),
                );
            let holder = payload.root_ref();
            out.carrier = Some(roots.len());
            roots.push(payload.insert(holder, copy));
        }
        if out.replace {
            for (property, value) in &instance.properties {
                if let Variant::Ref(target) = value
                    && let Some(target) = tree.id_of(*target)
                {
                    patch.refs.push((update.id, property.to_string(), target));
                }
            }
        }
        patch.updated.push(out);
    }

    let nothing = patch.removed.is_empty()
        && patch.added.is_empty()
        && patch.moved.is_empty()
        && patch.updated.is_empty()
        && patch.refs.is_empty();
    if nothing {
        return None;
    }
    let bytes = if roots.is_empty() {
        Vec::new()
    } else {
        binary::write(&payload, &roots, Packing::Plain).ok()?
    };
    Some(wire::encoded(&ToPlugin::Patch(patch), &bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Core;
    use crate::core::tree::tests::{grown, named};
    use crate::core::tree::{Set, Updated};
    use rbx_dom_weak::types::Vector3;
    use serde_json::{Value, json};
    use std::sync::mpsc::{self, Receiver};

    const SHARED: &str = "game.ReplicatedStorage.Shared";

    struct Window {
        core: Core,
        client: Client,
        sent: Receiver<Vec<u8>>,
        mode: Mode,
        built: Option<Built>,
        another_is_live: bool,
        unrecorded: Vec<Id>,
    }

    struct Heard {
        header: Value,
        payload: Vec<u8>,
    }

    fn shared() -> InstanceBuilder {
        InstanceBuilder::new("Folder")
            .with_name("Shared")
            .with_child(
                InstanceBuilder::new("ModuleScript")
                    .with_name("Maths")
                    .with_property("Source", "return 1"),
            )
            .with_child(
                InstanceBuilder::new("Part")
                    .with_name("Brick")
                    .with_property("Anchored", true),
            )
    }

    fn window(authority: Authority) -> Window {
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(InstanceBuilder::new("ReplicatedStorage").with_child(shared()))
                .with_child(InstanceBuilder::new("Lighting").with_property("Brightness", 3.0f32)),
        );
        let mut core = Core::new(authority);
        core.tree = tree;
        let storage = named(&core.tree, "game.ReplicatedStorage");
        core.tree.apply(
            Patch {
                updated: vec![Updated {
                    open: Some(true),
                    ..Updated::of(storage)
                }],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );
        let (outbox, sent) = mpsc::channel();
        Window {
            core,
            client: Client::new(7, outbox),
            sent,
            mode: Mode::TwoWay,
            built: None,
            another_is_live: false,
            unrecorded: Vec::new(),
        }
    }

    impl Window {
        fn received(&mut self, header: Value, payload: &[u8]) -> Result<Option<Proposal>, String> {
            let unrecorded = &self.unrecorded;
            let setting = Setting {
                project: "game",
                mode: self.mode,
                authority: self.core.authority,
                built: self.built.as_mut(),
                another_is_live: self.another_is_live,
                unrecorded: &|id| unrecorded.contains(&id),
            };
            self.client.received(
                &wire::encoded(&header, payload),
                &self.core.tree,
                &self.core.journal,
                setting,
            )
        }

        fn says(&mut self, header: Value, payload: &[u8]) -> Vec<Heard> {
            let proposal = self.received(header, payload).unwrap();
            if let Some(mut proposal) = proposal {
                let accepted = self.core.accept(
                    self.client.origin(),
                    proposal.base,
                    proposal.patch,
                    &mut proposal.fragment,
                );
                self.client.settled(
                    proposal.receipt,
                    &self.core.tree,
                    &accepted.rejected,
                    self.core.journal.revision(),
                );
            }
            self.heard()
        }

        fn heard(&self) -> Vec<Heard> {
            self.sent
                .try_iter()
                .map(|bytes| {
                    let frame: wire::Frame<Value> = wire::decoded(&bytes).unwrap();
                    Heard {
                        header: frame.header,
                        payload: frame.payload,
                    }
                })
                .collect()
        }

        fn hello(&mut self) -> Vec<Heard> {
            self.says(
                json!({ "type": "hello", "protocol": wire::PROTOCOL, "launch": "key" }),
                &[],
            )
        }

        fn uploads(&mut self, roots: Vec<InstanceBuilder>) -> Vec<Heard> {
            let dom = WeakDom::new(InstanceBuilder::new("Folder").with_children(roots));
            let fragment = Fragment::holding(dom);
            let listed: Vec<Value> = fragment
                .roots()
                .iter()
                .map(|&root| {
                    let instance = fragment.dom.get_by_ref(root).unwrap();
                    json!({
                        "name": instance.name,
                        "class": instance.class.as_str(),
                        "shape": shape_of_fragment(&fragment, &fragment.subtree(root)),
                    })
                })
                .collect();
            let payload = binary::write(&fragment.dom, &fragment.roots(), Packing::Plain).unwrap();
            let storage = named(&self.core.tree, "game.ReplicatedStorage");
            self.says(
                json!({ "type": "tree", "anchors": [{ "id": storage, "found": true, "roots": listed }] }),
                &payload,
            )
        }

        fn id(&self, path: &str) -> Id {
            named(&self.core.tree, path)
        }
    }

    fn kinds(heard: &[Heard]) -> Vec<&str> {
        heard
            .iter()
            .map(|heard| heard.header["type"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn hello_is_answered_with_a_welcome_and_a_pull_of_each_fixed_instance() {
        let mut window = window(Authority::Files);

        let heard = window.hello();

        assert_eq!(kinds(&heard), ["welcome", "pull"]);
        assert_eq!(heard[0].header["mode"], "two-way");
        assert_eq!(heard[0].header["refs"]["ObjectValue"], json!(["Value"]));
        let anchors = heard[1].header["anchors"].as_array().unwrap();
        assert_eq!(heard[1].header["bytes"], true);
        assert_eq!(anchors.len(), 3);
        assert_eq!(anchors[0]["path"], json!([]));
        assert_eq!(
            anchors[1],
            json!({
                "id": window.id("game.ReplicatedStorage"),
                "path": [{ "name": "ReplicatedStorage", "class": "ReplicatedStorage" }],
                "open": true,
                "names": ["Shared"],
                "terrain": false
            })
        );
    }

    #[test]
    fn another_protocol_is_refused_with_what_to_do() {
        let mut window = window(Authority::Files);

        let refusal = window
            .client
            .received(
                &wire::encoded(&json!({ "type": "hello", "protocol": 99 }), &[]),
                &window.core.tree,
                &window.core.journal,
                Setting {
                    project: "game",
                    mode: Mode::TwoWay,
                    authority: Authority::Files,
                    built: None,
                    another_is_live: false,
                    unrecorded: &|_| false,
                },
            )
            .err()
            .unwrap();

        assert!(refusal.contains("tether plugin install"), "{refusal}");
    }

    #[test]
    fn a_place_that_matches_the_files_is_bound_and_only_told_the_service_properties() {
        let mut window = window(Authority::Files);
        window.hello();

        let heard = window.uploads(vec![shared()]);

        assert_eq!(kinds(&heard), ["bind", "patch"]);
        let shared = window.id(SHARED) as i64;
        assert_eq!(heard[0].header["anchors"][0]["roots"], json!([[shared, 3]]));
        assert_eq!(heard[1].header["added"], json!([]));
        assert_eq!(
            heard[1].header["updated"],
            json!([{ "id": window.id("game.Lighting"), "values": { "Brightness": { "Float32": 3.0 } } }])
        );
        assert!(window.client.is_live());
    }

    #[test]
    fn when_files_win_studio_is_sent_what_it_lacks_and_told_what_to_destroy() {
        let mut window = window(Authority::Files);
        window.hello();

        let heard = window.uploads(vec![
            InstanceBuilder::new("Folder")
                .with_name("Shared")
                .with_child(InstanceBuilder::new("Part").with_name("Stray"))
                .with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("Maths")
                        .with_property("Source", "return 2"),
                ),
            InstanceBuilder::new("Folder").with_name("Shared"),
        ]);

        let maths = window.id(&format!("{SHARED}.Maths"));
        let brick = window.id(&format!("{SHARED}.Brick"));
        assert_eq!(
            heard[0].header["anchors"][0]["roots"],
            json!([[window.id(SHARED), 1, 0, 1, maths, 1], [-1, 1]])
        );
        let patch = &heard[1].header;
        assert_eq!(
            patch["added"],
            json!([{ "parent": window.id(SHARED), "ids": [brick, 1] }])
        );
        assert_eq!(
            patch["updated"][1],
            json!({ "id": maths, "source": "return 1" })
        );
        let sent = binary::read(&heard[1].payload).unwrap().dom;
        let added = sent.get_by_ref(sent.root().children()[0]).unwrap();
        assert_eq!(added.name, "Brick");
        assert_eq!(window.core.journal.revision(), 0);
    }

    fn studio_holds_more_in(window: &mut Window) -> Vec<Heard> {
        window.hello();
        window.uploads(vec![
            InstanceBuilder::new("Folder")
                .with_name("Shared")
                .with_child(InstanceBuilder::new("Part").with_name("Stray"))
                .with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("Maths")
                        .with_property("Source", "return 2"),
                ),
        ])
    }

    #[test]
    fn when_files_win_what_the_files_hold_no_record_of_is_taken_from_studio() {
        let mut window = window(Authority::Files);
        window.unrecorded = vec![window.id(SHARED)];

        let heard = studio_holds_more_in(&mut window);

        assert_eq!(kinds(&heard), ["bind", "patch"]);
        let stray = window.id(&format!("{SHARED}.Stray"));
        let maths = window.id(&format!("{SHARED}.Maths"));
        assert_eq!(
            heard[0].header["anchors"][0]["roots"],
            json!([[window.id(SHARED), 1, stray, 1, maths, 1]])
        );
        let tree = &window.core.tree;
        assert_eq!(
            tree.instance(maths)
                .unwrap()
                .properties
                .get(&"Source".into()),
            Some(&Variant::String("return 2".to_string()))
        );
        assert!(
            tree.children(window.id(SHARED)).iter().all(|&child| tree
                .instance(child)
                .unwrap()
                .name
                != "Brick")
        );
        assert_eq!(heard[1].header["added"], json!([]));
    }

    #[test]
    fn files_to_studio_only_leaves_alone_what_the_files_hold_no_record_of() {
        let mut window = window(Authority::Files);
        window.mode = Mode::Files;
        window.unrecorded = vec![window.id(SHARED)];
        let brick = window.id(&format!("{SHARED}.Brick"));

        let heard = studio_holds_more_in(&mut window);

        let maths = window.id(&format!("{SHARED}.Maths"));
        assert_eq!(
            heard[0].header["anchors"][0]["roots"],
            json!([[window.id(SHARED), 1, -1, 1, maths, 1]])
        );
        assert_eq!(heard[1].header["added"], json!([]));
        assert!(window.core.tree.holds(brick));
        assert_eq!(window.core.journal.revision(), 0);
    }

    #[test]
    fn when_studio_wins_the_tree_takes_what_studio_has() {
        let mut window = window(Authority::Studio);
        window.hello();

        let heard = window.uploads(vec![
            InstanceBuilder::new("Folder")
                .with_name("Shared")
                .with_child(InstanceBuilder::new("Part").with_name("Stray"))
                .with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("Maths")
                        .with_property("Source", "return 2"),
                ),
        ]);

        assert_eq!(kinds(&heard), ["bind", "patch"]);
        let stray = window.id(&format!("{SHARED}.Stray"));
        let maths = window.id(&format!("{SHARED}.Maths"));
        assert_eq!(
            heard[0].header["anchors"][0]["roots"],
            json!([[window.id(SHARED), 1, stray, 1, maths, 1]])
        );
        let tree = &window.core.tree;
        assert_eq!(tree.children(window.id(SHARED)), [maths, stray]);
        assert_eq!(
            tree.instance(maths).unwrap().properties[&Ustr::from("Source")],
            Variant::String("return 2".to_string())
        );
        assert_eq!(window.core.journal.revision(), 1);
    }

    #[test]
    fn a_second_window_never_overwrites_what_a_live_one_made() {
        let mut window = window(Authority::Studio);
        window.another_is_live = true;
        window.hello();

        window.uploads(vec![InstanceBuilder::new("Folder").with_name("Shared")]);

        assert_eq!(window.core.journal.revision(), 0);
        assert_eq!(window.core.tree.children(window.id(SHARED)).len(), 2);
    }

    #[test]
    fn the_place_tether_built_is_bound_by_its_shape_without_any_bytes() {
        let mut window = window(Authority::Studio);
        window.built = Some(Built {
            key: "key".to_string(),
            revision: 0,
            claimed: false,
        });
        let asked = window.hello();
        assert_eq!(asked[1].header["bytes"], false);
        let brick = window.id(&format!("{SHARED}.Brick"));
        window.core.accept(
            Origin::Files,
            0,
            Patch {
                updated: vec![Updated {
                    properties: vec![Set {
                        property: "Size".into(),
                        value: Some(Vector3::new(1.0, 2.0, 3.0).into()),
                    }],
                    ..Updated::of(brick)
                }],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );

        let walked = |window: &Window| {
            json!({ "type": "tree", "anchors": [
                { "id": window.id("game"), "found": true, "roots": [] },
                { "id": window.id("game.ReplicatedStorage"), "found": true, "roots": [
                    { "name": "Shared", "class": "Folder", "shape": [2, 0, 0] }
                ] },
                { "id": window.id("game.Lighting"), "found": true, "roots": [] }
            ] })
        };
        let heard = window.says(walked(&window), &[]);

        assert_eq!(kinds(&heard), ["bind", "patch"]);
        assert_eq!(
            heard[0].header["anchors"][1]["roots"],
            json!([[window.id(SHARED), 3]])
        );
        assert_eq!(
            heard[1].header["updated"],
            json!([{ "id": brick, "values": { "Size": { "Vector3": [1.0, 2.0, 3.0] } } }])
        );
        assert!(window.built.as_ref().unwrap().claimed);
    }

    #[test]
    fn a_built_place_is_bound_without_what_studio_does_not_have() {
        let mut window = window(Authority::Studio);
        window.built = Some(Built {
            key: "key".to_string(),
            revision: 0,
            claimed: false,
        });
        window.hello();

        let heard = window.says(
            json!({ "type": "tree", "anchors": [
                { "id": window.id("game"), "found": true, "roots": [] },
                { "id": window.id("game.ReplicatedStorage"), "found": true, "roots": [
                    { "name": "Shared", "class": "Folder", "shape": [2, 0, 0] }
                ] },
                { "id": window.id("game.Lighting"), "found": false, "roots": [] }
            ] }),
            &[],
        );

        assert_eq!(kinds(&heard), ["bind", "notice"]);
        assert_eq!(heard[0].header["anchors"].as_array().unwrap().len(), 2);
        assert_eq!(
            heard[1].header["text"],
            "game.Lighting is not in this place, so it is not synced"
        );
    }

    #[test]
    fn an_upload_studio_serialized_differently_names_the_instance_that_differs() {
        let mut window = window(Authority::Studio);
        window.hello();
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder").with_child(
                InstanceBuilder::new("Folder")
                    .with_name("Shared")
                    .with_child(
                        InstanceBuilder::new("Model")
                            .with_name("Car")
                            .with_child(InstanceBuilder::new("Part").with_name("Wheel"))
                            .with_child(InstanceBuilder::new("Humanoid").with_name("Driver")),
                    ),
            ),
        );
        let payload = binary::write(&dom, dom.root().children(), Packing::Plain).unwrap();
        let storage = window.id("game.ReplicatedStorage");

        let problem = window
            .received(
                json!({ "type": "tree", "anchors": [{ "id": storage, "found": true, "roots": [
                    { "name": "Shared", "class": "Folder", "shape": [1, 1, 0] }
                ] }] }),
                &payload,
            )
            .err()
            .unwrap();

        assert_eq!(
            problem,
            "Studio serialized game.ReplicatedStorage.Shared.Car (Model) with 2 children where the plugin walked 1. It serialized: Wheel (Part), Driver (Humanoid)"
        );
    }

    #[test]
    fn a_built_place_whose_shape_differs_is_asked_for_its_bytes() {
        let mut window = window(Authority::Studio);
        window.built = Some(Built {
            key: "key".to_string(),
            revision: 0,
            claimed: false,
        });
        window.hello();

        let heard = window.says(
            json!({ "type": "tree", "anchors": [
                { "id": window.id("game"), "found": true, "roots": [] },
                { "id": window.id("game.ReplicatedStorage"), "found": true, "roots": [
                    { "name": "Shared", "class": "Folder", "shape": [1, 0] }
                ] },
                { "id": window.id("game.Lighting"), "found": true, "roots": [] }
            ] }),
            &[],
        );

        assert_eq!(kinds(&heard), ["pull"]);
        assert_eq!(heard[0].header["bytes"], true);
    }

    #[test]
    fn a_change_from_studio_updates_the_tree_and_new_instances_get_real_ids() {
        let mut window = window(Authority::Studio);
        window.hello();
        window.uploads(vec![shared()]);
        let brick = window.id(&format!("{SHARED}.Brick"));
        let copies = WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_child(
                    InstanceBuilder::new("Part")
                        .with_name("Brick")
                        .with_property("Anchored", false),
                )
                .with_child(InstanceBuilder::new("Model").with_name("Group"))
                .with_child(InstanceBuilder::new("Part").with_name("Inside")),
        );
        let payload = binary::write(&copies, copies.root().children(), Packing::Plain).unwrap();

        let heard = window.says(
            json!({
                "type": "change", "base": window.core.journal.revision(), "seq": 4,
                "removed": [window.id(&format!("{SHARED}.Maths"))],
                "moved": [[brick, -1]],
                "copies": [
                    { "id": brick, "refs": [] },
                    { "id": -1, "parent": window.id(SHARED), "refs": [["PrimaryPart", brick]] },
                    { "id": -2, "parent": -1, "refs": [] }
                ]
            }),
            &payload,
        );

        let group = window.id(&format!("{SHARED}.Group"));
        let inside = window.id(&format!("{SHARED}.Group.Inside"));
        assert_eq!(kinds(&heard), ["settled"]);
        assert_eq!(heard[0].header["seq"], 4);
        let mut ids = heard[0].header["ids"].as_array().unwrap().clone();
        ids.sort_by_key(|pair| -pair[0].as_i64().unwrap());
        assert_eq!(ids, [json!([-1, group]), json!([-2, inside])]);
        let tree = &window.core.tree;
        assert_eq!(tree.path(brick), format!("{SHARED}.Group.Brick"));
        assert_eq!(
            tree.instance(brick).unwrap().properties[&Ustr::from("Anchored")],
            Variant::Bool(false)
        );
        assert_eq!(
            tree.instance(group).unwrap().properties[&Ustr::from("PrimaryPart")],
            Variant::Ref(tree.referent(brick).unwrap())
        );
        assert_eq!(tree.children(window.id(SHARED)), [group]);
    }

    #[test]
    fn a_change_that_loses_to_the_files_is_put_back_in_studio() {
        let mut window = window(Authority::Files);
        window.hello();
        window.uploads(vec![shared()]);
        let brick = window.id(&format!("{SHARED}.Brick"));
        let base = window.core.journal.revision();
        window.core.accept(
            Origin::Files,
            base,
            Patch {
                updated: vec![Updated {
                    properties: vec![Set {
                        property: "Transparency".into(),
                        value: Some(Variant::Float32(0.5)),
                    }],
                    ..Updated::of(brick)
                }],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );
        let copies = WeakDom::new(
            InstanceBuilder::new("Part")
                .with_name("Brick")
                .with_property("Anchored", true)
                .with_property("Transparency", 1.0f32),
        );
        let payload = binary::write(&copies, &[copies.root_ref()], Packing::Plain).unwrap();

        let heard = window.says(
            json!({ "type": "change", "base": base, "seq": 1, "copies": [{ "id": brick, "refs": [] }] }),
            &payload,
        );

        assert_eq!(kinds(&heard), ["patch", "settled"]);
        assert_eq!(
            heard[0].header["updated"],
            json!([{ "id": brick, "values": { "Transparency": { "Float32": 0.5 } } }])
        );
    }

    #[test]
    fn an_instance_added_under_one_that_is_gone_is_destroyed_in_studio() {
        let mut window = window(Authority::Studio);
        window.hello();
        window.uploads(vec![shared()]);
        let shared = window.id(SHARED);
        let base = window.core.journal.revision();
        window.core.accept(
            Origin::Files,
            base,
            Patch {
                removed: vec![shared],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );
        let copies = WeakDom::new(InstanceBuilder::new("Part").with_name("Lamp"));
        let payload = binary::write(&copies, &[copies.root_ref()], Packing::Plain).unwrap();

        let heard = window.says(
            json!({
                "type": "change", "base": base, "seq": 2,
                "copies": [{ "id": -1, "parent": shared, "refs": [] }]
            }),
            &payload,
        );

        assert_eq!(kinds(&heard), ["patch", "settled", "notice"]);
        assert_eq!(heard[0].header["removed"], json!([-1]));
        assert_eq!(heard[1].header["ids"], json!([[-1, 0]]));
        assert_eq!(
            heard[2].header["text"],
            "Lamp was added under an instance that is gone, so it was removed"
        );
    }

    #[test]
    fn a_change_made_elsewhere_is_forwarded_and_ones_own_is_not() {
        let mut window = window(Authority::Files);
        window.hello();
        window.uploads(vec![shared()]);
        let maths = window.id(&format!("{SHARED}.Maths"));
        let source = |text: &str| Patch {
            updated: vec![Updated {
                properties: vec![Set {
                    property: "Source".into(),
                    value: Some(Variant::String(text.to_string())),
                }],
                ..Updated::of(maths)
            }],
            ..Patch::default()
        };

        for (origin, text) in [(Origin::Files, "return 5"), (Origin::Client(7), "return 6")] {
            let revision = window.core.journal.revision();
            window
                .core
                .accept(origin, revision, source(text), &mut Fragment::empty());
            let entry = window.core.journal.latest().unwrap().clone();
            window.client.entry(&entry, &window.core.tree);
        }

        let heard = window.heard();
        assert_eq!(kinds(&heard), ["patch"]);
        assert_eq!(
            heard[0].header["updated"],
            json!([{ "id": maths, "source": "return 5" }])
        );
    }

    #[test]
    fn a_property_scripts_cannot_write_replaces_the_whole_instance() {
        let mut window = window(Authority::Files);
        let brick = window.id(&format!("{SHARED}.Brick"));
        let sent = Sent {
            updated: vec![SentUpdate {
                id: brick,
                renamed: false,
                properties: vec!["Anchored".into(), "FormFactor".into()],
            }],
            ..Sent::default()
        };
        window.core.tree.apply(
            Patch {
                updated: vec![Updated {
                    properties: vec![Set {
                        property: "FormFactor".into(),
                        value: Some(rbx_dom_weak::types::Enum::from_u32(1).into()),
                    }],
                    ..Updated::of(brick)
                }],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );

        let frame: wire::Frame<Value> =
            wire::decoded(&outgoing(&sent, 1, &window.core.tree).unwrap()).unwrap();

        let updated = &frame.header["updated"][0];
        if reflection::scripts_can_write("Part", "FormFactor") {
            return;
        }
        assert_eq!(updated["replace"], true);
        assert_eq!(updated["carrier"], 0);
        let carrier = binary::read(&frame.payload).unwrap().dom;
        assert_eq!(
            carrier
                .get_by_ref(carrier.root().children()[0])
                .unwrap()
                .name,
            "Brick"
        );
    }

    #[test]
    fn a_terrain_whose_voxels_changed_is_sent_whole_with_its_other_changes_as_values() {
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    InstanceBuilder::new("Workspace").with_child(
                        InstanceBuilder::new("Terrain")
                            .with_property(
                                "SmoothGrid",
                                Variant::BinaryString(vec![1, 5, 255].into()),
                            )
                            .with_property(
                                "WaterColor",
                                Variant::Color3(rbx_dom_weak::types::Color3::new(0.1, 0.2, 0.3)),
                            ),
                    ),
                ),
        );
        let terrain = named(&tree, "game.Workspace.Terrain");
        let sent = Sent {
            updated: vec![SentUpdate {
                id: terrain,
                renamed: false,
                properties: vec!["SmoothGrid".into(), "WaterColor".into()],
            }],
            ..Sent::default()
        };

        let frame: wire::Frame<Value> = wire::decoded(&outgoing(&sent, 1, &tree).unwrap()).unwrap();

        let updated = &frame.header["updated"][0];
        assert_eq!(updated["replace"], true);
        assert_eq!(updated["carrier"], 0);
        assert!(updated["values"]["WaterColor"].is_object());
        let carrier = binary::read(&frame.payload).unwrap().dom;
        let copy = carrier.get_by_ref(carrier.root().children()[0]).unwrap();
        assert_eq!(copy.class, "Terrain");
        assert_eq!(
            copy.properties.get(&"SmoothGrid".into()),
            Some(&Variant::BinaryString(vec![1, 5, 255].into()))
        );
    }

    #[test]
    fn attributes_json_cannot_hold_travel_on_the_carrier() {
        use rbx_dom_weak::types::{Attributes, NumberSequence, NumberSequenceKeypoint};
        let fade = NumberSequence {
            keypoints: vec![
                NumberSequenceKeypoint::new(0.0, 1.0, 0.0),
                NumberSequenceKeypoint::new(1.0, 0.0, 0.0),
            ],
        };
        let with = |attributes: Attributes| {
            grown(
                InstanceBuilder::new("DataModel")
                    .with_name("game")
                    .with_child(
                        InstanceBuilder::new("Workspace").with_child(
                            InstanceBuilder::new("Part")
                                .with_name("Glow")
                                .with_property("Attributes", attributes),
                        ),
                    ),
            )
        };
        let sent_for = |tree: &Tree| -> wire::Frame<Value> {
            let sent = Sent {
                updated: vec![SentUpdate {
                    id: named(tree, "game.Workspace.Glow"),
                    renamed: false,
                    properties: vec!["Attributes".into()],
                }],
                ..Sent::default()
            };
            wire::decoded(&outgoing(&sent, 1, tree).unwrap()).unwrap()
        };
        let plain = with(Attributes::new().with("Speed", 2.0f64));
        let mixed = with(
            Attributes::new()
                .with("Speed", 2.0f64)
                .with("Fade", fade.clone()),
        );

        let plainly = sent_for(&plain);
        let carried = sent_for(&mixed);

        assert!(plainly.header["updated"][0]["attributes"]["Speed"].is_object());
        assert!(plainly.payload.is_empty());
        let updated = &carried.header["updated"][0];
        assert_eq!(updated["carried"], json!(["Attributes"]));
        assert!(updated.get("attributes").is_none_or(Value::is_null));
        let carrier = binary::read(&carried.payload).unwrap().dom;
        let copy = carrier.get_by_ref(carrier.root().children()[0]).unwrap();
        let Some(Variant::Attributes(attributes)) = copy.properties.get(&"Attributes".into())
        else {
            panic!("the carrier holds no attributes");
        };
        assert_eq!(attributes.get("Fade"), Some(&Variant::NumberSequence(fade)));
    }

    #[test]
    fn in_files_mode_changes_from_studio_are_dropped() {
        let mut window = window(Authority::Files);
        window.mode = Mode::Files;
        window.hello();
        window.uploads(vec![shared()]);

        let heard = window.says(
            json!({ "type": "change", "base": 0, "seq": 1, "removed": [window.id(SHARED)] }),
            &[],
        );

        assert!(heard.is_empty());
        assert!(window.core.tree.holds(window.id(SHARED)));
    }
}
