//! Writes what changed in the tree into the project's files: where each instance's files go,
//! and the writes, moves and deletions that put them there.

use super::Files;
use super::forms::script::{self, RUN_CONTEXT, SOURCE};
use super::forms::{Form, KEPT_EMPTY, Source, json_model, meta, model, text};
use super::layout::{Layout, Placed, stem_of};
use super::links;
use super::read::{self, file_name, hash};
use super::requires;
use crate::binary::patch;
use crate::core::Rejected;
use crate::core::journal::Revision;
use crate::core::tree::{Applied, Fragment, Id, Parent, Patch, Tree};
use crate::reflection;
use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{InstanceBuilder, Ustr, WeakDom};
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

const QUIET_FOR: Duration = Duration::from_millis(1000);
const LONGEST_WAIT: Duration = Duration::from_secs(5);
const FOLDER: &str = "Folder";
const ATTRIBUTES: &str = "Attributes";
const NAME: &str = "Name";
const FIRST_WAIT_FOR_A_HELD_FILE: Duration = Duration::from_millis(25);
const LONGEST_WAIT_FOR_A_HELD_FILE: Duration = Duration::from_millis(400);
const SHARING_VIOLATION_ON_WINDOWS: i32 = 32;
const LOCK_VIOLATION_ON_WINDOWS: i32 = 33;

#[derive(Default)]
pub struct Queue {
    whole: HashSet<Id>,
    alone: HashSet<Id>,
    touched: HashSet<Id>,
    renamed: HashSet<Id>,
    reshaped: HashSet<Id>,
    set: HashMap<Id, Vec<Edited>>,
    doomed: Vec<Source>,
    first: Option<Instant>,
    last: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Edited {
    id: Id,
    property: Ustr,
}

#[derive(Debug, Default, PartialEq)]
pub struct Written {
    pub written: Vec<PathBuf>,
    pub deleted: Vec<PathBuf>,
    pub respelled: Vec<PathBuf>,
    pub notes: Vec<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Fitted {
    pub rejected: Vec<Rejected>,
    pub notes: Vec<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct AtStake {
    pub deleted: Vec<PathBuf>,
    pub overwritten: Vec<PathBuf>,
}

type Wanted = Vec<(PathBuf, Option<Vec<u8>>)>;

impl Files<'_> {
    pub fn fitted(&self, tree: &Tree, patch: &mut Patch, fragment: &Fragment) -> Fitted {
        let mut fitted = Fitted::default();
        self.leave_ignored_trees(tree, patch, fragment, &mut fitted);
        patch.added.retain(|added| {
            let fits = self.takes_children(tree, added.parent);
            if !fits {
                fitted.notes.push(format!(
                    "{} takes no new instances from Studio, so what was added to it is not saved",
                    tree.path(added.parent)
                ));
            }
            fits
        });
        patch.moved.retain(|moved| {
            let fits = !self.is_pinned(moved.id)
                && !self.is_json(moved.id)
                && match moved.parent {
                    Parent::Known(parent) => self.takes_children(tree, parent),
                    Parent::Added(_) => true,
                };
            if !fits {
                fitted.rejected.push(Rejected::Move { id: moved.id });
                fitted.notes.push(format!(
                    "{} cannot be moved there from Studio, so it was put back",
                    tree.path(moved.id)
                ));
            }
            fits
        });
        patch.removed.retain(|&id| {
            let pinned = self.is_pinned(id);
            if pinned {
                fitted.rejected.push(Rejected::Removal { id });
                fitted.notes.push(format!(
                    "{} is named by the project file, so it was put back",
                    tree.path(id)
                ));
            }
            !pinned
        });
        patch.updated.retain_mut(|updated| {
            let Some(source) = self.sources.get(&updated.id) else {
                return true;
            };
            if updated.name.is_some() && self.is_pinned(updated.id) {
                updated.name = None;
                fitted.rejected.push(Rejected::Rename { id: updated.id });
                fitted.notes.push(format!(
                    "{} is named by the project file, so its name was put back",
                    tree.path(updated.id)
                ));
            }
            if source.form == Form::Project && !updated.properties.is_empty() {
                for set in updated.properties.drain(..) {
                    fitted.rejected.push(Rejected::Set {
                        id: updated.id,
                        property: set.property.to_string(),
                    });
                }
                fitted.notes.push(format!(
                    "{} is declared in the project file, so its properties were put back",
                    tree.path(updated.id)
                ));
            }
            if source.form == Form::Json {
                if updated.name.take().is_some() {
                    fitted.rejected.push(Rejected::Rename { id: updated.id });
                    fitted.notes.push(format!(
                        "{} is read from a JSON file, so its name was put back",
                        tree.path(updated.id)
                    ));
                }
                let before = updated.properties.len();
                updated.properties.retain(|set| set.property != SOURCE);
                if updated.properties.len() != before {
                    fitted.rejected.push(Rejected::Set {
                        id: updated.id,
                        property: SOURCE.to_string(),
                    });
                    fitted.notes.push(format!(
                        "{} is read from a JSON file, so its source was put back",
                        tree.path(updated.id)
                    ));
                }
            }
            !updated.is_empty()
        });
        fitted.notes.dedup();
        fitted
    }

    /// Takes out of the patch every step inside a tree `syncbackRules.ignoreTrees` lists, so
    /// nothing in it is written or deleted, with one note for each such tree.
    fn leave_ignored_trees(
        &self,
        tree: &Tree,
        patch: &mut Patch,
        fragment: &Fragment,
        fitted: &mut Fitted,
    ) {
        let path_of = |id: Id| tree.names_below_root(id).join("/");
        let ignored = |path: &str| self.project.ignored_tree(path).map(str::to_string);
        let mut trees: Vec<String> = Vec::new();
        patch.added.retain(|added| {
            let mut path = path_of(added.parent);
            if let Some(root) = fragment.dom.get_by_ref(added.root) {
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(&root.name);
            }
            let held = ignored(&path);
            trees.extend(held.clone());
            held.is_none()
        });
        patch.moved.retain(|moved| {
            let held = ignored(&path_of(moved.id)).or_else(|| match moved.parent {
                Parent::Known(parent) => ignored(&path_of(parent)),
                Parent::Added(_) => None,
            });
            if held.is_some() {
                fitted.rejected.push(Rejected::Move { id: moved.id });
            }
            trees.extend(held.clone());
            held.is_none()
        });
        patch.removed.retain(|&id| {
            let held = ignored(&path_of(id));
            if held.is_some() {
                fitted.rejected.push(Rejected::Removal { id });
            }
            trees.extend(held.clone());
            held.is_none()
        });
        patch.updated.retain(|updated| {
            let held = ignored(&path_of(updated.id));
            if held.is_some() {
                if updated.name.is_some() {
                    fitted.rejected.push(Rejected::Rename { id: updated.id });
                }
                for set in &updated.properties {
                    fitted.rejected.push(Rejected::Set {
                        id: updated.id,
                        property: set.property.to_string(),
                    });
                }
            }
            trees.extend(held.clone());
            held.is_none()
        });
        trees.sort();
        trees.dedup();
        for ignored in trees {
            fitted.notes.push(format!(
                "{ignored} is in the project's `syncbackRules.ignoreTrees`, so what changed in it is not saved"
            ));
        }
    }

    pub fn at_stake(&self, tree: &Tree, patch: &Patch) -> AtStake {
        let mut at_stake = AtStake::default();
        let model_holding = |id: Id| {
            let source = self.sources.get(&self.owner(tree, id)?)?;
            matches!(source.form, Form::Model | Form::JsonModel)
                .then(|| source.file())
                .flatten()
        };
        for &id in &patch.removed {
            if !self.sources.contains_key(&id) {
                at_stake.overwritten.extend(model_holding(id));
            }
            for below in tree.subtree(id) {
                let file = self.sources.get(&below).and_then(|source| source.file());
                at_stake.deleted.extend(file);
            }
        }
        for updated in &patch.updated {
            at_stake.overwritten.extend(model_holding(updated.id));
        }
        for added in &patch.added {
            at_stake.overwritten.extend(model_holding(added.parent));
        }
        at_stake.deleted.sort();
        at_stake.overwritten.sort();
        at_stake.overwritten.dedup();
        at_stake
    }

    pub fn reflect(&mut self, tree: &Tree, applied: &Applied, now: Instant) {
        if applied.is_empty() {
            return;
        }
        for removed in &applied.removed {
            for &id in &removed.ids {
                self.doom(id);
                self.unlink(id);
            }
            self.shrank(tree, removed.parent);
        }
        for &id in &applied.added {
            self.arrived(tree, id);
        }
        for moved in &applied.moved {
            for id in tree.subtree(moved.id) {
                self.doom(id);
            }
            self.shrank(tree, moved.from);
            self.arrived(tree, moved.id);
        }
        for changed in &applied.updated {
            if changed.renamed_from.is_some() {
                self.renamed(tree, changed.id);
            }
            if !changed.properties.is_empty() {
                self.rewrite(tree, changed.id, &changed.properties);
            }
        }
        self.wait(now);
    }

    pub fn restore(&mut self, tree: &Tree, rejected: &[Rejected], now: Instant) {
        for rejected in rejected {
            match rejected {
                Rejected::Set { id, property } => {
                    self.rewrite(tree, *id, &[property.as_str().into()]);
                }
                Rejected::Rename { id } if self.sources.contains_key(id) => {
                    self.rewrite(tree, *id, &[]);
                }
                Rejected::Rename { id } => self.rewrite(tree, *id, &[NAME.into()]),
                Rejected::Removal { id } => {
                    for below in tree.subtree(*id) {
                        if let Some(source) = self.forget(below) {
                            for path in owned(&source) {
                                self.seen.remove(&path);
                            }
                        }
                    }
                    self.arrived(tree, *id);
                }
                Rejected::Move { .. } | Rejected::Addition { .. } | Rejected::Missing { .. } => {
                    continue;
                }
            }
            self.wait(now);
        }
    }

    pub fn next_write(&self) -> Option<Instant> {
        Some((self.queue.last? + QUIET_FOR).min(self.queue.first? + LONGEST_WAIT))
    }

    pub fn write(&mut self, tree: &Tree, revision: Revision) -> Written {
        let mut queue = std::mem::take(&mut self.queue);
        let mut written = Written::default();
        let mut wanted: HashSet<PathBuf> = HashSet::new();
        let mut folders: HashSet<PathBuf> = HashSet::new();
        let mut stale: Vec<Source> = std::mem::take(&mut queue.doomed);

        let mut anchors: Vec<Id> = queue
            .whole
            .iter()
            .copied()
            .filter(|&id| tree.holds(id))
            .collect();
        anchors.sort_unstable();
        let mut outermost: Vec<Id> = anchors
            .iter()
            .copied()
            .filter(|&anchor| {
                !anchors
                    .iter()
                    .any(|&other| other != anchor && tree.is_within(anchor, other))
            })
            .collect();
        outermost.sort_by_cached_key(|&anchor| tree.instance(anchor).map(|it| it.name.clone()));

        for &anchor in &outermost {
            let Some(placed) = self.layout(tree, &queue.renamed).standing(anchor) else {
                written.notes.push(format!(
                    "{} has no folder to be saved in",
                    tree.path(anchor)
                ));
                continue;
            };
            self.respelled(&placed, &mut stale, &mut written);
            let before: Vec<(Id, Source)> = tree
                .subtree(anchor)
                .into_iter()
                .filter_map(|id| Some((id, self.sources.get(&id)?.clone())))
                .collect();
            let in_the_same_file: HashSet<Id> = placed
                .iter()
                .filter(|placed| self.sources.get(&placed.id) == Some(&placed.source))
                .map(|placed| placed.id)
                .collect();
            let was: HashMap<Id, Source> = before.iter().cloned().collect();
            for (id, source) in before {
                self.forget(id);
                stale.push(source);
            }
            for placed in &placed {
                claim(&placed.source, &mut wanted, &mut folders);
                self.record(placed.id, placed.source.clone(), revision);
            }
            for placed in &placed {
                let is_in_the_same_file = in_the_same_file.contains(&placed.id);
                let is_untouched = !queue.touched.contains(&placed.id);
                if is_in_the_same_file && is_untouched {
                    continue;
                }
                let only_its_path_changed = is_untouched && !queue.renamed.contains(&placed.id);
                if only_its_path_changed
                    && let Some(was) = was.get(&placed.id)
                    && self.carry(was, &placed.source, &mut written)
                {
                    continue;
                }
                let edits = queue.edits_alone(placed.id, is_in_the_same_file);
                if !self.put(tree, placed, edits, &mut written)
                    && let Some(was) = was.get(&placed.id)
                {
                    self.forget(placed.id);
                    claim(was, &mut wanted, &mut folders);
                    self.record(placed.id, was.clone(), revision);
                }
            }
        }

        for &id in &queue.alone {
            let covered = outermost
                .iter()
                .any(|&anchor| anchor == id || tree.is_within(id, anchor));
            if covered || !tree.holds(id) {
                continue;
            }
            let Some(source) = self.layout(tree, &queue.renamed).alone(id) else {
                continue;
            };
            let was = self.forget(id);
            let edits = queue.edits_alone(id, was.as_ref() == Some(&source));
            stale.extend(was.clone());
            claim(&source, &mut wanted, &mut folders);
            self.record(id, source.clone(), revision);
            if !self.put(tree, &Placed { id, source }, edits, &mut written)
                && let Some(was) = was
            {
                self.forget(id);
                claim(&was, &mut wanted, &mut folders);
                self.record(id, was, revision);
            }
        }

        while let Some(target) = self.newly_linked.pop() {
            let placed = self.owner(tree, target).and_then(|owner| {
                let source = self.sources.get(&owner)?.clone();
                Some(Placed { id: owner, source })
            });
            if let Some(placed) = placed {
                self.put(tree, &placed, None, &mut written);
            }
        }

        stale.sort_by_key(|source| std::cmp::Reverse(source.path.components().count()));
        for source in &stale {
            for path in owned(source) {
                let ours = !wanted.contains(&path) && self.seen.remove(&path).is_some();
                if ours && patiently(|| fs::remove_file(&path)).is_ok() {
                    written.deleted.push(path);
                }
            }
        }
        for source in &stale {
            if let Some(folder) = source.folder()
                && !folders.contains(folder)
            {
                let _ = fs::remove_dir(folder);
            }
        }
        written
    }

    /// Tells whether an instance belongs in a folder but has no file of its own yet, as a child
    /// Studio provides has until something is written to it.
    pub fn is_unrecorded(&self, tree: &Tree, id: Id) -> bool {
        !self.sources.contains_key(&id)
            && tree
                .parent(id)
                .and_then(|parent| self.sources.get(&parent))
                .is_some_and(|source| source.form == Form::Directory)
    }

    pub(super) fn is_pinned(&self, id: Id) -> bool {
        self.sources.get(&id).is_some_and(|source| {
            source.form == Form::Project || self.named_by_the_project.contains(&source.path)
        })
    }

    fn is_json(&self, id: Id) -> bool {
        self.sources
            .get(&id)
            .is_some_and(|source| source.form == Form::Json)
    }

    fn takes_children(&self, tree: &Tree, id: Id) -> bool {
        if tree.is_open(id) {
            return false;
        }
        match self.sources.get(&id) {
            Some(source) if matches!(source.form, Form::Project | Form::Json) => false,
            Some(source) if self.named_by_the_project.contains(&source.path) => {
                source.folder().is_some() || matches!(source.form, Form::Model | Form::JsonModel)
            }
            _ => true,
        }
    }

    fn layout<'a>(&'a self, tree: &'a Tree, renamed: &'a HashSet<Id>) -> Layout<'a> {
        Layout {
            tree,
            recorded: &self.sources,
            named_by_the_project: &self.named_by_the_project,
            renamed,
            project: self.project,
        }
    }

