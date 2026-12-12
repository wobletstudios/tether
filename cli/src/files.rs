pub mod forms;
pub mod json;
pub mod layout;
pub mod links;
pub mod names;
pub mod read;
pub mod requires;
pub mod watch;
pub mod write;

use crate::binary::Lost;
use crate::core::compare::{Difference, compare};
use crate::core::journal::Revision;
use crate::core::tree::{Added, Applied, Fragment, HOLDER, Id, Patch, Tree};
use crate::project::Project;
use crate::reflection;
use forms::script::SOURCE;
use forms::{Form, Kind, Source};
use rbx_dom_weak::types::{Ref, Variant};
use read::{Described, Nested, Reader, file_name, hash};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Files<'a> {
    project: &'a Project,
    sources: HashMap<Id, Source>,
    by_path: HashMap<PathBuf, Id>,
    seen: HashMap<PathBuf, u64>,
    in_step_at: HashMap<Id, Revision>,
    root: Option<Id>,
    named_by_the_project: HashSet<PathBuf>,
    project_files: HashSet<PathBuf>,
    nested_at: HashMap<Id, PathBuf>,
    reread_as: HashMap<PathBuf, PathBuf>,
    queue: write::Queue,
    link_of: HashMap<Id, String>,
    linked: HashMap<String, Id>,
    newly_linked: Vec<Id>,
    ids: HashMap<Id, String>,
    aliases: requires::Aliases,
    pub lost: Vec<(PathBuf, Lost)>,
}

pub struct Change {
    pub base: Revision,
    pub patch: Patch,
    pub fragment: Fragment,
    pub arriving: Arriving,
}

#[derive(Default)]
pub struct Arriving {
    sources: Vec<(Ref, Source)>,
    links: Vec<links::Link>,
    nested: Vec<Nested>,
    ids: Vec<(Ref, String)>,
}

#[derive(Default)]
pub struct Changes {
    pub changes: Vec<Change>,
    pub notes: Vec<String>,
}

