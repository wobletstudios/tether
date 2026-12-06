use crate::core::tree::{Id, Tree};
use serde::Serialize;
use std::path::{Path, PathBuf};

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

pub fn written(tree: &Tree, folder: &Path, paths_of: &dyn Fn(Id) -> Vec<PathBuf>) -> String {
    let Some(root) = tree
        .root()
        .and_then(|root| node(tree, root, folder, paths_of))
    else {
        return "{}".to_string();
    };
    serde_json::to_string(&root).unwrap_or_default()
}

fn node<'a>(
    tree: &'a Tree,
    id: Id,
    folder: &Path,
    paths_of: &dyn Fn(Id) -> Vec<PathBuf>,
) -> Option<Node<'a>> {
    let instance = tree.instance(id)?;
    Some(Node {
        name: &instance.name,
        class_name: instance.class.as_str(),
        file_paths: paths_of(id)
            .iter()
            .map(|path| {
                path.strip_prefix(folder)
                    .unwrap_or(path)
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect(),
        children: tree
            .children(id)
            .into_iter()
            .filter_map(|child| node(tree, child, folder, paths_of))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tree::tests::{grown, named};
    use rbx_dom_weak::InstanceBuilder;

    #[test]
    fn each_instance_lists_its_files_from_the_project_folder() {
        let tree = grown(
            InstanceBuilder::new("Folder").with_name("Lib").with_child(
                InstanceBuilder::new("ModuleScript")
                    .with_name("Maths")
                    .with_child(InstanceBuilder::new("Part")),
            ),
        );
        let maths = named(&tree, "Lib.Maths");
        let paths_of = |id: Id| {
            if id == maths {
                vec![PathBuf::from("/work/game/src/Maths/init.luau")]
            } else {
                Vec::new()
            }
        };

        let written = written(&tree, Path::new("/work/game"), &paths_of);

        assert_eq!(
            written,
            r#"{"name":"Lib","className":"Folder","children":[{"name":"Maths","className":"ModuleScript","filePaths":["src/Maths/init.luau"],"children":[{"name":"Part","className":"Part"}]}]}"#
        );
    }

    #[test]
    fn an_empty_tree_is_an_empty_object() {
        assert_eq!(written(&Tree::new(), Path::new("/"), &|_| Vec::new()), "{}");
    }
}