    /// The id a link to an instance carries: the one it has, or else one made from where the
    /// instance stands, numbered past any other instance already holding it.
    fn link_for(&mut self, tree: &Tree, target: Id) -> String {
        if let Some(link) = self.link_of.get(&target) {
            return link.clone();
        }
        let standing = standing_of(tree, target);
        let link = (0..)
            .map(|number| link_made_from(&standing, number))
            .find(|link| !self.linked.contains_key(link))
            .unwrap_or_default();
        self.link(target, link.clone());
        self.newly_linked.push(target);
        link
    }

    fn wait(&mut self, now: Instant) {
        self.queue.first.get_or_insert(now);
        self.queue.last = Some(now);
    }

    fn doom(&mut self, id: Id) {
        self.in_step_at.remove(&id);
        if let Some(source) = self.forget(id) {
            self.queue.doomed.push(source);
        }
    }

    fn rewrite(&mut self, tree: &Tree, id: Id, properties: &[Ustr]) {
        if self.is_unrecorded(tree, id) {
            self.arrived(tree, id);
            return;
        }
        if let Some(owner) = self.owner(tree, id) {
            self.queue.touched.insert(owner);
            self.queue.alone.insert(owner);
            self.queue
                .set
                .entry(owner)
                .or_default()
                .extend(properties.iter().map(|&property| Edited { id, property }));
        }
    }

    fn renamed(&mut self, tree: &Tree, id: Id) {
        if self.sources.contains_key(&id) {
            self.queue.renamed.insert(id);
            self.queue.touched.insert(id);
            self.queue.set.entry(id).or_default().push(Edited {
                id,
                property: NAME.into(),
            });
            self.arrived(tree, id);
        } else {
            self.rewrite(tree, id, &[NAME.into()]);
        }
    }

    fn shrank(&mut self, tree: &Tree, parent: Id) {
        match self.sources.get(&parent).map(|source| source.form) {
            Some(Form::Project) => {}
            Some(Form::Directory) => {
                self.queue.alone.insert(parent);
            }
            _ => self.reshaped(tree, parent),
        }
    }

    fn arrived(&mut self, tree: &Tree, id: Id) {
        let Some(parent) = tree.parent(id) else {
            return;
        };
        match self.sources.get(&parent).map(|source| source.form) {
            Some(Form::Project) => {
                self.queue.whole.insert(id);
            }
            Some(Form::Directory) => {
                self.queue.whole.insert(id);
                self.queue.alone.insert(parent);
            }
            _ => self.reshaped(tree, parent),
        }
    }

