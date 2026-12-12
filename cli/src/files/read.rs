use super::forms::{self, Form, Kind, Source, json_model, json_module, meta, model, script, text};
use super::names;
use crate::binary::Lost;
use crate::files::json;
use crate::project::{DEFAULT_FILE, Node, Project};
use crate::reflection;
use rayon::prelude::*;
use rbx_dom_weak::types::{Attributes, Ref, Variant};
use rbx_dom_weak::{InstanceBuilder, Ustr};
use std::fs;
use std::path::{Path, PathBuf};

const ATTRIBUTES: &str = "Attributes";
const PLACE: &str = "DataModel";
const FOLDER: &str = "Folder";

pub struct Described {
    pub root: InstanceBuilder,
    pub class: Ustr,
    pub sources: Vec<(Ref, Source)>,
    pub unknown: Vec<(Ref, Vec<Ustr>)>,
    pub open: Vec<Ref>,
    pub lost: Vec<(PathBuf, Lost)>,
    pub seen: Vec<(PathBuf, u64)>,
    pub nested: Vec<Nested>,
    pub ids: Vec<(Ref, String)>,
    children: Vec<Ustr>,
}

pub struct Nested {
    pub root: Ref,
    pub entry: PathBuf,
    pub file: PathBuf,
    pub named: Vec<PathBuf>,
}

pub struct Reader<'a> {
    pub project: &'a Project,
}

