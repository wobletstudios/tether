use crate::binary::{self, Packing};
use crate::core::compare::{self, Anchored, Compared, Difference, Pair, is_fixed};
use crate::core::journal::{Entry, Journal, Origin, Revision};
use crate::core::tree::{Added, Applied, Fragment, Id, Moved, Parent, Patch, Tree};
use crate::core::{Authority, Rejected};
use crate::reflection;
use crate::server::segments;
use crate::server::shape::{self, Matching};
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
    pub resumable: &'a mut Resumable,
}

pub struct Client {
    number: u32,
    outbox: Sender<Vec<u8>>,
    state: State,
    asked: Vec<Id>,
    built_at: Option<Revision>,
    answered: Option<Answered>,
}

enum State {
    Greeting,
    Walking,
    Fetching(Box<Fetching>),
    Settling,
    Resuming { since: Revision },
    Live,
}

/// The frames that answered a window's latest change, kept to send again when the socket
/// dropped before they arrived.
#[derive(Clone)]
struct Answered {
    seq: u64,
    frames: Vec<Vec<u8>>,
}

/// The windows that dropped while live, which a window reconnecting to this serve can resume
/// instead of joining again. A session names this serve as well as the window, so a window that
/// reconnects to a restarted serve joins from the start.
pub struct Resumable {
    serving: String,
    dropped: HashMap<String, Dropped>,
}

struct Dropped {
    number: u32,
    answered: Option<Answered>,
}

/// What a joining window walked, kept while Studio sends the parts of it that differ.
struct Fetching {
    matching: Matching,
    uploaded: Vec<wire::Uploaded>,
    revision: Revision,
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
    roots: Vec<Vec<Place>>,
}