    fn reshaped(&mut self, tree: &Tree, id: Id) {
        if let Some(owner) = self.owner(tree, id) {
            self.queue.touched.insert(owner);
            self.queue.reshaped.insert(owner);
        }
        let anchor = self.anchor(tree, id);
        self.queue.whole.insert(anchor);
    }

    fn owner(&self, tree: &Tree, id: Id) -> Option<Id> {
        let mut at = id;
        while !self.sources.contains_key(&at) {
            at = tree.parent(at)?;
        }
        Some(at)
    }

    fn anchor(&self, tree: &Tree, id: Id) -> Id {
        let mut at = id;
        loop {
            if self.is_pinned(at) {
                return at;
            }
            let Some(parent) = tree.parent(at) else {
                return at;
            };
            match self.sources.get(&parent).map(|source| source.form) {
                Some(Form::Directory | Form::Project) => return at,
                _ => at = parent,
            }
        }
    }

    fn respelled(&mut self, placed: &[Placed], stale: &mut [Source], written: &mut Written) {
        for placed in placed {
            let Some(recorded) = self.sources.get(&placed.id).cloned() else {
                continue;
            };
            let is_a_file = recorded.folder().is_none() && placed.source.folder().is_none();
            let beside = is_a_file.then(|| (recorded.meta(), placed.source.meta()));
            self.respell(&recorded.path, &placed.source.path, stale, written);
            if let Some((old, new)) = beside {
                self.respell(&old, &new, stale, written);
            }
        }
    }

    fn respell(&mut self, old: &Path, new: &Path, stale: &mut [Source], written: &mut Written) {
        if old == new || !is_one_entry(old, new) || patiently(|| fs::rename(old, new)).is_err() {
            return;
        }
        let moved = |path: &Path| {
            let below = path.strip_prefix(old).ok()?;
            Some(if below.as_os_str().is_empty() {
                new.to_path_buf()
            } else {
                new.join(below)
            })
        };
        self.seen = std::mem::take(&mut self.seen)
            .into_iter()
            .map(|(path, hash)| (moved(&path).unwrap_or(path), hash))
            .collect();
        self.by_path = std::mem::take(&mut self.by_path)
            .into_iter()
            .map(|(path, id)| (moved(&path).unwrap_or(path), id))
            .collect();
        for source in self.sources.values_mut().chain(stale.iter_mut()) {
            if let Some(path) = moved(&source.path) {
                source.path = path;
            }
        }
        for (path, _) in &mut self.lost {
            if let Some(moved) = moved(path) {
                *path = moved;
            }
        }
        written.respelled.push(new.to_path_buf());
    }

    /// Moves the files of an instance whose only change is where its files go, so that a model
    /// keeps what this tether cannot read. Moves nothing, and answers false, unless every file
    /// it owns is tether's and has somewhere free to go.
    fn carry(&mut self, was: &Source, now: &Source, written: &mut Written) -> bool {
        if was.form != now.form || was.init != now.init || was.path == now.path {
            return false;
        }
        let moves: Vec<(PathBuf, PathBuf)> = owned(was)
            .into_iter()
            .zip(owned(now))
            .filter(|(from, _)| from.exists())
            .collect();
        let movable = moves
            .iter()
            .all(|(from, to)| self.seen.contains_key(from) && !to.exists());
        if moves.is_empty() || !movable {
            return false;
        }
        for (from, to) in moves {
            let moved = to
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| patiently(|| fs::rename(&from, &to)));
            if let Err(error) = moved {
                written.notes.push(format!("{}: {error}", to.display()));
                continue;
            }
            if let Some(hash) = self.seen.remove(&from) {
                self.seen.insert(to.clone(), hash);
            }
            for (path, _) in &mut self.lost {
                if *path == from {
                    *path = to.clone();
                }
            }
            written.deleted.push(from);
            written.written.push(to);
        }
        true
    }

    /// Writes an instance's files, and answers false when a file tether does not know stands in
    /// the way, so that the instance can keep the files it had.
    fn put(
        &mut self,
        tree: &Tree,
        placed: &Placed,
        edits: Option<&[Edited]>,
        written: &mut Written,
    ) -> bool {
        let wanted = match self.wanted(tree, placed, edits, &mut written.notes) {
            Ok(wanted) => wanted,
            Err(problem) => {
                written
                    .notes
                    .push(format!("{}: {problem}", placed.source.path.display()));
                return true;
            }
        };
        let mut is_unblocked = true;
        for (path, bytes) in wanted {
            let Some(bytes) = bytes else {
                if self.seen.remove(&path).is_some() && patiently(|| fs::remove_file(&path)).is_ok()
                {
                    written.deleted.push(path);
                }
                continue;
            };
            let now = hash(&bytes);
            let known = self.seen.get(&path).copied();
            let exists = path.exists();
            if exists && known == Some(now) {
                continue;
            }
            if exists && known.is_none() {
                if file_name(&path) != KEPT_EMPTY {
                    written.notes.push(format!(
                        "{} is not a file tether reads, so it was left as it is",
                        path.display()
                    ));
                    is_unblocked = false;
                }
                continue;
            }
            let made = path
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| patiently(|| fs::write(&path, &bytes)));
            match made {
                Ok(()) => {
                    self.seen.insert(path.clone(), now);
                    written.written.push(path);
                }
                Err(error) => written.notes.push(format!("{}: {error}", path.display())),
            }
        }
        is_unblocked
    }

    fn wanted(
        &mut self,
        tree: &Tree,
        placed: &Placed,
        edits: Option<&[Edited]>,
        notes: &mut Vec<String>,
    ) -> Result<Wanted, String> {
        let source = &placed.source;
        let Some(instance) = tree.instance(placed.id) else {
            return Ok(Vec::new());
        };
        let class = instance.class.as_str();
        let name = instance.name.as_str();
        let pinned = self.named_by_the_project.contains(&source.path);
        let node = pinned
            .then(|| read::rooted_at(&self.project.name, &self.project.tree, &source.path))
            .flatten()
            .map(|rooted| rooted.node);
        let stem = stem_of(source);
        let mut left_out: Vec<&str> = Vec::new();
        if let Some(node) = node {
            left_out.extend(
                node.properties
                    .keys()
                    .map(|property| reflection::canonical_name(class, property)),
            );
            if !node.attributes.is_empty() {
                left_out.push(ATTRIBUTES);
            }
        }
        let name_in_meta = (!pinned && stem != name).then_some(name);
        let attributes_key: Ustr = ATTRIBUTES.into();
        let marked_attributes = self
            .link_of
            .get(&placed.id)
            .map(|link| links::marked(instance.properties.get(&attributes_key), link));
        let kept_in_meta: Vec<(&Ustr, &Variant)> = instance
            .properties
            .iter()
            .filter(|(property, _)| marked_attributes.is_none() || **property != attributes_key)
            .chain(
                marked_attributes
                    .as_ref()
                    .map(|marked| (&attributes_key, marked)),
            )
            .collect();
        let opened_here =
            tree.is_open(placed.id) && node.is_none_or(|node| node.ignore_unknown != Some(true));

        match source.form {
            Form::Project => Ok(Vec::new()),
            Form::Directory => {
                let class_is_given =
                    class == FOLDER || node.is_some_and(|node| node.class_name.is_some());
                let meta = meta::written(
                    &meta::Kept {
                        class,
                        name: name_in_meta,
                        class_name: (!class_is_given).then_some(class),
                        ignore_unknown: opened_here,
                        left_out: &left_out,
                    },
                    kept_in_meta.iter().copied(),
                );
                let keeps_empty = meta.is_none() && instance.children().is_empty();
                Ok(vec![
                    (source.meta(), meta),
                    (source.path.join(KEPT_EMPTY), keeps_empty.then(Vec::new)),
                ])
            }
            Form::Script(kind) => {
                let file = source.file().ok_or("a script without a file")?;
                let text_in_studio = match instance.properties.get(&SOURCE.into()) {
                    Some(Variant::String(text)) => text.as_str(),
                    _ => "",
                };
                let implied = kind
                    .run_context(self.project.emit_legacy_scripts)
                    .and_then(|context| reflection::enum_item(RUN_CONTEXT, context));
                let actual = match instance.properties.get(&RUN_CONTEXT.into()) {
                    Some(Variant::Enum(item)) => Some(item.to_u32()),
                    _ => None,
                };
                left_out.push(SOURCE);
                if implied == actual {
                    left_out.push(RUN_CONTEXT);
                }
                let meta = meta::written(
                    &meta::Kept {
                        class,
                        name: name_in_meta,
                        class_name: None,
                        ignore_unknown: opened_here,
                        left_out: &left_out,
                    },
                    kept_in_meta.iter().copied(),
                );
                let aliases = self.aliases.in_game(&file, |folder| {
                    requires::game_path(tree.names_below_root(*self.by_path.get(folder)?))
                })?;
                let text_with_aliases = requires::with_aliases(text_in_studio, &aliases);
                let text = text_with_aliases.as_deref().unwrap_or(text_in_studio);
                let existing = fs::read(&file).ok();
                let bytes = script::written(text, existing.as_deref());
                Ok(vec![(file, Some(bytes)), (source.meta(), meta)])
            }
            Form::Json => {
                left_out.push(SOURCE);
                let meta = meta::written(
                    &meta::Kept {
                        class,
                        name: name_in_meta,
                        class_name: None,
                        ignore_unknown: opened_here,
                        left_out: &left_out,
                    },
                    kept_in_meta.iter().copied(),
                );
                Ok(vec![(source.meta(), meta)])
            }
            Form::Text => {
                let file = source.file().ok_or("a text file without a path")?;
                let value = match instance.properties.get(&text::VALUE.into()) {
                    Some(Variant::String(value)) => value.as_str(),
                    _ => "",
                };
                left_out.push(text::VALUE);
                let meta = meta::written(
                    &meta::Kept {
                        class,
                        name: name_in_meta,
                        class_name: None,
                        ignore_unknown: opened_here,
                        left_out: &left_out,
                    },
                    kept_in_meta.iter().copied(),
                );
                let existing = fs::read(&file).ok();
                let bytes = script::written(value, existing.as_deref());
                Ok(vec![(file, Some(bytes)), (source.meta(), meta)])
            }
            Form::Model => {
                let file = source.file().ok_or("a model without a file")?;
                let held = if source.init.is_some() {
                    vec![placed.id]
                } else {
                    tree.subtree(placed.id)
                };
                let mut dropped: Vec<String> = held
                    .iter()
                    .flat_map(|&id| {
                        let class = tree.instance(id).map(|instance| instance.class);
                        tree.unknown(id).iter().map(move |property| {
                            format!("{}.{property}", class.unwrap_or_default())
                        })
                    })
                    .collect();
                dropped.sort();
                dropped.dedup();
                let meta = source.init.is_some().then(|| {
                    let meta = meta::written(
                        &meta::Kept {
                            class,
                            name: None,
                            class_name: None,
                            ignore_unknown: opened_here,
                            left_out: &[],
                        },
                        std::iter::empty(),
                    );
                    (source.meta(), meta)
                });
                let leaving = leaving(tree, &held);
                let marks = self.marks(&held);
                let is_linked = !leaving.is_empty() || !marks.is_empty();

                if !dropped.is_empty() {
                    let in_place = match edits {
                        Some(_) if is_linked => {
                            Err("it holds references to instances in other files".to_string())
                        }
                        Some(edits) => in_place(tree, placed.id, &file, edits),
                        None => {
                            Err("its instances were added, removed, moved or renamed".to_string())
                        }
                    };
                    match in_place {
                        Ok(bytes) => {
                            return Ok(std::iter::once((file, Some(bytes))).chain(meta).collect());
                        }
                        Err(why) => {
                            notes.push(format!(
                                "{} was rewritten without {}, which this tether cannot read ({why}). Update tether, then save the model from Studio again.",
                                file.display(),
                                dropped.join(", ")
                            ));
                            self.lost.retain(|(path, _)| *path != file);
                        }
                    }
                }
                let referent = tree
                    .referent(placed.id)
                    .ok_or("an instance left the tree")?;
                let bytes = if !is_linked && source.init.is_none() {
                    model::written(tree.dom(), referent)?
                } else {
                    let copy =
                        self.linked_copy(tree, placed.id, source.init.is_some(), leaving, marks)?;
                    model::written(&copy.dom, copy.root)?
                };
                Ok(std::iter::once((file, Some(bytes))).chain(meta).collect())
            }
            Form::JsonModel => {
                let file = source.file().ok_or("a model without a file")?;
                let held = tree.subtree(placed.id);
                let leaving = leaving(tree, &held);
                let marks = self.marks(&held);
                let copy = self.linked_copy(tree, placed.id, false, leaving, marks)?;
                let kept: HashMap<Ref, String> = held
                    .iter()
                    .zip(&copy.order)
                    .filter_map(|(id, &copied)| Some((copied, self.ids.get(id)?.clone())))
                    .collect();
                let model = json_model::written(&copy.dom, copy.root, &stem, &kept)?;
                let held_as: HashMap<Ref, Id> = copy
                    .order
                    .iter()
                    .copied()
                    .zip(held.iter().copied())
                    .collect();
                for id in &held {
                    self.ids.remove(id);
                }
                for (copied, given) in model.ids {
                    if let Some(&id) = held_as.get(&copied) {
                        self.ids.insert(id, given);
                    }
                }
                Ok(vec![(file, Some(model.bytes))])
            }
        }
    }

    /// The link of each instance a file holds that another file's reference points at.
    fn marks(&self, held: &[Id]) -> Vec<(usize, String)> {
        held.iter()
            .enumerate()
            .filter_map(|(index, id)| Some((index, self.link_of.get(id)?.clone())))
            .collect()
    }

    /// A copy of the instances a file holds, the root alone when the file holds only the root,
    /// with each reference that leaves them and each mark written as a link attribute.
    fn linked_copy(
        &mut self,
        tree: &Tree,
        root: Id,
        alone: bool,
        leaving: Vec<Leaving>,
        marks: Vec<(usize, String)>,
    ) -> Result<LinkedCopy, String> {
        let instance = tree.instance(root).ok_or("an instance left the tree")?;
        let referent = tree.referent(root).ok_or("an instance left the tree")?;
        let mut dom = WeakDom::new(InstanceBuilder::new(FOLDER));
        let copied = if alone {
            let holder = dom.root_ref();
            dom.insert(
                holder,
                InstanceBuilder::new(instance.class)
                    .with_name(instance.name.as_str())
                    .with_properties(
                        instance
                            .properties
                            .iter()
                            .map(|(property, value)| (*property, value.clone())),
                    ),
            )
        } else {
            *tree
                .dom()
                .clone_multiple_into_external(&[referent], &mut dom)
                .first()
                .ok_or("a model could not be copied")?
        };
        let order = in_order(&dom, copied);
        for leaving in leaving {
            let link = self.link_for(tree, leaving.target);
            if let Some(copied) = order
                .get(leaving.index)
                .and_then(|&node| dom.get_by_ref_mut(node))
            {
                links::point(copied, leaving.property, &link);
            }
        }
        for (index, link) in marks {
            if let Some(copied) = order.get(index).and_then(|&node| dom.get_by_ref_mut(node)) {
                links::mark(copied, &link);
            }
        }
        Ok(LinkedCopy {
            dom,
            root: copied,
            order,
        })
    }
}