impl<'a> Files<'a> {
    pub fn new(project: &'a Project) -> Files<'a> {
        Files {
            project,
            sources: HashMap::new(),
            by_path: HashMap::new(),
            seen: HashMap::new(),
            in_step_at: HashMap::new(),
            root: None,
            named_by_the_project: project.tree.paths_named(),
            project_files: HashSet::from([project.file.clone()]),
            nested_at: HashMap::new(),
            reread_as: HashMap::new(),
            queue: write::Queue::default(),
            link_of: HashMap::new(),
            linked: HashMap::new(),
            newly_linked: Vec::new(),
            ids: HashMap::new(),
            aliases: requires::Aliases::default(),
            lost: Vec::new(),
        }
    }

    pub fn first(&mut self) -> Result<Change, String> {
        let described = Reader {
            project: self.project,
        }
        .whole()?;
        let taken = self.taken(described, None)?;
        self.seen.extend(taken.seen);
        Ok(Change {
            base: 0,
            patch: Patch {
                added: vec![Added {
                    parent: HOLDER,
                    root: taken.root,
                }],
                ..Patch::default()
            },
            fragment: taken.fragment,
            arriving: taken.arriving,
        })
    }

    pub fn watched(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = self.project_files.iter().cloned().collect();
        roots.extend(self.aliases.files.iter().cloned());
        roots.extend(
            self.sources
                .values()
                .filter(|source| source.form != Form::Project)
                .map(|source| source.path.clone()),
        );
        watch::covering(roots.into_iter())
    }

    pub fn changed(&mut self, paths: &[PathBuf], tree: &Tree, revision: Revision) -> Changes {
        let mut changes = Changes::default();
        let mut entries: Vec<PathBuf> = Vec::new();
        let mut gone: Vec<PathBuf> = Vec::new();
        let mut listings = Listings::default();
        for path in paths {
            let path = &self.as_spelled_on_disk(path);
            if file_name(path) == requires::SETTINGS {
                let note = format!("{} changed; restart tether to use it", path.display());
                if !changes.notes.contains(&note) {
                    changes.notes.push(note);
                }
                continue;
            }
            let now = fs::read(path)
                .ok()
                .filter(|_| !self.is_respelled(path, &mut listings))
                .map(|bytes| hash(&bytes));
            let was = self.seen.get(path).copied();
            if path.is_file() && now == was {
                continue;
            }
            if !path.exists() && was.is_none() && !self.by_path.contains_key(path) {
                continue;
            }
            if now.is_none() {
                gone.push(path.clone());
            }
            if self.project_files.contains(path) {
                changes.notes.push(format!(
                    "{} changed; restart tether to use it",
                    file_name(path)
                ));
                continue;
            }
            let reread = self.entry_of(path).into_iter().chain(self.emptied_by(path));
            entries
                .extend(reread.map(|entry| self.reread_as.get(&entry).cloned().unwrap_or(entry)));
        }

        for entry in watch::covering(entries.into_iter()) {
            match self.reread(&entry, tree, revision) {
                Ok(Some(change)) => changes.changes.push(change),
                Ok(None) => {}
                Err(problem) => changes.notes.push(problem),
            }
        }
        for path in gone {
            self.seen.remove(&path);
        }
        changes
    }

    pub fn settled(
        &mut self,
        tree: &Tree,
        arriving: Arriving,
        applied: &Applied,
        revision: Revision,
    ) {
        for removed in &applied.removed {
            for id in &removed.ids {
                self.in_step_at.remove(id);
                self.forget(*id);
                self.unlink(*id);
                self.ids.remove(id);
            }
        }
        for (referent, source) in arriving.sources {
            if let Some(id) = tree.id_of(referent) {
                self.record(id, source, revision);
            }
        }
        for link in arriving.links {
            if let Some(id) = tree.id_of(link.node) {
                self.link(id, link.id);
            }
        }
        for (referent, given) in arriving.ids {
            if let Some(id) = tree.id_of(referent) {
                self.ids.insert(id, given);
            }
        }
        for nested in arriving.nested {
            let Some(id) = tree.id_of(nested.root) else {
                continue;
            };
            for named in &nested.named {
                self.reread_as.insert(named.clone(), nested.entry.clone());
            }
            self.named_by_the_project.extend(nested.named);
            self.project_files.insert(nested.file);
            self.by_path.insert(nested.entry.clone(), id);
            self.nested_at.insert(id, nested.entry);
        }
        self.root = tree.root();
    }

    pub fn paths(&self, id: Id) -> Vec<PathBuf> {
        let Some(source) = self.sources.get(&id) else {
            return Vec::new();
        };
        if source.form == Form::Project {
            return if self.root == Some(id) {
                vec![source.path.clone()]
            } else {
                Vec::new()
            };
        }
        let mut paths: Vec<PathBuf> = source.file().into_iter().collect();
        let meta = source.meta();
        if self.seen.contains_key(&meta) {
            paths.push(meta);
        }
        paths
    }

    /// The instance a file or folder holds, if tether read or wrote one there.
    pub fn held_at(&self, path: &Path) -> Option<Id> {
        self.by_path.get(path).copied()
    }

    fn as_spelled_on_disk(&self, reported: &Path) -> PathBuf {
        let is_known =
            |path: &Path| self.seen.contains_key(path) || self.by_path.contains_key(path);
        if is_known(reported) {
            return reported.to_path_buf();
        }
        match fs::canonicalize(reported) {
            Ok(on_disk) if is_known(&on_disk) => on_disk,
            _ => reported.to_path_buf(),
        }
    }

    fn forget(&mut self, id: Id) -> Option<Source> {
        if let Some(entry) = self.nested_at.remove(&id)
            && self.by_path.get(&entry) == Some(&id)
        {
            self.by_path.remove(&entry);
        }
        let source = self.sources.remove(&id)?;
        if self.by_path.get(&source.path) == Some(&id) {
            self.by_path.remove(&source.path);
        }
        Some(source)
    }

    fn link(&mut self, id: Id, link: String) {
        self.linked.insert(link.clone(), id);
        self.link_of.insert(id, link);
    }

    fn unlink(&mut self, id: Id) {
        if let Some(link) = self.link_of.remove(&id) {
            self.linked.remove(&link);
        }
    }

    fn record(&mut self, id: Id, source: Source, revision: Revision) {
        if source.form != Form::Project {
            self.by_path.insert(source.path.clone(), id);
        }
        self.sources.insert(id, source);
        self.in_step_at.insert(id, revision);
    }

    fn taken(&mut self, described: Described, standing: Option<Standing>) -> Result<Taken, String> {
        let mut fragment = Fragment::empty();
        let root = fragment.add(described.root);
        let arriving_at: HashMap<&Path, Ref> = described
            .sources
            .iter()
            .filter(|(_, source)| source.form != Form::Project)
            .map(|(referent, source)| (source.path.as_path(), *referent))
            .chain(
                described
                    .nested
                    .iter()
                    .map(|nested| (nested.entry.as_path(), nested.root)),
            )
            .collect();
        let above_the_root: Option<Vec<&str>> = standing
            .as_ref()
            .and_then(|standing| Some(standing.tree.names_below_root(standing.under?)));
        let mut for_studio: Vec<(Ref, String)> = Vec::new();
        for (referent, source) in &described.sources {
            let (Form::Script(_), Some(file)) = (source.form, source.file()) else {
                continue;
            };
            let aliases = self.aliases.in_game(&file, |folder| {
                if let Some(&arriving) = arriving_at.get(folder) {
                    let mut names: Vec<&str> = fragment
                        .dom
                        .ancestors_of(arriving)
                        .filter(|instance| instance.referent() != fragment.dom.root_ref())
                        .map(|instance| instance.name.as_str())
                        .collect();
                    names.reverse();
                    return match &above_the_root {
                        Some(above) => requires::game_path(above.iter().copied().chain(names)),
                        None => requires::game_path(names.into_iter().skip(1)),
                    };
                }
                let standing = standing.as_ref()?;
                let id = *self.by_path.get(folder)?;
                requires::game_path(standing.tree.names_below_root(id))
            })?;
            let written = fragment
                .dom
                .get_by_ref(*referent)
                .and_then(|instance| instance.properties.get(&SOURCE.into()));
            if let Some(Variant::String(written)) = written
                && let Some(respelled) = requires::with_game_paths(written, &aliases)
            {
                for_studio.push((*referent, respelled));
            }
        }
        for (referent, respelled) in for_studio {
            if let Some(instance) = fragment.dom.get_by_ref_mut(referent) {
                instance
                    .properties
                    .insert(SOURCE.into(), Variant::String(respelled));
            }
        }
        let tree = standing.as_ref().map(|standing| standing.tree);
        let links = links::resolved(&mut fragment.dom, &|link| {
            tree?.referent(*self.linked.get(link)?)
        })
        .links;
        fragment.unknown = described.unknown.into_iter().collect();
        fragment.open = Some(described.open.into_iter().collect());
        self.lost
            .retain(|(path, _)| !described.lost.iter().any(|(reread, _)| reread == path));
        self.lost.extend(described.lost);
        Ok(Taken {
            fragment,
            root,
            seen: described.seen,
            arriving: Arriving {
                sources: described.sources,
                links,
                nested: described.nested,
                ids: described.ids,
            },
        })
    }

    fn entry_of(&self, path: &Path) -> Option<PathBuf> {
        let name = file_name(path);
        if name == forms::KEPT_EMPTY {
            return None;
        }
        if name.starts_with('.') || self.project.is_ignored(path) {
            return None;
        }
        let named = forms::named(&name);
        let folder = path.parent()?;
        let mut entry = match &named {
            Some(named) if named.stem == forms::INIT => folder.to_path_buf(),
            Some(named) if named.kind == Kind::Meta => {
                let known = self.by_path.iter().find(|(known, id)| {
                    known.parent() == Some(folder)
                        && self
                            .sources
                            .get(id)
                            .is_some_and(|source| source.meta() == path)
                });
                match known {
                    Some((known, _)) => known.clone(),
                    None => fs::read_dir(folder)
                        .ok()?
                        .filter_map(|entry| Some(entry.ok()?.path()))
                        .find(|other| {
                            forms::named(&file_name(other)).is_some_and(|other| {
                                other.kind != Kind::Meta && other.stem == named.stem
                            })
                        })?,
                }
            }
            Some(_) => path.to_path_buf(),
            None if path.is_dir() || self.by_path.contains_key(path) => path.to_path_buf(),
            None => return None,
        };

        if self.by_path.contains_key(&entry) {
            return Some(entry);
        }
        loop {
            let parent = entry.parent()?.to_path_buf();
            if let Some(id) = self.by_path.get(&parent) {
                let holds_entries = self
                    .sources
                    .get(id)
                    .is_some_and(|source| source.folder().is_some());
                return holds_entries.then_some(entry);
            }
            entry = parent;
        }
    }

    /// The highest known folder a deleted path leaves without a file, which reading it again
    /// removes, as a fresh read would leave it out.
    fn emptied_by(&self, path: &Path) -> Option<PathBuf> {
        if path.exists() {
            return None;
        }
        let reader = Reader {
            project: self.project,
        };
        path.ancestors()
            .skip(1)
            .take_while(|folder| self.by_path.contains_key(*folder) && !reader.holds_a_file(folder))
            .last()
            .map(Path::to_path_buf)
    }

    fn reread(
        &mut self,
        entry: &Path,
        tree: &Tree,
        revision: Revision,
    ) -> Result<Option<Change>, String> {
        let described = if self.is_respelled(entry, &mut Listings::default()) {
            None
        } else {
            Reader {
                project: self.project,
            }
            .at(entry)?
        };
        let known = self.by_path.get(entry).copied().or_else(|| {
            described
                .as_ref()
                .and_then(|described| self.provided_in_its_place(entry, described, tree))
        });
        let base = known
            .and_then(|id| self.in_step_at.get(&id).copied())
            .unwrap_or(revision);

        match (known, described) {
            (None, None) => Ok(None),
            (Some(id), None) => Ok(Some(Change {
                base,
                patch: Patch {
                    removed: vec![id],
                    ..Patch::default()
                },
                fragment: Fragment::empty(),
                arriving: Arriving::default(),
            })),
            (None, Some(described)) => {
                let Some(&parent) = entry.parent().and_then(|parent| self.by_path.get(parent))
                else {
                    return Ok(None);
                };
                let taken = self.taken(
                    described,
                    Some(Standing {
                        tree,
                        under: Some(parent),
                    }),
                )?;
                self.seen.extend(taken.seen);
                Ok(Some(Change {
                    base,
                    patch: Patch {
                        added: vec![Added {
                            parent,
                            root: taken.root,
                        }],
                        ..Patch::default()
                    },
                    fragment: taken.fragment,
                    arriving: taken.arriving,
                }))
            }
            (Some(id), Some(described)) => {
                let Taken {
                    mut fragment,
                    root,
                    seen,
                    arriving,
                } = self.taken(
                    described,
                    Some(Standing {
                        tree,
                        under: tree.parent(id).filter(|_| Some(id) != tree.root()),
                    }),
                )?;
                let mut difference = compare(tree, id, &fragment, root);
                self.keep_what_the_disk_changed(
                    tree,
                    &fragment,
                    &Found::of(&seen, &arriving.sources),
                    &mut difference,
                );
                self.seen.extend(seen);
                let paired: HashMap<Ref, Id> = difference
                    .pairs
                    .iter()
                    .map(|pair| (pair.node, pair.id))
                    .collect();
                let mut still_arriving = Arriving::default();
                for (referent, source) in arriving.sources {
                    match paired.get(&referent) {
                        Some(&id) => self.record(id, source, base),
                        None => still_arriving.sources.push((referent, source)),
                    }
                }
                for link in arriving.links {
                    match paired.get(&link.node) {
                        Some(&id) => self.link(id, link.id),
                        None => still_arriving.links.push(link),
                    }
                }
                Ok(Some(Change {
                    base,
                    patch: difference.toward_tree(tree, &mut fragment),
                    fragment,
                    arriving: still_arriving,
                }))
            }
        }
    }
}

/// The names each folder holds, read once per batch of changes.
#[derive(Default)]
struct Listings {
    by_folder: HashMap<PathBuf, HashSet<OsString>>,
}

impl Listings {
    /// Whether a path's last part is spelled as its folder lists it, or the folder cannot be
    /// listed.
    fn spell(&mut self, path: &Path) -> bool {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return true;
        };
        let names = self
            .by_folder
            .entry(folder.to_path_buf())
            .or_insert_with(|| {
                fs::read_dir(folder)
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| Some(entry.ok()?.file_name()))
                    .collect()
            });
        names.is_empty() || names.contains(name)
    }
}

