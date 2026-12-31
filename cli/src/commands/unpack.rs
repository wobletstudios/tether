use super::{Read, agrees_to, loaded, read, warn_of_what_was_lost};
use crate::binary;
use crate::core::Authority;
use crate::core::compare::{self, Difference, Differing, Pair};
use crate::core::journal::Origin;
use crate::core::texture_pack;
use crate::core::tree::Fragment;
use crate::core::tree::Tree;
use crate::core::values;
use crate::files::links;
use crate::place;
use crate::reflection;
use rbx_dom_weak::Ustr;
use rbx_dom_weak::types::{Ref, Variant, VariantType};
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

const THE_PLACE_FILE: Origin = Origin::Client(0);

pub struct Unpack {
    pub project: PathBuf,
    pub input: PathBuf,
    pub yes: bool,
    pub services_only: bool,
    pub exact: bool,
}

pub fn unpack(arguments: &Unpack) -> Result<(), String> {
    let project = loaded(&arguments.project)?;
    if !project.is_a_place() {
        return Err(
            "`tether unpack` needs a project whose tree is a place (`\"$className\": \"DataModel\"`)"
                .to_string(),
        );
    }
    let Read {
        mut core,
        mut files,
    } = read(&project, Authority::Studio)?;
    warn_of_what_was_lost(&project, &files);

    let input = arguments.input.display();
    let bytes = fs::read(&arguments.input).map_err(|error| format!("{input}: {error}"))?;
    let read = binary::read(&bytes).map_err(|error| format!("{input}: {error}"))?;
    for lost in &read.lost {
        eprintln!("warning: {input}: {}", lost.says());
    }
    let mut fragment = binary::fragment(read);
    for dropped in without_links(&mut fragment) {
        eprintln!("warning: {input}: {dropped}");
    }

    let walk = place::walk(&core.tree, &mut fragment);
    for &absent in &walk.absent {
        eprintln!(
            "warning: {} is not in {input}, so its files are left as they are",
            core.tree.path(absent)
        );
    }
    let mut difference = if arguments.services_only {
        Difference::default()
    } else {
        compare::compare_anchors(&core.tree, &fragment, &walk.anchored).difference
    };
    let own = own_properties(&core.tree, &fragment, walk.bound);
    difference.pairs.extend(own.pairs);
    difference.differing.extend(own.differing);
    if arguments.exact {
        held_exactly(&core.tree, &fragment, &mut difference);
    }
    let mut patch = difference.toward_tree(&core.tree, &mut fragment);
    let fitted = files.fitted(&core.tree, &mut patch, &fragment);
    for note in &fitted.notes {
        eprintln!("warning: {note}");
    }
    let agreed = arguments.yes
        || agrees_to(
            &project,
            &files.at_stake(&core.tree, &patch),
            &format!("{input} differs from the files, and the place wins."),
            "Pass --yes to allow it.",
        );
    if !agreed {
        return Err("nothing was unpacked".to_string());
    }

    let base = core.journal.revision();
    let accepted = core.accept(THE_PLACE_FILE, base, patch, &mut fragment);
    files.reflect(&core.tree, &accepted.applied, Instant::now());
    let written = files.write(&core.tree, core.journal.revision());
    for note in &written.notes {
        eprintln!("warning: {note}");
    }
    println!(
        "Unpacked {input}: {} files written, {} deleted.",
        written.written.len(),
        written.deleted.len()
    );
    Ok(())
}

/// Compares the properties and attributes of the services and the other instances fixed in
/// place with the place's, leaving out their names, which the project gives, and references,
/// which their files cannot hold.
fn own_properties(tree: &Tree, place: &Fragment, bound: Vec<Pair>) -> Difference {
    let mut own = compare::compare_alone(tree, bound, place);
    for differing in &mut own.differing {
        differing.name = false;
        let Some(described) = place.dom.get_by_ref(differing.node) else {
            continue;
        };
        differing.properties.retain(|property| {
            reflection::stored_type(&described.class, property) != Some(VariantType::Ref)
        });
    }
    own.differing
        .retain(|differing| !differing.properties.is_empty());
    own
}