struct LinkedCopy {
    dom: WeakDom,
    root: Ref,
    order: Vec<Ref>,
}

/// Each reference from an instance a file holds to an instance the file does not hold.
fn leaving(tree: &Tree, held: &[Id]) -> Vec<Leaving> {
    let within: HashSet<Id> = held.iter().copied().collect();
    let mut leaving = Vec::new();
    for (index, &id) in held.iter().enumerate() {
        let properties = tree.instance(id).map(|instance| &instance.properties);
        for (property, value) in properties.into_iter().flatten() {
            if let Variant::Ref(pointed) = value
                && let Some(target) = tree.id_of(*pointed)
                && !within.contains(&target)
            {
                leaving.push(Leaving {
                    index,
                    property: *property,
                    target,
                });
            }
        }
    }
    leaving
}

struct Leaving {
    index: usize,
    property: Ustr,
    target: Id,
}

/// Runs one step on a file, trying it again for a moment while another program holds the file.
// On Windows an editor, antivirus or the search indexer opening a file makes a write, rename or
// deletion of it fail for a moment.
fn patiently<T>(mut step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut wait = FIRST_WAIT_FOR_A_HELD_FILE;
    loop {
        match step() {
            Err(error) if is_held(&error) && wait <= LONGEST_WAIT_FOR_A_HELD_FILE => {
                thread::sleep(wait);
                wait *= 2;
            }
            done => return done,
        }
    }
}

/// Tells whether a failed step failed because another program holds the file.
fn is_held(error: &io::Error) -> bool {
    let held_on_windows = cfg!(windows)
        && matches!(
            error.raw_os_error(),
            Some(SHARING_VIOLATION_ON_WINDOWS | LOCK_VIOLATION_ON_WINDOWS)
        );
    held_on_windows
        || matches!(
            error.kind(),
            io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy
        )
}

/// Where an instance stands below the root: each name on the way down, with its place among
/// siblings of that name.
fn standing_of(tree: &Tree, id: Id) -> Vec<(String, usize)> {
    let mut standing: Vec<(String, usize)> = std::iter::successors(Some(id), |&at| tree.parent(at))
        .filter(|&at| Some(at) != tree.root())
        .filter_map(|at| {
            let name = tree.instance(at)?.name.clone();
            let place = tree.parent(at).map_or(0, |parent| {
                tree.children(parent)
                    .into_iter()
                    .filter(|&sibling| {
                        tree.instance(sibling)
                            .is_some_and(|instance| instance.name == name)
                    })
                    .position(|sibling| sibling == at)
                    .unwrap_or(0)
            });
            Some((name, place))
        })
        .collect();
    standing.reverse();
    standing
}

