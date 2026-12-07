use crate::reflection;
use rbx_binary::{CompressionType, Serializer};
use rbx_dom_weak::types::{
    Attributes, BrickColor, CFrame, Color3, ContentId, Enum, Matrix3, Ref, Tags, Variant, Vector3,
};
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::fs;
use std::path::Path;

const NEVER_A_PROPERTY: &str = "TetherGone";

const NEON: u32 = 288;

const SOURCE_SANS_BOLD: u32 = 4;

pub struct OldForm {
    pub class: &'static str,
    pub name: &'static str,
    stand_in_of_equal_length: &'static str,
    value: OldValue,
    pub successor: &'static str,
}

enum OldValue {
    Asset,
    Font,
    BrickColor,
}

pub const OLD_FORMS: [OldForm; 7] = [
    OldForm {
        class: "MeshPart",
        name: "MeshId",
        stand_in_of_equal_length: "MeshIx",
        value: OldValue::Asset,
        successor: "MeshContent",
    },
    OldForm {
        class: "MeshPart",
        name: "TextureID",
        stand_in_of_equal_length: "TextureIX",
        value: OldValue::Asset,
        successor: "TextureContent",
    },
    OldForm {
        class: "Decal",
        name: "Texture",
        stand_in_of_equal_length: "Texturx",
        value: OldValue::Asset,
        successor: "TextureContent",
    },
    OldForm {
        class: "Sound",
        name: "SoundId",
        stand_in_of_equal_length: "SoundIx",
        value: OldValue::Asset,
        successor: "AudioContent",
    },
    OldForm {
        class: "ImageLabel",
        name: "Image",
        stand_in_of_equal_length: "Imagx",
        value: OldValue::Asset,
        successor: "ImageContent",
    },
    OldForm {
        class: "TextLabel",
        name: "Font",
        stand_in_of_equal_length: "Fonx",
        value: OldValue::Font,
        successor: "FontFace",
    },
    OldForm {
        class: "Part",
        name: "BrickColor",
        stand_in_of_equal_length: "BrickColox",
        value: OldValue::BrickColor,
        successor: "Color3uint8",
    },
];

#[derive(Debug, PartialEq, Clone)]
pub struct Mix {
    pub class: String,
    pub count: usize,
}

#[derive(Debug, PartialEq, Default, Clone, Copy)]
pub struct Extras {
    pub roots: bool,
    pub stale: bool,
    pub retyped: bool,
    pub mesh: bool,
    pub rich: bool,
    pub old: bool,
    pub groups: usize,
}

#[derive(Debug, PartialEq)]
pub struct Recipe {
    pub mixes: Vec<Mix>,
    pub compression: CompressionType,
    pub extras: Extras,
}

pub fn run(arguments: &[String]) -> Result<(), String> {
    let Some((output, words)) = arguments.split_first() else {
        return Err("generate needs a file and at least one Class=count".to_string());
    };
    let recipe = parse_recipe(words)?;
    let path = Path::new(output);
    let bytes = match path.extension().and_then(|extension| extension.to_str()) {
        Some("rbxm") => model(&recipe)?,
        Some("rbxl") => place(&recipe)?,
        _ => return Err(format!("{output} must end in .rbxm or .rbxl")),
    };
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    fs::write(path, &bytes).map_err(|error| format!("{output}: {error}"))?;
    println!("wrote {output}: {} bytes", bytes.len());
    Ok(())
}

