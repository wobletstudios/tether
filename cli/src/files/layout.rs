use super::forms::script::{RUN_CONTEXT, Script};
use super::forms::{self, Form, Source, json_module, model};
use super::names;
use super::read::file_name;
use crate::core::tree::{Id, Tree};
use crate::reflection;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const FOLDER: &str = "Folder";

#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub id: Id,
    pub source: Source,
}

pub struct Layout<'a> {
    pub tree: &'a Tree,
    pub recorded: &'a HashMap<Id, Source>,
    pub named_by_the_project: &'a HashSet<PathBuf>,
    pub renamed: &'a HashSet<Id>,
    pub emits_legacy: bool,
}

pub fn stem_of(source: &Source) -> String {
    let name = file_name(&source.path);
    if source.folder().is_some() {
        return name;
    }
    forms::named(&name).map_or(name, |named| named.stem)
}

impl Layout<'_> {
    pub fn is_pinned(&self, id: Id) -> bool {
        self.recorded.get(&id).is_some_and(|source| {
            source.form == Form::Project || self.named_by_the_project.contains(&source.path)
        })
    }

    pub fn standing(&self, id: Id) -> Option<Vec<Placed>> {
        if self.is_pinned(id) {
            return Some(self.kept(id));
        }
        let parent = self.tree.parent(id)?;
        let folder = self.recorded.get(&parent)?.folder()?.to_path_buf();
        let stem = self.stem(id, &folder, &self.taken_beside(id, parent, &folder));
        Some(self.placed(id, &folder, &stem))
    }

    pub fn alone(&self, id: Id) -> Option<Source> {
        let recorded = self.recorded.get(&id)?;
        if self.is_pinned(id) || recorded.form == Form::Directory {
            return Some(recorded.clone());
        }
        let folder = recorded.path.parent()?;
        Some(self.own(id, folder, &stem_of(recorded)))
    }

    fn kept(&self, id: Id) -> Vec<Placed> {
        let Some(source) = self.recorded.get(&id).cloned() else {
            return Vec::new();
        };
        let mut placed = Vec::new();
        match (source.form, source.folder()) {
            (Form::Project, _) => {
                for child in self.tree.children(id) {
                    if self.is_pinned(child) {
                        placed.extend(self.kept(child));
                    }
                }
            }
            (_, Some(folder)) => placed.extend(self.within(id, folder)),
            (_, None) => {}
        }
        placed.insert(0, Placed { id, source });
        placed
    }

    fn within(&self, parent: Id, folder: &Path) -> Vec<Placed> {
        let children = self.tree.children(parent);
        let kept: Vec<Option<String>> = children
            .iter()
            .map(|&child| self.kept_stem(child, folder))
            .collect();
        let mut taken: Vec<String> = kept.iter().flatten().cloned().collect();
        let mut placed = Vec::new();
        for (&child, kept) in children.iter().zip(kept) {
            if self.is_pinned(child) {
                placed.extend(self.kept(child));
                continue;
            }
            let stem = kept.unwrap_or_else(|| {
                let stem = self.stem(child, folder, &taken);
                taken.push(stem.clone());
                stem
            });
            placed.extend(self.placed(child, folder, &stem));
        }
        placed
    }

    fn placed(&self, id: Id, folder: &Path, stem: &str) -> Vec<Placed> {
        let source = self.own(id, folder, stem);
        let below = match source.folder() {
            Some(folder) => self.within(id, folder),
            None => Vec::new(),
        };
        let mut placed = vec![Placed { id, source }];
        placed.extend(below);
        placed
    }

    fn own(&self, id: Id, folder: &Path, stem: &str) -> Source {
        let Some(instance) = self.tree.instance(id) else {
            return Source {
                form: Form::Directory,
                path: folder.join(stem),
                nested: false,
            };
        };
        let class = instance.class.as_str();
        let has_children = !instance.children().is_empty();
        let script = Script::of(
            class,
            instance.properties.get(&RUN_CONTEXT.into()),
            self.emits_legacy,
        );
        let recorded = self.recorded.get(&id).map(|recorded| recorded.form);
        let stays_a_directory = recorded == Some(Form::Directory);
        match script {
            Some(Script::Module) if recorded == Some(Form::Json) => Source {
                form: Form::Json,
                path: folder.join(format!("{stem}{}", json_module::ENDING)),
                nested: false,
            },
            Some(script) if has_children => Source {
                form: Form::Script(script),
                path: folder.join(stem),
                nested: true,
            },
            Some(script) => Source {
                form: Form::Script(script),
                path: folder.join(format!("{stem}{}", script.ending())),
                nested: false,
            },
            None if class == FOLDER || stays_a_directory => Source {
                form: Form::Directory,
                path: folder.join(stem),
                nested: false,
            },
            None if self.holds_a_script(id) => Source {
                form: Form::Model,
                path: folder.join(stem),
                nested: true,
            },
            None => Source {
                form: Form::Model,
                path: folder.join(format!("{stem}{}", model::ENDING)),
                nested: false,
            },
        }
    }

    fn holds_a_script(&self, id: Id) -> bool {
        self.tree.subtree(id).into_iter().skip(1).any(|below| {
            self.tree
                .instance(below)
                .is_some_and(|instance| reflection::is_script(&instance.class))
        })
    }

    fn kept_stem(&self, id: Id, folder: &Path) -> Option<String> {
        let recorded = self.recorded.get(&id)?;
        let stays = recorded.form != Form::Project
            && recorded.path.parent() == Some(folder)
            && !self.renamed.contains(&id)
            && !self.is_pinned(id);
        stays.then(|| stem_of(recorded))
    }

    fn stem(&self, id: Id, folder: &Path, taken: &[String]) -> String {
        if let Some(kept) = self.kept_stem(id, folder) {
            return kept;
        }
        let name = self
            .tree
            .instance(id)
            .map(|instance| instance.name.as_str())
            .unwrap_or_default();
        names::among(&names::stem(name), taken)
    }

    fn taken_beside(&self, id: Id, parent: Id, folder: &Path) -> Vec<String> {
        self.tree
            .children(parent)
            .into_iter()
            .filter(|&sibling| sibling != id)
            .filter_map(|sibling| self.recorded.get(&sibling))
            .filter(|source| source.form != Form::Project && source.path.parent() == Some(folder))
            .map(stem_of)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tree::tests::{grown, named};
    use rbx_dom_weak::InstanceBuilder;

    fn laid_out(root: InstanceBuilder) -> Vec<(String, Form, bool)> {
        let tree = grown(
            InstanceBuilder::new("Folder")
                .with_name("src")
                .with_child(root),
        );
        let src = named(&tree, "src");
        let recorded = HashMap::from([(
            src,
            Source {
                form: Form::Directory,
                path: PathBuf::from("/p/src"),
                nested: false,
            },
        )]);
        let layout = Layout {
            tree: &tree,
            recorded: &recorded,
            named_by_the_project: &HashSet::new(),
            renamed: &HashSet::new(),
            emits_legacy: false,
        };
        layout
            .standing(tree.children(src)[0])
            .unwrap()
            .into_iter()
            .map(|placed| {
                (
                    placed
                        .source
                        .path
                        .strip_prefix("/p/src")
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    placed.source.form,
                    placed.source.nested,
                )
            })
            .collect()
    }

    fn module(name: &str) -> InstanceBuilder {
        InstanceBuilder::new("ModuleScript").with_name(name)
    }

    #[test]
    fn a_script_is_a_file_and_one_with_children_a_directory() {
        assert_eq!(
            laid_out(module("Maths")),
            [(
                "Maths.luau".to_string(),
                Form::Script(Script::Module),
                false
            )]
        );
        assert_eq!(
            laid_out(module("Maths").with_child(module("Inner"))),
            [
                ("Maths".to_string(), Form::Script(Script::Module), true),
                (
                    "Maths/Inner.luau".to_string(),
                    Form::Script(Script::Module),
                    false
                ),
            ]
        );
    }

    #[test]
    fn a_folder_is_a_directory_and_lays_out_each_child() {
        let placed = laid_out(
            InstanceBuilder::new("Folder")
                .with_name("Things")
                .with_child(InstanceBuilder::new("Part").with_name("Brick"))
                .with_child(module("Maths")),
        );

        assert_eq!(
            placed,
            [
                ("Things".to_string(), Form::Directory, false),
                ("Things/Brick.rbxm".to_string(), Form::Model, false),
                (
                    "Things/Maths.luau".to_string(),
                    Form::Script(Script::Module),
                    false
                ),
            ]
        );
    }

    #[test]
    fn an_instance_is_one_model_file_until_a_script_sits_below_it() {
        let car = || {
            InstanceBuilder::new("Model").with_name("Car").with_child(
                InstanceBuilder::new("Folder")
                    .with_name("Wheels")
                    .with_child(InstanceBuilder::new("Part").with_name("Wheel")),
            )
        };

        assert_eq!(
            laid_out(car()),
            [("Car.rbxm".to_string(), Form::Model, false)]
        );
        assert_eq!(
            laid_out(car().with_child(module("Drive"))),
            [
                ("Car".to_string(), Form::Model, true),
                ("Car/Wheels".to_string(), Form::Directory, false),
                ("Car/Wheels/Wheel.rbxm".to_string(), Form::Model, false),
                (
                    "Car/Drive.luau".to_string(),
                    Form::Script(Script::Module),
                    false
                ),
            ]
        );
    }

    #[test]
    fn names_that_would_share_a_file_are_numbered_and_unsafe_ones_escaped() {
        let placed = laid_out(
            InstanceBuilder::new("Folder")
                .with_name("Things")
                .with_child(module("a/b"))
                .with_child(module("Maths"))
                .with_child(InstanceBuilder::new("Part").with_name("maths")),
        );

        let paths: Vec<&str> = placed.iter().map(|placed| placed.0.as_str()).collect();
        assert_eq!(
            paths,
            [
                "Things",
                "Things/a_b.luau",
                "Things/Maths.luau",
                "Things/maths~2.rbxm"
            ]
        );
    }
}