impl Files<'_> {
    /// Keeps of a reread's difference only what the disk changed. The tree runs ahead of the
    /// disk for whatever tether has yet to write, so a difference in files unchanged since tether
    /// last read or wrote them is the disk lagging behind, not an edit, and an instance tether
    /// has written no file for is not missing from the disk. An instance the tree lacks is judged
    /// by every file below it too, since a plain folder has no file of its own to have changed.
    fn keep_what_the_disk_changed(
        &self,
        tree: &Tree,
        fragment: &Fragment,
        found: &Found,
        difference: &mut Difference,
    ) {
        let changed = |source: &Source| {
            source
                .file()
                .into_iter()
                .chain([source.meta()])
                .any(|path| found.hashes.get(path.as_path()) != self.seen.get(&path))
        };
        difference.missing.retain(|&id| match self.held(tree, id) {
            Some(Held::InItsOwnFiles(source)) => {
                found.at.get(source.path.as_path()) != Some(&source) || changed(source)
            }
            Some(Held::InsideAModel(source)) => changed(source),
            None => false,
        });
        difference
            .differing
            .retain(|differing| found.holder(fragment, differing.node).is_none_or(changed));
        difference.extra.retain(|extra| {
            found.holder(fragment, extra.root).is_none_or(changed)
                || found.held_below(fragment, extra.root).any(changed)
        });
    }

    /// Where tether last read or wrote an instance, if it has.
    fn held(&self, tree: &Tree, id: Id) -> Option<Held<'_>> {
        if let Some(source) = self.sources.get(&id) {
            return Some(Held::InItsOwnFiles(source));
        }
        let mut at = tree.parent(id)?;
        loop {
            if let Some(source) = self.sources.get(&at) {
                return matches!(source.form, Form::Model | Form::JsonModel)
                    .then_some(Held::InsideAModel(source));
            }
            at = tree.parent(at)?;
        }
    }

    /// Whether a path still opens but its folder now spells it differently. On a filesystem that
    /// ignores case, a file renamed only in case opens under its old name too, so the old name is
    /// recognised as gone by its spelling. A path the project names is spelled as the project
    /// file has it, which need not match the disk, so it is never respelled.
    fn is_respelled(&self, path: &Path, listings: &mut Listings) -> bool {
        path.exists() && !self.named_by_the_project.contains(path) && !listings.spell(path)
    }

    /// Finds the child Studio always makes that a new file describes, when its folder held it
    /// without a file until now, so that the file becomes that child's instead of a second one.
    fn provided_in_its_place(
        &self,
        entry: &Path,
        described: &Described,
        tree: &Tree,
    ) -> Option<Id> {
        let parent = *self.by_path.get(entry.parent()?)?;
        let parent_class = tree.instance(parent)?.class;
        if !reflection::provided_under(&parent_class).any(|class| class == described.class.as_str())
        {
            return None;
        }
        tree.children(parent).into_iter().find(|&child| {
            tree.instance(child)
                .is_some_and(|instance| instance.class == described.class)
                && self.is_unrecorded(tree, child)
        })
    }
}

