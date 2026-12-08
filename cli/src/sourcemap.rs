//! The sourcemap: the tree as luau-lsp reads it, each instance with the files it comes from.

use crate::core::tree::{Id, Tree};
use crate::reflection;
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Which instances a sourcemap lists.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Listed {
    /// Scripts and their ancestors, as Rojo lists them by default.
    Scripts,
    /// Every instance in the tree.
    Everything,
}

/// A sourcemap's text, with the instances and files it lists.
#[derive(Default)]
pub struct Map {
    pub text: String,
    pub ids: HashSet<Id>,
    pub paths: HashSet<PathBuf>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Node<'a> {
    name: &'a str,
    class_name: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    file_paths: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<Node<'a>>,
}

struct Walk<'a> {
    tree: &'a Tree,
    folder: &'a Path,
    paths_of: &'a dyn Fn(Id) -> Vec<PathBuf>,
    listed: Listed,
    ids: HashSet<Id>,
    paths: HashSet<PathBuf>,
}

/// Writes the sourcemap of the tree, with file paths relative to the project's folder.
pub fn written(
    tree: &Tree,
    folder: &Path,
    paths_of: &dyn Fn(Id) -> Vec<PathBuf>,
    listed: Listed,
) -> Map {
    let mut walk = Walk {
        tree,
        folder,
        paths_of,
        listed,
        ids: HashSet::new(),
        paths: HashSet::new(),
    };
    let Some(root) = tree.root().and_then(|root| walk.node(root, true)) else {
        return Map {
            text: "{}".to_string(),
            ..Map::default()
        };
    };
    Map {
        text: serde_json::to_string(&root).unwrap_or_default(),
        ids: walk.ids,
        paths: walk.paths,
    }
}

/// Whether a sourcemap listing only scripts would list anything in the subtree.
pub fn holds_a_script(tree: &Tree, id: Id) -> bool {
    tree.subtree(id).into_iter().any(|id| {
        tree.instance(id)
            .is_some_and(|instance| reflection::is_script(&instance.class))
    })
}

impl<'a> Walk<'a> {
    /// The node of one instance, or `None` when the map leaves it out.
    fn node(&mut self, id: Id, is_root: bool) -> Option<Node<'a>> {
        let tree = self.tree;
        let instance = tree.instance(id)?;
        let children: Vec<Node<'a>> = tree
            .children(id)
            .into_iter()
            .filter_map(|child| self.node(child, false))
            .collect();
        let is_listed = match self.listed {
            Listed::Everything => true,
            Listed::Scripts => {
                is_root || !children.is_empty() || reflection::is_script(&instance.class)
            }
        };
        if !is_listed {
            return None;
        }
        let paths = (self.paths_of)(id);
        let file_paths = paths
            .iter()
            .map(|path| {
                path.strip_prefix(self.folder)
                    .unwrap_or(path)
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect();
        self.ids.insert(id);
        self.paths.extend(paths);
        Some(Node {
            name: &instance.name,
            class_name: instance.class.as_str(),
            file_paths,
            children,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tree::tests::{grown, named};
    use rbx_dom_weak::InstanceBuilder;

    fn library() -> Tree {
        grown(
            InstanceBuilder::new("Folder")
                .with_name("Lib")
                .with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("Maths")
                        .with_child(InstanceBuilder::new("Part")),
                )
                .with_child(
                    InstanceBuilder::new("Folder")
                        .with_name("Models")
                        .with_child(InstanceBuilder::new("Part")),
                ),
        )
    }

    fn maths_file(tree: &Tree) -> impl Fn(Id) -> Vec<PathBuf> {
        let maths = named(tree, "Lib.Maths");
        move |id: Id| {
            if id == maths {
                vec![PathBuf::from("/work/game/src/Maths/init.luau")]
            } else {
                Vec::new()
            }
        }
    }

    #[test]
    fn each_instance_lists_its_files_from_the_project_folder() {
        let tree = library();

        let map = written(
            &tree,
            Path::new("/work/game"),
            &maths_file(&tree),
            Listed::Everything,
        );

        assert_eq!(
            map.text,
            r#"{"name":"Lib","className":"Folder","children":[{"name":"Maths","className":"ModuleScript","filePaths":["src/Maths/init.luau"],"children":[{"name":"Part","className":"Part"}]},{"name":"Models","className":"Folder","children":[{"name":"Part","className":"Part"}]}]}"#
        );
    }

    #[test]
    fn a_map_of_scripts_leaves_out_what_holds_none() {
        let tree = library();

        let map = written(
            &tree,
            Path::new("/work/game"),
            &maths_file(&tree),
            Listed::Scripts,
        );

        assert_eq!(
            map.text,
            r#"{"name":"Lib","className":"Folder","children":[{"name":"Maths","className":"ModuleScript","filePaths":["src/Maths/init.luau"]}]}"#
        );
        assert_eq!(
            map.ids,
            HashSet::from([named(&tree, "Lib"), named(&tree, "Lib.Maths")])
        );
        assert_eq!(
            map.paths,
            HashSet::from([PathBuf::from("/work/game/src/Maths/init.luau")])
        );
        assert!(holds_a_script(&tree, named(&tree, "Lib")));
        assert!(!holds_a_script(&tree, named(&tree, "Lib.Models")));
    }

    #[test]
    fn an_empty_tree_is_an_empty_object() {
        let map = written(
            &Tree::new(),
            Path::new("/"),
            &|_| Vec::new(),
            Listed::Scripts,
        );
        assert_eq!(map.text, "{}");
    }
}
