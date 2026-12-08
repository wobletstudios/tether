use crate::core::values;
use crate::files::json;
use crate::project::without_comments;
use crate::reflection;
use rbx_dom_weak::types::{Attributes, Ref, Variant};
use rbx_dom_weak::{InstanceBuilder, Ustr};
use serde_json::{Map, Value};

pub const ENDING: &str = ".meta.json";

const ATTRIBUTES: &str = "Attributes";

#[derive(Debug, Default, PartialEq)]
pub struct Meta {
    pub class_name: Option<String>,
    pub name: Option<String>,
    pub properties: Map<String, Value>,
    pub attributes: Map<String, Value>,
    pub ignore_unknown: Option<bool>,
}

pub fn read(bytes: &[u8]) -> Result<Meta, String> {
    let text = String::from_utf8_lossy(bytes);
    let value: Value =
        serde_json::from_str(&without_comments(&text)).map_err(|error| error.to_string())?;
    let Value::Object(fields) = value else {
        return Err("a meta file is an object".to_string());
    };
    let mut meta = Meta::default();
    for (key, value) in fields {
        match (key.as_str(), value) {
            ("className", Value::String(class_name)) => meta.class_name = Some(class_name),
            ("name", Value::String(name)) => meta.name = Some(name),
            ("properties", Value::Object(properties)) => meta.properties = properties,
            ("attributes", Value::Object(attributes)) => meta.attributes = attributes,
            ("ignoreUnknownInstances", Value::Bool(ignore)) => meta.ignore_unknown = Some(ignore),
            ("id", _) => {}
            ("className" | "name" | "properties" | "attributes" | "ignoreUnknownInstances", _) => {
                return Err(format!("`{key}` has the wrong kind of value"));
            }
            (key, _) => return Err(format!("`{key}` is not a meta file setting")),
        }
    }
    Ok(meta)
}

pub fn apply(
    meta: &Meta,
    mut builder: InstanceBuilder,
    class: &str,
) -> Result<InstanceBuilder, String> {
    for (property, written) in &meta.properties {
        let name = reflection::canonical_name(class, property);
        builder.add_property(name, json::resolved(class, name, written)?);
    }
    if !meta.attributes.is_empty() {
        builder.add_property(ATTRIBUTES, json::attributes(&meta.attributes)?);
    }
    if let Some(name) = &meta.name {
        builder.set_name(name);
    }
    Ok(builder)
}

pub struct Kept<'a> {
    pub class: &'a str,
    pub name: Option<&'a str>,
    pub class_name: Option<&'a str>,
    pub ignore_unknown: bool,
    pub left_out: &'a [&'a str],
}

pub fn written<'a>(
    kept: &Kept,
    properties: impl Iterator<Item = (&'a Ustr, &'a Variant)>,
) -> Option<Vec<u8>> {
    let mut fields = Map::new();
    if let Some(class_name) = kept.class_name {
        fields.insert("className".to_string(), Value::from(class_name));
    }
    if let Some(name) = kept.name {
        fields.insert("name".to_string(), Value::from(name));
    }
    if kept.ignore_unknown {
        fields.insert("ignoreUnknownInstances".to_string(), Value::from(true));
    }

    let written = fields_of(kept.class, kept.left_out, properties, |_| None);
    if !written.properties.is_empty() {
        fields.insert("properties".to_string(), Value::Object(written.properties));
    }
    if !written.attributes.is_empty() {
        fields.insert("attributes".to_string(), Value::Object(written.attributes));
    }

    if fields.is_empty() {
        return None;
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(fields)).ok()?;
    text.push('\n');
    Some(text.into_bytes())
}

pub struct Fields {
    pub properties: Map<String, Value>,
    pub attributes: Map<String, Value>,
    pub unwritten: Vec<String>,
}

/// The properties and attributes a JSON file gives an instance, each sorted by name: those saved
/// and compared that say more than the default, and each reference that `refer` can write. A
/// value that would not read back from JSON, such as a NaN, is left out and named in `unwritten`.
pub fn fields_of<'a>(
    class: &str,
    left_out: &[&str],
    properties: impl Iterator<Item = (&'a Ustr, &'a Variant)>,
    refer: impl Fn(Ref) -> Option<Value>,
) -> Fields {
    let mut written: Vec<(&str, Value)> = Vec::new();
    let mut unwritten: Vec<String> = Vec::new();
    let mut attributes: Option<&Attributes> = None;
    for (name, value) in properties {
        if left_out.contains(&name.as_str())
            || !values::is_compared(class, name)
            || !reflection::is_saved(class, name)
        {
            continue;
        }
        match value {
            Variant::Ref(target) => {
                written.extend(refer(*target).map(|value| (name.as_str(), value)))
            }
            Variant::Attributes(found) => attributes = Some(found),
            _ => {
                let goes_without_saying = match reflection::default_of(class, name) {
                    Some(default) => values::stored_alike(default, value),
                    None => is_empty(value),
                };
                if goes_without_saying {
                    continue;
                }
                let as_json = json::written(class, name, value);
                if json::resolved(class, name, &as_json).is_err() {
                    unwritten.push(name.to_string());
                    continue;
                }
                written.push((name.as_str(), as_json));
            }
        }
    }
    written.sort_by(|one, other| one.0.cmp(other.0));
    let mut attributes: Vec<(String, Value)> = attributes
        .map(json::attributes_written)
        .unwrap_or_default()
        .into_iter()
        .collect();
    attributes.sort_by(|one, other| one.0.cmp(&other.0));
    let mut attributes: Map<String, Value> = attributes.into_iter().collect();
    if json::attributes(&attributes).is_err() {
        unwritten.push(ATTRIBUTES.to_string());
        attributes.clear();
    }
    Fields {
        properties: written
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
        attributes,
        unwritten,
    }
}

