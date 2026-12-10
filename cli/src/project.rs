use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const DEFAULT_FILE: &str = "default.project.json";

const READ_BUT_UNUSED: [&str; 7] = [
    "servePort",
    "serveAddress",
    "placeId",
    "gameId",
    "servePlaceIds",
    "blockedPlaceIds",
    "syncRules",
];

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[derive(Debug)]
pub struct Project {
    pub name: String,
    pub file: PathBuf,
    pub folder: PathBuf,
    pub tree: Node,
    pub emit_legacy_scripts: bool,
    pub warnings: Vec<String>,
    ignored: GlobSet,
    models: GlobSet,
    ignored_trees: Vec<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Node {
    pub class_name: Option<String>,
    pub path: Option<PathBuf>,
    /// Whether a `$path` that leads nowhere leaves the node out instead of failing.
    pub optional: bool,
    pub properties: Map<String, Value>,
    pub attributes: Map<String, Value>,
    pub ignore_unknown: Option<bool>,
    pub children: Vec<Child>,
}

#[derive(Debug, PartialEq)]
pub struct Child {
    pub name: String,
    pub node: Node,
}

impl Node {
    pub fn paths_named(&self) -> HashSet<PathBuf> {
        let mut paths: HashSet<PathBuf> = self.path.iter().cloned().collect();
        for child in &self.children {
            paths.extend(child.node.paths_named());
        }
        paths
    }
}

impl Project {
    pub fn load(path: &Path) -> Result<Project, String> {
        let file = if path.is_dir() {
            path.join(DEFAULT_FILE)
        } else {
            path.to_path_buf()
        };
        let text =
            fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        let file =
            fs::canonicalize(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        Project::parse(&text, &file).map_err(|problem| format!("{}: {problem}", file.display()))
    }

    pub fn parse(text: &str, file: &Path) -> Result<Project, String> {
        let folder = file.parent().unwrap_or(Path::new(".")).to_path_buf();
        let value: Value =
            serde_json::from_str(&without_comments(text)).map_err(|error| error.to_string())?;
        let Value::Object(fields) = value else {
            return Err("a project file is an object".to_string());
        };

        let mut project = Project {
            name: String::new(),
            file: file.to_path_buf(),
            tree: Node::default(),
            emit_legacy_scripts: true,
            warnings: Vec::new(),
            ignored: GlobSet::empty(),
            models: GlobSet::empty(),
            ignored_trees: Vec::new(),
            folder,
        };
        let mut has_tree = false;
        for (key, value) in fields {
            match (key.as_str(), value) {
                ("name", Value::String(name)) => project.name = name,
                ("tree", Value::Object(tree)) => {
                    has_tree = true;
                    project.tree = node(tree, "tree", &project.folder, &mut project.warnings)?;
                }
                ("emitLegacyScripts", Value::Bool(emit)) => project.emit_legacy_scripts = emit,
                ("globIgnorePaths", Value::Array(globs)) => {
                    project.ignored = glob_set(
                        &globs,
                        &Globs {
                            setting: "globIgnorePaths",
                            star_stays_in_one_name: false,
                        },
                    )?;
                }
                ("syncbackRules", Value::Object(rules)) => {
                    for (rule, value) in rules {
                        match (rule.as_str(), value) {
                            ("models", Value::Array(globs)) => {
                                project.models = glob_set(
                                    &globs,
                                    &Globs {
                                        setting: "syncbackRules.models",
                                        star_stays_in_one_name: true,
                                    },
                                )?;
                            }
                            ("ignoreTrees", Value::Array(trees)) => {
                                project.ignored_trees = trees
                                    .iter()
                                    .map(|tree| {
                                        tree.as_str()
                                            .map(|tree| tree.trim_matches('/').to_string())
                                            .ok_or_else(|| {
                                                "syncbackRules.ignoreTrees holds text".to_string()
                                            })
                                    })
                                    .collect::<Result<_, _>>()?;
                            }
                            (rule @ ("models" | "ignoreTrees"), _) => {
                                return Err(format!(
                                    "`syncbackRules.{rule}` has the wrong kind of value"
                                ));
                            }
                            (rule, _) => project.warnings.push(format!(
                                "`syncbackRules.{rule}` is a Rojo setting tether does not use"
                            )),
                        }
                    }
                }
                (key, _) if READ_BUT_UNUSED.contains(&key) => project
                    .warnings
                    .push(format!("`{key}` is a Rojo setting tether does not use")),
                (
                    "name" | "tree" | "emitLegacyScripts" | "globIgnorePaths" | "syncbackRules",
                    _,
                ) => {
                    return Err(format!("`{key}` has the wrong kind of value"));
                }
                (key, _) => return Err(format!("`{key}` is not a project setting")),
            }
        }
        if !has_tree {
            return Err("a project file needs a `tree`".to_string());
        }
        if project.name.is_empty() {
            project.name = project
                .folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        Ok(project)
    }

    pub fn key(&self) -> u64 {
        self.file
            .to_string_lossy()
            .bytes()
            .fold(FNV_OFFSET, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
            })
    }

    pub fn is_ignored(&self, path: &Path) -> bool {
        let within = path.strip_prefix(&self.folder).unwrap_or(path);
        self.ignored.is_match(within)
    }

    pub fn is_one_model(&self, instance_path: &str) -> bool {
        self.models.is_match(instance_path)
    }

    /// The tree `syncbackRules.ignoreTrees` lists that holds an instance, named by its path below
    /// the root with `/` between names: the tree itself or anything below it, matched by whole
    /// names, so `Packages` does not hold `PackagesOld`.
    pub fn ignored_tree(&self, instance_path: &str) -> Option<&str> {
        self.ignored_trees
            .iter()
            .find(|tree| {
                instance_path
                    .strip_prefix(tree.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
            .map(String::as_str)
    }

    pub fn is_a_place(&self) -> bool {
        self.tree.class_name.as_deref() == Some("DataModel")
    }
}

struct Globs<'a> {
    setting: &'a str,
    star_stays_in_one_name: bool,
}

fn glob_set(globs: &[Value], kind: &Globs) -> Result<GlobSet, String> {
    let mut set = GlobSetBuilder::new();
    for glob in globs {
        let glob = glob
            .as_str()
            .ok_or_else(|| format!("{} holds text", kind.setting))?;
        set.add(
            GlobBuilder::new(glob)
                .literal_separator(kind.star_stays_in_one_name)
                .build()
                .map_err(|error| error.to_string())?,
        );
    }
    set.build().map_err(|error| error.to_string())
}

fn node(
    fields: Map<String, Value>,
    named: &str,
    folder: &Path,
    warnings: &mut Vec<String>,
) -> Result<Node, String> {
    let mut read = Node::default();
    for (key, value) in fields {
        let wrong = || format!("`{key}` in `{named}` has the wrong kind of value");
        match (key.as_str(), value) {
            ("$className", Value::String(class_name)) => read.class_name = Some(class_name),
            ("$path", Value::String(path)) => read.path = Some(normalized(&folder.join(path))),
            ("$path", Value::Object(path)) => match path.get("optional") {
                Some(Value::String(optional)) if path.len() == 1 => {
                    read.path = Some(normalized(&folder.join(optional)));
                    read.optional = true;
                }
                _ => return Err(wrong()),
            },
            ("$properties", Value::Object(properties)) => read.properties = properties,
            ("$attributes", Value::Object(attributes)) => read.attributes = attributes,
            ("$ignoreUnknownInstances", Value::Bool(ignore)) => read.ignore_unknown = Some(ignore),
            ("$id", _) => warnings.push(format!(
                "`$id` in `{named}` is a Rojo setting tether does not use"
            )),
            (key, _) if key.starts_with('$') => {
                return Err(match key {
                    "$className"
                    | "$path"
                    | "$properties"
                    | "$attributes"
                    | "$ignoreUnknownInstances" => wrong(),
                    _ => format!("`{key}` in `{named}` is not a project setting"),
                });
            }
            (_, Value::Object(child)) => {
                let node = node(child, &key, folder, warnings)?;
                read.children.push(Child { name: key, node });
            }
            _ => return Err(wrong()),
        }
    }
    Ok(read)
}

pub fn normalized(path: &Path) -> PathBuf {
    let mut parts = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts
}

pub fn without_comments(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    let mut in_text = false;
    while let Some(character) = characters.next() {
        if in_text {
            kept.push(character);
            match character {
                '\\' => kept.extend(characters.next()),
                '"' => in_text = false,
                _ => {}
            }
            continue;
        }
        match (character, characters.peek()) {
            ('"', _) => {
                in_text = true;
                kept.push(character);
            }
            ('/', Some('/')) => {
                for skipped in characters.by_ref() {
                    if skipped == '\n' {
                        kept.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                characters.next();
                let mut last = ' ';
                for skipped in characters.by_ref() {
                    if last == '*' && skipped == '/' {
                        break;
                    }
                    if skipped == '\n' {
                        kept.push('\n');
                    }
                    last = skipped;
                }
            }
            (',', _) => {
                let mut ahead = characters.clone();
                let closes = loop {
                    match ahead.next() {
                        Some(next) if next.is_whitespace() => {}
                        Some('}' | ']') => break true,
                        _ => break false,
                    }
                };
                if !closes {
                    kept.push(',');
                }
            }
            _ => kept.push(character),
        }
    }
    kept
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn parsed(text: &str) -> Project {
        Project::parse(text, Path::new("/work/game/default.project.json")).unwrap()
    }

    fn refusal(text: &str) -> String {
        Project::parse(text, Path::new("/work/game/default.project.json")).unwrap_err()
    }

    #[test]
    fn an_optional_path_is_read_and_any_other_object_is_refused() {
        let project = parsed(r#"{ "tree": { "Dev": { "$path": { "optional": "dev" } } } }"#);
        let dev = &project.tree.children[0].node;
        assert_eq!(dev.path.as_deref(), Some(Path::new("/work/game/dev")));
        assert!(dev.optional);

        assert_eq!(
            refusal(r#"{ "tree": { "$path": { "required": "dev" } } }"#),
            "`$path` in `tree` has the wrong kind of value"
        );
    }

    #[test]
    fn a_project_reads_its_name_tree_and_settings() {
        let project = parsed(
            r#"{
                "name": "game",
                "emitLegacyScripts": false,
                "globIgnorePaths": ["**/*.story.luau"],
                "tree": {
                    "$className": "DataModel",
                    "ReplicatedStorage": {
                        "$ignoreUnknownInstances": true,
                        "Shared": { "$path": "src/shared" }
                    },
                    "Lighting": { "$properties": { "Brightness": 2 }, "$attributes": { "Night": true } }
                }
            }"#,
        );

        assert_eq!(project.name, "game");
        assert!(!project.emit_legacy_scripts);
        assert!(project.is_a_place());
        let storage = &project.tree.children[0];
        assert_eq!(storage.name, "ReplicatedStorage");
        assert_eq!(storage.node.ignore_unknown, Some(true));
        assert_eq!(
            storage.node.children[0].node.path.as_deref(),
            Some(Path::new("/work/game/src/shared"))
        );
        let lighting = &project.tree.children[1].node;
        assert_eq!(lighting.properties["Brightness"], 2);
        assert_eq!(lighting.attributes["Night"], true);
    }

    #[test]
    fn a_path_that_climbs_out_of_the_project_folder_is_flattened() {
        let project = parsed(r#"{ "tree": { "$path": "../shared/./lib" } }"#);

        assert_eq!(
            project.tree.path.as_deref(),
            Some(Path::new("/work/shared/lib"))
        );
    }

    #[test]
    fn children_keep_the_order_the_file_gives_them() {
        let project = parsed(r#"{ "tree": { "Zebra": {}, "Apple": {}, "Mango": {} } }"#);

        let names: Vec<&str> = project
            .tree
            .children
            .iter()
            .map(|child| child.name.as_str())
            .collect();
        assert_eq!(names, ["Zebra", "Apple", "Mango"]);
    }

    #[test]
    fn a_project_without_a_name_takes_its_folders() {
        assert_eq!(parsed(r#"{ "tree": {} }"#).name, "game");
    }

    #[test]
    fn comments_and_trailing_commas_are_accepted() {
        let project = parsed(
            "{\n// the name\n\"name\": \"a // b\", /* the\ntree */ \"tree\": { \"A\": {}, },\n}",
        );

        assert_eq!(project.name, "a // b");
        assert_eq!(project.tree.children.len(), 1);
    }

    #[test]
    fn a_comment_keeps_the_line_count_so_errors_point_at_the_right_line() {
        let stripped = without_comments("{\n/* one\ntwo */\n\"a\": 1 // b\n}");

        assert_eq!(stripped.lines().count(), 5);
    }

    #[test]
    fn rojo_settings_tether_does_not_use_are_warned_about() {
        let project = parsed(r#"{ "servePort": 34872, "tree": { "$id": "root" } }"#);

        assert_eq!(
            project.warnings,
            [
                "`servePort` is a Rojo setting tether does not use",
                "`$id` in `tree` is a Rojo setting tether does not use"
            ]
        );
    }

    #[test]
    fn an_unknown_setting_is_refused_by_name() {
        assert_eq!(
            refusal(r#"{ "tree": {}, "treee": {} }"#),
            "`treee` is not a project setting"
        );
        assert_eq!(
            refusal(r#"{ "tree": { "A": { "$clasName": "Part" } } }"#),
            "`$clasName` in `A` is not a project setting"
        );
        assert_eq!(
            refusal(r#"{ "tree": { "$path": 4 } }"#),
            "`$path` in `tree` has the wrong kind of value"
        );
        assert_eq!(
            refusal(r#"{ "name": "x" }"#),
            "a project file needs a `tree`"
        );
    }

    #[test]
    fn ignored_paths_are_matched_from_the_project_folder() {
        let project = parsed(r#"{ "globIgnorePaths": ["**/*.story.luau"], "tree": {} }"#);

        assert!(project.is_ignored(Path::new("/work/game/src/ui/Button.story.luau")));
        assert!(!project.is_ignored(Path::new("/work/game/src/ui/Button.luau")));
    }

    #[test]
    fn the_models_rule_matches_instance_paths_and_other_syncback_rules_are_warned_about() {
        let project = parsed(
            r#"{
                "syncbackRules": {
                    "ignoreProperties": { "Part": ["Color"] },
                    "models": ["ServerStorage/Cutscenes/*/FX", "Workspace/Map/**"]
                },
                "tree": {}
            }"#,
        );

        assert!(project.is_one_model("ServerStorage/Cutscenes/Intro/FX"));
        assert!(!project.is_one_model("ServerStorage/Cutscenes/Intro/Deep/FX"));
        assert!(!project.is_one_model("ServerStorage/Cutscenes/Intro/FX/Spark"));
        assert!(project.is_one_model("Workspace/Map/Trees/Oak"));
        assert_eq!(
            project.warnings,
            ["`syncbackRules.ignoreProperties` is a Rojo setting tether does not use"]
        );
        assert_eq!(
            refusal(r#"{ "syncbackRules": { "models": "Workspace" }, "tree": {} }"#),
            "`syncbackRules.models` has the wrong kind of value"
        );
    }

    #[test]
    fn an_ignored_tree_holds_itself_and_what_is_below_it_by_whole_names() {
        let project = parsed(
            r#"{ "syncbackRules": { "ignoreTrees": ["ReplicatedStorage/Packages/"] }, "tree": {} }"#,
        );

        assert_eq!(
            project.ignored_tree("ReplicatedStorage/Packages"),
            Some("ReplicatedStorage/Packages")
        );
        assert!(
            project
                .ignored_tree("ReplicatedStorage/Packages/Promise/lib")
                .is_some()
        );
        assert!(
            project
                .ignored_tree("ReplicatedStorage/PackagesOld")
                .is_none()
        );
        assert!(project.ignored_tree("ReplicatedStorage").is_none());
        assert!(project.warnings.is_empty());
        assert_eq!(
            refusal(r#"{ "syncbackRules": { "ignoreTrees": "Teams" }, "tree": {} }"#),
            "`syncbackRules.ignoreTrees` has the wrong kind of value"
        );
    }

    #[test]
    fn the_key_is_the_same_for_the_same_file_and_differs_between_files() {
        let one = parsed(r#"{ "tree": {} }"#);
        let other = Project::parse(
            r#"{ "tree": {} }"#,
            Path::new("/work/other/default.project.json"),
        )
        .unwrap();

        assert_eq!(one.key(), parsed(r#"{ "tree": {} }"#).key());
        assert_ne!(one.key(), other.key());
    }
}