/// A link id made from where its instance stands, so that unpacking one place always gives the
/// same ids. `number` tells apart instances that stood in one place at different times.
fn link_made_from(standing: &[(String, usize)], number: usize) -> String {
    let mut hasher = Sha1::new();
    for (name, place) in standing {
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(place.to_string());
        hasher.update([0]);
    }
    hasher.update(number.to_string());
    hasher.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn in_order(dom: &WeakDom, root: Ref) -> Vec<Ref> {
    let mut found = Vec::new();
    let mut waiting = vec![root];
    while let Some(next) = waiting.pop() {
        found.push(next);
        if let Some(instance) = dom.get_by_ref(next) {
            waiting.extend(instance.children().iter().rev());
        }
    }
    found
}

impl Queue {
    fn edits_alone(&self, id: Id, is_in_the_same_file: bool) -> Option<&[Edited]> {
        (is_in_the_same_file && !self.reshaped.contains(&id))
            .then(|| self.set.get(&id).map_or(&[][..], Vec::as_slice))
    }
}

fn in_place(tree: &Tree, model: Id, file: &Path, edits: &[Edited]) -> Result<Vec<u8>, String> {
    let original = fs::read(file).map_err(|error| error.to_string())?;
    let edits: Vec<patch::Edit> = edits
        .iter()
        .map(|edited| {
            let instance = tree
                .instance(edited.id)
                .ok_or("an edited instance left the tree")?;
            let value = if edited.property == NAME {
                Variant::String(instance.name.clone())
            } else {
                instance
                    .properties
                    .get(&edited.property)
                    .or_else(|| reflection::default_of(&instance.class, &edited.property))
                    .cloned()
                    .ok_or_else(|| format!("{} was cleared and has no default", edited.property))?
            };
            let mut at = Vec::new();
            let mut node = edited.id;
            while node != model {
                let parent = tree
                    .parent(node)
                    .ok_or("an edited instance left the model")?;
                let index = tree
                    .children(parent)
                    .iter()
                    .position(|&child| child == node)
                    .ok_or("an edited instance left the model")?;
                at.push(index);
                node = parent;
            }
            at.reverse();
            Ok(patch::Edit {
                at,
                property: edited.property.to_string(),
                value,
            })
        })
        .collect::<Result<_, String>>()?;
    patch::patched(&original, &edits)
}

fn is_one_entry(spelled: &Path, respelled: &Path) -> bool {
    matches!(
        (fs::canonicalize(spelled), fs::canonicalize(respelled)),
        (Ok(spelled), Ok(respelled)) if spelled == respelled
    )
}

fn owned(source: &Source) -> Vec<PathBuf> {
    if source.form == Form::Project {
        return Vec::new();
    }
    let mut paths: Vec<PathBuf> = source.file().into_iter().collect();
    paths.push(source.meta());
    paths.extend(source.folder().map(|folder| folder.join(KEPT_EMPTY)));
    paths
}

fn claim(source: &Source, wanted: &mut HashSet<PathBuf>, folders: &mut HashSet<PathBuf>) {
    wanted.extend(owned(source));
    folders.extend(source.folder().map(PathBuf::from));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::slashed;

    #[test]
    fn a_step_on_a_held_file_is_tried_again_until_it_succeeds() {
        let mut tries = 0;
        let done = patiently(|| {
            tries += 1;
            if tries < 3 {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            } else {
                Ok(tries)
            }
        });

        assert_eq!(done.unwrap(), 3);
    }

    #[test]
    fn a_step_that_fails_for_another_reason_is_not_tried_again() {
        let mut tries = 0;
        let done: io::Result<()> = patiently(|| {
            tries += 1;
            Err(io::Error::from(io::ErrorKind::NotFound))
        });

        assert!(done.is_err());
        assert_eq!(tries, 1);
    }

    #[test]
    fn a_file_held_for_too_long_fails_after_about_a_second() {
        let started = Instant::now();
        let done: io::Result<()> =
            patiently(|| Err(io::Error::from(io::ErrorKind::PermissionDenied)));

        assert!(done.is_err());
        assert!(started.elapsed() < Duration::from_secs(2));
    }
    use crate::core::compare::compare;
    use crate::core::journal::Origin;
    use crate::core::tree::tests::named;
    use crate::core::tree::{Added, Set, Updated};
    use crate::files::read::tests::{laid_out, model, project};
    use crate::files::tests::{PROJECT, SHARED, Synced, started};
    use crate::project::Project;
    use tempfile::TempDir;

    fn fixture() -> TempDir {
        laid_out(&[
            ("src/Maths.luau", b"return 1\n"),
            ("src/Things/Deep.luau", b"return 2\n"),
            (
                "src/Car.rbxm",
                &model(
                    InstanceBuilder::new("Model").with_name("Car").with_child(
                        InstanceBuilder::new("Part")
                            .with_name("Wheel")
                            .with_property("Anchored", true),
                    ),
                ),
            ),
        ])
    }

    fn from_studio(synced: &mut Synced, mut patch: Patch, mut fragment: Fragment) -> Written {
        synced
            .files
            .fitted(&synced.core.tree, &mut patch, &fragment);
        let revision = synced.core.journal.revision();
        let accepted = synced
            .core
            .accept(Origin::Client(1), revision, patch, &mut fragment);
        synced
            .files
            .reflect(&synced.core.tree, &accepted.applied, Instant::now());
        synced
            .files
            .write(&synced.core.tree, synced.core.journal.revision())
    }

    fn set(id: Id, property: &str, value: Variant) -> Patch {
        Patch {
            updated: vec![Updated {
                properties: vec![Set {
                    property: property.into(),
                    value: Some(value),
                }],
                ..Updated::of(id)
            }],
            ..Patch::default()
        }
    }

    fn added(synced: &mut Synced, parent: &str, root: InstanceBuilder) -> Written {
        let fragment = Fragment::of(root);
        let patch = Patch {
            added: vec![Added {
                parent: named(&synced.core.tree, parent),
                root: fragment.roots()[0],
            }],
            ..Patch::default()
        };
        from_studio(synced, patch, fragment)
    }

    fn removed(synced: &mut Synced, path: &str) -> Written {
        let patch = Patch {
            removed: vec![named(&synced.core.tree, path)],
            ..Patch::default()
        };
        from_studio(synced, patch, Fragment::empty())
    }

    fn renamed(synced: &mut Synced, path: &str, name: &str) -> Written {
        let patch = Patch {
            updated: vec![Updated {
                name: Some(name.to_string()),
                ..Updated::of(named(&synced.core.tree, path))
            }],
            ..Patch::default()
        };
        from_studio(synced, patch, Fragment::empty())
    }

    fn within(project: &Project, paths: &[PathBuf]) -> Vec<String> {
        let mut names: Vec<String> = paths
            .iter()
            .map(|path| slashed(path.strip_prefix(&project.folder).unwrap()))
            .collect();
        names.sort();
        names
    }

    fn on_disk(folder: &TempDir) -> Vec<String> {
        fn walk(at: &std::path::Path, root: &std::path::Path, found: &mut Vec<String>) {
            for entry in fs::read_dir(at).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, root, found);
                } else {
                    found.push(slashed(path.strip_prefix(root).unwrap()));
                }
            }
        }
        let mut found = Vec::new();
        walk(&folder.path().join("src"), folder.path(), &mut found);
        found.sort();
        found
    }

    fn assert_the_files_read_back_as_the_tree(synced: &Synced, project: &Project) {
        let mut fresh = Files::new(project);
        let change = fresh.first().unwrap();
        let tree = &synced.core.tree;
        let difference = compare(
            tree,
            tree.root().unwrap(),
            &change.fragment,
            change.fragment.roots()[0],
        );
        let differing: Vec<String> = difference
            .differing
            .iter()
            .map(|differing| format!("{} {:?}", tree.path(differing.id), differing.properties))
            .collect();
        let missing: Vec<String> = difference.missing.iter().map(|&id| tree.path(id)).collect();
        assert!(
            difference.is_empty(),
            "differing {differing:?}, missing {missing:?}, extra {}",
            difference.extra.len()
        );
    }

    #[test]
    fn new_source_from_studio_is_written_to_the_script_file_alone() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let maths = named(&synced.core.tree, &format!("{SHARED}.Maths"));

        let written = from_studio(
            &mut synced,
            set(maths, "Source", Variant::String("return 5\n".to_string())),
            Fragment::empty(),
        );

        assert_eq!(within(&project, &written.written), ["src/Maths.luau"]);
        assert_eq!(written.deleted, Vec::<PathBuf>::new());
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Maths.luau")).unwrap(),
            "return 5\n"
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn what_tether_wrote_is_not_read_as_a_change() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let maths = named(&synced.core.tree, &format!("{SHARED}.Maths"));
        from_studio(
            &mut synced,
            set(maths, "Source", Variant::String("return 5\n".to_string())),
            Fragment::empty(),
        );

        let applied = synced.touch(&folder, &["src/Maths.luau"]);

        assert!(applied.is_empty());
    }

    #[test]
    fn a_new_folder_from_studio_becomes_a_directory_of_files() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        let written = added(
            &mut synced,
            SHARED,
            InstanceBuilder::new("Folder")
                .with_name("Tools")
                .with_child(
                    InstanceBuilder::new("Script")
                        .with_name("Run")
                        .with_property("Source", "print(1)\n")
                        .with_property("Disabled", true),
                )
                .with_child(InstanceBuilder::new("Part").with_name("Brick"))
                .with_child(InstanceBuilder::new("Folder").with_name("Empty")),
        );

        assert_eq!(
            within(&project, &written.written),
            [
                "src/Tools/Brick.model.json",
                "src/Tools/Empty/.gitkeep",
                "src/Tools/Run.meta.json",
                "src/Tools/Run.server.luau",
            ]
        );
        assert_eq!(written.notes, Vec::<String>::new());
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn removing_an_instance_deletes_its_files_and_nothing_else() {
        let folder = fixture();
        fs::write(folder.path().join("src/Things/notes.md"), "mine").unwrap();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        let written = removed(&mut synced, &format!("{SHARED}.Things"));

        assert_eq!(within(&project, &written.deleted), ["src/Things/Deep.luau"]);
        assert_eq!(
            on_disk(&folder),
            ["src/Car.rbxm", "src/Maths.luau", "src/Things/notes.md"]
        );
        removed(&mut synced, &format!("{SHARED}.Car"));
        assert_eq!(on_disk(&folder), ["src/Maths.luau", "src/Things/notes.md"]);
    }

    #[test]
    fn removing_an_empty_folder_read_from_disk_deletes_it() {
        let folder = fixture();
        fs::create_dir(folder.path().join("src/Empty")).unwrap();
        fs::write(folder.path().join("src/Empty/.gitkeep"), "").unwrap();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        let written = removed(&mut synced, &format!("{SHARED}.Empty"));

        assert_eq!(within(&project, &written.deleted), ["src/Empty/.gitkeep"]);
        assert!(!folder.path().join("src/Empty").exists());
    }

    #[test]
    fn renaming_an_instance_renames_its_files() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        renamed(&mut synced, &format!("{SHARED}.Things"), "Stuff");
        renamed(&mut synced, &format!("{SHARED}.Maths"), "Sums?");

        assert_eq!(
            on_disk(&folder),
            [
                "src/Car.rbxm",
                "src/Stuff/Deep.luau",
                "src/Sums_.luau",
                "src/Sums_.meta.json"
            ]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_rename_to_a_name_with_the_same_file_name_reaches_the_meta_file() {
        let folder = laid_out(&[
            ("src/a_b.luau", b"return 1\n"),
            ("src/a_b.meta.json", br#"{ "name": "a/b" }"#),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        renamed(&mut synced, &format!("{SHARED}.a/b"), "a?b");

        let meta = fs::read_to_string(folder.path().join("src/a_b.meta.json")).unwrap();
        assert!(meta.contains("a?b"), "{meta}");
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_rename_that_only_changes_case_renames_the_files() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        renamed(&mut synced, &format!("{SHARED}.Maths"), "maths");
        renamed(&mut synced, &format!("{SHARED}.Things"), "things");
        renamed(&mut synced, &format!("{SHARED}.Car"), "car");

        assert_eq!(
            on_disk(&folder),
            [
                "src/car.model.json",
                "src/maths.luau",
                "src/things/Deep.luau"
            ]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
        let read_as_changes = synced.touch(
            &folder,
            &[
                "src/Maths.luau",
                "src/maths.luau",
                "src/Things",
                "src/things",
                "src/Car.model.json",
                "src/car.model.json",
            ],
        );
        assert!(read_as_changes.is_empty());
    }

    #[test]
    fn a_rename_that_only_changes_case_reaches_a_name_the_file_name_cannot_hold() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        renamed(&mut synced, &format!("{SHARED}.Maths"), "Sums?");
        renamed(&mut synced, &format!("{SHARED}.Car"), "Car?");

        renamed(&mut synced, &format!("{SHARED}.Sums?"), "sums?");
        renamed(&mut synced, &format!("{SHARED}.Car?"), "car?");

        assert_eq!(
            on_disk(&folder),
            [
                "src/Things/Deep.luau",
                "src/car_.model.json",
                "src/sums_.luau",
                "src/sums_.meta.json"
            ]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_folder_read_from_init_lua_is_written_as_init_luau() {
        let folder = laid_out(&[
            ("src/init.lua", b"return 1\n"),
            ("src/Lib/init.lua", b"return 2\n"),
            ("src/Lib/Child.luau", b"return 3\n"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let shared = named(&synced.core.tree, SHARED);
        let lib = named(&synced.core.tree, &format!("{SHARED}.Lib"));
        assert_eq!(
            within(&project, &synced.files.paths(shared)),
            ["src/init.lua"]
        );
        assert_eq!(
            within(&project, &synced.files.paths(lib)),
            ["src/Lib/init.lua"]
        );

        for id in [shared, lib] {
            from_studio(
                &mut synced,
                set(id, "Source", Variant::String("return 4\n".to_string())),
                Fragment::empty(),
            );
        }

        assert_eq!(
            on_disk(&folder),
            ["src/Lib/Child.luau", "src/Lib/init.luau", "src/init.luau"]
        );
        assert_eq!(
            within(&project, &synced.files.paths(lib)),
            ["src/Lib/init.luau"]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_script_with_a_child_becomes_a_directory_and_a_file_again_without_it() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        added(
            &mut synced,
            &format!("{SHARED}.Maths"),
            InstanceBuilder::new("ModuleScript").with_name("Inner"),
        );

        assert_eq!(
            on_disk(&folder),
            [
                "src/Car.rbxm",
                "src/Maths/Inner.luau",
                "src/Maths/init.luau",
                "src/Things/Deep.luau"
            ]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);

        removed(&mut synced, &format!("{SHARED}.Maths.Inner"));

        assert_eq!(
            on_disk(&folder),
            ["src/Car.rbxm", "src/Maths.luau", "src/Things/Deep.luau"]
        );
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Maths.luau")).unwrap(),
            "return 1\n"
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_model_that_gains_a_script_becomes_a_directory_around_it() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        added(
            &mut synced,
            &format!("{SHARED}.Car.Wheel"),
            InstanceBuilder::new("Script")
                .with_name("Spin")
                .with_property("Source", "print(2)\n"),
        );

        assert_eq!(
            on_disk(&folder),
            [
                "src/Car/Wheel/Spin.server.luau",
                "src/Car/Wheel/init.rbxm",
                "src/Car/init.rbxm",
                "src/Maths.luau",
                "src/Things/Deep.luau"
            ]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);

        removed(&mut synced, &format!("{SHARED}.Car.Wheel.Spin"));

        assert_eq!(
            on_disk(&folder),
            [
                "src/Car.model.json",
                "src/Maths.luau",
                "src/Things/Deep.luau"
            ]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_model_the_models_rule_names_stays_one_file_when_it_gains_a_script() {
        let folder = fixture();
        let project = project(
            &folder,
            r#"{
                "name": "game",
                "syncbackRules": { "models": ["ReplicatedStorage/Shared/Car"] },
                "tree": {
                    "$className": "DataModel",
                    "ReplicatedStorage": { "Shared": { "$path": "src" } }
                }
            }"#,
        );
        let mut synced = started(&project);

        added(
            &mut synced,
            &format!("{SHARED}.Car.Wheel"),
            InstanceBuilder::new("Script")
                .with_name("Spin")
                .with_property("Source", "print(2)\n"),
        );

        assert_eq!(
            on_disk(&folder),
            ["src/Car.rbxm", "src/Maths.luau", "src/Things/Deep.luau"]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
        let spin = named(&synced.core.tree, &format!("{SHARED}.Car.Wheel.Spin"));

        from_studio(
            &mut synced,
            set(spin, "Source", Variant::String("print(3)\n".to_string())),
            Fragment::empty(),
        );

        assert_eq!(
            on_disk(&folder),
            ["src/Car.rbxm", "src/Maths.luau", "src/Things/Deep.luau"]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn files_laid_out_before_the_models_rule_named_them_become_one_file_at_the_next_layout() {
        let folder = laid_out(&[
            (
                "src/Car/init.rbxm",
                &model(InstanceBuilder::new("Model").with_name("Car")),
            ),
            ("src/Car/Spin.server.luau", b"print(1)\n"),
        ]);
        let project = project(
            &folder,
            r#"{
                "name": "game",
                "syncbackRules": { "models": ["ReplicatedStorage/Shared/Car"] },
                "tree": {
                    "$className": "DataModel",
                    "ReplicatedStorage": { "Shared": { "$path": "src" } }
                }
            }"#,
        );
        let mut synced = started(&project);
        let car = named(&synced.core.tree, &format!("{SHARED}.Car"));

        from_studio(
            &mut synced,
            set(car, "Archivable", Variant::Bool(false)),
            Fragment::empty(),
        );

        assert_eq!(
            on_disk(&folder),
            ["src/Car/Spin.server.luau", "src/Car/init.rbxm"]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);

        added(
            &mut synced,
            &format!("{SHARED}.Car"),
            InstanceBuilder::new("Part").with_name("Wheel"),
        );

        assert_eq!(on_disk(&folder), ["src/Car.rbxm"]);
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_change_inside_a_model_rewrites_its_file() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let wheel = named(&synced.core.tree, &format!("{SHARED}.Car.Wheel"));

        let written = from_studio(
            &mut synced,
            set(wheel, "Anchored", Variant::Bool(false)),
            Fragment::empty(),
        );

        assert_eq!(within(&project, &written.written), ["src/Car.model.json"]);
        assert_the_files_read_back_as_the_tree(&synced, &project);
        added(
            &mut synced,
            &format!("{SHARED}.Car"),
            InstanceBuilder::new("Part").with_name("Door"),
        );
        assert_eq!(
            on_disk(&folder),
            [
                "src/Car.model.json",
                "src/Maths.luau",
                "src/Things/Deep.luau"
            ]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_model_holding_what_tether_cannot_read_keeps_it_through_a_property_change() {
        let car = model(
            InstanceBuilder::new("Model").with_name("Car").with_child(
                InstanceBuilder::new("Part")
                    .with_name("Wheel")
                    .with_property("Anchored", true)
                    .with_property("Transparency", 0.5f32),
            ),
        );
        let from_the_future = crate::binary::tests::retyped(&car, "Part", "Transparency", 0x7f);
        let folder = laid_out(&[("src/Car.rbxm", &from_the_future)]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let wheel = named(&synced.core.tree, &format!("{SHARED}.Car.Wheel"));
        let unreadable = |bytes: &[u8]| {
            let file = crate::binary::chunks::parse(bytes).unwrap();
            file.chunks
                .iter()
                .filter(|chunk| chunk.name == crate::binary::chunks::PROPERTY)
                .map(|chunk| crate::binary::chunks::property(chunk).unwrap())
                .find(|property| property.name == "Transparency")
                .map(|property| property.values.to_vec())
        };

        let written = from_studio(
            &mut synced,
            set(wheel, "Anchored", Variant::Bool(false)),
            Fragment::empty(),
        );

        let kept = fs::read(folder.path().join("src/Car.rbxm")).unwrap();
        assert_eq!(written.notes, Vec::<String>::new());
        assert_eq!(unreadable(&kept), unreadable(&from_the_future));
        assert!(unreadable(&kept).is_some());
        assert_eq!(
            synced.property(&format!("{SHARED}.Car.Wheel"), "Anchored"),
            Some(Variant::Bool(false))
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);

        let rewritten = added(
            &mut synced,
            &format!("{SHARED}.Car"),
            InstanceBuilder::new("Part").with_name("Door"),
        );

        assert_eq!(rewritten.notes.len(), 1);
        assert!(
            rewritten.notes[0].contains("Part.Transparency"),
            "{:?}",
            rewritten.notes
        );
        let after = fs::read(folder.path().join("src/Car.rbxm")).unwrap();
        assert_eq!(unreadable(&after), None);
    }

    #[test]
    fn renaming_a_folder_moves_the_models_below_it_with_what_tether_cannot_read() {
        let car = model(
            InstanceBuilder::new("Model").with_name("Car").with_child(
                InstanceBuilder::new("Part")
                    .with_name("Wheel")
                    .with_property("Transparency", 0.5f32),
            ),
        );
        let from_the_future = crate::binary::tests::retyped(&car, "Part", "Transparency", 0x7f);
        let folder = laid_out(&[
            ("src/Garage/Car.rbxm", &from_the_future),
            ("src/Garage/Note.luau", b"return 1\n"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        let written = renamed(&mut synced, &format!("{SHARED}.Garage"), "Shed");

        assert_eq!(written.notes, Vec::<String>::new());
        assert_eq!(
            on_disk(&folder),
            ["src/Shed/Car.rbxm", "src/Shed/Note.luau"]
        );
        assert_eq!(
            fs::read(folder.path().join("src/Shed/Car.rbxm")).unwrap(),
            from_the_future
        );
        assert_eq!(
            synced
                .files
                .lost
                .iter()
                .map(|(path, _)| path.clone())
                .collect::<Vec<_>>(),
            [folder
                .path()
                .canonicalize()
                .unwrap()
                .join("src/Shed/Car.rbxm")]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn references_between_files_survive_as_link_attributes() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let wheel = InstanceBuilder::new("Part").with_name("Wheel");
        let body = InstanceBuilder::new("Part").with_name("Body");
        let run = InstanceBuilder::new("ModuleScript").with_name("Run");
        let weld = InstanceBuilder::new("WeldConstraint")
            .with_name("Weld")
            .with_property("Part0", wheel.referent())
            .with_property("Part1", body.referent());
        let pointer = InstanceBuilder::new("ObjectValue")
            .with_name("Pointer")
            .with_property("Value", run.referent());

        added(
            &mut synced,
            SHARED,
            InstanceBuilder::new("Model")
                .with_name("Kart")
                .with_property("PrimaryPart", body.referent())
                .with_children([wheel, body, weld, run, pointer]),
        );

        assert_eq!(
            on_disk(&folder),
            [
                "src/Car.rbxm",
                "src/Kart/Body.model.json",
                "src/Kart/Pointer.model.json",
                "src/Kart/Run.luau",
                "src/Kart/Run.meta.json",
                "src/Kart/Weld.model.json",
                "src/Kart/Wheel.model.json",
                "src/Kart/init.rbxm",
                "src/Maths.luau",
                "src/Things/Deep.luau"
            ]
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
        let kart = named(&synced.core.tree, &format!("{SHARED}.Kart"));
        assert_eq!(
            synced
                .core
                .tree
                .instance(kart)
                .unwrap()
                .properties
                .get(&"Attributes".into()),
            None
        );

        let touched = synced.touch(&folder, &["src/Kart/Weld.model.json", "src/Kart/init.rbxm"]);
        assert!(touched.is_empty());
        renamed(&mut synced, &format!("{SHARED}.Kart.Body"), "Chassis");
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_reference_inside_a_json_model_keeps_its_targets_id_through_a_rename() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let body = InstanceBuilder::new("Part").with_name("Body");
        let weld = InstanceBuilder::new("WeldConstraint")
            .with_name("Weld")
            .with_property("Part0", body.referent());
        added(
            &mut synced,
            SHARED,
            InstanceBuilder::new("Model")
                .with_name("Kart")
                .with_children([body, weld]),
        );
        let file = folder.path().join("src/Kart.model.json");
        let text = || fs::read_to_string(&file).unwrap();
        assert!(text().contains(r#""id": "Body""#), "{}", text());

        renamed(&mut synced, &format!("{SHARED}.Kart.Body"), "Chassis");
        assert!(text().contains(r#""name": "Chassis""#), "{}", text());
        assert!(text().contains(r#""id": "Body""#), "{}", text());
        assert_the_files_read_back_as_the_tree(&synced, &project);

        let mut reread = started(&project);
        let chassis = named(&reread.core.tree, &format!("{SHARED}.Kart.Chassis"));
        from_studio(
            &mut reread,
            set(chassis, "Anchored", Variant::Bool(true)),
            Fragment::empty(),
        );
        assert!(text().contains(r#""Anchored": true"#), "{}", text());
        assert!(text().contains(r#""id": "Body""#), "{}", text());
        assert_the_files_read_back_as_the_tree(&reread, &project);
    }

    #[test]
    fn a_property_of_a_script_goes_to_its_meta_file_and_leaves_with_its_default() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let maths = named(&synced.core.tree, &format!("{SHARED}.Maths"));
        let tags = |names: &[&str]| {
            let mut tags = rbx_dom_weak::types::Tags::new();
            for name in names {
                tags.push(name);
            }
            Variant::Tags(tags)
        };

        from_studio(
            &mut synced,
            set(maths, "Tags", tags(&["Hot"])),
            Fragment::empty(),
        );

        assert_eq!(
            fs::read_to_string(folder.path().join("src/Maths.meta.json")).unwrap(),
            "{\n  \"properties\": {\n    \"Tags\": [\n      \"Hot\"\n    ]\n  }\n}\n"
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);

        let written = from_studio(
            &mut synced,
            set(maths, "Tags", tags(&[])),
            Fragment::empty(),
        );

        assert_eq!(within(&project, &written.deleted), ["src/Maths.meta.json"]);
    }

    #[test]
    fn what_the_project_file_names_cannot_be_renamed_removed_or_added_to_from_studio() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let synced = started(&project);
        let tree = &synced.core.tree;
        let shared = named(tree, SHARED);
        let storage = named(tree, "game.ReplicatedStorage");
        let fragment = Fragment::of(InstanceBuilder::new("Folder").with_name("Loose"));
        let mut patch = Patch {
            added: vec![Added {
                parent: storage,
                root: fragment.roots()[0],
            }],
            removed: vec![shared],
            updated: vec![
                Updated {
                    name: Some("Renamed".to_string()),
                    ..Updated::of(shared)
                },
                set(storage, "Archivable", Variant::Bool(false))
                    .updated
                    .remove(0),
            ],
            ..Patch::default()
        };

        let fitted = synced.files.fitted(tree, &mut patch, &fragment);

        assert!(patch.added.is_empty() && patch.removed.is_empty() && patch.updated.is_empty());
        assert_eq!(
            fitted.rejected,
            [
                Rejected::Removal { id: shared },
                Rejected::Rename { id: shared },
                Rejected::Set {
                    id: storage,
                    property: "Archivable".to_string()
                },
            ]
        );
        assert_eq!(fitted.notes.len(), 4);
    }

    #[test]
    fn a_text_file_takes_its_string_values_value_and_keeps_its_line_endings() {
        let folder = laid_out(&[("src/Codes.txt", b"old\r\nlist\r\n")]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let codes = named(&synced.core.tree, &format!("{SHARED}.Codes"));
        assert_eq!(
            synced.core.tree.instance(codes).unwrap().class,
            "StringValue"
        );
        let mut patch = set(codes, "Value", Variant::String("new\nlist\n".to_string()));
        patch.updated[0].properties.push(Set {
            property: "Archivable".into(),
            value: Some(Variant::Bool(false)),
        });

        let written = from_studio(&mut synced, patch, Fragment::empty());

        assert_eq!(
            within(&project, &written.written),
            ["src/Codes.meta.json", "src/Codes.txt"]
        );
        assert_eq!(
            fs::read(folder.path().join("src/Codes.txt")).unwrap(),
            b"new\r\nlist\r\n"
        );
        assert!(
            !fs::read_to_string(folder.path().join("src/Codes.meta.json"))
                .unwrap()
                .contains("Value")
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn a_json_module_keeps_its_file_and_takes_only_its_other_properties_from_studio() {
        let folder = laid_out(&[("src/Flags.json", br#"{ "on": true }"#)]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let flags = named(&synced.core.tree, &format!("{SHARED}.Flags"));
        let mut patch = set(flags, "Source", Variant::String("return 1".to_string()));
        patch.updated[0].name = Some("Renamed".to_string());
        patch.updated[0].properties.push(Set {
            property: "Archivable".into(),
            value: Some(Variant::Bool(false)),
        });

        let fitted = synced
            .files
            .fitted(&synced.core.tree, &mut patch, &Fragment::empty());
        let written = from_studio(&mut synced, patch, Fragment::empty());

        assert_eq!(
            fitted.rejected,
            [
                Rejected::Rename { id: flags },
                Rejected::Set {
                    id: flags,
                    property: "Source".to_string()
                },
            ]
        );
        assert_eq!(within(&project, &written.written), ["src/Flags.meta.json"]);
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Flags.json")).unwrap(),
            r#"{ "on": true }"#
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }

    #[test]
    fn what_a_nested_project_names_cannot_be_renamed_or_removed_from_studio() {
        let folder = laid_out(&[
            (
                "src/promise/default.project.json",
                br#"{ "name": "promise", "tree": { "$path": "lib" } }"#,
            ),
            ("src/promise/lib/init.luau", b"return 1\n"),
        ]);
        let project = project(&folder, PROJECT);
        let synced = started(&project);
        let promise = named(&synced.core.tree, &format!("{SHARED}.promise"));
        let mut patch = Patch {
            removed: vec![promise],
            updated: vec![Updated {
                name: Some("Renamed".to_string()),
                ..Updated::of(promise)
            }],
            ..Patch::default()
        };

        let fitted = synced
            .files
            .fitted(&synced.core.tree, &mut patch, &Fragment::empty());

        assert_eq!(
            fitted.rejected,
            [
                Rejected::Removal { id: promise },
                Rejected::Rename { id: promise },
            ]
        );
    }

    #[test]
    fn a_studio_change_in_an_ignored_tree_is_put_back_and_writes_nothing() {
        let folder = fixture();
        let ignoring = PROJECT.replacen(
            '{',
            r#"{ "syncbackRules": { "ignoreTrees": ["ReplicatedStorage/Shared/Things"] },"#,
            1,
        );
        let project = project(&folder, &ignoring);
        let mut synced = started(&project);
        let deep = named(&synced.core.tree, &format!("{SHARED}.Things.Deep"));
        let mut patch = set(deep, "Source", Variant::String("return 3\n".to_string()));
        patch.removed.push(deep);

        let fitted = synced
            .files
            .fitted(&synced.core.tree, &mut patch, &Fragment::empty());

        assert!(patch.removed.is_empty() && patch.updated.is_empty());
        assert_eq!(
            fitted.rejected,
            [
                Rejected::Removal { id: deep },
                Rejected::Set {
                    id: deep,
                    property: "Source".to_string()
                },
            ]
        );
        assert_eq!(fitted.notes.len(), 1);

        let written = added(
            &mut synced,
            &format!("{SHARED}.Things"),
            InstanceBuilder::new("ModuleScript").with_name("New"),
        );
        assert!(written.written.is_empty());
        assert!(!folder.path().join("src/Things/New.luau").exists());
    }

    #[test]
    fn a_file_tether_does_not_read_is_never_overwritten() {
        let folder = fixture();
        fs::write(folder.path().join("src/Notes.luau"), "mine").unwrap();
        let ignoring = PROJECT.replacen('{', "{ \"globIgnorePaths\": [\"**/Notes.luau\"],", 1);
        let project = project(&folder, &ignoring);
        let mut synced = started(&project);

        let written = added(
            &mut synced,
            SHARED,
            InstanceBuilder::new("ModuleScript").with_name("Notes"),
        );

        assert_eq!(written.written, Vec::<PathBuf>::new());
        assert_eq!(written.notes.len(), 1);
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Notes.luau")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn a_rename_onto_a_file_tether_does_not_read_keeps_the_old_file() {
        let folder = fixture();
        fs::write(folder.path().join("src/Notes.luau"), "mine").unwrap();
        let ignoring = PROJECT.replacen('{', "{ \"globIgnorePaths\": [\"**/Notes.luau\"],", 1);
        let project = project(&folder, &ignoring);
        let mut synced = started(&project);
        let maths = named(&synced.core.tree, &format!("{SHARED}.Maths"));

        let written = renamed(&mut synced, &format!("{SHARED}.Maths"), "Notes");
        let set_later = from_studio(
            &mut synced,
            set(maths, "Source", Variant::String("return 3\n".into())),
            Fragment::empty(),
        );

        assert_eq!(written.notes.len(), 1);
        assert_eq!(written.deleted, Vec::<PathBuf>::new());
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Notes.luau")).unwrap(),
            "mine"
        );
        assert_eq!(set_later.notes, Vec::<String>::new());
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Maths.luau")).unwrap(),
            "return 3\n"
        );
    }

    #[test]
    fn writes_wait_for_a_quiet_second_but_never_longer_than_five() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let maths = named(&synced.core.tree, &format!("{SHARED}.Maths"));
        assert_eq!(synced.files.next_write(), None);
        let start = Instant::now();

        for tenths in 0..80 {
            let revision = synced.core.journal.revision();
            let accepted = synced.core.accept(
                Origin::Client(1),
                revision,
                set(
                    maths,
                    "Source",
                    Variant::String(format!("return {tenths}\n")),
                ),
                &mut Fragment::empty(),
            );
            let now = start + Duration::from_millis(tenths * 100);
            synced
                .files
                .reflect(&synced.core.tree, &accepted.applied, now);
            let expected = (now + QUIET_FOR).min(start + LONGEST_WAIT);
            assert_eq!(synced.files.next_write(), Some(expected));
        }

        synced
            .files
            .write(&synced.core.tree, synced.core.journal.revision());
        assert_eq!(synced.files.next_write(), None);
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Maths.luau")).unwrap(),
            "return 79\n"
        );
    }

    #[test]
    fn a_deleted_file_the_tree_keeps_is_written_back() {
        let folder = fixture();
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let things = named(&synced.core.tree, &format!("{SHARED}.Things"));
        fs::remove_dir_all(folder.path().join("src/Things")).unwrap();

        synced.files.restore(
            &synced.core.tree,
            &[Rejected::Removal { id: things }],
            Instant::now(),
        );
        synced
            .files
            .write(&synced.core.tree, synced.core.journal.revision());

        assert_eq!(
            on_disk(&folder),
            ["src/Car.rbxm", "src/Maths.luau", "src/Things/Deep.luau"]
        );
    }

    #[test]
    fn a_game_path_from_studio_is_written_with_the_alias_that_covers_it() {
        let folder = laid_out(&[
            (".luaurc", br#"{ "aliases": { "shared": "./src" } }"#),
            ("src/Maths.luau", b"return 1\n"),
            ("src/Things/Deep.luau", b"return 2\n"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let maths = named(&synced.core.tree, &format!("{SHARED}.Maths"));
        let on_disk = |path: &str| fs::read_to_string(folder.path().join(path)).unwrap();

        from_studio(
            &mut synced,
            set(
                maths,
                "Source",
                Variant::String(
                    "local Deep = require(\"@game/ReplicatedStorage/Shared/Things/Deep\")\nreturn require(\"@game/Workspace/Elsewhere\")\n"
                        .to_string(),
                ),
            ),
            Fragment::empty(),
        );

        assert_eq!(
            on_disk("src/Maths.luau"),
            "local Deep = require(\"@shared/Things/Deep\")\nreturn require(\"@game/Workspace/Elsewhere\")\n"
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);

        added(
            &mut synced,
            &format!("{SHARED}.Things"),
            InstanceBuilder::new("ModuleScript")
                .with_name("New")
                .with_property(
                    "Source",
                    "return require(\"@game/ReplicatedStorage/Shared/Maths\")\n",
                ),
        );

        assert_eq!(
            on_disk("src/Things/New.luau"),
            "return require(\"@shared/Maths\")\n"
        );
        assert_the_files_read_back_as_the_tree(&synced, &project);
    }
}