/// A place in a joining window's walk: matched with the tree by shape, or read from what Studio
/// sent.
#[derive(Clone, Copy)]
enum Place {
    Matched(Id),
    Read(Ref),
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
            answered: None,
        }
    }

    pub fn origin(&self) -> Origin {
        Origin::Client(self.number)
    }

    pub fn is_live(&self) -> bool {
        matches!(self.state, State::Live)
    }

    /// Whether the window had joined, so that it may resume if its socket drops.
    pub fn has_joined(&self) -> bool {
        matches!(self.state, State::Live | State::Resuming { .. })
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
                protocol,
                launch,
                resume,
                ..
            } => {
                if protocol != wire::PROTOCOL {
                    return Err(format!(
                        "the plugin speaks protocol {protocol} and this tether speaks {}; run `tether plugin install`, then restart Studio",
                        wire::PROTOCOL
                    ));
                }
                if let Some(resume) = resume
                    && let Some(dropped) = setting.resumable.dropped.remove(&resume.session)
                    && journal.since(resume.revision).is_some()
                {
                    self.resumed(dropped, &resume, &setting);
                    return Ok(None);
                }
                self.welcome(&setting, None);
                self.built_at = match (launch, setting.built) {
                    (Some(key), Some(built)) if key == built.key && !built.claimed => {
                        built.claimed = true;
                        Some(built.revision)
                    }
                    _ => None,
                };
                self.pull(tree);
                Ok(None)
            }
            FromPlugin::Ready => match self.state {
                State::Resuming { since } => {
                    let entries = journal.since(since).ok_or(
                        "the files changed too much while Studio was away; connect again to sync",
                    )?;
                    for entry in entries {
                        self.entry_from_elsewhere(entry, tree);
                    }
                    self.joined();
                    Ok(None)
                }
                _ => Err("the plugin said it was ready without resuming".to_string()),
            },
            FromPlugin::Tree { anchors } if matches!(self.state, State::Walking) => {
                self.walked(anchors, tree, journal)?;
                Ok(None)
            }
            FromPlugin::Tree { .. } => Err("the plugin sent a tree nobody asked for".to_string()),
            FromPlugin::Fetched(upload) => {
                match std::mem::replace(&mut self.state, State::Settling) {
                    State::Fetching(fetching) => {
                        self.fetched(*fetching, &upload, &frame.payload, tree, journal, &setting)
                    }
                    _ => Err("the plugin sent instances nobody asked for".to_string()),
                }
            }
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
                if !self.has_joined() || setting.mode == Mode::Files {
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
                restored.updated.extend(of_anchors(tree, &self.asked));
                if let Some(files) = walked.then_the_files {
                    restored.added.extend(files.added);
                    restored.updated.extend(files.updated);
                }
                self.patch(&restored, now, tree);
                self.joined();
            }
            Receipt::Live(proposed) => {
                // The window finds what it added by provisional id only until `settled` arrives.
                let ids = proposed
                    .ids
                    .iter()
                    .map(|&(proposed, node)| (proposed, tree.id_of(node).unwrap_or(0)))
                    .collect();
                let mut frames: Vec<Vec<u8>> = outgoing(&restored, now, tree).into_iter().collect();
                frames.push(wire::encoded(
                    &ToPlugin::Settled {
                        seq: proposed.seq,
                        ids,
                    },
                    &[],
                ));
                for frame in &frames {
                    let _ = self.outbox.send(frame.clone());
                }
                self.answered = Some(Answered {
                    seq: proposed.seq,
                    frames,
                });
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
        if self.is_live() {
            self.entry_from_elsewhere(entry, tree);
        }
    }

    /// Forwards a journal entry to the window unless the window made it.
    fn entry_from_elsewhere(&self, entry: &Entry, tree: &Tree) {
        if entry.origin != self.origin() {
            self.forward(&entry.applied, entry.revision, tree);
        }
    }

    /// Greets the window: names its session, and says whether it resumed one.
    fn welcome(&self, setting: &Setting, resumed: Option<wire::Resumed>) {
        self.send(
            &ToPlugin::Welcome {
                protocol: wire::PROTOCOL,
                project: setting.project.to_string(),
                session: setting.resumable.session(self.number),
                mode: setting.mode.name(),
                refs: reflection::classes_with_references(),
                ignored: reflection::changes_to_ignore(),
                resumed,
            },
            &[],
        );
    }

    /// Takes over a dropped window's session. The window first sends what changed in Studio
    /// while it was away and says it is ready; only then is it sent what the tree took since its
    /// revision, so a conflict between the two is settled by the authority as it is while live.
    fn resumed(&mut self, dropped: Dropped, resume: &wire::Resume, setting: &Setting) {
        crate::commands::trace::line(|| {
            format!(
                "Studio {} resumes as Studio {}",
                self.number, dropped.number
            )
        });
        self.number = dropped.number;
        self.state = State::Resuming {
            since: resume.revision,
        };
        let answered_seq = dropped.answered.as_ref().map(|answered| answered.seq);
        let resend = resume
            .awaiting
            .is_some_and(|awaiting| Some(awaiting) != answered_seq);
        self.welcome(setting, Some(wire::Resumed { resend }));
        if let Some(answered) = &dropped.answered
            && resume.awaiting == Some(answered.seq)
        {
            for frame in &answered.frames {
                let _ = self.outbox.send(frame.clone());
            }
        }
        self.answered = dropped.answered;
    }

    /// Sends the window a change the tree took from elsewhere.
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

    /// Asks the window to walk each fixed instance the project names.
    fn pull(&mut self, tree: &Tree) {
        let anchors = anchors(tree);
        self.asked = anchors.iter().map(|anchor| anchor.id).collect();
        self.state = State::Walking;
        crate::commands::trace::line(|| format!("asked Studio {} for its tree", self.number));
        self.send(&ToPlugin::Pull { anchors }, &[]);
    }

    /// Matches the window's walk with the tree, and binds it when the two have the same shape.
    /// Otherwise asks the window for what differs: only what lies below each instance whose
    /// children differ, when tether built the place and the files have not changed since, or
    /// else everything it walked.
    fn walked(
        &mut self,
        anchors: Vec<wire::Uploaded>,
        tree: &Tree,
        journal: &Journal,
    ) -> Result<(), String> {
        if anchors
            .iter()
            .any(|uploaded| !self.asked.contains(&uploaded.id))
        {
            return Err("the plugin sent a part of the place nobody asked for".to_string());
        }
        for missing in anchors.iter().filter(|anchor| !anchor.found) {
            self.warn_it_is_not_synced(missing.id, tree);
        }
        let caught_up = self.built_at.and_then(|built_at| journal.since(built_at));
        let mut matching = match &caught_up {
            Some(_) => shape::matched(tree, &self.asked, &anchors)?,
            None => shape::unmatched(&self.asked, &anchors)?,
        };
        if matching.differing.is_empty() {
            let walked = Walked {
                anchors: placed(matching, HashMap::new())?,
                paired: HashMap::new(),
                left_alone: HashSet::new(),
                then_the_files: None,
            };
            self.send(
                &ToPlugin::Bind {
                    revision: journal.revision(),
                    anchors: bound(&walked, tree, wire::LEAVE_ALONE),
                },
                &[],
            );
            for entry in caught_up.unwrap_or_default() {
                self.forward(&entry.applied, entry.revision, tree);
            }
            self.joined();
            return Ok(());
        }
        if caught_up.is_some_and(|entries| !entries.is_empty()) {
            matching = shape::unmatched(&self.asked, &anchors)?;
        }
        for differing in &matching.differing {
            crate::commands::trace::line(|| {
                let places: usize = differing.spans.iter().map(|span| span.to - span.from).sum();
                format!(
                    "asking Studio for the {places} instances below {}",
                    tree.path(differing.id)
                )
            });
        }
        let wanted = matching
            .differing
            .iter()
            .flat_map(|differing| {
                differing.spans.iter().map(|span| wire::Wanted {
                    anchor: differing.anchor,
                    root: span.root,
                    from: span.from,
                    to: span.to,
                })
            })
            .collect();
        self.send(&ToPlugin::Fetch { wanted }, &[]);
        self.state = State::Fetching(Box::new(Fetching {
            matching,
            uploaded: anchors,
            revision: journal.revision(),
        }));
        Ok(())
    }

    /// Compares what the window sent for each differing instance with the tree's children of it,
    /// then either brings the window in line with the files or proposes what it holds to the
    /// tree. Walks again when the files changed while the window was sending.
    fn fetched(
        &mut self,
        fetching: Fetching,
        upload: &wire::Fetched,
        payload: &[u8],
        tree: &Tree,
        journal: &Journal,
        setting: &Setting,
    ) -> Result<Option<Proposal>, String> {
        if journal.revision() != fetching.revision {
            self.pull(tree);
            return Ok(None);
        }
        let Fetching {
            matching, uploaded, ..
        } = fetching;
        let mut fragment = if payload.is_empty() {
            Fragment::empty()
        } else {
            binary::fragment(segments::stitched(
                payload,
                &upload.segments,
                &upload.pieces,
            )?)
        };

        let mut nodes = fragment.roots().into_iter();
        let mut sent: Vec<Ref> = Vec::new();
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
                    if let Some(difference) =
                        shape::serialized_differently(&fragment, &walk, walked)
                    {
                        return Err(format!(
                            "Studio serialized {}.{difference}",
                            tree.path(differing.id)
                        ));
                    }
                    for &node in &walk {
                        places[place] = Some(node);
                        place += 1;
                    }
                    sent.extend(&walk);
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
        for across in &upload.across {
            if let (Some(&node), Some(&target)) = (sent.get(across.at), sent.get(across.to))
                && let Some(instance) = fragment.dom.get_by_ref_mut(node)
            {
                instance
                    .properties
                    .insert(across.property.as_str().into(), Variant::Ref(target));
            }
        }
        for outward in &upload.refs {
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

        let mut walked = Walked {
            anchors: placed(matching, read)?,
            paired: HashMap::new(),
            left_alone: HashSet::new(),
            then_the_files: None,
        };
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
            let mut updated = of_anchors(tree, &self.asked);
            updated.append(&mut sent.updated);
            sent.updated = updated;
            self.patch(&sent, journal.revision(), tree);
            self.joined();
            return Ok(None);
        }

        Ok(Some(Proposal {
            base: journal.revision(),
            patch: difference.toward_tree(tree, &mut fragment),
            fragment,
            receipt: Receipt::First(walked),
        }))
    }

    /// Ends the window's join and makes it live. Everything the join sent since `bind` is one
    /// step in the window's undo history, and undoing it disconnects the window.
    fn joined(&mut self) {
        self.state = State::Live;
        self.send(&ToPlugin::Joined, &[]);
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

impl Resumable {
    /// Starts a store whose sessions name this serve by its process and the time it started.
    pub fn new() -> Resumable {
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        Resumable {
            serving: format!("{:x}-{started:x}", std::process::id()),
            dropped: HashMap::new(),
        }
    }

    /// The session a window's welcome names, by its number.
    fn session(&self, number: u32) -> String {
        format!("{}.{number}", self.serving)
    }

    /// Keeps a window whose socket closed, when it had joined, so that it may resume.
    pub fn keep(&mut self, client: Client) {
        if client.has_joined() {
            self.dropped.insert(
                self.session(client.number),
                Dropped {
                    number: client.number,
                    answered: client.answered,
                },
            );
        }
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

/// Gives each place in a joining window's walk what it is: the tree's instance it was matched
/// with, or the instance Studio sent for it.
fn placed(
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
    let cut = segments::cut(tree, &added, segments::MOST_INSTANCES);
    let mut within: HashSet<Id> = HashSet::new();
    let mut whole_in: HashMap<Id, usize> = HashMap::new();
    for (segment, pieces) in cut.iter().enumerate() {
        for piece in pieces {
            let ids = if piece.alone {
                vec![piece.id]
            } else {
                tree.subtree(piece.id)
            };
            if !piece.alone {
                whole_in.extend(ids.iter().map(|&id| (id, segment)));
            }
            within.extend(&ids);
            patch.added.push(wire::AddedOut {
                parent: tree.parent(piece.id).unwrap_or_default(),
                ids: wire::runs(&ids.iter().map(|&id| id as i64).collect::<Vec<i64>>()),
            });
        }
    }
    for &id in &within {
        let Some(instance) = tree.instance(id) else {
            continue;
        };
        for (property, value) in &instance.properties {
            if let Variant::Ref(target) = value
                && let Some(target) = tree.id_of(*target)
                && !whole_in
                    .get(&id)
                    .is_some_and(|segment| whole_in.get(&target) == Some(segment))
            {
                patch.refs.push((id, property.to_string(), target));
            }
        }
    }
    patch.refs.sort();

    let mut parts: Vec<Part> = cut.iter().map(|pieces| part_of(tree, pieces)).collect();
    let mut carriers = Part::new();
    let mut carried = patch.added.len();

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
                    && !reflection::plugin_can_write(class, &property)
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
            let holder = carriers.dom.root_ref();
            out.carrier = Some(carried);
            carried += 1;
            carriers.roots.push(carriers.dom.insert(holder, copy));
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
    let replaced: Vec<Id> = patch
        .updated
        .iter()
        .filter(|out| out.replace)
        .map(|out| out.id)
        .collect();
    for &target in &replaced {
        for (referrer, property) in tree.referrers(target) {
            patch.refs.push((referrer, property.to_string(), target));
        }
    }
    if !replaced.is_empty() {
        patch.refs.sort();
        patch.refs.dedup();
    }

    let nothing = patch.removed.is_empty()
        && patch.added.is_empty()
        && patch.moved.is_empty()
        && patch.updated.is_empty()
        && patch.refs.is_empty();
    if nothing {
        return None;
    }
    parts.push(carriers);
    let mut bytes = Vec::new();
    for part in parts.iter().filter(|part| !part.roots.is_empty()) {
        let written = binary::write(&part.dom, &part.roots, Packing::Plain).ok()?;
        patch.segments.push(written.len());
        bytes.extend(written);
    }
    Some(wire::encoded(&ToPlugin::Patch(patch), &bytes))
}

/// One separately serialized part of a patch's payload: Studio keeps a reference only between
/// instances deserialized in the same call.
struct Part {
    dom: WeakDom,
    roots: Vec<Ref>,
}

impl Part {
    fn new() -> Part {
        Part {
            dom: WeakDom::new(InstanceBuilder::new(HOLDER_CLASS)),
            roots: Vec::new(),
        }
    }
}

/// Copies a segment's pieces into a part, in order: a whole piece with everything below it and
/// the references among them, a piece alone as the instance without children or references.
fn part_of(tree: &Tree, pieces: &[segments::Piece]) -> Part {
    let mut part = Part::new();
    let whole: Vec<Ref> = pieces
        .iter()
        .filter(|piece| !piece.alone)
        .filter_map(|piece| tree.referent(piece.id))
        .collect();
    let mut cloned = tree
        .dom()
        .clone_multiple_into_external(&whole, &mut part.dom)
        .into_iter();
    for piece in pieces {
        if !piece.alone {
            part.roots.extend(cloned.next());
            continue;
        }
        let Some(instance) = tree.instance(piece.id) else {
            continue;
        };
        let alone = InstanceBuilder::new(instance.class)
            .with_name(instance.name.as_str())
            .with_properties(
                instance
                    .properties
                    .iter()
                    .filter(|(_, value)| !matches!(value, Variant::Ref(_)))
                    .map(|(name, value)| (*name, value.clone())),
            );
        let holder = part.dom.root_ref();
        part.roots.push(part.dom.insert(holder, alone));
    }
    part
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
        resumable: Resumable,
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
            resumable: Resumable::new(),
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
                resumable: &mut self.resumable,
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
                        "shape": shape(&fragment, root),
                    })
                })
                .collect();
            let payload = binary::write(&fragment.dom, &fragment.roots(), Packing::Plain).unwrap();
            let storage = named(&self.core.tree, "game.ReplicatedStorage");
            let asked = self.says(
                json!({ "type": "tree", "anchors": [{ "id": storage, "found": true, "roots": listed }] }),
                &[],
            );
            assert_eq!(kinds(&asked), ["fetch"]);
            self.says(json!({ "type": "fetched", "refs": [] }), &payload)
        }

        fn id(&self, path: &str) -> Id {
            named(&self.core.tree, path)
        }

        /// Closes the window's socket and opens a new one, as numbered by the endpoint.
        fn reconnects(&mut self, number: u32) {
            let (outbox, sent) = mpsc::channel();
            let dropped = std::mem::replace(&mut self.client, Client::new(number, outbox));
            self.resumable.keep(dropped);
            self.sent = sent;
        }

        fn resumes(&mut self, session: &Value, revision: Revision, awaiting: Value) -> Vec<Heard> {
            self.says(
                json!({
                    "type": "hello", "protocol": wire::PROTOCOL,
                    "resume": { "session": session, "revision": revision, "awaiting": awaiting }
                }),
                &[],
            )
        }

        fn files_set(&mut self, id: Id, property: &str, value: Variant) {
            let revision = self.core.journal.revision();
            self.core.accept(
                Origin::Files,
                revision,
                Patch {
                    updated: vec![Updated {
                        properties: vec![Set {
                            property: property.into(),
                            value: Some(value),
                        }],
                        ..Updated::of(id)
                    }],
                    ..Patch::default()
                },
                &mut Fragment::empty(),
            );
        }

        fn studio_sets_brick(&mut self, base: Revision, seq: u64, anchored: bool) -> Vec<Heard> {
            let brick = self.id(&format!("{SHARED}.Brick"));
            let copies = WeakDom::new(
                InstanceBuilder::new("Part")
                    .with_name("Brick")
                    .with_property("Anchored", anchored),
            );
            let payload = binary::write(&copies, &[copies.root_ref()], Packing::Plain).unwrap();
            self.says(
                json!({ "type": "change", "base": base, "seq": seq, "copies": [{ "id": brick, "refs": [] }] }),
                &payload,
            )
        }
    }

    fn shape(fragment: &Fragment, root: Ref) -> Vec<usize> {
        fragment
            .subtree(root)
            .iter()
            .map(|&node| fragment.dom.get_by_ref(node).unwrap().children().len())
            .collect()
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
                    resumable: &mut Resumable::new(),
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

        assert_eq!(kinds(&heard), ["bind", "patch", "joined"]);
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

        assert_eq!(kinds(&heard), ["bind", "patch", "joined"]);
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

        assert_eq!(kinds(&heard), ["bind", "patch", "joined"]);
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
        window.hello();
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

        assert_eq!(kinds(&heard), ["bind", "patch", "joined"]);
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

        assert_eq!(kinds(&heard), ["notice", "bind", "joined"]);
        assert_eq!(heard[1].header["anchors"].as_array().unwrap().len(), 2);
        assert_eq!(
            heard[0].header["text"],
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
        window.says(
            json!({ "type": "tree", "anchors": [{ "id": storage, "found": true, "roots": [
                { "name": "Shared", "class": "Folder", "shape": [1, 1, 0] }
            ] }] }),
            &[],
        );

        let problem = window
            .received(json!({ "type": "fetched", "refs": [] }), &payload)
            .err()
            .unwrap();

        assert_eq!(
            problem,
            "Studio serialized game.ReplicatedStorage.Shared.Car (Model) with 2 children where the plugin walked 1. It serialized: Wheel (Part), Driver (Humanoid)"
        );
    }

    fn built(authority: Authority) -> Window {
        let mut window = window(authority);
        window.built = Some(Built {
            key: "key".to_string(),
            revision: 0,
            claimed: false,
        });
        window.hello();
        window
    }

    fn walked_in(window: &Window, shared: &[u32]) -> Value {
        json!({ "type": "tree", "anchors": [
            { "id": window.id("game"), "found": true, "roots": [] },
            { "id": window.id("game.ReplicatedStorage"), "found": true, "roots": [
                { "name": "Shared", "class": "Folder", "shape": shared }
            ] },
            { "id": window.id("game.Lighting"), "found": true, "roots": [] }
        ] })
    }

    #[test]
    fn a_built_place_whose_shape_differs_sends_only_what_is_below_where_it_differs() {
        let mut window = built(Authority::Studio);

        let asked = window.says(walked_in(&window, &[1, 0]), &[]);

        assert_eq!(kinds(&asked), ["fetch"]);
        let storage = window.id("game.ReplicatedStorage");
        assert_eq!(
            asked[0].header["wanted"],
            json!([{ "anchor": storage, "root": 0, "from": 1, "to": 2 }])
        );
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder").with_child(
                InstanceBuilder::new("ModuleScript")
                    .with_name("Maths")
                    .with_property("Source", "return 1"),
            ),
        );
        let payload = binary::write(&dom, dom.root().children(), Packing::Plain).unwrap();

        let heard = window.says(json!({ "type": "fetched", "refs": [] }), &payload);

        assert_eq!(kinds(&heard), ["bind", "patch", "joined"]);
        let maths = window.id(&format!("{SHARED}.Maths"));
        assert_eq!(
            heard[0].header["anchors"][1]["roots"],
            json!([wire::runs(&[window.id(SHARED) as i64, maths as i64])])
        );
        let brick = window.id(&format!("{SHARED}.Brick"));
        assert_eq!(
            heard[1].header["added"],
            json!([{ "parent": window.id(SHARED), "ids": [brick, 1] }])
        );
    }

    #[test]
    fn a_reference_out_of_what_studio_sent_points_at_the_instance_matched_by_shape() {
        let mut window = built(Authority::Studio);
        window.mode = Mode::Studio;
        let maths = window.id(&format!("{SHARED}.Maths"));
        let brick = window.id(&format!("{SHARED}.Brick"));

        window.says(walked_in(&window, &[2, 0, 1, 0]), &[]);
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_child(InstanceBuilder::new("ObjectValue").with_name("Pointer")),
        );
        let payload = binary::write(&dom, dom.root().children(), Packing::Plain).unwrap();
        let storage = window.id("game.ReplicatedStorage");
        window.says(
            json!({ "type": "fetched", "refs": [
                { "at": 0, "property": "Value", "anchor": storage, "root": 0, "place": 1 }
            ] }),
            &payload,
        );

        let tree = &window.core.tree;
        let pointer = tree.children(brick)[0];
        assert_eq!(
            tree.instance(pointer).unwrap().properties[&Ustr::from("Value")],
            Variant::Ref(tree.referent(maths).unwrap())
        );
    }

    #[test]
    fn the_files_changing_while_studio_sends_starts_the_join_again() {
        let mut window = built(Authority::Studio);
        window.says(walked_in(&window, &[1, 0]), &[]);
        let brick = window.id(&format!("{SHARED}.Brick"));
        window.core.accept(
            Origin::Files,
            0,
            Patch {
                removed: vec![brick],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );

        let heard = window.says(json!({ "type": "fetched", "refs": [] }), &[]);

        assert_eq!(kinds(&heard), ["pull"]);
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
    fn a_window_that_dropped_while_live_resumes_and_hears_the_files_after_sending_its_own_changes()
    {
        let mut window = window(Authority::Studio);
        let session = window.hello()[0].header["session"].clone();
        window.uploads(vec![shared()]);
        let left_at = window.core.journal.revision();
        window.reconnects(8);
        let maths = window.id(&format!("{SHARED}.Maths"));
        window.files_set(maths, "Source", Variant::String("return 5".to_string()));

        let welcomed = window.resumes(&session, left_at, Value::Null);
        assert_eq!(kinds(&welcomed), ["welcome"]);
        assert_eq!(welcomed[0].header["resumed"], json!({ "resend": false }));
        assert_eq!(welcomed[0].header["session"], session);
        assert_eq!(window.client.origin(), Origin::Client(7));

        let answered = window.studio_sets_brick(left_at, 3, false);
        assert_eq!(kinds(&answered), ["settled"]);
        let caught_up = window.says(json!({ "type": "ready" }), &[]);

        assert_eq!(kinds(&caught_up), ["patch", "joined"]);
        assert_eq!(
            caught_up[0].header["updated"],
            json!([{ "id": maths, "source": "return 5" }])
        );
        assert!(window.client.is_live());
        let brick = window.id(&format!("{SHARED}.Brick"));
        assert_eq!(
            window.core.tree.instance(brick).unwrap().properties[&Ustr::from("Anchored")],
            Variant::Bool(false)
        );
    }

    #[test]
    fn a_window_reconnecting_with_a_session_this_serve_did_not_start_joins_from_the_start() {
        let mut window = window(Authority::Studio);
        window.hello();
        window.uploads(vec![shared()]);
        window.reconnects(8);

        let heard = window.resumes(&json!("elsewhere.7"), 0, Value::Null);

        assert_eq!(kinds(&heard), ["welcome", "pull"]);
        assert_eq!(heard[0].header.get("resumed"), None);
    }

    #[test]
    fn a_change_whose_answer_was_lost_is_answered_again_and_one_never_received_is_asked_for_again()
    {
        let mut window = window(Authority::Studio);
        let session = window.hello()[0].header["session"].clone();
        window.uploads(vec![shared()]);
        let base = window.core.journal.revision();
        window.studio_sets_brick(base, 3, false);
        window.reconnects(8);

        let heard = window.resumes(&session, base, json!(3));
        assert_eq!(kinds(&heard), ["welcome", "settled"]);
        assert_eq!(heard[0].header["resumed"], json!({ "resend": false }));
        assert_eq!(heard[1].header["seq"], 3);

        window.reconnects(9);
        let heard = window.resumes(&session, base, json!(4));
        assert_eq!(kinds(&heard), ["welcome"]);
        assert_eq!(heard[0].header["resumed"], json!({ "resend": true }));
    }

    #[test]
    fn an_upload_cut_into_segments_is_stitched_with_its_references_across_them() {
        let mut window = window(Authority::Studio);
        window.hello();
        let alone = WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_child(InstanceBuilder::new("Folder").with_name("Shared")),
        );
        let children = WeakDom::new(
            InstanceBuilder::new("Folder")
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
                .with_child(InstanceBuilder::new("ObjectValue").with_name("Pointer")),
        );
        let first = binary::write(&alone, alone.root().children(), Packing::Plain).unwrap();
        let second = binary::write(&children, children.root().children(), Packing::Plain).unwrap();
        let storage = named(&window.core.tree, "game.ReplicatedStorage");
        let listed = json!([{ "name": "Shared", "class": "Folder", "shape": [3, 0, 0, 0] }]);
        let asked = window.says(
            json!({ "type": "tree", "anchors": [{ "id": storage, "found": true, "roots": listed }] }),
            &[],
        );
        assert_eq!(kinds(&asked), ["fetch"]);

        window.says(
            json!({
                "type": "fetched", "refs": [],
                "across": [{ "at": 3, "property": "Value", "to": 0 }],
                "segments": [first.len(), second.len()],
                "pieces": [
                    { "at": 0, "under": -1 },
                    { "at": 1, "under": 0 },
                    { "at": 2, "under": 0 },
                    { "at": 3, "under": 0 },
                ],
            }),
            &[first, second].concat(),
        );

        let tree = &window.core.tree;
        let shared = window.id(SHARED);
        let pointer = window.id(&format!("{SHARED}.Pointer"));
        assert_eq!(tree.children(shared).len(), 3);
        assert_eq!(
            tree.instance(pointer).unwrap().properties[&Ustr::from("Value")],
            Variant::Ref(tree.referent(shared).unwrap())
        );
    }

    #[test]
    fn an_addition_larger_than_a_segment_is_sent_in_parts_with_crossing_references_named() {
        let leaves = |folder: &str| -> Vec<InstanceBuilder> {
            (0..segments::MOST_INSTANCES * 2 / 5)
                .map(|index| InstanceBuilder::new("Part").with_name(format!("{folder}{index}")))
                .collect()
        };
        let far = InstanceBuilder::new("Part").with_name("Far");
        let near = InstanceBuilder::new("Part").with_name("Near");
        let big = InstanceBuilder::new("Folder").with_name("Big");
        let pointers = InstanceBuilder::new("Folder")
            .with_name("A")
            .with_children(leaves("A"))
            .with_child(
                InstanceBuilder::new("ObjectValue")
                    .with_name("ToFar")
                    .with_property("Value", Variant::Ref(far.referent())),
            )
            .with_child(
                InstanceBuilder::new("ObjectValue")
                    .with_name("ToNear")
                    .with_property("Value", Variant::Ref(near.referent())),
            )
            .with_child(
                InstanceBuilder::new("ObjectValue")
                    .with_name("ToBig")
                    .with_property("Value", Variant::Ref(big.referent())),
            );
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    big.with_child(pointers)
                        .with_child(
                            InstanceBuilder::new("Folder")
                                .with_name("B")
                                .with_children(leaves("B"))
                                .with_child(near),
                        )
                        .with_child(
                            InstanceBuilder::new("Folder")
                                .with_name("C")
                                .with_children(leaves("C"))
                                .with_child(far),
                        ),
                ),
        );
        let big = named(&tree, "game.Big");
        let id = |path: &str| named(&tree, &format!("game.Big.{path}"));
        let sent = Sent {
            added: vec![big],
            ..Sent::default()
        };

        let frame: wire::Frame<Value> = wire::decoded(&outgoing(&sent, 1, &tree).unwrap()).unwrap();

        let added = frame.header["added"].as_array().unwrap();
        let parents: Vec<i64> = added
            .iter()
            .map(|added| added["parent"].as_i64().unwrap())
            .collect();
        let game = tree.parent(big).unwrap() as i64;
        let big_id = big as i64;
        assert_eq!(parents, [game, big_id, big_id, big_id]);
        assert_eq!(added[0]["ids"], json!([big, 1]));
        let lengths: Vec<usize> = frame.header["segments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|length| length.as_u64().unwrap() as usize)
            .collect();
        assert_eq!(lengths.len(), 2);
        assert_eq!(lengths.iter().sum::<usize>(), frame.payload.len());
        let first = binary::read(&frame.payload[..lengths[0]]).unwrap().dom;
        let second = binary::read(&frame.payload[lengths[0]..]).unwrap().dom;
        let names = |dom: &WeakDom| -> Vec<String> {
            dom.root()
                .children()
                .iter()
                .map(|&root| dom.get_by_ref(root).unwrap().name.clone())
                .collect()
        };
        assert_eq!(names(&first), ["Big", "A", "B"]);
        assert_eq!(names(&second), ["C"]);
        assert!(
            first
                .get_by_ref(first.root().children()[0])
                .unwrap()
                .children()
                .is_empty()
        );
        assert_eq!(
            frame.header["refs"],
            json!([
                [id("A.ToFar"), "Value", id("C.Far")],
                [id("A.ToBig"), "Value", big],
            ])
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
        if reflection::plugin_can_write("Part", "FormFactor") {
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
    fn a_terrain_whose_only_change_a_plugin_can_set_is_sent_without_its_voxels() {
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
                            .with_property("Decoration", Variant::Bool(true)),
                    ),
                ),
        );
        let terrain = named(&tree, "game.Workspace.Terrain");
        let sent = Sent {
            updated: vec![SentUpdate {
                id: terrain,
                renamed: false,
                properties: vec!["Decoration".into()],
            }],
            ..Sent::default()
        };

        let frame: wire::Frame<Value> = wire::decoded(&outgoing(&sent, 1, &tree).unwrap()).unwrap();

        let updated = &frame.header["updated"][0];
        assert!(updated.get("carrier").is_none_or(Value::is_null));
        assert_ne!(updated["replace"], true);
        assert!(updated["values"]["Decoration"].is_object());
    }

    #[test]
    fn a_replaced_instance_is_pointed_at_again_by_everything_that_referred_to_it() {
        let wheel = InstanceBuilder::new("MeshPart")
            .with_name("Wheel")
            .with_property("MeshId", Variant::ContentId("rbxassetid://1".into()));
        let wheel_ref = wheel.referent();
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    InstanceBuilder::new("Workspace")
                        .with_child(wheel)
                        .with_child(
                            InstanceBuilder::new("ObjectValue")
                                .with_name("Spare")
                                .with_property("Value", Variant::Ref(wheel_ref)),
                        )
                        .with_child(
                            InstanceBuilder::new("Model")
                                .with_name("Car")
                                .with_property("PrimaryPart", Variant::Ref(wheel_ref)),
                        ),
                ),
        );
        let wheel = named(&tree, "game.Workspace.Wheel");
        let sent = Sent {
            updated: vec![SentUpdate {
                id: wheel,
                renamed: false,
                properties: vec!["MeshId".into()],
            }],
            ..Sent::default()
        };

        let frame: wire::Frame<Value> = wire::decoded(&outgoing(&sent, 1, &tree).unwrap()).unwrap();

        assert_eq!(frame.header["updated"][0]["replace"], true);
        let refs = frame.header["refs"].as_array().unwrap();
        assert!(refs.contains(&json!([
            named(&tree, "game.Workspace.Spare"),
            "Value",
            wheel
        ])));
        assert!(refs.contains(&json!([
            named(&tree, "game.Workspace.Car"),
            "PrimaryPart",
            wheel
        ])));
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