fn is_empty(value: &Variant) -> bool {
    match value {
        Variant::Tags(tags) => tags.is_empty(),
        Variant::BinaryString(bytes) => AsRef::<[u8]>::as_ref(bytes).is_empty(),
        Variant::String(text) => text.is_empty(),
        Variant::SharedString(shared) => shared.data().is_empty(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::UstrMap;
    use rbx_dom_weak::types::{Color3, Enum};

    fn kept<'a>(class: &'a str) -> Kept<'a> {
        Kept {
            class,
            name: None,
            class_name: None,
            ignore_unknown: false,
            left_out: &[],
        }
    }

    fn properties(pairs: Vec<(&str, Variant)>) -> UstrMap<Variant> {
        pairs
            .into_iter()
            .map(|(name, value)| (Ustr::from(name), value))
            .collect()
    }

    #[test]
    fn a_meta_file_reads_its_fields() {
        let meta = read(
            br#"{
                // why the name differs
                "name": "a/b",
                "className": "Configuration",
                "ignoreUnknownInstances": true,
                "properties": { "Archivable": false },
                "attributes": { "Cost": 5 }
            }"#,
        )
        .unwrap();

        assert_eq!(meta.name.as_deref(), Some("a/b"));
        assert_eq!(meta.class_name.as_deref(), Some("Configuration"));
        assert_eq!(meta.ignore_unknown, Some(true));
        assert_eq!(meta.properties["Archivable"], false);
        assert_eq!(meta.attributes["Cost"], 5);
    }

    #[test]
    fn an_unknown_field_is_refused_by_name() {
        assert_eq!(
            read(br#"{ "propertys": {} }"#),
            Err("`propertys` is not a meta file setting".to_string())
        );
        assert_eq!(
            read(br#"{ "name": 4 }"#),
            Err("`name` has the wrong kind of value".to_string())
        );
        assert_eq!(read(b"[]"), Err("a meta file is an object".to_string()));
    }

    #[test]
    fn applying_sets_properties_attributes_and_the_name() {
        let meta = read(
            br#"{ "name": "Real", "properties": { "Material": "Neon" }, "attributes": { "Hot": true } }"#,
        )
        .unwrap();

        let dom = rbx_dom_weak::WeakDom::new(
            apply(
                &meta,
                InstanceBuilder::new("Part").with_name("Stem"),
                "Part",
            )
            .unwrap(),
        );

        let part = dom.root();
        assert_eq!(part.name, "Real");
        assert_eq!(
            part.properties[&Ustr::from("Material")],
            Enum::from_u32(reflection::enum_item("Material", "Neon").unwrap()).into()
        );
        assert_eq!(
            part.properties[&Ustr::from("Attributes")],
            Attributes::new().with("Hot", true).into()
        );
    }

    #[test]
    fn only_what_differs_from_the_class_default_is_written() {
        let properties = properties(vec![
            ("Anchored", Variant::Bool(true)),
            ("Locked", Variant::Bool(false)),
            ("Tags", Variant::Tags(Vec::<String>::new().into())),
            ("UniqueId", Variant::Bool(true)),
            (
                "Attributes",
                Attributes::new()
                    .with("Tint", Color3::new(1.0, 0.0, 0.0))
                    .into(),
            ),
        ]);

        let written = written(&kept("Part"), properties.iter()).unwrap();

        assert_eq!(
            String::from_utf8(written).unwrap(),
            "{\n  \"properties\": {\n    \"Anchored\": true\n  },\n  \"attributes\": {\n    \"Tint\": {\n      \"Color3\": [\n        1.0,\n        0.0,\n        0.0\n      ]\n    }\n  }\n}\n"
        );
    }

    #[test]
    fn nothing_to_record_means_no_meta_file() {
        let properties = properties(vec![("Locked", Variant::Bool(false))]);

        assert_eq!(written(&kept("Part"), properties.iter()), None);
    }

    #[test]
    fn what_is_written_reads_back_as_the_same_properties() {
        let before = properties(vec![
            ("Anchored", Variant::Bool(true)),
            ("Transparency", Variant::Float32(0.25)),
        ]);
        let written = written(
            &Kept {
                name: Some("Real"),
                left_out: &["Transparency"],
                ..kept("Part")
            },
            before.iter(),
        )
        .unwrap();

        let meta = read(&written).unwrap();

        assert_eq!(meta.name.as_deref(), Some("Real"));
        assert_eq!(meta.properties.len(), 1);
        assert_eq!(meta.properties["Anchored"], true);
    }
}