struct Standing<'a> {
    tree: &'a Tree,
    under: Option<Id>,
}

struct Taken {
    fragment: Fragment,
    root: Ref,
    seen: Vec<(PathBuf, u64)>,
    arriving: Arriving,
}

/// What a reread found on disk: the hash of each file it read, and the source of each node
/// that has a file or folder of its own.
struct Found<'a> {
    hashes: HashMap<&'a Path, u64>,
    sources: HashMap<Ref, &'a Source>,
    at: HashMap<&'a Path, &'a Source>,
}

impl<'a> Found<'a> {
    /// Indexes what a reread found.
    fn of(seen: &'a [(PathBuf, u64)], sources: &'a [(Ref, Source)]) -> Found<'a> {
        Found {
            hashes: seen
                .iter()
                .map(|(path, hash)| (path.as_path(), *hash))
                .collect(),
            sources: sources
                .iter()
                .map(|(node, source)| (*node, source))
                .collect(),
            at: sources
                .iter()
                .map(|(_, source)| (source.path.as_path(), source))
                .collect(),
        }
    }

    /// The source whose files hold a node: its own, or that of the model file it is inside.
    fn holder(&self, fragment: &Fragment, node: Ref) -> Option<&'a Source> {
        let mut at = fragment.dom.get_by_ref(node)?;
        loop {
            if let Some(source) = self.sources.get(&at.referent()) {
                return Some(source);
            }
            at = fragment.dom.get_by_ref(at.parent())?;
        }
    }

    /// The sources of the nodes below a node that have files or folders of their own.
    fn held_below(&self, fragment: &Fragment, node: Ref) -> impl Iterator<Item = &'a Source> {
        fragment
            .subtree(node)
            .into_iter()
            .skip(1)
            .filter_map(|below| self.sources.get(&below).copied())
    }
}

