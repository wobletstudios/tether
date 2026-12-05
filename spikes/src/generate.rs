use rbx_binary::{CompressionType, Serializer};
use rbx_dom_weak::types::{Attributes, CFrame, Matrix3, Ref, Tags, Vector3};
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::fs;
use std::path::Path;

#[derive(Debug, PartialEq)]
pub struct Mix {
    pub class: String,
    pub count: usize,
}

pub fn run(arguments: &[String]) -> Result<(), String> {
    let Some((output, rest)) = arguments.split_first() else {
        return Err("generate needs a file and at least one Class=count".to_string());
    };
    let (compression, mixes) = match rest {
        [flag, name, mixes @ ..] if flag == "--compression" => (parse_compression(name)?, mixes),
        mixes => (CompressionType::Lz4, mixes),
    };
    let mixes = parse_mixes(mixes)?;
    let path = Path::new(output);
    let bytes = match path.extension().and_then(|extension| extension.to_str()) {
        Some("rbxm") => model(&mixes, compression)?,
        Some("rbxl") => place(&mixes, compression)?,
        _ => return Err(format!("{output} must end in .rbxm or .rbxl")),
    };
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    fs::write(path, &bytes).map_err(|error| format!("{output}: {error}"))?;
    println!("wrote {output}: {} bytes", bytes.len());
    Ok(())
}

pub fn parse_compression(name: &str) -> Result<CompressionType, String> {
    match name {
        "lz4" => Ok(CompressionType::Lz4),
        "zstd" => Ok(CompressionType::Zstd),
        "none" => Ok(CompressionType::None),
        other => Err(format!(
            "`{other}` is not a compression; use lz4, zstd or none"
        )),
    }
}

pub fn parse_mixes(arguments: &[String]) -> Result<Vec<Mix>, String> {
    if arguments.is_empty() {
        return Err("generate needs at least one Class=count".to_string());
    }
    arguments
        .iter()
        .map(|argument| {
            let refusal = || format!("`{argument}` is not Class=count, as in Part=1000");
            let (class, count) = argument.split_once('=').ok_or_else(refusal)?;
            let count = count.parse().map_err(|_| refusal())?;
            Ok(Mix {
                class: class.to_string(),
                count,
            })
        })
        .collect()
}

pub fn model(mixes: &[Mix], compression: CompressionType) -> Result<Vec<u8>, String> {
    let dom = WeakDom::new(generated(mixes));
    write(&dom, &[dom.root_ref()], compression)
}

pub fn place(mixes: &[Mix], compression: CompressionType) -> Result<Vec<u8>, String> {
    let workspace = InstanceBuilder::new("Workspace").with_child(generated(mixes));
    let dom = WeakDom::new(InstanceBuilder::new("DataModel").with_child(workspace));
    write(&dom, dom.root().children(), compression)
}

fn generated(mixes: &[Mix]) -> InstanceBuilder {
    let mut folder = InstanceBuilder::new("Folder").with_name("Generated");
    for mix in mixes {
        for index in 1..=mix.count {
            folder.add_child(instance(&mix.class, index));
        }
    }
    folder
}

fn instance(class: &str, index: usize) -> InstanceBuilder {
    let mut tags = Tags::new();
    tags.push("Generated");
    let builder = InstanceBuilder::new(class)
        .with_name(format!("{class}{index}"))
        .with_property("Attributes", Attributes::new().with("Index", index as f64))
        .with_property("Tags", tags);
    match class {
        "Script" | "LocalScript" | "ModuleScript" => {
            builder.with_property("Source", format!("return {index}\n"))
        }
        "Part" | "MeshPart" => builder
            .with_property("Anchored", true)
            .with_property("Size", Vector3::new(4.0, 1.0, 2.0))
            .with_property(
                "CFrame",
                CFrame::new(
                    Vector3::new(index as f32 * 4.0, 0.5, 0.0),
                    Matrix3::identity(),
                ),
            ),
        _ => builder,
    }
}

fn write(dom: &WeakDom, roots: &[Ref], compression: CompressionType) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    Serializer::new()
        .compression_type(compression)
        .serialize(&mut bytes, dom, roots)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixes() -> Vec<Mix> {
        vec![
            Mix {
                class: "Part".to_string(),
                count: 3,
            },
            Mix {
                class: "Script".to_string(),
                count: 2,
            },
        ]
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
        for compression in [
            CompressionType::Lz4,
            CompressionType::Zstd,
            CompressionType::None,
        ] {
            let bytes = model(&mixes(), compression).unwrap();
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
        let bytes = place(&mixes(), CompressionType::Lz4).unwrap();
        let dom = rbx_binary::from_reader(bytes.as_slice()).unwrap();

        assert_eq!(child_names(&dom, dom.root_ref()), ["Workspace"]);
        let workspace = dom.root().children()[0];
        assert_eq!(child_names(&dom, workspace), ["Generated"]);
    }

    #[test]
    fn an_unknown_compression_is_refused() {
        let refusal = parse_compression("gzip").unwrap_err();

        assert_eq!(
            refusal,
            "`gzip` is not a compression; use lz4, zstd or none"
        );
    }

    #[test]
    fn an_argument_that_is_not_class_and_count_is_refused() {
        let refusal = parse_mixes(&["Part".to_string()]).unwrap_err();

        assert_eq!(refusal, "`Part` is not Class=count, as in Part=1000");
    }
}
