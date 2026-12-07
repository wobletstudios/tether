use crate::chunks::{self, Detail};
use crate::generate::{self, OLD_FORMS, Recipe};
use std::collections::BTreeMap;

type Forms = BTreeMap<(String, String), u8>;

pub fn changes(old: &Recipe, saved: &[u8]) -> Vec<String> {
    let before = match generate::model(old).and_then(|bytes| forms(&bytes)) {
        Ok(before) => before,
        Err(refusal) => return vec![format!("the old file: {refusal}")],
    };
    let after = match forms(saved) {
        Ok(after) => after,
        Err(refusal) => return vec![format!("the saved bytes: {refusal}")],
    };

    let mut kept = 0;
    let mut lines = Vec::new();
    for ((class, property), &arrived) in &before {
        match after.get(&(class.clone(), property.clone())) {
            Some(&saved) if saved == arrived => kept += 1,
            Some(&saved) => lines.push(format!(
                "{class}.{property}: {} in the old file, saved as {}",
                type_name(arrived),
                type_name(saved)
            )),
            None => lines.push(format!(
                "{class}.{property}: {} in the old file, not saved; {}",
                type_name(arrived),
                successor(class, property, &after)
            )),
        }
    }
    lines.insert(
        0,
        format!(
            "{kept} of {} properties are saved in the form they arrived in",
            before.len()
        ),
    );
    lines
}

fn successor(class: &str, property: &str, after: &Forms) -> String {
    let Some(form) = OLD_FORMS
        .iter()
        .find(|form| form.class == class && form.name == property)
    else {
        return "the harness knows no successor".to_string();
    };
    match after.get(&(class.to_string(), form.successor.to_string())) {
        Some(&saved) => format!("{} is saved as {}", form.successor, type_name(saved)),
        None => format!("{} is not saved either", form.successor),
    }
}

fn forms(bytes: &[u8]) -> Result<Forms, String> {
    Ok(chunks::list(bytes)?
        .into_iter()
        .filter_map(|chunk| match chunk.detail {
            Detail::Property {
                class,
                property,
                type_id: Some(type_id),
            } => Some(((class, property), type_id)),
            _ => None,
        })
        .collect())
}

fn type_name(type_id: u8) -> String {
    match type_id {
        0x01 => "String".to_string(),
        0x0b => "BrickColor".to_string(),
        0x12 => "Enum".to_string(),
        0x1a => "Color3uint8".to_string(),
        0x1c => "SharedString".to_string(),
        0x20 => "Font".to_string(),
        0x22 => "Content".to_string(),
        other => format!("type 0x{other:02x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::tests::recipe;

    #[test]
    fn a_file_saved_as_it_arrived_lists_nothing() {
        let old = recipe(&["Part=1"]);

        let lines = changes(&old, &generate::model(&old).unwrap());

        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].ends_with(" properties are saved in the form they arrived in"),
            "{}",
            lines[0]
        );
    }

    #[test]
    fn a_property_saved_under_its_successor_is_listed_with_both_forms() {
        let saved = generate::model(&recipe(&["MeshPart=1", "mesh"])).unwrap();

        let lines = changes(&recipe(&["MeshPart=1", "old"]), &saved);

        assert!(
            lines.contains(
                &"MeshPart.MeshId: String in the old file, not saved; MeshContent is saved as Content"
                    .to_string()
            ),
            "{lines:?}"
        );
        assert!(
            lines.contains(
                &"MeshPart.TextureID: String in the old file, not saved; TextureContent is not saved either"
                    .to_string()
            ),
            "{lines:?}"
        );
    }

    #[test]
    fn bytes_that_are_not_a_model_say_so() {
        let lines = changes(&recipe(&["Part=1"]), b"nothing");

        assert_eq!(lines, ["the saved bytes: not a Roblox binary file"]);
    }
}
