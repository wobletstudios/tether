use super::forms::script::{RUN_CONTEXT, Script};
use super::forms::{self, Form, Source, json_model, json_module, model, text};
use super::names;
use super::read::file_name;
use crate::core::tree::{Id, Tree};
use crate::project::Project;
use crate::reflection;
use rbx_dom_weak::types::Variant;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const FOLDER: &str = "Folder";
const ANIMATION: &str = "KeyframeSequence";
// Past this a JSON model is too long to review as a diff, which is what it is for. On
// AnimeExpeditions the trees over it are particle effects, one ParticleEmitter writing ~15 KB.
const LONGEST_JSON_MODEL: usize = 64 * 1024;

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
    pub project: &'a Project,
}

fn as_written(recorded: &Source) -> Source {
    Source {
        init: recorded.init.as_ref().and(recorded.form.init()),
        ..recorded.clone()
    }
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
            return Some(as_written(recorded));
        }
        let folder = recorded.path.parent()?;
        let own = self.own(id, folder, &stem_of(recorded));
        let children_stay_where_they_are = own.folder().is_some() == recorded.folder().is_some();
        Some(if children_stay_where_they_are {
            own
        } else {
            as_written(recorded)
        })
    }

    fn kept(&self, id: Id) -> Vec<Placed> {
        let Some(source) = self.recorded.get(&id).map(as_written) else {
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
        let mut stems: HashMap<Id, String> = children
            .iter()
            .filter_map(|&child| Some((child, self.kept_stem(child, folder)?)))
            .collect();
        let mut taken: Vec<String> = stems.values().cloned().collect();
        for child in self.in_name_order(&children) {
            if !stems.contains_key(&child) && !self.is_pinned(child) {
                let stem = self.stem(child, folder, &taken);
                taken.push(stem.clone());
                stems.insert(child, stem);
            }
        }
        let mut placed = Vec::new();
        for child in children {
            if self.is_pinned(child) {
                placed.extend(self.kept(child));
            } else {
                placed.extend(self.placed(child, folder, &stems[&child]));
            }
        }
        placed
    }

    /// Siblings ordered by their names' bytes, so that of names differing only in case the same
    /// one is numbered whatever order the place holds them in.
    fn in_name_order(&self, siblings: &[Id]) -> Vec<Id> {
        let name = |id: &Id| {
            self.tree
                .instance(*id)
                .map(|instance| instance.name.clone())
        };
        let mut ordered = siblings.to_vec();
        ordered.sort_by_cached_key(name);
        ordered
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
                init: None,
            };
        };
        let class = instance.class.as_str();
        let has_children = !instance.children().is_empty();
        let script = Script::of(
            class,
            instance.properties.get(&RUN_CONTEXT.into()),
            self.project.emit_legacy_scripts,
        );
        let recorded = self.recorded.get(&id).map(|recorded| recorded.form);
        let stays_a_directory = recorded == Some(Form::Directory);
        match script {
            Some(Script::Module) if recorded == Some(Form::Json) => Source {
                form: Form::Json,
                path: folder.join(format!("{stem}{}", json_module::ENDING)),
                init: None,
            },
            _ if self.is_one_model(id) => Source {
                form: Form::Model,
                path: folder.join(format!("{stem}{}", model::ENDING)),
                init: None,
            },
            Some(script) if has_children => Source {
                form: Form::Script(script),
                path: folder.join(stem),
                init: Form::Script(script).init(),
            },
            Some(script) => Source {
                form: Form::Script(script),
                path: folder.join(format!("{stem}{}", script.ending())),
                init: None,
            },
            None if class == FOLDER || stays_a_directory => Source {
                form: Form::Directory,
                path: folder.join(stem),
                init: None,
            },
            None if class == text::CLASS && !has_children => Source {
                form: Form::Text,
                path: folder.join(format!("{stem}{}", text::ENDING)),
                init: None,
            },
            None if self.holds_a_script(id) => Source {
                form: Form::Model,
                path: folder.join(stem),
                init: Form::Model.init(),
            },
            None if self.needs_binary(id) || !self.fits_as_json(id) => Source {
                form: Form::Model,
                path: folder.join(format!("{stem}{}", model::ENDING)),
                init: None,
            },
            None => Source {
                form: Form::JsonModel,
                path: folder.join(format!("{stem}{}", json_model::ENDING)),
                init: None,
            },
        }
    }

    /// Whether the tree under an instance is short enough to be written as a JSON model.
    fn fits_as_json(&self, id: Id) -> bool {
        self.tree
            .referent(id)
            .is_some_and(|root| json_model::fits(self.tree.dom(), root, LONGEST_JSON_MODEL))
    }

    /// Whether the tree under an instance holds what only a model file keeps: binary data, an
    /// animation, or a property this tether cannot read.
    fn needs_binary(&self, id: Id) -> bool {
        self.tree.subtree(id).into_iter().any(|below| {
            !self.tree.unknown(below).is_empty()
                || self.tree.instance(below).is_some_and(|instance| {
                    instance.class == ANIMATION || instance.properties.values().any(is_binary)
                })
        })
    }

    fn is_one_model(&self, id: Id) -> bool {
        self.project
            .is_one_model(&self.tree.names_below_root(id).join("/"))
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

/// Whether a value is bytes that JSON would only hold as an unreadable string.
fn is_binary(value: &Variant) -> bool {
    match value {
        Variant::SharedString(shared) => !shared.data().is_empty(),
        Variant::BinaryString(bytes) => !AsRef::<[u8]>::as_ref(bytes).is_empty(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tree::tests::{grown, named};
    use crate::files::tests::slashed;
    use crate::project::tests::parsed;
    use rbx_dom_weak::InstanceBuilder;
    use rbx_dom_weak::types::BinaryString;

    fn laid_out(root: InstanceBuilder) -> Vec<(String, Form, bool)> {
        laid_out_by(
            &parsed(r#"{ "emitLegacyScripts": false, "tree": {} }"#),
            root,
        )
    }

    fn laid_out_by(project: &Project, root: InstanceBuilder) -> Vec<(String, Form, bool)> {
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
                init: None,
            },
        )]);
        let layout = Layout {
            tree: &tree,
            recorded: &recorded,
            named_by_the_project: &HashSet::new(),
            renamed: &HashSet::new(),
            project,
        };
        layout
            .standing(tree.children(src)[0])
            .unwrap()
            .into_iter()
            .map(|placed| {
                (
                    slashed(placed.source.path.strip_prefix("/p/src").unwrap()),
                    placed.source.form,
                    placed.source.init.is_some(),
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
                (
                    "Things/Brick.model.json".to_string(),
                    Form::JsonModel,
                    false
                ),
                (
                    "Things/Maths.luau".to_string(),
                    Form::Script(Script::Module),
                    false
                ),
            ]
        );
    }

    #[test]
    fn an_instance_the_models_rule_names_is_one_model_file_whatever_it_holds() {
        let project = parsed(
            r#"{
                "emitLegacyScripts": false,
                "syncbackRules": { "models": ["Effects/*"] },
                "tree": {}
            }"#,
        );

        let placed = laid_out_by(
            &project,
            InstanceBuilder::new("Folder")
                .with_name("Effects")
                .with_child(
                    InstanceBuilder::new("Folder")
                        .with_name("Spark")
                        .with_child(module("Emit")),
                )
                .with_child(module("Burst").with_child(module("Inner"))),
        );

        assert_eq!(
            placed,
            [
                ("Effects".to_string(), Form::Directory, false),
                ("Effects/Spark.rbxm".to_string(), Form::Model, false),
                ("Effects/Burst.rbxm".to_string(), Form::Model, false),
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
            [("Car.model.json".to_string(), Form::JsonModel, false)]
        );
        assert_eq!(
            laid_out(car().with_child(module("Drive"))),
            [
                ("Car".to_string(), Form::Model, true),
                ("Car/Wheels".to_string(), Form::Directory, false),
                (
                    "Car/Wheels/Wheel.model.json".to_string(),
                    Form::JsonModel,
                    false
                ),
                (
                    "Car/Drive.luau".to_string(),
                    Form::Script(Script::Module),
                    false
                ),
            ]
        );
    }

    #[test]
    fn a_tree_holding_binary_data_an_animation_or_a_nan_is_a_model_file() {
        let holding = |child: InstanceBuilder| {
            laid_out(
                InstanceBuilder::new("Model")
                    .with_name("Car")
                    .with_child(child),
            )
        };

        assert_eq!(
            holding(InstanceBuilder::new("Part").with_name("Wheel")),
            [("Car.model.json".to_string(), Form::JsonModel, false)]
        );
        assert_eq!(
            holding(
                InstanceBuilder::new("MeshPart")
                    .with_property("PhysicsData", BinaryString::from(vec![1, 2])),
            ),
            [("Car.rbxm".to_string(), Form::Model, false)]
        );
        assert_eq!(
            holding(
                InstanceBuilder::new("PartOperation")
                    .with_property("PhysicsData", BinaryString::from(Vec::new())),
            ),
            [("Car.model.json".to_string(), Form::JsonModel, false)]
        );
        assert_eq!(
            holding(InstanceBuilder::new("KeyframeSequence")),
            [("Car.rbxm".to_string(), Form::Model, false)]
        );
        assert_eq!(
            holding(InstanceBuilder::new("NumberValue").with_property("Value", f64::NAN)),
            [("Car.rbxm".to_string(), Form::Model, false)]
        );
    }

    #[test]
    fn a_tree_too_long_to_review_as_json_is_a_model_file() {
        let holding = |length: usize| {
            laid_out(InstanceBuilder::new("Model").with_name("Car").with_child(
                InstanceBuilder::new("StringValue").with_property("Value", "a".repeat(length)),
            ))
        };

        assert_eq!(
            holding(LONGEST_JSON_MODEL / 2),
            [("Car.model.json".to_string(), Form::JsonModel, false)]
        );
        assert_eq!(
            holding(LONGEST_JSON_MODEL),
            [("Car.rbxm".to_string(), Form::Model, false)]
        );
    }

    #[test]
    fn of_names_differing_only_in_case_the_one_first_by_its_bytes_is_unnumbered() {
        let placed = laid_out(
            InstanceBuilder::new("Folder")
                .with_name("Things")
                .with_child(InstanceBuilder::new("Part").with_name("maths"))
                .with_child(module("Maths")),
        );

        let paths: Vec<&str> = placed.iter().map(|placed| placed.0.as_str()).collect();
        assert_eq!(
            paths,
            ["Things", "Things/maths.__2.model.json", "Things/Maths.luau"]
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
                "Things/maths.__2.model.json"
            ]
        );
    }
}