pub fn parse_recipe(words: &[String]) -> Result<Recipe, String> {
    let mut recipe = Recipe {
        mixes: Vec::new(),
        compression: CompressionType::Lz4,
        extras: Extras::default(),
    };
    for word in words {
        match word.as_str() {
            "roots" => recipe.extras.roots = true,
            "stale" => recipe.extras.stale = true,
            "retyped" => recipe.extras.retyped = true,
            "mesh" => recipe.extras.mesh = true,
            "rich" => recipe.extras.rich = true,
            "old" => recipe.extras.old = true,
            word => {
                if let Some(name) = word.strip_prefix("compression=") {
                    recipe.compression = parse_compression(name)?;
                } else if let Some(count) = word.strip_prefix("groups=") {
                    recipe.extras.groups = count
                        .parse()
                        .map_err(|_| format!("`{word}` is not groups=count, as in groups=100"))?;
                } else {
                    recipe.mixes.push(parse_mix(word)?);
                }
            }
        }
    }
    if recipe.mixes.is_empty() {
        return Err("generate needs at least one Class=count".to_string());
    }
    Ok(recipe)
}

fn parse_compression(name: &str) -> Result<CompressionType, String> {
    match name {
        "lz4" => Ok(CompressionType::Lz4),
        "zstd" => Ok(CompressionType::Zstd),
        "none" => Ok(CompressionType::None),
        other => Err(format!(
            "`{other}` is not a compression; use lz4, zstd or none"
        )),
    }
}

fn parse_mix(word: &str) -> Result<Mix, String> {
    let refusal = || format!("`{word}` is not Class=count, as in Part=1000");
    let (class, count) = word.split_once('=').ok_or_else(refusal)?;
    let count = count.parse().map_err(|_| refusal())?;
    Ok(Mix {
        class: class.to_string(),
        count,
    })
}

pub fn model(recipe: &Recipe) -> Result<Vec<u8>, String> {
    let dom = WeakDom::new(generated(recipe));
    if recipe.extras.roots {
        write(&dom, dom.root().children(), recipe)
    } else {
        write(&dom, &[dom.root_ref()], recipe)
    }
}

pub fn place(recipe: &Recipe) -> Result<Vec<u8>, String> {
    let workspace = InstanceBuilder::new("Workspace").with_child(generated(recipe));
    let dom = WeakDom::new(InstanceBuilder::new("DataModel").with_child(workspace));
    write(&dom, dom.root().children(), recipe)
}

pub fn generated(recipe: &Recipe) -> InstanceBuilder {
    let folder = InstanceBuilder::new("Folder").with_name("Generated");
    let instances = recipe
        .mixes
        .iter()
        .flat_map(|mix| (1..=mix.count).map(|index| instance(&mix.class, index, recipe.extras)));
    if recipe.extras.groups == 0 {
        return folder.with_children(instances);
    }

    let mut groups: Vec<InstanceBuilder> = (1..=recipe.extras.groups)
        .map(|group| InstanceBuilder::new("Model").with_name(format!("Group{group}")))
        .collect();
    for (position, instance) in instances.enumerate() {
        groups[position % recipe.extras.groups].add_child(instance);
    }
    folder.with_children(groups)
}

fn instance(class: &str, index: usize, extras: Extras) -> InstanceBuilder {
    let mut tags = Tags::new();
    tags.push("Generated");
    let mut builder = InstanceBuilder::new(class)
        .with_name(format!("{class}{index}"))
        .with_property("Attributes", Attributes::new().with("Index", index as f64))
        .with_property("Tags", tags);
    if extras.stale {
        builder = builder.with_property(NEVER_A_PROPERTY, "left behind");
    }
    if extras.old {
        for form in OLD_FORMS.iter().filter(|form| form.class == class) {
            let value = match form.value {
                OldValue::Asset => Variant::String("rbxassetid://1".to_string()),
                OldValue::Font => Variant::Enum(Enum::from_u32(SOURCE_SANS_BOLD)),
                OldValue::BrickColor => Variant::BrickColor(BrickColor::BrightRed),
            };
            builder = builder.with_property(form.stand_in_of_equal_length, value);
        }
    }
    if extras.mesh && class == "MeshPart" {
        builder = builder.with_property("MeshId", ContentId::from("rbxassetid://1"));
    }
    if reflection::is_a(class, "LuaSourceContainer") {
        return builder.with_property("Source", format!("return {index}\n"));
    }
    if !reflection::is_a(class, "BasePart") {
        return builder;
    }

    let anchored = if extras.retyped {
        builder.with_property("Anchorxd", "yes")
    } else {
        builder.with_property("Anchored", true)
    };
    let position = Vector3::new(index as f32 * 4.0, 0.5, 0.0);
    let sized = anchored.with_property("Size", Vector3::new(4.0, 1.0, 2.0));
    if !extras.rich {
        return sized.with_property("CFrame", CFrame::new(position, Matrix3::identity()));
    }

    let (sin, cos) = (index as f32 * 0.37).sin_cos();
    let turned = Matrix3::new(
        Vector3::new(cos, 0.0, sin),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(-sin, 0.0, cos),
    );
    sized
        .with_property("CFrame", CFrame::new(position, turned))
        .with_property("Color", Color3::new(0.2, 0.4, 0.6))
        .with_property("Material", Enum::from_u32(NEON))
        .with_property("Transparency", 0.3_f32)
        .with_property("Reflectance", 0.1_f32)
}