impl Reader<'_> {
    pub fn whole(&self) -> Result<Described, String> {
        self.node(&self.project.name, &self.project.tree, None)?
            .ok_or_else(|| "the project's root points at nothing".to_string())
    }

    pub fn at(&self, path: &Path) -> Result<Option<Described>, String> {
        match rooted_at(&self.project.name, &self.project.tree, path) {
            Some(rooted) if path.exists() => self.node(rooted.name, rooted.node, rooted.parent),
            Some(_) => Ok(None),
            None => self.entry(path),
        }
    }

    pub fn entry(&self, path: &Path) -> Result<Option<Described>, String> {
        if !self.is_read(path) {
            return Ok(None);
        }
        let Ok(found) = fs::metadata(path) else {
            return Ok(None);
        };
        if found.is_dir() {
            if !self.holds_a_file(path) {
                return Ok(None);
            }
            return self.directory(path).map(Some);
        }
        let name = file_name(path);
        let Some(named) = forms::named(&name) else {
            return Ok(None);
        };
        if named.stem == forms::INIT {
            return Ok(None);
        }
        let at = |problem: String| format!("{}: {problem}", path.display());
        let bytes = fs::read(path).map_err(|error| at(error.to_string()))?;
        let seen = (path.to_path_buf(), hash(&bytes));
        let mut described = match named.kind {
            Kind::Meta => return Ok(None),
            Kind::Project => return self.nested(path, path).map(Some),
            Kind::Json => Described::of(
                json_module::read(&bytes, &named.stem).map_err(at)?,
                json_module::CLASS,
                Source {
                    form: Form::Json,
                    path: path.to_path_buf(),
                    init: None,
                },
            ),
            Kind::Text => Described::of(
                text::read(&bytes, &named.stem),
                text::CLASS,
                Source {
                    form: Form::Text,
                    path: path.to_path_buf(),
                    init: None,
                },
            ),
            Kind::Script(script) => {
                let builder = script::read(
                    script,
                    &named.stem,
                    &bytes,
                    self.project.emit_legacy_scripts,
                );
                Described::of(
                    builder,
                    script.class(self.project.emit_legacy_scripts),
                    Source {
                        form: Form::Script(script),
                        path: path.to_path_buf(),
                        init: None,
                    },
                )
            }
            Kind::Model => {
                let model = model::read(&bytes, &named.stem).map_err(at)?;
                let mut described = Described::of(
                    model.root,
                    &model.class,
                    Source {
                        form: Form::Model,
                        path: path.to_path_buf(),
                        init: None,
                    },
                );
                described.unknown = model.unknown;
                described.lost = model
                    .lost
                    .into_iter()
                    .map(|lost| (path.to_path_buf(), lost))
                    .collect();
                described.seen.push(seen);
                return Ok(Some(described));
            }
            Kind::JsonModel => {
                let model = json_model::read(&bytes, &named.stem).map_err(at)?;
                let mut described = Described::of(
                    model.root,
                    &model.class,
                    Source {
                        form: Form::JsonModel,
                        path: path.to_path_buf(),
                        init: None,
                    },
                );
                described.ids = model.ids;
                described.seen.push(seen);
                return Ok(Some(described));
            }
        };
        described.seen.push(seen);
        let meta_path = described.sources[0].1.meta();
        self.with_meta(described, &meta_path, false).map(Some)
    }

    /// Whether tether reads what is at a path, as its name and the project's ignore globs decide.
    fn is_read(&self, path: &Path) -> bool {
        !file_name(path).starts_with('.') && !self.project.is_ignored(path)
    }

    /// Whether a directory holds a file, in itself or in a directory beneath it that tether reads.
    /// Git keeps no directory without a file, so tether leaves one out, as a fresh clone lacks it.
    pub fn holds_a_file(&self, path: &Path) -> bool {
        let Ok(entries) = fs::read_dir(path) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => self.is_read(&path) && self.holds_a_file(&path),
                _ => true,
            }
        })
    }

    fn nested(&self, file: &Path, entry: &Path) -> Result<Described, String> {
        let project = Project::load(file)?;
        let mut described = Reader { project: &project }.whole()?;
        described.nested.push(Nested {
            root: described.root.referent(),
            entry: entry.to_path_buf(),
            file: project.file.clone(),
            named: project.tree.paths_named().into_iter().collect(),
        });
        Ok(described)
    }

    fn directory(&self, path: &Path) -> Result<Described, String> {
        let at = |problem: String| format!("{}: {problem}", path.display());
        let project_file = path.join(DEFAULT_FILE);
        if project_file.is_file() {
            return self.nested(&project_file, path);
        }
        let mut entries: Vec<PathBuf> = fs::read_dir(path)
            .map_err(|error| at(error.to_string()))?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .collect();
        let stem = |entry: &PathBuf| {
            let name = file_name(entry);
            forms::named(&name).map_or(name, |named| named.stem)
        };
        entries.sort_by(|one, other| {
            names::in_numbered_order(&stem(one), &stem(other)).then_with(|| one.cmp(other))
        });

        let name = file_name(path);
        let mut inits = entries.iter().filter_map(|entry| {
            let named = forms::named(&file_name(entry))?;
            (named.stem == forms::INIT && named.kind.is_init() && entry.is_file())
                .then_some((entry, named.kind))
        });
        let init = inits.next();
        if let Some((second, _)) = inits.next() {
            return Err(at(format!(
                "holds more than one init file; {} is the second",
                file_name(second)
            )));
        }

        let source = |form: Form| Source {
            form,
            path: path.to_path_buf(),
            init: init.map(|(file, _)| file_name(file)),
        };
        let mut described = match init {
            Some((file, Kind::Script(script))) => {
                let bytes = fs::read(file).map_err(|error| at(error.to_string()))?;
                let emits_legacy = self.project.emit_legacy_scripts;
                let mut described = Described::of(
                    script::read(script, &name, &bytes, emits_legacy),
                    script.class(emits_legacy),
                    source(Form::Script(script)),
                );
                described.seen.push((file.clone(), hash(&bytes)));
                described
            }
            Some((file, Kind::Model)) => {
                let bytes = fs::read(file).map_err(|error| at(error.to_string()))?;
                let model = model::read(&bytes, &name)
                    .map_err(|problem| format!("{}: {problem}", file.display()))?;
                let mut described = Described::of(model.root, &model.class, source(Form::Model));
                described.unknown = model.unknown;
                described.lost = model
                    .lost
                    .into_iter()
                    .map(|lost| (file.clone(), lost))
                    .collect();
                described.seen.push((file.clone(), hash(&bytes)));
                described
            }
            _ => Described::of(
                InstanceBuilder::new("Folder").with_name(&name),
                "Folder",
                source(Form::Directory),
            ),
        };
        let meta_path = described.sources[0].1.meta();
        described = self.with_meta(described, &meta_path, init.is_none())?;
        let kept_empty = path.join(forms::KEPT_EMPTY);
        if let Ok(bytes) = fs::read(&kept_empty) {
            described.seen.push((kept_empty, hash(&bytes)));
        }

        let children: Vec<Result<Option<Described>, String>> =
            entries.par_iter().map(|entry| self.entry(entry)).collect();
        for child in children {
            if let Some(child) = child? {
                described.take(child);
            }
        }
        Ok(described)
    }

    fn with_meta(
        &self,
        mut described: Described,
        path: &Path,
        may_set_class: bool,
    ) -> Result<Described, String> {
        let Ok(bytes) = fs::read(path) else {
            return Ok(described);
        };
        let at = |problem: String| format!("{}: {problem}", path.display());
        described.seen.push((path.to_path_buf(), hash(&bytes)));
        let meta = meta::read(&bytes).map_err(at)?;
        if let Some(class_name) = &meta.class_name {
            if !may_set_class {
                return Err(at(
                    "`className` only belongs in the init.meta.json of a directory without an init file"
                        .to_string(),
                ));
            }
            described.root.set_class(class_name.as_str());
            described.class = class_name.as_str().into();
        }
        let class = described.class;
        described.root = meta::apply(&meta, described.root, &class).map_err(at)?;
        if meta.ignore_unknown == Some(true) {
            described.open.push(described.root.referent());
        }
        Ok(described)
    }

    /// Describes a project node and its children, or nothing when an optional `$path` leads nowhere.
    fn node(
        &self,
        name: &str,
        node: &Node,
        parent: Option<&str>,
    ) -> Result<Option<Described>, String> {
        let mut described = match &node.path {
            Some(path) => {
                let read = match self.entry(path)? {
                    None if path.is_dir() && self.is_read(path) => Some(self.directory(path)?),
                    read => read,
                };
                let mut described = match read {
                    Some(described) => described,
                    None if node.optional => return Ok(None),
                    None => {
                        return Err(format!(
                            "{}: `{name}` points here, but nothing tether reads is here",
                            path.display()
                        ));
                    }
                };
                described.root.set_name(name);
                let is_a_plain_directory =
                    described.sources[0].1.form == Form::Directory && described.class == FOLDER;
                let class_name = match &node.class_name {
                    Some(class_name) => Some(class_name.as_str()),
                    None if is_a_plain_directory => inferred(name, parent),
                    None => None,
                };
                if let Some(class_name) = class_name
                    && class_name != described.class.as_str()
                {
                    if described.sources[0].1.form != Form::Directory {
                        return Err(format!(
                            "`{name}` is given the class {class_name}, but {} is a {}",
                            path.display(),
                            described.class
                        ));
                    }
                    described.root.set_class(class_name);
                    described.class = class_name.into();
                }
                if node.ignore_unknown == Some(true) {
                    described.open.push(described.root.referent());
                }
                described
            }
            None => {
                let class = node
                    .class_name
                    .as_deref()
                    .or_else(|| inferred(name, parent))
                    .ok_or_else(|| format!("`{name}` needs a `$className` or a `$path`"))?;
                let mut described = Described::of(
                    InstanceBuilder::new(class).with_name(name),
                    class,
                    Source {
                        form: Form::Project,
                        path: self.project.file.clone(),
                        init: None,
                    },
                );
                if node.ignore_unknown != Some(false) {
                    described.open.push(described.root.referent());
                }
                described
            }
        };

        let class = described.class;
        for (property, written) in &node.properties {
            let property = reflection::canonical_name(&class, property);
            let value = json::resolved(&class, property, written)
                .map_err(|problem| format!("`{name}`: {problem}"))?;
            described.root.add_property(property, value);
        }
        if !node.attributes.is_empty() {
            let attributes: Attributes = json::attributes(&node.attributes)
                .map_err(|problem| format!("`{name}`: {problem}"))?;
            described
                .root
                .add_property(ATTRIBUTES, Variant::from(attributes));
        }
        for child in &node.children {
            if let Some(child) = self.node(&child.name, &child.node, Some(&class))? {
                described.take(child);
            }
        }
        if described.sources[0].1.form == Form::Directory {
            described.provide();
        }
        Ok(Some(described))
    }
}

