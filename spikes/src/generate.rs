use rbx_binary::{CompressionType, Serializer};
use rbx_dom_weak::types::{
    Attributes, CFrame, Color3, ContentId, Enum, Matrix3, Ref, Tags, Vector3,
};
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::fs;
use std::path::Path;

const NEVER_A_PROPERTY: &str = "TetherGone";

const NEON: u32 = 288;

const ANCHORED: &[u8] = b"\x08\x00\x00\x00Anchored";
const ANCHORED_STAND_IN: &[u8] = b"\x08\x00\x00\x00Anchorxd";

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
            word => match word.strip_prefix("compression=") {
                Some(name) => recipe.compression = parse_compression(name)?,
                None => recipe.mixes.push(parse_mix(word)?),
            },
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
    let mut folder = InstanceBuilder::new("Folder").with_name("Generated");
    for mix in &recipe.mixes {
        for index in 1..=mix.count {
            folder.add_child(instance(&mix.class, index, recipe.extras));
        }
    }
    folder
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
    if extras.mesh && class == "MeshPart" {
        builder = builder.with_property("MeshId", ContentId::from("rbxassetid://1"));
    }
    match class {
        "Script" | "LocalScript" | "ModuleScript" => {
            builder.with_property("Source", format!("return {index}\n"))
        }
        "Part" | "MeshPart" => {
            let anchored = if extras.retyped {
                builder.with_property("Anchorxd", "yes")
            } else {
                builder.with_property("Anchored", true)
            };
            let position = Vector3::new(index as f32 * 4.0, 0.5, 0.0);
            let sized = anchored.with_property("Size", Vector3::new(4.0, 1.0, 2.0));
            if extras.rich {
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
            } else {
                sized.with_property("CFrame", CFrame::new(position, Matrix3::identity()))
            }
        }
        _ => builder,
    }
}

fn write(dom: &WeakDom, roots: &[Ref], recipe: &Recipe) -> Result<Vec<u8>, String> {
    let compression = if recipe.extras.retyped {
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
        retype_anchored(&mut bytes);
    }
    Ok(bytes)
}

fn retype_anchored(bytes: &mut [u8]) {
    let mut at = 0;
    while let Some(found) = bytes[at..]
        .windows(ANCHORED_STAND_IN.len())
        .position(|window| window == ANCHORED_STAND_IN)
    {
        let start = at + found;
        bytes[start..start + ANCHORED.len()].copy_from_slice(ANCHORED);
        at = start + ANCHORED.len();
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