fn write(dom: &WeakDom, roots: &[Ref], recipe: &Recipe) -> Result<Vec<u8>, String> {
    let names_are_patched = recipe.extras.retyped || recipe.extras.old;
    let compression = if names_are_patched {
        CompressionType::None
    } else {
        recipe.compression
    };
    let mut bytes = Vec::new();
    Serializer::new()
        .compression_type(compression)
        .serialize(&mut bytes, dom, roots)
        .map_err(|error| error.to_string())?;
    if recipe.extras.retyped {
        rename(&mut bytes, "Anchorxd", "Anchored");
    }
    if recipe.extras.old {
        for form in &OLD_FORMS {
            rename(&mut bytes, form.stand_in_of_equal_length, form.name);
        }
    }
    Ok(bytes)
}

fn rename(bytes: &mut [u8], stand_in: &str, name: &str) {
    let prefixed = |text: &str| [&(text.len() as u32).to_le_bytes(), text.as_bytes()].concat();
    let (stand_in, name) = (prefixed(stand_in), prefixed(name));

    let mut at = 0;
    while let Some(found) = bytes[at..]
        .windows(stand_in.len())
        .position(|window| window == stand_in)
    {
        let start = at + found;
        bytes[start..start + name.len()].copy_from_slice(&name);
        at = start + name.len();
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::chunks::{self, Detail};

    pub fn recipe(words: &[&str]) -> Recipe {
        let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
        parse_recipe(&words).unwrap()
    }

    fn child_names(dom: &WeakDom, parent: Ref) -> Vec<String> {
        let children = dom.get_by_ref(parent).unwrap().children();
        children
            .iter()
            .map(|&child| dom.get_by_ref(child).unwrap().name.clone())
            .collect()
    }

    #[test]
    fn a_model_reads_back_as_one_folder_holding_every_instance_in_order() {
        for compression in ["lz4", "zstd", "none"] {
            let word = format!("compression={compression}");
            let bytes = model(&recipe(&["Part=3", "Script=2", &word])).unwrap();
            let dom = rbx_binary::from_reader(bytes.as_slice()).unwrap();

            assert_eq!(child_names(&dom, dom.root_ref()), ["Generated"]);
            let folder = dom.root().children()[0];
            assert_eq!(
                child_names(&dom, folder),
                ["Part1", "Part2", "Part3", "Script1", "Script2"]
            );
        }
    }

    #[test]
    fn a_place_reads_back_with_the_folder_under_workspace() {
        let bytes = place(&recipe(&["Part=3"])).unwrap();
        let dom = rbx_binary::from_reader(bytes.as_slice()).unwrap();

        assert_eq!(child_names(&dom, dom.root_ref()), ["Workspace"]);
        let workspace = dom.root().children()[0];
        assert_eq!(child_names(&dom, workspace), ["Generated"]);
    }

    #[test]
    fn roots_makes_every_instance_a_root() {
        let bytes = model(&recipe(&["roots", "Part=2", "Script=1"])).unwrap();
        let dom = rbx_binary::from_reader(bytes.as_slice()).unwrap();

        assert_eq!(
            child_names(&dom, dom.root_ref()),
            ["Part1", "Part2", "Script1"]
        );
    }

    #[test]
    fn stale_adds_a_property_the_engine_never_had() {
        let bytes = model(&recipe(&["stale", "Part=1"])).unwrap();

        let chunks = chunks::list(&bytes).unwrap();
        assert!(chunks.iter().any(|chunk| matches!(
            &chunk.detail,
            Detail::Property { class, property, .. } if class == "Part" && property == NEVER_A_PROPERTY
        )));
    }

    #[test]
    fn groups_share_the_instances_between_that_many_models() {
        let bytes = model(&recipe(&["Part=5", "Folder=2", "groups=3"])).unwrap();

        let dom = rbx_binary::from_reader(bytes.as_slice()).unwrap();
        let folder = dom.get_by_ref(dom.root().children()[0]).unwrap();
        let held: Vec<(&str, usize)> = folder
            .children()
            .iter()
            .map(|&group| dom.get_by_ref(group).unwrap())
            .map(|group| (group.class.as_str(), group.children().len()))
            .collect();
        assert_eq!(held, [("Model", 3), ("Model", 2), ("Model", 2)]);
    }

    #[test]
    fn each_old_form_has_a_stand_in_the_database_does_not_know_of_equal_length() {
        let database = rbx_reflection_database::get_bundled();
        for form in &OLD_FORMS {
            assert_eq!(
                form.stand_in_of_equal_length.len(),
                form.name.len(),
                "{}",
                form.name
            );
            assert!(
                !database.classes[form.class]
                    .properties
                    .contains_key(form.stand_in_of_equal_length),
                "{}",
                form.stand_in_of_equal_length
            );
        }
    }

    #[test]
    fn old_writes_a_property_under_the_name_and_type_an_older_studio_used() {
        let bytes = model(&recipe(&["old", "MeshPart=2", "TextLabel=1"])).unwrap();

        let written: Vec<(String, String, Option<u8>)> = chunks::list(&bytes)
            .unwrap()
            .into_iter()
            .filter_map(|chunk| match chunk.detail {
                Detail::Property {
                    class,
                    property,
                    type_id,
                } if ["MeshId", "MeshIx", "MeshContent", "Font", "Fonx"]
                    .contains(&property.as_str()) =>
                {
                    Some((class, property, type_id))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            written,
            [
                ("MeshPart".to_string(), "MeshId".to_string(), Some(0x01)),
                ("TextLabel".to_string(), "Font".to_string(), Some(0x12)),
            ]
        );
    }

    #[test]
    fn retyped_writes_anchored_as_a_string() {
        let bytes = model(&recipe(&["retyped", "Part=2"])).unwrap();

        let chunks = chunks::list(&bytes).unwrap();
        let anchored: Vec<&Detail> = chunks
            .iter()
            .map(|chunk| &chunk.detail)
            .filter(|detail| matches!(detail, Detail::Property { property, .. } if property == "Anchored"))
            .collect();
        assert_eq!(
            anchored,
            [&Detail::Property {
                class: "Part".to_string(),
                property: "Anchored".to_string(),
                type_id: Some(0x01)
            }]
        );
    }

    #[test]
    fn an_unknown_compression_is_refused() {
        let refusal = parse_recipe(&["compression=gzip".to_string()]).unwrap_err();

        assert_eq!(
            refusal,
            "`gzip` is not a compression; use lz4, zstd or none"
        );
    }

    #[test]
    fn a_word_that_is_not_class_and_count_is_refused() {
        let refusal = parse_recipe(&["Part".to_string()]).unwrap_err();

        assert_eq!(refusal, "`Part` is not Class=count, as in Part=1000");
    }
}
