//! Speaks with one Studio window: greets it, takes it through the join, forwards the tree's
//! changes to it while it is live, and reads the changes it sends.

use crate::core::compare::{self, Compared};
use crate::core::journal::{Entry, Journal, Origin, Revision};
use crate::core::tree::{Applied, Fragment, Id, Patch, Tree};
use crate::core::{Authority, Rejected};
use crate::reflection;
use crate::server::change;
use crate::server::join::{self, Walked};
use crate::server::outgoing::{self, Sent, SentUpdate};
use crate::server::resume::{Answered, Dropped, Resumable};
use crate::server::shape::{self, Matching};
use crate::wire::{self, FromPlugin, ToPlugin};
use rbx_dom_weak::types::Ref;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;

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
    parts: Parts,
}

/// The payload a window has sent ahead of the delivery numbered `seq`. A window that starts a
/// change again numbers it anew, which drops what it sent for the one it gave up.
#[derive(Default)]
struct Parts {
    seq: u64,
    bytes: Vec<u8>,
}

enum State {
    Greeting,
    Walking,
    Fetching(Box<Fetching>),
    Settling,
    Resuming { since: Revision },
    Live,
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

/// A live window's change awaiting its answer: the instance at each position of its delivery, or
/// none where the position held a copy of an instance the tree already had.
pub struct Proposed {
    pub seq: u64,
    pub at: Vec<Option<Ref>>,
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
            parts: Parts::default(),
        }
    }

    /// The whole payload of the delivery numbered `seq`: the parts the window sent ahead of the
    /// message, then the message's own.
    fn delivered(&mut self, seq: u64, last: Vec<u8>) -> Vec<u8> {
        let parts = std::mem::take(&mut self.parts);
        let mut payload = if parts.seq == seq {
            parts.bytes
        } else {
            Vec::new()
        };
        payload.extend(last);
        payload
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

    /// What a window that dropped keeps for resuming, when it had joined.
    pub fn dropped(self) -> Option<Dropped> {
        self.has_joined().then_some(Dropped {
            number: self.number,
            answered: self.answered,
        })
    }

    pub fn notice(&self, level: &'static str, text: String) {
        crate::commands::trace::line(|| {
            format!("notice to Studio {}: {level}: {text}", self.number)
        });
        self.send(&ToPlugin::Notice { level, text }, &[]);
    }

    /// Tells the window whether changes are waiting to be written to the files.
    pub fn writing(&self, waiting: bool) {
        self.send(&ToPlugin::Writing { waiting }, &[]);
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
                    && let Some(dropped) = setting.resumable.take(&resume.session)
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
            FromPlugin::Part { seq } => {
                if self.parts.seq != seq {
                    self.parts = Parts {
                        seq,
                        bytes: Vec::new(),
                    };
                }
                self.parts.bytes.extend(frame.payload);
                Ok(None)
            }
            FromPlugin::Fetched(upload) => {
                let payload = self.delivered(0, frame.payload);
                match std::mem::replace(&mut self.state, State::Settling) {
                    State::Fetching(fetching) => {
                        self.fetched(*fetching, &upload, &payload, tree, journal, &setting)
                    }
                    _ => Err("the plugin sent instances nobody asked for".to_string()),
                }
            }
            FromPlugin::Change(change) => {
                crate::commands::trace::line(|| {
                    format!(
                        "Studio {} sent: {} removed, {:?} moved, {} updated, {} instances in {} pieces",
                        self.number,
                        change.removed.len(),
                        change.moved,
                        change.updated.len(),
                        change.delivery.count,
                        change.delivery.pieces.len()
                    )
                });
                let payload = self.delivered(change.seq, frame.payload);
                if !self.has_joined() || setting.mode == Mode::Files {
                    return Ok(None);
                }
                change::proposal(change, &payload, tree).map(Some)
            }
            FromPlugin::Applied { .. } => Ok(None),
        }
    }

    /// Answers a window's change once the core has taken it: puts back in the window what the
    /// tree refused, destroys what it added that the tree could not take, and gives its new
    /// instances their ids.
    pub fn settled(&mut self, receipt: Receipt, tree: &Tree, rejected: &[Rejected], now: Revision) {
        let delivered: &[Option<Ref>] = match &receipt {
            Receipt::Live(proposed) => &proposed.at,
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
                        delivered
                            .iter()
                            .position(|&node| node == Some(*root))
                            .map(wire::address_of),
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
                        anchors: join::bound(&walked, tree, unplaced),
                    },
                    &[],
                );
                restored.updated.extend(join::of_anchors(tree, &self.asked));
                if let Some(files) = walked.then_the_files {
                    restored.added.extend(files.added);
                    restored.updated.extend(files.updated);
                }
                self.patch(&restored, now, tree);
                self.joined();
            }
            Receipt::Live(proposed) => {
                // The window finds what it added by address only until `settled` arrives.
                let ids: Vec<i64> = proposed
                    .at
                    .iter()
                    .map(|node| node.and_then(|node| tree.id_of(node)).unwrap_or(0) as i64)
                    .collect();
                let mut frames: Vec<Vec<u8>> =
                    outgoing::patch(&restored, now, tree).into_iter().collect();
                frames.push(wire::encoded(
                    &ToPlugin::Settled {
                        seq: proposed.seq,
                        ids: wire::runs(&ids),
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
        self.patch(&Sent::of(applied), revision, tree);
    }

    /// Asks the window to walk each fixed instance the project names.
    fn pull(&mut self, tree: &Tree) {
        let anchors = join::anchors(tree);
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
                anchors: join::placed(matching, HashMap::new())?,
                paired: HashMap::new(),
                left_alone: HashSet::new(),
                then_the_files: None,
            };
            self.send(
                &ToPlugin::Bind {
                    revision: journal.revision(),
                    anchors: join::bound(&walked, tree, wire::LEAVE_ALONE),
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
        let join::Arrived {
            mut fragment,
            anchored,
            read,
        } = join::arrived(&matching, &uploaded, upload, payload, tree)?;

        let mut walked = Walked {
            anchors: join::placed(matching, read)?,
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
            let studios = join::studios_part(&mut difference, tree, &fragment, setting.unrecorded);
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
                for extra in &studios.extra {
                    walked.left_alone.extend(fragment.subtree(extra.root));
                }
            } else if !studios.is_empty() {
                walked.then_the_files = Some(Box::new(sent));
                return Ok(Some(Proposal {
                    base: journal.revision(),
                    patch: studios.toward_tree(tree, &mut fragment),
                    fragment,
                    receipt: Receipt::First(walked),
                }));
            }
            self.send(
                &ToPlugin::Bind {
                    revision: journal.revision(),
                    anchors: join::bound(&walked, tree, wire::DESTROY),
                },
                &[],
            );
            let mut updated = join::of_anchors(tree, &self.asked);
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
        if let Some(frame) = outgoing::patch(sent, revision, tree) {
            let _ = self.outbox.send(frame);
        }
    }

    fn send(&self, message: &ToPlugin, payload: &[u8]) {
        if let ToPlugin::Bind { .. } = message {
            crate::commands::trace::line(|| format!("told Studio {} to bind", self.number));
        }
        let _ = self.outbox.send(wire::encoded(message, payload));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::{self, Packing};
    use crate::core::Core;
    use crate::core::texture_pack::tests::material;
    use crate::core::tree::tests::{grown, named};
    use crate::core::tree::{Added, Set, Updated};
    use rbx_dom_weak::types::Variant;
    use rbx_dom_weak::types::Vector3;
    use rbx_dom_weak::{InstanceBuilder, Ustr, WeakDom};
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
            self.says(fetched(&fragment.dom, &payload), &payload)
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
            self.says(carried(brick, base, seq, &payload), &payload)
        }
    }

    fn top(dom: &WeakDom) -> Vec<(Ref, wire::Address)> {
        dom.root()
            .children()
            .iter()
            .map(|&root| (root, 0))
            .collect()
    }

    fn fetched(dom: &WeakDom, payload: &[u8]) -> Value {
        json!({ "type": "fetched", "delivery": wire::delivery_of(dom, &top(dom), payload.len()) })
    }

    fn carried(id: Id, base: Revision, seq: u64, payload: &[u8]) -> Value {
        json!({
            "type": "change", "base": base, "seq": seq,
            "updated": [{ "id": id, "carrier": 0 }],
            "delivery": { "count": 1, "segments": [payload.len()], "pieces": [{ "at": 0 }] }
        })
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
        assert_eq!(heard[1].header["delivery"]["pieces"], json!([]));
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
            patch["delivery"]["pieces"],
            json!([{ "at": 0, "under": window.id(SHARED) }])
        );
        assert_eq!(patch["ids"], json!([brick, 1]));
        assert_eq!(
            patch["updated"][1],
            json!({ "id": maths, "source": "return 1" })
        );
        let sent = binary::read(&heard[1].payload).unwrap().dom;
        let added = sent.get_by_ref(sent.root().children()[0]).unwrap();
        assert_eq!(added.name, "Brick");
        assert_eq!(window.core.journal.revision(), 0);
    }

    /// Adds to the tree, as the files would, a module `Lib` holding a folder `Presets` of one
    /// module, beside a module and a value.
    fn files_hold_a_folder_of_presets(window: &mut Window) {
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder").with_child(
                InstanceBuilder::new("ModuleScript")
                    .with_name("Lib")
                    .with_property("Source", "return 2")
                    .with_child(
                        InstanceBuilder::new("ModuleScript")
                            .with_name("PresetTypes")
                            .with_property("Source", "return true"),
                    )
                    .with_child(
                        InstanceBuilder::new("Folder")
                            .with_name("Presets")
                            .with_child(
                                InstanceBuilder::new("ModuleScript")
                                    .with_name("A")
                                    .with_property("Source", "return {}"),
                            ),
                    )
                    .with_child(
                        InstanceBuilder::new("StringValue")
                            .with_name("Selected")
                            .with_property("Value", "A"),
                    ),
            ),
        );
        let mut fragment = Fragment::holding(dom);
        let root = fragment.roots()[0];
        let parent = window.id(SHARED);
        let revision = window.core.journal.revision();
        window.core.accept(
            Origin::Files,
            revision,
            Patch {
                added: vec![Added { parent, root }],
                ..Patch::default()
            },
            &mut fragment,
        );
    }

    /// What Studio holds from before the folder took the module's place: `Lib` with a module
    /// `Presets` and a module `Selected`.
    fn shared_as_studio_still_has_it() -> InstanceBuilder {
        shared().with_child(
            InstanceBuilder::new("ModuleScript")
                .with_name("Lib")
                .with_property("Source", "return 1")
                .with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("Presets")
                        .with_property("Source", "return {}"),
                )
                .with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("Selected")
                        .with_property("Source", "return false"),
                ),
        )
    }

    /// Checks that the tree still holds the folder `Presets` with its module after a join, and
    /// that the window was sent the folder.
    fn the_folder_of_presets_is_kept_and_sent(window: &Window, heard: &[Heard]) {
        let tree = &window.core.tree;
        let presets = named(tree, &format!("{SHARED}.Lib.Presets"));
        assert_eq!(tree.instance(presets).unwrap().class, "Folder");
        named(tree, &format!("{SHARED}.Lib.Presets.A"));
        let patch = heard
            .iter()
            .find(|said| said.header["type"] == "patch")
            .unwrap();
        let sent = binary::read(&patch.payload).unwrap().dom;
        let names: Vec<&str> = sent
            .root()
            .children()
            .iter()
            .map(|&child| sent.get_by_ref(child).unwrap().name.as_str())
            .collect();
        assert!(names.contains(&"Presets"), "sent {names:?}");
    }

    #[test]
    fn a_window_joining_with_a_module_where_the_files_now_hold_a_folder_is_sent_the_folder() {
        let mut window = window(Authority::Files);
        files_hold_a_folder_of_presets(&mut window);
        let revision = window.core.journal.revision();
        window.hello();

        let heard = window.uploads(vec![shared_as_studio_still_has_it()]);

        assert_eq!(window.core.journal.revision(), revision);
        the_folder_of_presets_is_kept_and_sent(&window, &heard);
    }

    #[test]
    fn a_built_place_joining_after_a_folder_took_a_modules_place_is_sent_the_folder() {
        let mut window = window(Authority::Files);
        let shared = window.id(SHARED);
        let as_built = WeakDom::new(
            InstanceBuilder::new("Folder").with_child(
                InstanceBuilder::new("ModuleScript")
                    .with_name("Lib")
                    .with_property("Source", "return 1")
                    .with_child(
                        InstanceBuilder::new("ModuleScript")
                            .with_name("Presets")
                            .with_property("Source", "return {}"),
                    )
                    .with_child(
                        InstanceBuilder::new("ModuleScript")
                            .with_name("Selected")
                            .with_property("Source", "return false"),
                    ),
            ),
        );
        let mut fragment = Fragment::holding(as_built);
        let root = fragment.roots()[0];
        window.core.accept(
            Origin::Files,
            0,
            Patch {
                added: vec![Added {
                    parent: shared,
                    root,
                }],
                ..Patch::default()
            },
            &mut fragment,
        );
        window.built = Some(Built {
            key: "key".to_string(),
            revision: window.core.journal.revision(),
            claimed: false,
        });

        let lib = window.id(&format!("{SHARED}.Lib"));
        let now = WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("PresetTypes")
                        .with_property("Source", "return true"),
                )
                .with_child(
                    InstanceBuilder::new("Folder")
                        .with_name("Presets")
                        .with_child(
                            InstanceBuilder::new("ModuleScript")
                                .with_name("A")
                                .with_property("Source", "return {}"),
                        ),
                )
                .with_child(
                    InstanceBuilder::new("StringValue")
                        .with_name("Selected")
                        .with_property("Value", "A"),
                ),
        );
        let mut fragment = Fragment::holding(now);
        let added = fragment
            .roots()
            .into_iter()
            .map(|root| Added { parent: lib, root })
            .collect();
        let removed = vec![
            window.id(&format!("{SHARED}.Lib.Presets")),
            window.id(&format!("{SHARED}.Lib.Selected")),
        ];
        let revision = window.core.journal.revision();
        window.core.accept(
            Origin::Files,
            revision,
            Patch {
                added,
                removed,
                ..Patch::default()
            },
            &mut fragment,
        );
        let revision = window.core.journal.revision();

        window.hello();
        let asked = window.says(walked_in(&window, &[3, 0, 0, 2, 0, 0]), &[]);
        assert_eq!(kinds(&asked), ["fetch"]);
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder").with_child(shared_as_studio_still_has_it()),
        );
        let payload = binary::write(&dom, dom.root().children(), Packing::Plain).unwrap();
        let heard = window.says(fetched(&dom, &payload), &payload);

        assert_eq!(window.core.journal.revision(), revision);
        the_folder_of_presets_is_kept_and_sent(&window, &heard);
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
        assert_eq!(heard[1].header["delivery"]["pieces"], json!([]));
    }

    /// The texture pack the tree holds for a material after a window that holds another copy of it
    /// joins and the files win, and whether the window was told to change its copy.
    fn after_a_material_joins(mode: Mode, held: [&str; 2], studios: [&str; 2]) -> (String, bool) {
        let mut window = window(Authority::Files);
        window.mode = mode;
        let shared = window.id(SHARED);
        let mut fragment = Fragment::of(material(held[0], held[1]));
        let added = Added {
            parent: shared,
            root: fragment.roots()[0],
        };
        for child in window.core.tree.children(shared) {
            window.core.tree.apply(
                Patch {
                    removed: vec![child],
                    ..Patch::default()
                },
                &mut Fragment::empty(),
            );
        }
        window.core.tree.apply(
            Patch {
                added: vec![added],
                ..Patch::default()
            },
            &mut fragment,
        );
        window.hello();

        let heard = window.uploads(vec![
            InstanceBuilder::new("Folder")
                .with_name("Shared")
                .with_child(material(studios[0], studios[1])),
        ]);

        let brick = window.id(&format!("{SHARED}.Brick"));
        let pack = match window.core.tree.instance(brick).unwrap().properties
            [&Ustr::from("TexturePackContent")]
        {
            Variant::Content(ref content) => content.as_uri().unwrap().to_string(),
            ref other => panic!("{other:?} is no content"),
        };
        let sent = heard.iter().any(|heard| {
            heard.header["updated"]
                .as_array()
                .is_some_and(|updated| updated.iter().any(|updated| updated["id"] == brick))
        });
        (pack, sent)
    }

    #[test]
    fn when_files_win_a_texture_pack_studio_made_from_the_same_maps_is_taken() {
        let after = after_a_material_joins(Mode::TwoWay, ["map", "old"], ["map", "new"]);

        assert_eq!(after, ("new".to_string(), false));
    }

    #[test]
    fn when_files_win_a_texture_pack_studio_made_from_other_maps_is_not_taken() {
        let after = after_a_material_joins(Mode::TwoWay, ["map", "old"], ["other", "new"]);

        assert_eq!(after, ("old".to_string(), true));
    }

    #[test]
    fn files_to_studio_only_neither_takes_nor_sends_a_texture_pack() {
        let after = after_a_material_joins(Mode::Files, ["map", "old"], ["map", "new"]);

        assert_eq!(after, ("old".to_string(), false));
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
        assert_eq!(heard[1].header["delivery"]["pieces"], json!([]));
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
            .received(fetched(&dom, &payload), &payload)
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

        let heard = window.says(fetched(&dom, &payload), &payload);

        assert_eq!(kinds(&heard), ["bind", "patch", "joined"]);
        let maths = window.id(&format!("{SHARED}.Maths"));
        assert_eq!(
            heard[0].header["anchors"][1]["roots"],
            json!([wire::runs(&[window.id(SHARED) as i64, maths as i64])])
        );
        let brick = window.id(&format!("{SHARED}.Brick"));
        assert_eq!(
            heard[1].header["delivery"]["pieces"],
            json!([{ "at": 0, "under": window.id(SHARED) }])
        );
        assert_eq!(heard[1].header["ids"], json!([brick, 1]));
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
            json!({
                "type": "fetched",
                "outward": [{ "at": 0, "property": "Value", "anchor": storage, "root": 0, "place": 1 }],
                "delivery": wire::delivery_of(&dom, &top(&dom), payload.len()),
            }),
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

        let heard = window.says(json!({ "type": "fetched" }), &[]);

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
                "moved": [[brick, -2]],
                "updated": [{ "id": brick, "carrier": 0 }],
                "delivery": {
                    "count": 3, "segments": [payload.len()],
                    "pieces": [
                        { "at": 0 },
                        { "at": 1, "under": window.id(SHARED) },
                        { "at": 2, "under": -2 }
                    ],
                    "refs": [{ "from": -2, "property": "PrimaryPart", "to": brick }]
                }
            }),
            &payload,
        );

        let group = window.id(&format!("{SHARED}.Group"));
        let inside = window.id(&format!("{SHARED}.Group.Inside"));
        assert_eq!(kinds(&heard), ["settled"]);
        assert_eq!(heard[0].header["seq"], 4);
        assert_eq!(
            heard[0].header["ids"],
            json!(wire::runs(&[0, group as i64, inside as i64]))
        );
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
    fn the_parts_sent_ahead_of_a_change_are_its_payload_unless_the_change_was_started_again() {
        let mut window = window(Authority::Studio);
        window.hello();
        window.uploads(vec![shared()]);
        let shared = window.id(SHARED);
        let lamp = WeakDom::new(InstanceBuilder::new("Part").with_name("Lamp"));
        let payload = binary::write(&lamp, &[lamp.root_ref()], Packing::Plain).unwrap();
        let (first, rest) = payload.split_at(payload.len() / 2);

        window.says(json!({ "type": "part", "seq": 6 }), b"given up");
        window.says(json!({ "type": "part", "seq": 7 }), first);
        window.says(json!({ "type": "part", "seq": 7 }), rest);
        let heard = window.says(
            json!({
                "type": "change", "base": window.core.journal.revision(), "seq": 7,
                "delivery": {
                    "count": 1, "segments": [payload.len()], "pieces": [{ "at": 0, "under": shared }]
                }
            }),
            &[],
        );

        let lamp = window.id(&format!("{SHARED}.Lamp"));
        assert_eq!(kinds(&heard), ["settled"]);
        assert_eq!(heard[0].header["ids"], json!([lamp, 1]));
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

        let heard = window.says(carried(brick, base, 1, &payload), &payload);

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
                "delivery": {
                    "count": 1, "segments": [payload.len()], "pieces": [{ "at": 0, "under": shared }]
                }
            }),
            &payload,
        );

        assert_eq!(kinds(&heard), ["patch", "settled", "notice"]);
        assert_eq!(heard[0].header["removed"], json!([-1]));
        assert_eq!(heard[1].header["ids"], json!([0, 1]));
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
                "type": "fetched",
                "delivery": {
                    "count": 4,
                    "segments": [first.len(), second.len()],
                    "pieces": [
                        { "at": 0 },
                        { "at": 1, "under": -1 },
                        { "at": 2, "under": -1 },
                        { "at": 3, "under": -1 },
                    ],
                    "refs": [{ "from": -4, "property": "Value", "to": -1 }],
                },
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