/// Marks each property that only one side of a pair holds as differing, so the files take every
/// paired instance's properties as the place holds them. References are left to the comparison,
/// which knows what they point at.
fn held_exactly(tree: &Tree, place: &Fragment, difference: &mut Difference) {
    for pair in &difference.pairs {
        let (Some(ours), Some(theirs)) = (tree.instance(pair.id), place.dom.get_by_ref(pair.node))
        else {
            continue;
        };
        let class = theirs.class.as_str();
        let unknown = place.unknown.get(&pair.node).map_or(&[][..], Vec::as_slice);
        let mut one_sided: Vec<Ustr> = ours
            .properties
            .iter()
            .filter(|(name, _)| !theirs.properties.contains_key(*name))
            .chain(
                theirs
                    .properties
                    .iter()
                    .filter(|(name, _)| !ours.properties.contains_key(*name)),
            )
            .filter(|(name, value)| {
                !matches!(value, Variant::Ref(_))
                    && values::is_compared(class, name)
                    && !texture_pack::is_one(class, name)
                    && !tree.unknown(pair.id).contains(name)
                    && !unknown.contains(name)
            })
            .map(|(&name, _)| name)
            .collect();
        if one_sided.is_empty() {
            continue;
        }
        let differing = match difference
            .differing
            .iter()
            .position(|differing| differing.id == pair.id)
        {
            Some(at) => &mut difference.differing[at],
            None => {
                difference.differing.push(Differing {
                    id: pair.id,
                    node: pair.node,
                    name: false,
                    properties: Vec::new(),
                });
                difference.differing.last_mut().unwrap()
            }
        };
        one_sided.retain(|name| !differing.properties.contains(name));
        differing.properties.extend(one_sided);
        differing.properties.sort_unstable();
    }
}

fn without_links(place: &mut Fragment) -> Vec<String> {
    let mut dropped: Vec<String> = Vec::new();
    for unresolved in links::resolved(&mut place.dom, &|_| None).unresolved {
        let path = path(place, unresolved.node);
        let Some(instance) = place.dom.get_by_ref_mut(unresolved.node) else {
            continue;
        };
        links::unpoint(instance, &unresolved.property);
        let points_somewhere = matches!(
            instance.properties.get(&unresolved.property.as_str().into()),
            Some(Variant::Ref(target)) if target.is_some()
        );
        if points_somewhere {
            continue;
        }
        let property = &unresolved.property;
        dropped.push(match unresolved.holders {
            0 => format!(
                "{path}.{property} points at an instance that is not in the place, so it is left unset"
            ),
            holders => format!(
                "{path}.{property} points at an id that {holders} instances share, so it is left unset"
            ),
        });
    }
    dropped
}

