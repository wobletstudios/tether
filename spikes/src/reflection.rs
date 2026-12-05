use rbx_reflection::PropertyKind;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn properties(classes: &[&str]) -> Value {
    let database = rbx_reflection_database::get_bundled();
    let listed: BTreeMap<&str, Vec<Value>> = classes
        .iter()
        .map(|&class| {
            let mut scriptability = BTreeMap::new();
            let mut next = database.classes.get(class);
            while let Some(descriptor) = next {
                for property in descriptor.properties.values() {
                    if matches!(property.kind, PropertyKind::Canonical { .. }) {
                        scriptability
                            .insert(property.name, format!("{:?}", property.scriptability));
                    }
                }
                next = descriptor
                    .superclass
                    .and_then(|name| database.classes.get(name));
            }
            let properties = scriptability
                .into_iter()
                .map(
                    |(name, scriptability)| json!({ "name": name, "scriptability": scriptability }),
                )
                .collect();
            (class, properties)
        })
        .collect();
    json!(listed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_lists_its_own_and_inherited_properties_with_how_scripts_reach_them() {
        let listed = properties(&["Lighting"]);

        let lighting = listed["Lighting"].as_array().unwrap();
        assert!(lighting.contains(&json!({ "name": "Ambient", "scriptability": "ReadWrite" })));
        assert!(lighting.contains(&json!({ "name": "Name", "scriptability": "ReadWrite" })));
    }

    #[test]
    fn an_unknown_class_lists_nothing() {
        assert_eq!(properties(&["NoSuchClass"]), json!({ "NoSuchClass": [] }));
    }
}