/// Where tether last read or wrote an instance.
enum Held<'a> {
    InItsOwnFiles(&'a Source),
    InsideAModel(&'a Source),
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::core::journal::Origin;
    use crate::core::tree::tests::named;
    use crate::core::{Authority, Core};
    use rbx_dom_weak::InstanceBuilder;
    use rbx_dom_weak::Ustr;
    use rbx_dom_weak::types::Variant;
    use read::tests::{laid_out, project};
    use tempfile::TempDir;

    /// Spells a relative path with `/` between its parts, as the tests write paths on every system.
    pub fn slashed(path: &Path) -> String {
        path.components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    }

    pub const PROJECT: &str = r#"{
        "name": "game",
        "tree": {
            "$className": "DataModel",
            "ReplicatedStorage": { "Shared": { "$path": "src", "$properties": { "Archivable": false } } }
        }
    }"#;

    pub const SHARED: &str = "game.ReplicatedStorage.Shared";

    pub struct Synced<'a> {
        pub core: Core,
        pub files: Files<'a>,
    }

    pub fn started(project: &Project) -> Synced<'_> {
        let mut synced = Synced {
            core: Core::new(Authority::Studio),
            files: Files::new(project),
        };
        let change = synced.files.first().unwrap();
        synced.accept(change);
        synced
    }

    impl Synced<'_> {
        pub fn accept(&mut self, mut change: Change) -> Applied {
            let accepted = self.core.accept(
                Origin::Files,
                change.base,
                change.patch,
                &mut change.fragment,
            );
            self.files.settled(
                &self.core.tree,
                change.arriving,
                &accepted.applied,
                self.core.journal.revision(),
            );
            accepted.applied
        }

        pub fn touch(&mut self, folder: &TempDir, paths: &[&str]) -> Vec<Applied> {
            let root = folder.path().canonicalize().unwrap();
            let paths: Vec<PathBuf> = paths.iter().map(|path| root.join(path)).collect();
            let changes = self
                .files
                .changed(&paths, &self.core.tree, self.core.journal.revision());
            assert_eq!(changes.notes, Vec::<String>::new());
            changes
                .changes
                .into_iter()
                .map(|change| self.accept(change))
                .filter(|applied| !applied.is_empty())
                .collect()
        }

        pub fn property(&self, path: &str, property: &str) -> Option<Variant> {
            let id = named(&self.core.tree, path);
            self.core
                .tree
                .instance(id)
                .unwrap()
                .properties
                .get(&Ustr::from(property))
                .cloned()
        }
    }

    fn write(folder: &TempDir, path: &str, bytes: &[u8]) {
        let path = folder.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn a_nested_project_rereads_as_one_instance_and_its_file_asks_for_a_restart() {
        let folder = laid_out(&[
            (
                "src/_Index/promise/default.project.json",
                br#"{ "name": "promise", "tree": { "$path": "lib" } }"#,
            ),
            ("src/_Index/promise/lib/init.luau", b"return 1\n"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let promise = format!("{SHARED}._Index.promise");

        write(&folder, "src/_Index/promise/lib/init.luau", b"return 2\n");
        synced.touch(
            &folder,
            &["src/_Index/promise/lib/init.luau", "src/_Index/promise"],
        );

        assert_eq!(
            synced.property(&promise, "Source"),
            Some(Variant::String("return 2\n".to_string()))
        );
        let index = named(&synced.core.tree, &format!("{SHARED}._Index"));
        assert_eq!(synced.core.tree.children(index).len(), 1);
        let root = folder.path().canonicalize().unwrap();
        let changes = synced.files.changed(
            &[root.join("src/_Index/promise/default.project.json")],
            &synced.core.tree,
            synced.core.journal.revision(),
        );
        assert_eq!(
            changes.notes,
            ["default.project.json changed; restart tether to use it"]
        );
    }

    #[test]
    fn a_file_renamed_only_in_case_by_hand_is_one_instance_with_the_new_name() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1")]);
        let project = project(
            &folder,
            r#"{ "name": "game", "tree": { "$className": "DataModel", "ReplicatedStorage": { "$path": "src" } } }"#,
        );
        let mut synced = started(&project);

        fs::rename(
            folder.path().join("src/Maths.luau"),
            folder.path().join("src/maths.luau"),
        )
        .unwrap();
        synced.touch(&folder, &["src/Maths.luau", "src/maths.luau"]);

        let storage = named(&synced.core.tree, "game.ReplicatedStorage");
        let names: Vec<String> = synced
            .core
            .tree
            .children(storage)
            .into_iter()
            .map(|child| synced.core.tree.instance(child).unwrap().name.clone())
            .collect();
        assert_eq!(names, ["maths"]);
    }

    #[test]
    fn a_terrain_file_that_appears_becomes_the_terrain_the_folder_held_without_one() {
        let folder = laid_out(&[(
            "world/Part.rbxm",
            &read::tests::model(InstanceBuilder::new("Part")),
        )]);
        let project = project(
            &folder,
            r#"{ "name": "game", "tree": { "$className": "DataModel", "Workspace": { "$path": "world" } } }"#,
        );
        let mut synced = started(&project);
        let provided = named(&synced.core.tree, "game.Workspace.Terrain");

        write(
            &folder,
            "world/Terrain.rbxm",
            &read::tests::model(
                InstanceBuilder::new("Terrain")
                    .with_property("WaterWaveSize", Variant::Float32(0.5)),
            ),
        );
        synced.touch(&folder, &["world/Terrain.rbxm"]);

        let workspace = named(&synced.core.tree, "game.Workspace");
        let terrains: Vec<Id> = synced
            .core
            .tree
            .children(workspace)
            .into_iter()
            .filter(|&child| synced.core.tree.instance(child).unwrap().class == "Terrain")
            .collect();
        assert_eq!(terrains, [provided]);
        assert_eq!(
            synced.property("game.Workspace.Terrain", "WaterWaveSize"),
            Some(Variant::Float32(0.5))
        );
        assert!(!synced.files.is_unrecorded(&synced.core.tree, provided));
    }

    #[test]
    fn rereading_every_watched_folder_takes_only_what_changed() {
        let folder = laid_out(&[
            ("src/Maths.luau", b"return 1"),
            ("src/Lib/init.luau", b"return {}"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let folders: Vec<PathBuf> = synced
            .files
            .watched()
            .into_iter()
            .filter(|root| root.is_dir())
            .collect();

        let untouched =
            synced
                .files
                .changed(&folders, &synced.core.tree, synced.core.journal.revision());
        assert!(untouched.notes.is_empty(), "{:?}", untouched.notes);
        let applied: Vec<Applied> = untouched
            .changes
            .into_iter()
            .map(|change| synced.accept(change))
            .filter(|applied| !applied.is_empty())
            .collect();
        assert!(applied.is_empty());

        write(&folder, "src/Maths.luau", b"return 2");
        let changes =
            synced
                .files
                .changed(&folders, &synced.core.tree, synced.core.journal.revision());
        for change in changes.changes {
            synced.accept(change);
        }
        assert_eq!(
            synced.property(&format!("{SHARED}.Maths"), "Source"),
            Some(Variant::String("return 2".to_string()))
        );
    }

    #[test]
    fn after_the_first_read_each_instance_knows_its_files() {
        let folder = laid_out(&[
            ("src/Maths.luau", b"return 1"),
            ("src/Maths.meta.json", b"{}"),
            ("src/Lib/init.luau", b"return {}"),
        ]);
        let project = project(&folder, PROJECT);
        let synced = started(&project);

        let names = |id: Id| -> Vec<String> {
            synced
                .files
                .paths(id)
                .iter()
                .map(|path| slashed(path.strip_prefix(&project.folder).unwrap()))
                .collect()
        };
        let tree = &synced.core.tree;
        assert_eq!(
            names(named(tree, &format!("{SHARED}.Maths"))),
            ["src/Maths.luau", "src/Maths.meta.json"]
        );
        assert_eq!(
            names(named(tree, &format!("{SHARED}.Lib"))),
            ["src/Lib/init.luau"]
        );
        assert_eq!(names(named(tree, SHARED)), Vec::<String>::new());
        assert_eq!(names(named(tree, "game")), ["default.project.json"]);
        assert_eq!(
            names(named(tree, "game.ReplicatedStorage")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn an_edited_script_changes_only_its_source() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1"), ("src/Other.luau", b"")]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let maths = named(&synced.core.tree, &format!("{SHARED}.Maths"));

        write(&folder, "src/Maths.luau", b"return 2");
        let applied = synced.touch(&folder, &["src/Maths.luau"]);

        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].updated[0].id, maths);
        assert_eq!(applied[0].updated[0].properties, [Ustr::from("Source")]);
        assert_eq!(
            synced.property(&format!("{SHARED}.Maths"), "Source"),
            Some(Variant::String("return 2".to_string()))
        );
    }

    #[test]
    fn rereading_a_folder_leaves_alone_what_studio_changed_and_tether_has_yet_to_write() {
        use crate::core::tree::{Set, Updated};
        let folder = laid_out(&[("src/Maths.luau", b"return 1"), ("src/Other.luau", b"")]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        synced.core.authority = Authority::Files;
        let mut fragment = Fragment::of(InstanceBuilder::new("Folder").with_name("Pending"));
        let patch = Patch {
            added: vec![Added {
                parent: named(&synced.core.tree, SHARED),
                root: fragment.roots()[0],
            }],
            updated: vec![Updated {
                name: Some("Sums".to_string()),
                properties: vec![Set {
                    property: "Source".into(),
                    value: Some(Variant::String("return 5".to_string())),
                }],
                ..Updated::of(named(&synced.core.tree, &format!("{SHARED}.Maths")))
            }],
            ..Patch::default()
        };
        let revision = synced.core.journal.revision();
        let accepted = synced
            .core
            .accept(Origin::Client(1), revision, patch, &mut fragment);
        synced.files.reflect(
            &synced.core.tree,
            &accepted.applied,
            std::time::Instant::now(),
        );

        write(&folder, "src/Other.luau", b"return 2");
        synced.touch(&folder, &["src"]);

        named(&synced.core.tree, &format!("{SHARED}.Pending"));
        assert_eq!(
            synced.property(&format!("{SHARED}.Sums"), "Source"),
            Some(Variant::String("return 5".to_string()))
        );
        assert_eq!(
            synced.property(&format!("{SHARED}.Other"), "Source"),
            Some(Variant::String("return 2".to_string()))
        );
        let shared = named(&synced.core.tree, SHARED);
        assert_eq!(synced.core.tree.children(shared).len(), 3);
    }

    #[test]
    fn a_report_about_a_file_that_did_not_change_is_dropped() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1")]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let root = folder.path().canonicalize().unwrap();

        let changes = synced.files.changed(
            &[
                root.join("src/Maths.luau"),
                root.join("src/never-there.luau"),
            ],
            &synced.core.tree,
            synced.core.journal.revision(),
        );

        assert!(changes.changes.is_empty());
    }

    #[test]
    fn a_new_file_a_new_folder_and_a_deleted_file_follow_into_the_tree() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1")]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        write(&folder, "src/ui/deep/Button.luau", b"return {}");
        write(&folder, "src/New.server.luau", b"");
        fs::remove_file(folder.path().join("src/Maths.luau")).unwrap();
        let applied = synced.touch(
            &folder,
            &[
                "src/ui/deep/Button.luau",
                "src/ui/deep",
                "src/ui",
                "src/New.server.luau",
                "src/Maths.luau",
            ],
        );

        assert_eq!(applied.len(), 3);
        let tree = &synced.core.tree;
        assert_eq!(
            tree.instance(named(tree, &format!("{SHARED}.ui.deep.Button")))
                .unwrap()
                .class,
            "ModuleScript"
        );
        assert_eq!(
            tree.instance(named(tree, &format!("{SHARED}.New")))
                .unwrap()
                .class,
            "Script"
        );
        assert_eq!(tree.children(named(tree, SHARED)).len(), 2);

        write(&folder, "src/ui/deep/Button.luau", b"return 5");
        let applied = synced.touch(&folder, &["src/ui/deep/Button.luau"]);
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].updated[0].properties, [Ustr::from("Source")]);
    }

    /// Checks that `Lib` holds a folder `Presets` with its module `A`.
    fn a_folder_of_presets_took_the_place_of(synced: &Synced) {
        let tree = &synced.core.tree;
        assert_eq!(
            tree.instance(named(tree, &format!("{SHARED}.Lib.Presets")))
                .unwrap()
                .class,
            "Folder"
        );
        assert_eq!(
            tree.instance(named(tree, &format!("{SHARED}.Lib.Presets.A")))
                .unwrap()
                .class,
            "ModuleScript"
        );
    }

    #[test]
    fn a_folder_replaces_a_module_of_the_same_name_in_one_batch() {
        let folder = laid_out(&[
            ("src/Lib/init.luau", b"return 1"),
            ("src/Lib/Presets.luau", b"return {}"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        fs::remove_file(folder.path().join("src/Lib/Presets.luau")).unwrap();
        write(&folder, "src/Lib/Presets/A.luau", b"return {}");
        synced.touch(
            &folder,
            &[
                "src/Lib/Presets.luau",
                "src/Lib/Presets",
                "src/Lib/Presets/A.luau",
            ],
        );

        a_folder_of_presets_took_the_place_of(&synced);
    }

    #[test]
    fn a_folder_replaces_a_module_of_the_same_name_after_the_module_went() {
        let folder = laid_out(&[
            ("src/Lib/init.luau", b"return 1"),
            ("src/Lib/Presets.luau", b"return {}"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        fs::remove_file(folder.path().join("src/Lib/Presets.luau")).unwrap();
        synced.touch(&folder, &["src/Lib/Presets.luau"]);
        write(&folder, "src/Lib/Presets/A.luau", b"return {}");
        synced.touch(&folder, &["src/Lib/Presets", "src/Lib/Presets/A.luau"]);

        a_folder_of_presets_took_the_place_of(&synced);
    }

    #[test]
    fn a_folder_replaces_a_module_of_the_same_name_and_is_filled_later() {
        let folder = laid_out(&[
            ("src/Lib/init.luau", b"return 1"),
            ("src/Lib/Presets.luau", b"return {}"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        fs::remove_file(folder.path().join("src/Lib/Presets.luau")).unwrap();
        fs::create_dir(folder.path().join("src/Lib/Presets")).unwrap();
        synced.touch(&folder, &["src/Lib/Presets.luau", "src/Lib/Presets"]);
        write(&folder, "src/Lib/Presets/A.luau", b"return {}");
        synced.touch(&folder, &["src/Lib/Presets/A.luau"]);

        a_folder_of_presets_took_the_place_of(&synced);
    }

    #[test]
    fn a_new_folder_arrives_when_the_folder_it_is_in_is_reported_too() {
        let folder = laid_out(&[("src/Lib/init.luau", b"return 1")]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        write(&folder, "src/Lib/Presets/A.luau", b"return {}");
        synced.touch(
            &folder,
            &["src/Lib", "src/Lib/Presets", "src/Lib/Presets/A.luau"],
        );

        let tree = &synced.core.tree;
        let children: Vec<String> = tree
            .children(named(tree, &format!("{SHARED}.Lib")))
            .into_iter()
            .map(|child| tree.instance(child).unwrap().name.clone())
            .collect();
        assert_eq!(children, ["Presets"]);
    }

    #[test]
    fn a_folder_replaces_a_module_when_the_folder_they_are_in_is_reported_too() {
        let folder = laid_out(&[
            ("src/Lib/init.luau", b"return 1"),
            ("src/Lib/Presets.luau", b"return {}"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        fs::remove_file(folder.path().join("src/Lib/Presets.luau")).unwrap();
        write(&folder, "src/Lib/Presets/A.luau", b"return {}");
        write(&folder, "src/Lib/PresetTypes.luau", b"return true");
        synced.touch(
            &folder,
            &[
                "src/Lib",
                "src/Lib/Presets.luau",
                "src/Lib/Presets",
                "src/Lib/Presets/A.luau",
                "src/Lib/PresetTypes.luau",
            ],
        );

        let tree = &synced.core.tree;
        let mut children: Vec<String> = tree
            .children(named(tree, &format!("{SHARED}.Lib")))
            .into_iter()
            .map(|child| {
                let instance = tree.instance(child).unwrap();
                format!("{} ({})", instance.name, instance.class)
            })
            .collect();
        children.sort();
        assert_eq!(children, ["PresetTypes (ModuleScript)", "Presets (Folder)"]);
    }

    #[test]
    fn a_folder_studio_removed_stays_gone_while_its_files_wait_to_be_deleted() {
        let folder = laid_out(&[
            ("src/Lib/init.luau", b"return 1"),
            ("src/Lib/Presets/A.luau", b"return {}"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        synced.core.authority = Authority::Files;
        let patch = Patch {
            removed: vec![named(&synced.core.tree, &format!("{SHARED}.Lib.Presets"))],
            ..Patch::default()
        };
        let revision = synced.core.journal.revision();
        let accepted =
            synced
                .core
                .accept(Origin::Client(1), revision, patch, &mut Fragment::empty());
        synced.files.reflect(
            &synced.core.tree,
            &accepted.applied,
            std::time::Instant::now(),
        );
        assert!(folder.path().join("src/Lib/Presets/A.luau").exists());

        write(&folder, "src/Lib/Other.luau", b"return 2");
        synced.touch(&folder, &["src/Lib"]);

        let tree = &synced.core.tree;
        let children: Vec<String> = tree
            .children(named(tree, &format!("{SHARED}.Lib")))
            .into_iter()
            .map(|child| tree.instance(child).unwrap().name.clone())
            .collect();
        assert_eq!(children, ["Other"]);
    }

    fn children_of(synced: &Synced, path: &str) -> Vec<String> {
        let tree = &synced.core.tree;
        let mut names: Vec<String> = tree
            .children(named(tree, path))
            .into_iter()
            .map(|child| tree.instance(child).unwrap().name.clone())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_new_empty_folder_arrives_only_with_its_first_file() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1")]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        fs::create_dir_all(folder.path().join("src/New/Inner")).unwrap();
        let applied = synced.touch(&folder, &["src/New/Inner", "src/New"]);
        assert!(applied.is_empty());
        assert_eq!(children_of(&synced, SHARED), ["Maths"]);

        write(&folder, "src/New/Inner/A.luau", b"return {}");
        synced.touch(&folder, &["src/New/Inner/A.luau"]);
        assert_eq!(children_of(&synced, &format!("{SHARED}.New.Inner")), ["A"]);
    }

    #[test]
    fn deleting_the_last_file_of_a_folder_removes_each_folder_it_leaves_without_a_file() {
        let folder = laid_out(&[
            ("src/Outer/Beside.luau", b""),
            ("src/Outer/Middle/Inner/Only.luau", b""),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        fs::remove_file(folder.path().join("src/Outer/Middle/Inner/Only.luau")).unwrap();
        synced.touch(&folder, &["src/Outer/Middle/Inner/Only.luau"]);

        assert_eq!(children_of(&synced, SHARED), ["Outer"]);
        assert_eq!(children_of(&synced, &format!("{SHARED}.Outer")), ["Beside"]);
    }

    #[test]
    fn a_meta_file_and_an_init_file_change_the_instance_they_belong_to() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1"), ("src/Lib/A.luau", b"")]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        write(
            &folder,
            "src/Maths.meta.json",
            br#"{ "properties": { "Archivable": false } }"#,
        );
        write(&folder, "src/Lib/init.luau", b"return {}");
        let applied = synced.touch(&folder, &["src/Maths.meta.json", "src/Lib/init.luau"]);

        assert_eq!(applied.len(), 2);
        assert_eq!(
            synced.property(&format!("{SHARED}.Maths"), "Archivable"),
            Some(Variant::Bool(false))
        );
        let tree = &synced.core.tree;
        let lib = named(tree, &format!("{SHARED}.Lib"));
        assert_eq!(tree.instance(lib).unwrap().class, "ModuleScript");
        assert_eq!(tree.children(lib).len(), 1);
        assert_eq!(
            synced.files.sources.get(&lib).map(|source| source.form),
            Some(Form::Script(forms::script::Script::Module))
        );

        fs::remove_file(folder.path().join("src/Maths.meta.json")).unwrap();
        let applied = synced.touch(&folder, &["src/Maths.meta.json"]);
        assert_eq!(applied.len(), 1);
        assert_eq!(
            synced.property(&format!("{SHARED}.Maths"), "Archivable"),
            None
        );
    }

    #[test]
    fn rereading_a_project_path_keeps_what_the_project_gives_it() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1")]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);

        write(
            &folder,
            "src/init.meta.json",
            br#"{ "attributes": { "Hot": true } }"#,
        );
        let applied = synced.touch(&folder, &["src/init.meta.json"]);

        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].updated[0].properties, [Ustr::from("Attributes")]);
        let tree = &synced.core.tree;
        assert_eq!(tree.instance(named(tree, SHARED)).unwrap().name, "Shared");
        assert_eq!(
            synced.property(SHARED, "Archivable"),
            Some(Variant::Bool(false))
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_is_reported_and_the_tree_keeps_what_it_had() {
        let folder = laid_out(&[
            ("src/Maths.luau", b"return 1"),
            ("src/Maths.meta.json", b"{}"),
        ]);
        let project = project(&folder, PROJECT);
        let mut synced = started(&project);
        let root = folder.path().canonicalize().unwrap();

        write(&folder, "src/Maths.meta.json", b"{ nope");
        let changes = synced.files.changed(
            &[root.join("src/Maths.meta.json")],
            &synced.core.tree,
            synced.core.journal.revision(),
        );

        assert!(changes.changes.is_empty());
        assert_eq!(changes.notes.len(), 1);
        assert!(
            changes.notes[0].contains("Maths.meta.json"),
            "{:?}",
            changes.notes
        );
        assert!(
            synced
                .property(&format!("{SHARED}.Maths"), "Source")
                .is_some()
        );
    }

    const PLACE_WITH_PACKAGES: &str = r#"{
        "name": "game",
        "tree": {
            "$className": "DataModel",
            "ReplicatedStorage": {
                "Shared": { "$path": "src" },
                "Packages": { "$path": "Packages" }
            }
        }
    }"#;

    fn with_aliases() -> TempDir {
        laid_out(&[
            (
                ".luaurc",
                br#"{ "aliases": { "packages": "./Packages/", "shared": "src", "lune": "~/.lune/" } }"#,
            ),
            (
                "src/Maths.luau",
                b"local Signal = require(\"@packages/Signal\")\nlocal fs = require(\"@lune/fs\")\nreturn require(\"@shared/Things/Deep\")\n",
            ),
            ("src/Things/Deep.luau", b"return 2\n"),
            ("Packages/Signal.luau", b"return {}\n"),
            (
                "Packages/_Index/signal/.luaurc",
                br#"{ "aliases": { "packages": "./" } }"#,
            ),
            (
                "Packages/_Index/signal/signal/init.luau",
                b"return require(\"@packages/Promise\")\n",
            ),
        ])
    }

    fn source(synced: &Synced, path: &str) -> String {
        match synced.property(&format!("game.ReplicatedStorage.{path}"), "Source") {
            Some(Variant::String(source)) => source,
            other => panic!("{path} has the source {other:?}"),
        }
    }

    #[test]
    fn a_require_through_an_alias_is_read_as_the_game_path_of_the_alias_folder() {
        let folder = with_aliases();
        let project = project(&folder, PLACE_WITH_PACKAGES);
        let synced = started(&project);

        assert_eq!(
            source(&synced, "Shared.Maths"),
            "local Signal = require(\"@game/ReplicatedStorage/Packages/Signal\")\nlocal fs = require(\"@lune/fs\")\nreturn require(\"@game/ReplicatedStorage/Shared/Things/Deep\")\n"
        );
        assert_eq!(
            source(&synced, "Packages._Index.signal.signal"),
            "return require(\"@game/ReplicatedStorage/Packages/_Index/signal/Promise\")\n"
        );
    }

    #[test]
    fn a_file_read_again_has_its_aliases_respelled_from_where_the_folders_now_stand() {
        let folder = with_aliases();
        let project = project(&folder, PLACE_WITH_PACKAGES);
        let mut synced = started(&project);

        write(
            &folder,
            "src/Maths.luau",
            b"return require(\"@packages/Signal\")\n",
        );
        write(
            &folder,
            "src/New/Fresh.luau",
            b"return require(\"@shared/New/Other\")\n",
        );
        write(
            &folder,
            "Packages/_Index/signal/signal/init.luau",
            b"return require(\"@packages/Other\")\n",
        );
        synced.touch(
            &folder,
            &["src/Maths.luau", "src/New", "Packages/_Index/signal"],
        );

        assert_eq!(
            source(&synced, "Shared.Maths"),
            "return require(\"@game/ReplicatedStorage/Packages/Signal\")\n"
        );
        assert_eq!(
            source(&synced, "Shared.New.Fresh"),
            "return require(\"@game/ReplicatedStorage/Shared/New/Other\")\n"
        );
        assert_eq!(
            source(&synced, "Packages._Index.signal.signal"),
            "return require(\"@game/ReplicatedStorage/Packages/_Index/signal/Other\")\n"
        );
    }

    #[test]
    fn a_changed_alias_file_is_watched_and_asks_for_a_restart() {
        let folder = with_aliases();
        let project = project(&folder, PLACE_WITH_PACKAGES);
        let mut synced = started(&project);
        let aliases = folder.path().canonicalize().unwrap().join(".luaurc");

        let changes = synced.files.changed(
            &[aliases.clone(), aliases.clone()],
            &synced.core.tree,
            synced.core.journal.revision(),
        );

        assert_eq!(
            changes.notes,
            [format!(
                "{} changed; restart tether to use it",
                aliases.display()
            )]
        );
        assert!(changes.changes.is_empty());
        assert!(synced.files.watched().contains(&aliases));
    }
}