impl Described {
    fn of(root: InstanceBuilder, class: &str, source: Source) -> Described {
        Described {
            sources: vec![(root.referent(), source)],
            class: class.into(),
            root,
            unknown: Vec::new(),
            open: Vec::new(),
            lost: Vec::new(),
            seen: Vec::new(),
            nested: Vec::new(),
            ids: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Adds each child Studio always makes under this class that the files lack. It has no file
    /// until something is written to it, so a place's own one is kept rather than emptied.
    fn provide(&mut self) {
        for class in reflection::provided_under(&self.class) {
            if !self.children.iter().any(|child| child == class) {
                self.children.push(class.into());
                self.root
                    .add_child(InstanceBuilder::new(class).with_name(class));
            }
        }
    }

    fn take(&mut self, child: Described) {
        self.children.push(child.class);
        self.root.add_child(child.root);
        self.sources.extend(child.sources);
        self.unknown.extend(child.unknown);
        self.open.extend(child.open);
        self.lost.extend(child.lost);
        self.seen.extend(child.seen);
        self.nested.extend(child.nested);
        self.ids.extend(child.ids);
    }
}

pub struct Rooted<'a> {
    pub name: &'a str,
    pub node: &'a Node,
    pub parent: Option<&'a str>,
}

fn inferred<'a>(name: &'a str, parent: Option<&str>) -> Option<&'a str> {
    let is_named_for_its_class = match parent {
        Some(PLACE) => reflection::is_service(name),
        Some(parent) => reflection::provided_under(parent).any(|child| child == name),
        None => false,
    };
    is_named_for_its_class.then_some(name)
}