fn path(place: &Fragment, node: Ref) -> String {
    let mut names: Vec<&str> = std::iter::successors(place.dom.get_by_ref(node), |instance| {
        place.dom.get_by_ref(instance.parent())
    })
    .filter(|instance| instance.referent() != place.dom.root_ref())
    .map(|instance| instance.name.as_str())
    .collect();
    names.reverse();
    names.join(".")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::Packing;
    use crate::core::texture_pack::tests::material;
    use crate::files::forms::json_model::tests::read_back;
    use crate::files::read::tests::{laid_out, project};
    use rbx_dom_weak::types::{Attributes, Content, Enum};
    use rbx_dom_weak::{InstanceBuilder, UstrMap, WeakDom};

    const PROJECT: &str = r#"{
        "name": "game",
        "tree": {
            "$className": "DataModel",
            "ReplicatedStorage": { "$path": "src" }
        }
    }"#;

    fn saved(place: InstanceBuilder, folder: &tempfile::TempDir) -> PathBuf {
        let dom = WeakDom::new(place);
        let bytes = binary::write(&dom, dom.root().children(), Packing::Plain).unwrap();
        let path = folder.path().join("game.rbxl");
        fs::write(&path, bytes).unwrap();
        path
    }

    fn unpacked(folder: &tempfile::TempDir, place: InstanceBuilder) {
        let project = project(folder, PROJECT);
        unpack(&Unpack {
            project: project.file.clone(),
            input: saved(place, folder),
            yes: true,
            services_only: false,
            exact: false,
        })
        .unwrap();
    }

    #[test]
    fn a_place_is_written_out_in_tethers_layout() {
        let folder = laid_out(&[("src/.gitkeep", b"")]);

        unpacked(
            &folder,
            InstanceBuilder::new("DataModel").with_child(
                InstanceBuilder::new("ReplicatedStorage")
                    .with_child(
                        InstanceBuilder::new("ModuleScript")
                            .with_name("Maths")
                            .with_property("Source", "return 9\n"),
                    )
                    .with_child(
                        InstanceBuilder::new("Model")
                            .with_name("Car")
                            .with_child(InstanceBuilder::new("Part").with_name("Wheel")),
                    )
                    .with_child(
                        InstanceBuilder::new("Model").with_name("Door").with_child(
                            InstanceBuilder::new("Script")
                                .with_name("Opens")
                                .with_property("Source", "print('open')\n"),
                        ),
                    ),
            ),
        );

        let at = |path: &str| folder.path().join(path);
        assert_eq!(
            fs::read_to_string(at("src/Maths.luau")).unwrap(),
            "return 9\n"
        );
        assert!(at("src/Car.model.json").is_file());
        assert!(at("src/Door/init.rbxm").is_file());
        assert!(at("src/Door/Opens.server.luau").is_file());
    }

    fn barrage(transparency: f32) -> InstanceBuilder {
        InstanceBuilder::new("Part")
            .with_name("Barrage")
            .with_property("Transparency", transparency)
    }

    fn barrage_file(transparency: f32) -> String {
        format!(
            r#"{{ "name": "Barrage", "className": "Part", "properties": {{ "Transparency": {transparency} }} }}"#
        )
    }

    fn transparency_in(folder: &tempfile::TempDir, file: &str) -> Variant {
        read_back(&folder.path().join(file))
            .root()
            .properties
            .get(&"Transparency".into())
            .cloned()
            .unwrap()
    }

    fn the_place_with_both_barrages() -> InstanceBuilder {
        InstanceBuilder::new("DataModel").with_child(
            InstanceBuilder::new("ReplicatedStorage")
                .with_child(barrage(0.9))
                .with_child(barrage(0.5)),
        )
    }

    #[test]
    fn same_named_siblings_in_another_order_than_their_files_keep_their_files() {
        let first = barrage_file(0.5);
        let second = barrage_file(0.9);
        let folder = laid_out(&[
            ("src/Barrage.model.json", first.as_bytes()),
            ("src/Barrage.__2.model.json", second.as_bytes()),
        ]);

        unpacked(&folder, the_place_with_both_barrages());

        assert_eq!(
            fs::read_to_string(folder.path().join("src/Barrage.model.json")).unwrap(),
            first
        );
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Barrage.__2.model.json")).unwrap(),
            second
        );
    }

    #[test]
    fn a_kept_sibling_keeps_its_file_when_a_same_named_one_is_added_before_it() {
        let kept = barrage_file(0.5);
        let folder = laid_out(&[("src/Barrage.__2.model.json", kept.as_bytes())]);

        unpacked(&folder, the_place_with_both_barrages());

        assert_eq!(
            transparency_in(&folder, "src/Barrage.__2.model.json"),
            Variant::Float32(0.5)
        );
        assert_eq!(
            transparency_in(&folder, "src/Barrage.model.json"),
            Variant::Float32(0.9)
        );
    }

    #[test]
    fn files_the_place_lacks_are_deleted_and_files_it_matches_are_kept() {
        let folder = laid_out(&[
            ("src/Maths.luau", b"return 9\n"),
            ("src/Old.luau", b"return 1\n"),
        ]);

        unpacked(
            &folder,
            InstanceBuilder::new("DataModel").with_child(
                InstanceBuilder::new("ReplicatedStorage").with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("Maths")
                        .with_property("Source", "return 9\n"),
                ),
            ),
        );

        assert!(folder.path().join("src/Maths.luau").is_file());
        assert!(!folder.path().join("src/Old.luau").exists());
    }

    #[test]
    fn a_json_module_keeps_its_file_whatever_the_place_holds() {
        let folder = laid_out(&[("src/Flags.json", br#"{ "on": true }"#)]);

        unpacked(
            &folder,
            InstanceBuilder::new("DataModel").with_child(
                InstanceBuilder::new("ReplicatedStorage").with_child(
                    InstanceBuilder::new("ModuleScript")
                        .with_name("Flags")
                        .with_property("Source", "return { on = false }"),
                ),
            ),
        );

        assert_eq!(
            fs::read_to_string(folder.path().join("src/Flags.json")).unwrap(),
            r#"{ "on": true }"#
        );
        assert!(!folder.path().join("src/Flags.luau").exists());
    }

    #[test]
    fn a_string_value_without_children_is_written_as_a_text_file() {
        let folder = laid_out(&[("src/.gitkeep", b"")]);

        unpacked(
            &folder,
            InstanceBuilder::new("DataModel").with_child(
                InstanceBuilder::new("ReplicatedStorage")
                    .with_child(
                        InstanceBuilder::new("StringValue")
                            .with_name("Codes")
                            .with_property("Value", "{\"spring\": 50}\n"),
                    )
                    .with_child(
                        InstanceBuilder::new("StringValue")
                            .with_name("Holder")
                            .with_property("Value", "kept")
                            .with_child(InstanceBuilder::new("Folder")),
                    ),
            ),
        );

        assert_eq!(
            fs::read_to_string(folder.path().join("src/Codes.txt")).unwrap(),
            "{\"spring\": 50}\n"
        );
        assert!(!folder.path().join("src/Codes.meta.json").exists());
        assert!(folder.path().join("src/Holder.model.json").is_file());
    }

    fn sign(property: &str, value: Variant) -> InstanceBuilder {
        InstanceBuilder::new("Decal")
            .with_name("Sign")
            .with_property(property, value)
    }

    fn sign_after_unpacking(exact: bool) -> UstrMap<Variant> {
        let dom = WeakDom::new(sign("Gone", Variant::String(String::new())));
        let model = binary::write(&dom, &[dom.root_ref()], Packing::Plain).unwrap();
        let folder = laid_out(&[("src/Sign.rbxm", &model)]);
        let project = project(&folder, PROJECT);
        unpack(&Unpack {
            project: project.file.clone(),
            input: saved(
                InstanceBuilder::new("DataModel").with_child(
                    InstanceBuilder::new("ReplicatedStorage")
                        .with_child(sign("ResampleMode", Variant::Enum(Enum::from_u32(0)))),
                ),
                &folder,
            ),
            yes: true,
            services_only: false,
            exact,
        })
        .unwrap();

        let rewritten = folder.path().join("src/Sign.model.json");
        if rewritten.exists() {
            return read_back(&rewritten).root().properties.clone();
        }
        let read = binary::read(&fs::read(folder.path().join("src/Sign.rbxm")).unwrap()).unwrap();
        let sign = read.dom.get_by_ref(read.dom.root().children()[0]).unwrap();
        sign.properties.clone()
    }

    #[test]
    fn a_property_only_one_side_holds_at_its_zero_is_left_alone_without_exact() {
        let sign = sign_after_unpacking(false);

        assert!(sign.contains_key(&"Gone".into()));
        assert!(!sign.contains_key(&"ResampleMode".into()));
    }

    #[test]
    fn exact_gives_the_files_the_properties_the_place_holds() {
        let sign = sign_after_unpacking(true);

        assert!(!sign.contains_key(&"Gone".into()));
        assert_eq!(
            sign.get(&"ResampleMode".into()),
            Some(&Variant::Enum(Enum::from_u32(0)))
        );
    }

    fn brick_after_an_exact_unpack(placed: InstanceBuilder) -> UstrMap<Variant> {
        let folder = laid_out(&[(
            "src/Brick.model.json",
            br#"{ "className": "MaterialVariant", "properties": {
                "ColorMapContent": "rbxassetid://1", "TexturePackContent": "rbxassetid://2" } }"#,
        )]);
        let project = project(&folder, PROJECT);
        unpack(&Unpack {
            project: project.file.clone(),
            input: saved(
                InstanceBuilder::new("DataModel")
                    .with_child(InstanceBuilder::new("ReplicatedStorage").with_child(placed)),
                &folder,
            ),
            yes: true,
            services_only: false,
            exact: true,
        })
        .unwrap();
        read_back(&folder.path().join("src/Brick.model.json"))
            .root()
            .properties
            .clone()
    }

    #[test]
    fn a_material_file_keeps_its_texture_pack_until_the_place_has_another() {
        let pack = |placed: InstanceBuilder| {
            brick_after_an_exact_unpack(placed)
                .get(&"TexturePackContent".into())
                .cloned()
        };
        let uri = |uri: &str| Some(Variant::from(Content::from_uri(uri)));

        assert_eq!(pack(material("rbxassetid://1", "")), uri("rbxassetid://2"));
        assert_eq!(
            pack(material("rbxassetid://1", "rbxassetid://3")),
            uri("rbxassetid://3")
        );
        assert_eq!(pack(material("rbxassetid://4", "")), None);
    }

    #[test]
    fn a_place_differing_from_the_files_only_in_derived_caches_writes_nothing() {
        let folder = laid_out(&[(
            "src/Wheel.model.json",
            br#"{ "className": "Part", "properties": { "Anchored": true } }"#,
        )]);
        let project = project(&folder, PROJECT);
        let before = fs::read(folder.path().join("src/Wheel.model.json")).unwrap();

        unpack(&Unpack {
            project: project.file.clone(),
            input: saved(
                InstanceBuilder::new("DataModel").with_child(
                    InstanceBuilder::new("ReplicatedStorage").with_child(
                        InstanceBuilder::new("Part")
                            .with_name("Wheel")
                            .with_property("Anchored", true)
                            .with_property("UnscaledVolume", 2.0f32),
                    ),
                ),
                &folder,
            ),
            yes: true,
            services_only: false,
            exact: true,
        })
        .unwrap();

        assert_eq!(
            fs::read(folder.path().join("src/Wheel.model.json")).unwrap(),
            before
        );
    }

    #[test]
    fn an_exact_unpack_writes_and_deletes_nothing_in_an_ignored_tree() {
        let folder = laid_out(&[
            ("src/Packages/Promise.lua", b"return 'kept'\n"),
            ("src/Packages/Gone.lua", b"return 1\n"),
        ]);
        let ignoring = PROJECT.replacen(
            '{',
            r#"{ "syncbackRules": { "ignoreTrees": ["ReplicatedStorage/Packages"] },"#,
            1,
        );
        let project = project(&folder, &ignoring);
        let module = |name: &str, source: &str| {
            InstanceBuilder::new("ModuleScript")
                .with_name(name)
                .with_property("Source", source)
        };
        unpack(&Unpack {
            project: project.file.clone(),
            input: saved(
                InstanceBuilder::new("DataModel").with_child(
                    InstanceBuilder::new("ReplicatedStorage")
                        .with_child(module("Maths", "return 9\n"))
                        .with_child(
                            InstanceBuilder::new("Folder")
                                .with_name("Packages")
                                .with_child(module("Promise", "return 'changed'\n"))
                                .with_child(module("Added", "return 2\n")),
                        )
                        .with_child(
                            InstanceBuilder::new("Folder")
                                .with_name("PackagesOld")
                                .with_child(module("Old", "return 3\n")),
                        ),
                ),
                &folder,
            ),
            yes: true,
            services_only: false,
            exact: true,
        })
        .unwrap();

        let at = |path: &str| folder.path().join(path);
        assert_eq!(
            fs::read_to_string(at("src/Packages/Promise.lua")).unwrap(),
            "return 'kept'\n"
        );
        assert!(at("src/Packages/Gone.lua").is_file());
        assert!(!at("src/Packages/Promise.luau").exists());
        assert!(!at("src/Packages/Added.luau").exists());
        assert!(at("src/Maths.luau").is_file());
        assert!(at("src/PackagesOld/Old.luau").is_file());
    }

    fn linked(name: &str, value: &str) -> Attributes {
        Attributes::new().with(name, Variant::String(value.to_string()))
    }

    fn car(name: &str) -> InstanceBuilder {
        InstanceBuilder::new("Model")
            .with_name(name)
            .with_property("Attributes", linked("Rojo_Target_PrimaryPart", "w1"))
            .with_child(
                InstanceBuilder::new("Part")
                    .with_name("Wheel")
                    .with_property("Attributes", linked("Rojo_Id", "w1")),
            )
    }

    #[test]
    fn rojos_links_in_the_place_become_references_and_their_attributes_go() {
        let folder = laid_out(&[("src/.gitkeep", b"")]);

        unpacked(
            &folder,
            InstanceBuilder::new("DataModel").with_child(
                InstanceBuilder::new("ReplicatedStorage")
                    .with_child(car("Car"))
                    .with_child(car("Copy"))
                    .with_child(
                        InstanceBuilder::new("ObjectValue")
                            .with_name("Lost")
                            .with_property("Attributes", linked("Rojo_Target_Value", "gone")),
                    ),
            ),
        );

        let project = project(&folder, PROJECT);
        let Read { core, .. } = read(&project, Authority::Studio).unwrap();
        let dom = core.tree.dom();
        let named = |name: &str| {
            dom.descendants()
                .find(|instance| instance.name == name)
                .unwrap()
        };
        for car in [named("Car"), named("Copy")] {
            assert_eq!(
                car.properties.get(&"PrimaryPart".into()),
                Some(&Variant::Ref(car.children()[0]))
            );
        }
        assert!(
            dom.descendants()
                .all(|instance| !instance.properties.contains_key(&"Attributes".into()))
        );
    }

    #[test]
    fn a_service_a_path_names_keeps_its_class_in_its_meta_file() {
        let folder = laid_out(&[(
            "lighting/init.meta.json",
            br#"{ "className": "Lighting", "properties": { "Brightness": 3 } }"#,
        )]);
        let project = project(
            &folder,
            r#"{
                "name": "game",
                "tree": { "$className": "DataModel", "Lighting": { "$path": "lighting" } }
            }"#,
        );
        let arguments = Unpack {
            project: project.file.clone(),
            input: saved(
                InstanceBuilder::new("DataModel").with_child(
                    InstanceBuilder::new("Lighting")
                        .with_child(InstanceBuilder::new("Folder").with_name("Presets")),
                ),
                &folder,
            ),
            yes: true,
            services_only: false,
            exact: false,
        };

        unpack(&arguments).unwrap();

        let meta = fs::read_to_string(folder.path().join("lighting/init.meta.json")).unwrap();
        assert!(meta.contains(r#""className": "Lighting""#), "{meta}");
        assert_eq!(unpack(&arguments), Ok(()));
    }

    #[test]
    fn a_service_the_place_lacks_keeps_its_files() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1\n")]);

        unpacked(
            &folder,
            InstanceBuilder::new("DataModel").with_child(InstanceBuilder::new("Workspace")),
        );

        assert_eq!(
            fs::read_to_string(folder.path().join("src/Maths.luau")).unwrap(),
            "return 1\n"
        );
    }

    fn lighting_project(folder: &tempfile::TempDir, services_only: bool) -> Unpack {
        let project = project(
            folder,
            r#"{
                "name": "game",
                "tree": {
                    "$className": "DataModel",
                    "Lighting": { "$path": "lighting" },
                    "ReplicatedStorage": { "$path": "src" }
                }
            }"#,
        );
        Unpack {
            project: project.file.clone(),
            input: folder.path().join("game.rbxl"),
            yes: true,
            services_only,
            exact: false,
        }
    }

    fn lit_place() -> InstanceBuilder {
        InstanceBuilder::new("DataModel")
            .with_child(
                InstanceBuilder::new("Lighting")
                    .with_property("Brightness", 5.0f32)
                    .with_property(
                        "Attributes",
                        Attributes::new().with("Night", Variant::Bool(true)),
                    ),
            )
            .with_child(
                InstanceBuilder::new("ReplicatedStorage")
                    .with_property(
                        "Attributes",
                        Attributes::new().with("Version", Variant::Float64(2.0)),
                    )
                    .with_child(
                        InstanceBuilder::new("ModuleScript")
                            .with_name("Maths")
                            .with_property("Source", "return 9\n"),
                    )
                    .with_child(
                        InstanceBuilder::new("ModuleScript")
                            .with_name("Extra")
                            .with_property("Source", "return 2\n"),
                    ),
            )
    }

    #[test]
    fn a_service_takes_its_properties_and_attributes_from_the_place() {
        let folder = laid_out(&[
            (
                "lighting/init.meta.json",
                br#"{ "className": "Lighting", "properties": { "Brightness": 3 } }"#,
            ),
            ("src/Maths.luau", b"return 1\n"),
        ]);
        saved(lit_place(), &folder);
        let arguments = lighting_project(&folder, false);

        unpack(&arguments).unwrap();

        let meta = fs::read_to_string(folder.path().join("lighting/init.meta.json")).unwrap();
        assert!(meta.contains(r#""Brightness": 5"#), "{meta}");
        assert!(meta.contains(r#""Night": true"#), "{meta}");
        let storage = fs::read_to_string(folder.path().join("src/init.meta.json")).unwrap();
        assert!(storage.contains(r#""Version": 2"#), "{storage}");
        assert_eq!(
            fs::read_to_string(folder.path().join("src/Maths.luau")).unwrap(),
            "return 9\n"
        );
        unpack(&arguments).unwrap();
        assert_eq!(
            fs::read_to_string(folder.path().join("lighting/init.meta.json")).unwrap(),
            meta
        );
    }

    #[test]
    fn services_only_leaves_every_other_file_alone() {
        let folder = laid_out(&[
            ("lighting/init.meta.json", br#"{ "className": "Lighting" }"#),
            ("src/Maths.luau", b"return 1\n"),
            ("src/Old.luau", b"return 0\n"),
        ]);
        saved(lit_place(), &folder);

        unpack(&lighting_project(&folder, true)).unwrap();

        let at = |path: &str| folder.path().join(path);
        let meta = fs::read_to_string(at("lighting/init.meta.json")).unwrap();
        assert!(meta.contains(r#""Brightness": 5"#), "{meta}");
        assert!(meta.contains(r#""Night": true"#), "{meta}");
        let storage = fs::read_to_string(at("src/init.meta.json")).unwrap();
        assert!(storage.contains(r#""Version": 2"#), "{storage}");
        assert_eq!(
            fs::read_to_string(at("src/Maths.luau")).unwrap(),
            "return 1\n"
        );
        assert!(at("src/Old.luau").is_file());
        assert!(!at("src/Extra.luau").exists());
    }

    #[test]
    fn a_service_the_project_declares_keeps_the_project_files_properties() {
        let folder = laid_out(&[]);
        let text = r#"{
            "name": "game",
            "tree": {
                "$className": "DataModel",
                "Lighting": { "$className": "Lighting", "$properties": { "Brightness": 3 } }
            }
        }"#;
        let project = project(&folder, text);
        let arguments = Unpack {
            project: project.file.clone(),
            input: saved(lit_place(), &folder),
            yes: true,
            services_only: true,
            exact: false,
        };

        unpack(&arguments).unwrap();

        assert_eq!(fs::read_to_string(&project.file).unwrap(), text);
    }

    /// Every file below `src`, by its path there.
    fn written_below_src(folder: &tempfile::TempDir) -> Vec<(PathBuf, Vec<u8>)> {
        let src = folder.path().join("src");
        let mut written = Vec::new();
        let mut waiting = vec![src.clone()];
        while let Some(at) = waiting.pop() {
            for entry in fs::read_dir(at).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    waiting.push(path);
                } else {
                    let bytes = fs::read(&path).unwrap();
                    written.push((path.strip_prefix(&src).unwrap().to_path_buf(), bytes));
                }
            }
        }
        written.sort();
        written
    }

    #[test]
    fn unpacking_one_place_into_empty_folders_writes_the_same_files() {
        let place = || {
            let nil = || Variant::UniqueId(rbx_dom_weak::types::UniqueId::nil());
            let wheel = InstanceBuilder::new("Part")
                .with_name("Wheel")
                .with_property("UniqueId", nil());
            let points = InstanceBuilder::new("ObjectValue")
                .with_name("Points")
                .with_property("Value", wheel.referent());
            InstanceBuilder::new("DataModel").with_child(
                InstanceBuilder::new("ReplicatedStorage")
                    .with_child(
                        InstanceBuilder::new("Model")
                            .with_name("car")
                            .with_property("UniqueId", nil())
                            .with_child(wheel)
                            .with_child(
                                InstanceBuilder::new("Script")
                                    .with_name("Drives")
                                    .with_property("Source", "print('vroom')\n"),
                            ),
                    )
                    .with_child(
                        InstanceBuilder::new("Model")
                            .with_name("Car")
                            .with_property("UniqueId", nil()),
                    )
                    .with_child(points),
            )
        };
        let once = laid_out(&[("src/.gitkeep", b"")]);
        let again = laid_out(&[("src/.gitkeep", b"")]);

        unpacked(&once, place());
        unpacked(&again, place());

        let written = written_below_src(&once);
        assert!(
            written
                .iter()
                .any(|(path, _)| path.ends_with("Car.model.json")),
            "{written:?}"
        );
        assert_eq!(written, written_below_src(&again));
    }

    #[test]
    fn what_studio_provides_under_a_named_folder_is_written_though_the_files_lack_it() {
        let folder = laid_out(&[
            (
                "player/init.meta.json",
                br#"{ "className": "StarterPlayer" }"#,
            ),
            ("world/init.meta.json", br#"{ "className": "Workspace" }"#),
        ]);
        let project = project(
            &folder,
            r#"{
                "name": "game",
                "tree": {
                    "$className": "DataModel",
                    "StarterPlayer": { "$path": "player" },
                    "Workspace": { "$path": "world" }
                }
            }"#,
        );
        let arguments = Unpack {
            project: project.file.clone(),
            input: saved(
                InstanceBuilder::new("DataModel")
                    .with_child(
                        InstanceBuilder::new("StarterPlayer")
                            .with_child(
                                InstanceBuilder::new("StarterPlayerScripts").with_child(
                                    InstanceBuilder::new("LocalScript")
                                        .with_name("Gate")
                                        .with_property("Source", "print('gate')\n"),
                                ),
                            )
                            .with_child(InstanceBuilder::new("StarterCharacterScripts")),
                    )
                    .with_child(
                        InstanceBuilder::new("Workspace").with_child(
                            InstanceBuilder::new("Terrain")
                                .with_property("WaterWaveSize", 0.5f32)
                                .with_child(InstanceBuilder::new("Clouds")),
                        ),
                    ),
                &folder,
            ),
            yes: true,
            services_only: false,
            exact: false,
        };

        unpack(&arguments).unwrap();

        let at = |path: &str| folder.path().join(path);
        assert!(at("player/StarterPlayerScripts/init.rbxm").is_file());
        assert!(at("player/StarterPlayerScripts/Gate.client.luau").is_file());
        assert!(!at("player/StarterCharacterScripts").exists());
        assert!(at("world/Terrain.model.json").is_file());

        let Read { core, .. } = read(&project, Authority::Studio).unwrap();
        let dom = core.tree.dom();
        let of_class = |class: &str| {
            dom.descendants()
                .filter(|instance| instance.class == class)
                .collect::<Vec<_>>()
        };
        assert_eq!(of_class("StarterPlayerScripts").len(), 1);
        assert_eq!(of_class("StarterCharacterScripts").len(), 1);
        assert_eq!(of_class("LocalScript").len(), 1);
        let terrain = of_class("Terrain")[0];
        assert_eq!(
            terrain.properties.get(&"WaterWaveSize".into()),
            Some(&Variant::Float32(0.5))
        );
        assert_eq!(terrain.children().len(), 1);
        assert_eq!(
            unpack(&arguments),
            Ok(()),
            "a second unpack finds the files as they are"
        );
    }

    #[test]
    fn a_model_project_is_refused() {
        let folder = laid_out(&[("src/Maths.luau", b"return 1\n")]);
        let project = project(&folder, r#"{ "name": "lib", "tree": { "$path": "src" } }"#);

        let refused = unpack(&Unpack {
            project: project.file.clone(),
            input: folder.path().join("game.rbxl"),
            yes: true,
            services_only: false,
            exact: false,
        });

        assert_eq!(
            refused,
            Err("`tether unpack` needs a project whose tree is a place (`\"$className\": \"DataModel\"`)".to_string())
        );
    }
}
