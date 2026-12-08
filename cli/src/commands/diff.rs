//! `tether diff`: a model file as text, for git to compare through `textconv`. Each top-level
//! instance is written as a JSON model, with binary data shown as its length and hash.

use crate::binary::{self, Read};
use crate::files::forms::json_model;
use crate::files::json;
use crate::files::read::hash;
use rbx_dom_weak::WeakDom;
use rbx_dom_weak::types::{Ref, Variant};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Prints a model file as text.
pub fn diff(file: &Path) -> Result<(), String> {
    let at = |problem: String| format!("{}: {problem}", file.display());
    let bytes = fs::read(file).map_err(|error| at(error.to_string()))?;
    if bytes.is_empty() {
        return Ok(());
    }
    let read = binary::read(&bytes).map_err(at)?;
    print!("{}", described(read).map_err(at)?);
    Ok(())
}

/// The text of a model file: a line for each property tether could not read, then each
/// top-level instance as a JSON model.
fn described(read: Read) -> Result<String, String> {
    let mut text = String::new();
    for lost in &read.lost {
        text.push_str(&format!("// {}\n", lost.says()));
    }
    let mut dom = read.dom;
    shown(&mut dom);
    let roots = dom.root().children().to_vec();
    for root in roots {
        let name = dom
            .get_by_ref(root)
            .map(|instance| instance.name.clone())
            .unwrap_or_default();
        let written = json_model::written(&dom, root, &name, &HashMap::new())?;
        text.push_str(&String::from_utf8_lossy(&written.bytes));
    }
    Ok(text)
}

/// Replaces each value a JSON model would not show well with text saying what it is: binary data
/// by its length and hash, and a value JSON cannot hold by how Rust prints it.
fn shown(dom: &mut WeakDom) {
    let referents: Vec<Ref> = dom
        .descendants()
        .map(|instance| instance.referent())
        .collect();
    for referent in referents {
        let Some(instance) = dom.get_by_ref_mut(referent) else {
            continue;
        };
        let class = instance.class;
        for (property, value) in instance.properties.iter_mut() {
            let shown = match &*value {
                Variant::BinaryString(bytes) if !AsRef::<[u8]>::as_ref(bytes).is_empty() => {
                    Some(summary(bytes.as_ref()))
                }
                Variant::SharedString(shared) if !shared.data().is_empty() => {
                    Some(summary(shared.data()))
                }
                Variant::Ref(_) | Variant::Attributes(_) => None,
                other => json::resolved(&class, property, &json::written(&class, property, other))
                    .is_err()
                    .then(|| format!("{other:?}")),
            };
            if let Some(shown) = shown {
                *value = Variant::String(shown);
            }
        }
    }
}

/// Binary data as its length and hash, which change when it does.
fn summary(bytes: &[u8]) -> String {
    format!("{} bytes, hash {:016x}", bytes.len(), hash(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::Packing;
    use rbx_dom_weak::InstanceBuilder;
    use rbx_dom_weak::types::BinaryString;

    #[test]
    fn a_model_file_reads_as_its_instances_with_binary_data_summed_up() {
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder").with_child(
                InstanceBuilder::new("Model").with_name("Car").with_child(
                    InstanceBuilder::new("MeshPart")
                        .with_name("Body")
                        .with_property("PhysicsData", BinaryString::from(vec![7; 300]))
                        .with_property("Transparency", f32::NAN),
                ),
            ),
        );
        let roots = dom.root().children().to_vec();
        let bytes = binary::write(&dom, &roots, Packing::Compressed).unwrap();

        let text = described(binary::read(&bytes).unwrap()).unwrap();

        assert!(text.starts_with("{\n  \"className\": \"Model\""), "{text}");
        assert!(text.contains(r#""name": "Body""#), "{text}");
        assert!(text.contains("300 bytes, hash "), "{text}");
        assert!(text.contains("Float32(NaN)"), "{text}");
    }
}