/// Finds the project node whose `$path` is the given path, with the class of its parent node,
/// so that it is read again with the class it was inferred to have the first time.
pub fn rooted_at<'a>(name: &'a str, node: &'a Node, path: &Path) -> Option<Rooted<'a>> {
    rooted_under(name, node, path, None)
}

/// Finds the project node at a path among a node and its descendants, given its parent's class.
fn rooted_under<'a>(
    name: &'a str,
    node: &'a Node,
    path: &Path,
    parent: Option<&'a str>,
) -> Option<Rooted<'a>> {
    if node.path.as_deref() == Some(path) {
        return Some(Rooted { name, node, parent });
    }
    let class = node
        .class_name
        .as_deref()
        .or_else(|| inferred(name, parent));
    node.children
        .iter()
        .find_map(|child| rooted_under(&child.name, &child.node, path, class))
}

pub fn hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::binary::{self, Packing};
    use rbx_dom_weak::WeakDom;
    use rbx_dom_weak::types::Enum;
    use tempfile::TempDir;

    pub fn laid_out(files: &[(&str, &[u8])]) -> TempDir {
        let folder = tempfile::tempdir().unwrap();
        for (path, bytes) in files {
            let path = folder.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        folder
    }

    pub fn project(folder: &TempDir, text: &str) -> Project {
        let file = folder.path().join("default.project.json");
        fs::write(&file, text).unwrap();
        Project::load(&file).unwrap()
    }

    pub fn model(root: InstanceBuilder) -> Vec<u8> {
        let dom = WeakDom::new(root);
        binary::write(&dom, &[dom.root_ref()], Packing::Compressed).unwrap()
    }

    const PLACE_OF_SRC: &str = r#"{
        "name": "game",
        "emitLegacyScripts": false,
        "globIgnorePaths": ["**/*.story.luau"],
        "tree": {
            "$className": "DataModel",
            "ReplicatedStorage": { "Shared": { "$path": "src" } },
            "Lighting": { "$properties": { "Brightness": 3 }, "$attributes": { "Night": true } }
        }
    }"#;

    #[test]
    fn a_service_folder_read_again_keeps_the_class_its_name_gives_it() {
        let folder = laid_out(&[("lighting/.gitkeep", b"")]);
        let project = project(
            &folder,
            r#"{ "name": "game", "tree": { "$className": "DataModel",
                "Lighting": { "$path": "lighting" } } }"#,
        );
        let reader = Reader { project: &project };
        let lighting = folder.path().canonicalize().unwrap().join("lighting");
        let again = reader.at(&lighting).unwrap().unwrap();
        assert_eq!(again.class.as_str(), "Lighting");
    }

    fn read(files: &[(&str, &[u8])]) -> (WeakDom, Described) {
        let folder = laid_out(files);
        let project = project(&folder, PLACE_OF_SRC);
        let mut described = Reader { project: &project }.whole().unwrap();
        let root = std::mem::replace(&mut described.root, InstanceBuilder::empty());
        (WeakDom::new(root), described)
    }

    fn at<'a>(dom: &'a WeakDom, path: &str) -> &'a rbx_dom_weak::Instance {
        path.split('/').fold(dom.root(), |instance, name| {
            instance
                .children()
                .iter()
                .map(|&child| dom.get_by_ref(child).unwrap())
                .find(|child| child.name == name)
                .unwrap_or_else(|| panic!("nothing is named {name} in {path}"))
        })
    }

    fn property<'a>(instance: &'a rbx_dom_weak::Instance, name: &str) -> Option<&'a Variant> {
        instance.properties.get(&Ustr::from(name))
    }

    #[test]
    fn an_optional_path_that_leads_nowhere_leaves_its_node_out() {
        const OPTIONAL: &str = r#"{
            "name": "tools",
            "tree": {
                "$className": "Folder",
                "Dev": { "$path": { "optional": "dev" } },
                "Kept": { "$path": "kept" }
            }
        }"#;
        let names = |files: &[(&str, &[u8])]| -> Vec<String> {
            let folder = laid_out(files);
            let project = project(&folder, OPTIONAL);
            let mut described = Reader { project: &project }.whole().unwrap();
            let root = std::mem::replace(&mut described.root, InstanceBuilder::empty());
            let dom = WeakDom::new(root);
            dom.root()
                .children()
                .iter()
                .map(|&child| dom.get_by_ref(child).unwrap().name.clone())
                .collect()
        };

        assert_eq!(names(&[("kept/a.luau", b"")]), ["Kept"]);
        assert_eq!(
            names(&[("kept/a.luau", b""), ("dev/b.luau", b"")]),
            ["Dev", "Kept"]
        );
    }

    fn read_with_folders(files: &[(&str, &[u8])], folders: &[&str]) -> WeakDom {
        let folder = laid_out(files);
        for made in folders {
            fs::create_dir_all(folder.path().join(made)).unwrap();
        }
        let project = project(&folder, PLACE_OF_SRC);
        let mut described = Reader { project: &project }.whole().unwrap();
        WeakDom::new(std::mem::replace(
            &mut described.root,
            InstanceBuilder::empty(),
        ))
    }

    fn children_of(dom: &WeakDom, path: &str) -> Vec<String> {
        let mut names: Vec<String> = at(dom, path)
            .children()
            .iter()
            .map(|&child| dom.get_by_ref(child).unwrap().name.clone())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_directory_without_a_file_anywhere_beneath_it_is_left_out() {
        let dom = read_with_folders(
            &[("src/Kept/Module.luau", b"return 1")],
            &["src/Empty", "src/Hollow/Deeper/Deepest", "src/Kept/Empty"],
        );
        assert_eq!(children_of(&dom, "ReplicatedStorage/Shared"), ["Kept"]);
        assert_eq!(
            children_of(&dom, "ReplicatedStorage/Shared/Kept"),
            ["Module"]
        );
    }

    #[test]
    fn any_file_keeps_its_directory() {
        let dom = read_with_folders(
            &[
                ("src/Marked/.gitkeep", b""),
                (
                    "src/Described/init.meta.json",
                    br#"{ "className": "Configuration" }"#,
                ),
                ("src/Unread/picture.png", b""),
                ("src/Above/Below/.gitkeep", b""),
            ],
            &[],
        );
        assert_eq!(
            children_of(&dom, "ReplicatedStorage/Shared"),
            ["Above", "Described", "Marked", "Unread"]
        );
        assert_eq!(
            at(&dom, "ReplicatedStorage/Shared/Described").class,
            "Configuration"
        );
        assert_eq!(
            children_of(&dom, "ReplicatedStorage/Shared/Above"),
            ["Below"]
        );
    }

    #[test]
    fn an_empty_directory_the_project_names_is_still_read() {
        let dom = read_with_folders(&[], &["src"]);
        assert_eq!(children_of(&dom, "ReplicatedStorage"), ["Shared"]);
    }

    #[test]
    fn numbered_siblings_are_read_in_the_order_of_their_numbers() {
        let (dom, _) = read(&[
            ("src/Part.luau", b"return 1"),
            ("src/Part.__2.luau", b"return 2"),
            ("src/Part.__3/init.luau", b"return 3"),
            ("src/Part.__10.luau", b"return 10"),
            ("src/Part.__11.luau", b"return 11"),
        ]);

        let sources: Vec<Option<&Variant>> = at(&dom, "ReplicatedStorage/Shared")
            .children()
            .iter()
            .map(|&child| property(dom.get_by_ref(child).unwrap(), "Source"))
            .collect();
        let expected = ["return 1", "return 2", "return 3", "return 10", "return 11"]
            .map(|source| Variant::String(source.to_string()));
        assert_eq!(sources, expected.iter().map(Some).collect::<Vec<_>>());
    }

    #[test]
    fn a_folder_holding_a_project_file_reads_as_that_project() {
        let (dom, described) = read(&[
            ("src/Packages/Promise.luau", b"return 1\n"),
            (
                "src/Packages/_Index/promise/default.project.json",
                br#"{ "name": "promise", "tree": { "$path": "lib" } }"#,
            ),
            ("src/Packages/_Index/promise/lib/init.luau", b"return 2\n"),
            ("src/Packages/_Index/promise/modules/Junk.luau", b"ignored"),
        ]);

        let promise = at(&dom, "ReplicatedStorage/Shared/Packages/_Index/promise");
        assert_eq!(promise.class, "ModuleScript");
        assert!(promise.children().is_empty());
        assert_eq!(described.nested.len(), 1);
        let nested = &described.nested[0];
        assert!(nested.entry.ends_with("src/Packages/_Index/promise"));
        assert!(nested.file.ends_with("promise/default.project.json"));
        assert_eq!(nested.named.len(), 1);
        assert!(nested.named[0].ends_with("promise/lib"));
    }

    #[test]
    fn a_project_file_a_node_points_at_is_read_under_the_nodes_name() {
        let folder = laid_out(&[
            (
                "inner.project.json",
                br#"{ "name": "inner", "tree": { "$className": "Folder", "Data": { "$path": "data" } } }"#,
            ),
            ("data/A.luau", b"return 1\n"),
        ]);
        let project = project(
            &folder,
            r#"{ "name": "game", "tree": { "$className": "DataModel",
                "ReplicatedStorage": { "Inner": { "$path": "inner.project.json" } } } }"#,
        );

        let described = Reader { project: &project }.whole().unwrap();
        let dom = WeakDom::new(described.root);

        let inner = at(&dom, "ReplicatedStorage/Inner");
        assert_eq!(inner.class, "Folder");
        assert_eq!(
            at(&dom, "ReplicatedStorage/Inner/Data/A").class,
            "ModuleScript"
        );
    }

    #[test]
    fn a_json_file_reads_as_a_module_returning_its_data() {
        let (dom, described) = read(&[
            ("src/Flags.json", br#"{ "on": true }"#),
            (
                "src/Flags.meta.json",
                br#"{ "properties": { "Archivable": false } }"#,
            ),
        ]);

        let flags = at(&dom, "ReplicatedStorage/Shared/Flags");
        assert_eq!(flags.class, "ModuleScript");
        assert_eq!(
            property(flags, "Source"),
            Some(&Variant::String("return {\n\ton = true,\n}".to_string()))
        );
        assert_eq!(property(flags, "Archivable"), Some(&Variant::Bool(false)));
        assert_eq!(at(&dom, "ReplicatedStorage/Shared").children().len(), 1);
        assert!(
            described
                .sources
                .iter()
                .any(|(_, source)| source.form == Form::Json)
        );
    }

    #[test]
    fn a_project_becomes_its_services_with_each_path_read_under_them() {
        let (dom, described) = read(&[
            ("src/Maths.luau", b"return 1\n"),
            ("src/Run.server.luau", b"print()\r\n"),
            ("src/ui/Button.luau", b"return {}"),
            ("src/ui/Button.story.luau", b"ignored"),
            ("src/notes.md", b"ignored"),
            ("src/.hidden/x.luau", b"ignored"),
        ]);

        assert_eq!(dom.root().class, "DataModel");
        assert_eq!(dom.root().name, "game");
        let shared = at(&dom, "ReplicatedStorage/Shared");
        assert_eq!(shared.class, "Folder");
        assert_eq!(shared.children().len(), 3);
        assert_eq!(
            at(&dom, "ReplicatedStorage/Shared/Maths").class,
            "ModuleScript"
        );
        let run = at(&dom, "ReplicatedStorage/Shared/Run");
        assert_eq!(run.class, "Script");
        assert_eq!(
            property(run, "Source"),
            Some(&Variant::String("print()\n".to_string()))
        );
        assert_eq!(
            property(run, "RunContext"),
            Some(&Enum::from_u32(reflection::enum_item("RunContext", "Server").unwrap()).into())
        );
        assert_eq!(at(&dom, "ReplicatedStorage/Shared/ui").children().len(), 1);
        assert_eq!(
            property(at(&dom, "Lighting"), "Brightness"),
            Some(&Variant::Float32(3.0))
        );
        assert_eq!(
            property(at(&dom, "Lighting"), "Attributes"),
            Some(&Attributes::new().with("Night", true).into())
        );
        assert_eq!(described.sources.len(), 8);
        assert_eq!(described.open.len(), 3);
    }

    #[test]
    fn an_init_file_turns_its_directory_into_that_instance() {
        let (dom, described) = read(&[
            ("src/Lib/init.luau", b"return {}"),
            ("src/Lib/Part.luau", b"return 1"),
            (
                "src/Plain/init.meta.json",
                br#"{ "className": "Configuration", "ignoreUnknownInstances": true }"#,
            ),
            (
                "src/Tower/init.rbxm",
                &model(InstanceBuilder::new("Model").with_name("Tower")),
            ),
            ("src/Tower/Fire.server.luau", b""),
        ]);

        let lib = at(&dom, "ReplicatedStorage/Shared/Lib");
        assert_eq!(lib.class, "ModuleScript");
        assert_eq!(lib.children().len(), 1);
        assert_eq!(
            at(&dom, "ReplicatedStorage/Shared/Plain").class,
            "Configuration"
        );
        let tower = at(&dom, "ReplicatedStorage/Shared/Tower");
        assert_eq!(tower.class, "Model");
        assert_eq!(tower.children().len(), 1);
        let nested = described
            .sources
            .iter()
            .filter(|(_, source)| source.init.is_some())
            .count();
        assert_eq!(nested, 2);
        assert_eq!(described.open.len(), 4);
    }

    #[test]
    fn a_meta_file_beside_a_script_sets_its_properties_and_name() {
        let (dom, _) = read(&[
            ("src/a_b.luau", b"return 1"),
            (
                "src/a_b.meta.json",
                br#"{ "name": "a+b", "properties": { "Archivable": false } }"#,
            ),
        ]);

        let script = at(&dom, "ReplicatedStorage/Shared/a+b");
        assert_eq!(script.class, "ModuleScript");
        assert_eq!(property(script, "Archivable"), Some(&Variant::Bool(false)));
    }

    #[test]
    fn a_model_file_is_one_instance_with_everything_under_it() {
        let (dom, described) = read(&[(
            "src/House.rbxm",
            &model(
                InstanceBuilder::new("Model")
                    .with_name("House")
                    .with_child(InstanceBuilder::new("Part").with_name("Door")),
            ),
        )]);

        let house = at(&dom, "ReplicatedStorage/Shared/House");
        assert_eq!(house.class, "Model");
        assert_eq!(
            at(&dom, "ReplicatedStorage/Shared/House/Door").class,
            "Part"
        );
        let models: Vec<&Source> = described
            .sources
            .iter()
            .map(|(_, source)| source)
            .filter(|source| source.form == Form::Model)
            .collect();
        assert_eq!(models.len(), 1);
        assert!(models[0].init.is_none());
    }

    #[test]
    fn problems_name_the_file_they_are_in() {
        let refusal = |files: &[(&str, &[u8])], text: &str| {
            let folder = laid_out(files);
            let project = project(&folder, text);
            let problem = Reader { project: &project }.whole().err().unwrap();
            problem
                .replace(
                    &folder.path().canonicalize().unwrap().display().to_string(),
                    "",
                )
                .replace('\\', "/")
        };

        assert_eq!(
            refusal(
                &[("src/a.meta.json", b"{"), ("src/a.luau", b"")],
                PLACE_OF_SRC
            ),
            "/src/a.meta.json: EOF while parsing an object at line 1 column 1"
        );
        assert_eq!(
            refusal(&[("src/a.rbxm", b"junk")], PLACE_OF_SRC),
            "/src/a.rbxm: not a Roblox binary file"
        );
        assert_eq!(
            refusal(
                &[("src/init.luau", b""), ("src/init.server.luau", b"")],
                PLACE_OF_SRC
            ),
            "/src: holds more than one init file; init.server.luau is the second"
        );
        assert_eq!(
            refusal(&[], PLACE_OF_SRC),
            "/src: `Shared` points here, but nothing tether reads is here"
        );
        assert_eq!(
            refusal(
                &[],
                r#"{ "tree": { "$className": "DataModel", "Stuff": {} } }"#
            ),
            "`Stuff` needs a `$className` or a `$path`"
        );
    }
}
