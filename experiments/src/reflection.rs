use rbx_reflection::{ClassTag, PropertyKind, PropertySerialization, Scriptability};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn is_a(class: &str, ancestor: &str) -> bool {
    let database = rbx_reflection_database::get_bundled();
    let mut next = database.classes.get(class);
    while let Some(descriptor) = next {
        if descriptor.name == ancestor {
            return true;
        }
        next = descriptor
            .superclass
            .and_then(|name| database.classes.get(name));
    }
    false
}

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

/// How many classes beside its own a property is listed with: enough to reach one instance of
/// it when its own class cannot be made.
const OTHER_CLASSES_TO_TRY: usize = 3;

/// Lists each saved property the database says a script cannot write, with the classes to try it
/// on: its own first, then a few that inherit it and that a plugin can make or get as a service.
pub fn unwritable() -> Value {
    let database = rbx_reflection_database::get_bundled();
    let reachable = |class: &str| {
        database.classes.get(class).is_some_and(|descriptor| {
            descriptor.tags.contains(&ClassTag::Service)
                || !descriptor.tags.contains(&ClassTag::NotCreatable)
        })
    };
    let mut listed: Vec<Value> = Vec::new();
    for descriptor in database.classes.values() {
        for property in descriptor.properties.values() {
            let saved = matches!(
                property.kind,
                PropertyKind::Canonical {
                    serialization: PropertySerialization::Serializes
                        | PropertySerialization::SerializesAs(_)
                }
            );
            if !saved || matches!(property.scriptability, Scriptability::ReadWrite) {
                continue;
            }
            let mut inheriting: Vec<&str> = database
                .classes
                .keys()
                .map(|name| name.as_ref())
                .filter(|&name| name != descriptor.name && reachable(name))
                .filter(|&name| is_a(name, descriptor.name))
                .collect();
            inheriting.sort_unstable();
            inheriting.truncate(OTHER_CLASSES_TO_TRY);
            let classes: Vec<&str> = std::iter::once(descriptor.name)
                .chain(inheriting)
                .collect();
            listed.push(json!({
                "class": descriptor.name,
                "name": property.name,
                "scriptability": format!("{:?}", property.scriptability),
                "classes": classes,
            }));
        }
    }
    listed.sort_by(|a, b| {
        (a["class"].as_str(), a["name"].as_str()).cmp(&(b["class"].as_str(), b["name"].as_str()))
    });
    json!(listed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unwritable_saved_property_is_listed_with_its_own_class_first() {
        let listed = unwritable();

        let decoration = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["class"] == "Terrain" && entry["name"] == "Decoration")
            .unwrap();
        assert_eq!(decoration["classes"][0], "Terrain");
        assert_eq!(decoration["scriptability"], "None");
    }

    #[test]
    fn a_class_lists_its_own_and_inherited_properties_with_how_scripts_reach_them() {
        let listed = properties(&["Lighting"]);

        let lighting = listed["Lighting"].as_array().unwrap();
        assert!(lighting.contains(&json!({ "name": "Ambient", "scriptability": "ReadWrite" })));
        assert!(lighting.contains(&json!({ "name": "Name", "scriptability": "ReadWrite" })));
    }

    #[test]
    fn a_class_is_itself_and_each_class_above_it() {
        assert!(is_a("WedgePart", "WedgePart"));
        assert!(is_a("WedgePart", "BasePart"));
        assert!(is_a("ModuleScript", "LuaSourceContainer"));
        assert!(!is_a("Folder", "BasePart"));
        assert!(!is_a("NoSuchClass", "Instance"));
    }

    #[test]
    fn an_unknown_class_lists_nothing() {
        assert_eq!(properties(&["NoSuchClass"]), json!({ "NoSuchClass": [] }));
    }
}
