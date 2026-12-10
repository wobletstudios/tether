//! A `.model.json` file: a tree of instances without scripts or binary data, written as JSON so
//! that a change to it reads as text. A reference between two of its instances names the
//! target's `id`; one that leaves the file is a link attribute, as in a model file.

use super::meta;
use crate::core::values;
use crate::files::{json, names};
use crate::project::without_comments;
use crate::reflection;
use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{Instance, InstanceBuilder, Ustr, WeakDom};
use serde_json::{Map, Value, json};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::io;

pub const ENDING: &str = ".model.json";

const REF: &str = "Ref";

pub struct JsonModel {
    pub root: InstanceBuilder,
    pub class: Ustr,
    pub ids: Vec<(Ref, String)>,
}

pub struct Written {
    pub bytes: Vec<u8>,
    pub ids: Vec<(Ref, String)>,
}

/// Reads a JSON model, its root named by the file's stem unless the file names it.
pub fn read(bytes: &[u8], stem: &str) -> Result<JsonModel, String> {
    let text = String::from_utf8_lossy(bytes);
    let value: Value =
        serde_json::from_str(&without_comments(&text)).map_err(|error| error.to_string())?;
    let mut referents = Vec::new();
    let mut ids = HashMap::new();
    numbered(&value, &mut referents, &mut ids)?;
    let class = match &value {
        Value::Object(fields) => fields.get("className").and_then(Value::as_str),
        _ => None,
    }
    .unwrap_or_default()
    .into();
    let root = built(&value, Some(stem), &mut referents.into_iter(), &ids)?;
    Ok(JsonModel {
        class,
        root,
        ids: ids
            .into_iter()
            .map(|(id, referent)| (referent, id))
            .collect(),
    })
}

/// Writes the tree under `root` as a JSON model. Each instance a reference inside the tree
/// points at gets an id: the one `kept` gives it, or else one made from its name.
pub fn written(
    dom: &WeakDom,
    root: Ref,
    stem: &str,
    kept: &HashMap<Ref, String>,
) -> Result<Written, String> {
    let ids = ids_of(dom, root, kept)?;
    let value = node(dom, root, Some(stem), &ids)?;
    let mut text = serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?;
    text.push('\n');
    Ok(Written {
        bytes: text.into_bytes(),
        ids: ids.into_iter().collect(),
    })
}

/// Whether the tree under `root` writes as a JSON model of at most `limit` bytes.
pub fn fits(dom: &WeakDom, root: Ref, limit: usize) -> bool {
    let Ok(ids) = ids_of(dom, root, &HashMap::new()) else {
        return false;
    };
    let Ok(value) = node(dom, root, None, &ids) else {
        return false;
    };
    serde_json::to_writer_pretty(Counted { bytes: 0, limit }, &value).is_ok()
}

struct Counted {
    bytes: usize,
    limit: usize,
}

impl io::Write for Counted {
    fn write(&mut self, written: &[u8]) -> io::Result<usize> {
        self.bytes += written.len();
        if self.bytes > self.limit {
            return Err(io::Error::other("past the limit"));
        }
        Ok(written.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The id of each instance a reference inside the tree points at, in the order the tree holds
/// them: the one `kept` gives it, or else its name, numbered when another id took it.
fn ids_of(
    dom: &WeakDom,
    root: Ref,
    kept: &HashMap<Ref, String>,
) -> Result<HashMap<Ref, String>, String> {
    dom.get_by_ref(root).ok_or("the model's root left it")?;
    let held: Vec<&Instance> = dom.descendants_of(root).collect();
    let within: HashSet<Ref> = held.iter().map(|instance| instance.referent()).collect();
    let mut pointed_at: HashSet<Ref> = HashSet::new();
    for instance in &held {
        for (property, value) in &instance.properties {
            if let Variant::Ref(target) = value
                && within.contains(target)
                && reflection::is_saved(&instance.class, property)
            {
                pointed_at.insert(*target);
            }
        }
    }
    let targets: Vec<&Instance> = held
        .into_iter()
        .filter(|instance| pointed_at.contains(&instance.referent()))
        .collect();

    let mut taken: Vec<String> = Vec::new();
    let mut ids: HashMap<Ref, String> = HashMap::new();
    for target in &targets {
        if let Some(id) = kept
            .get(&target.referent())
            .filter(|id| !taken.contains(id))
        {
            taken.push(id.clone());
            ids.insert(target.referent(), id.clone());
        }
    }
    for target in &targets {
        if let Entry::Vacant(entry) = ids.entry(target.referent()) {
            let id = names::among(&target.name, &taken);
            taken.push(id.clone());
            entry.insert(id);
        }
    }
    Ok(ids)
}

/// Gives each instance in the file a referent, in the order `built` takes them, and gathers the
/// referent of each `id`.
fn numbered(
    value: &Value,
    referents: &mut Vec<Ref>,
    ids: &mut HashMap<String, Ref>,
) -> Result<(), String> {
    let Value::Object(fields) = value else {
        return Err("each instance is an object".to_string());
    };
    let referent = Ref::new();
    referents.push(referent);
    if let Some(Value::String(id)) = fields.get("id")
        && ids.insert(id.clone(), referent).is_some()
    {
        return Err(format!("two instances have the id `{id}`"));
    }
    if let Some(Value::Array(children)) = fields.get("children") {
        for child in children {
            numbered(child, referents, ids)?;
        }
    }
    Ok(())
}

/// Builds one instance and those under it, named `name` unless the file names it.
fn built(
    value: &Value,
    name: Option<&str>,
    referents: &mut impl Iterator<Item = Ref>,
    ids: &HashMap<String, Ref>,
) -> Result<InstanceBuilder, String> {
    let Value::Object(fields) = value else {
        return Err("each instance is an object".to_string());
    };
    let referent = referents.next().ok_or("an instance was not numbered")?;
    let mut class = None;
    let mut named = name.map(str::to_string);
    let mut properties = None;
    let mut attributes = None;
    let mut children: &[Value] = &[];
    for (key, value) in fields {
        match (key.as_str(), value) {
            ("className", Value::String(given)) => class = Some(given.as_str()),
            ("name", Value::String(given)) => named = Some(given.clone()),
            ("id", Value::String(_)) => {}
            ("properties", Value::Object(given)) => properties = Some(given),
            ("attributes", Value::Object(given)) => attributes = Some(given),
            ("children", Value::Array(given)) => children = given,
            ("className" | "name" | "id" | "properties" | "attributes" | "children", _) => {
                return Err(format!("`{key}` has the wrong kind of value"));
            }
            (key, _) => return Err(format!("`{key}` is not a model file setting")),
        }
    }
    let class = class.ok_or("each instance needs a `className`")?;
    let named = named.ok_or_else(|| format!("a {class} below the root needs a `name`"))?;
    let at = |problem: String| format!("{named}: {problem}");
    let mut builder = InstanceBuilder::new(class)
        .with_referent(referent)
        .with_name(&named);
    for (property, written) in properties.into_iter().flatten() {
        let property = reflection::canonical_name(class, property);
        if values::is_remade_on_load(class, property) {
            continue;
        }
        let value = match written {
            Value::Object(pointer) if pointer.len() == 1 && pointer.contains_key(REF) => {
                let Some(Value::String(id)) = pointer.get(REF) else {
                    return Err(at(format!("{property}: a `Ref` names an id")));
                };
                let target = ids.get(id).ok_or_else(|| {
                    at(format!(
                        "{property} points at `{id}`, but no instance here has that id"
                    ))
                })?;
                Variant::Ref(*target)
            }
            _ => json::resolved(class, property, written).map_err(at)?,
        };
        builder.add_property(property, value);
    }
    if let Some(attributes) = attributes {
        builder.add_property("Attributes", json::attributes(attributes).map_err(at)?);
    }
    for child in children {
        builder.add_child(built(child, None, referents, ids).map_err(at)?);
    }
    Ok(builder)
}

/// One instance as JSON, with its name only where the file's stem does not give it.
fn node(
    dom: &WeakDom,
    referent: Ref,
    stem: Option<&str>,
    ids: &HashMap<Ref, String>,
) -> Result<Value, String> {
    let instance = dom
        .get_by_ref(referent)
        .ok_or("an instance left the model")?;
    let class = instance.class.as_str();
    let mut fields = Map::new();
    if stem != Some(instance.name.as_str()) {
        fields.insert("name".to_string(), json!(instance.name));
    }
    fields.insert("className".to_string(), json!(class));
    if let Some(id) = ids.get(&referent) {
        fields.insert("id".to_string(), json!(id));
    }
    let written = meta::fields_of(class, &[], instance.properties.iter(), |target| {
        ids.get(&target)
            .map(|id| Value::Object(Map::from_iter([(REF.to_string(), json!(id))])))
    });
    if let Some(property) = written.unwritten.first() {
        return Err(format!(
            "{}.{property} holds a value JSON cannot hold",
            instance.name
        ));
    }
    if !written.properties.is_empty() {
        fields.insert("properties".to_string(), Value::Object(written.properties));
    }
    if !written.attributes.is_empty() {
        fields.insert("attributes".to_string(), Value::Object(written.attributes));
    }
    let children = instance
        .children()
        .iter()
        .map(|&child| node(dom, child, None, ids))
        .collect::<Result<Vec<Value>, String>>()?;
    if !children.is_empty() {
        fields.insert("children".to_string(), Value::Array(children));
    }
    Ok(Value::Object(fields))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::Path;

    /// The tree a JSON model file holds, its root the dom's root.
    pub fn read_back(path: &Path) -> WeakDom {
        let stem = path
            .file_name()
            .and_then(|name| name.to_str()?.strip_suffix(ENDING))
            .unwrap_or_default();
        WeakDom::new(read(&std::fs::read(path).unwrap(), stem).unwrap().root)
    }

    #[test]
    fn what_studio_remakes_on_load_is_left_out() {
        let read = read(
            br#"{ "className": "Part", "properties": { "UnscaledVolume": { "Float32": 2.0 }, "HistoryId": { "UniqueId": "00000000000000000000000000000000" }, "Anchored": true } }"#,
            "Wheel",
        )
        .unwrap();
        let wheel = WeakDom::new(read.root);

        let properties = &wheel.root().properties;
        assert!(!properties.contains_key(&"UnscaledVolume".into()));
        assert!(!properties.contains_key(&"HistoryId".into()));
        assert!(properties.contains_key(&"Anchored".into()));
    }

    fn kart() -> WeakDom {
        let body = InstanceBuilder::new("Part").with_name("Body");
        let other = InstanceBuilder::new("Part").with_name("Body");
        let weld = InstanceBuilder::new("WeldConstraint")
            .with_name("Weld")
            .with_property("Part0", body.referent())
            .with_property("Part1", other.referent());
        WeakDom::new(
            InstanceBuilder::new("Model")
                .with_name("Kart")
                .with_property("PrimaryPart", body.referent())
                .with_children([body, other, weld]),
        )
    }

    fn child(dom: &WeakDom, index: usize) -> &rbx_dom_weak::Instance {
        dom.get_by_ref(dom.root().children()[index]).unwrap()
    }

    #[test]
    fn a_reference_inside_the_file_names_its_targets_id_and_reads_back_to_it() {
        let dom = kart();

        let written = written(&dom, dom.root_ref(), "Kart", &HashMap::new()).unwrap();
        let text = String::from_utf8(written.bytes.clone()).unwrap();
        let read = WeakDom::new(read(&written.bytes, "Kart").unwrap().root);

        assert!(
            text.contains(
                r#""PrimaryPart": {
      "Ref": "Body"
    }"#
            ),
            "{text}"
        );
        assert!(text.contains(r#""id": "Body.__2""#), "{text}");
        assert!(!text.contains(r#""name": "Kart""#), "{text}");
        let body = read.root().children()[0];
        let other = read.root().children()[1];
        assert_eq!(read.root().name, "Kart");
        assert_eq!(
            read.root().properties.get(&"PrimaryPart".into()),
            Some(&Variant::Ref(body))
        );
        assert_eq!(
            child(&read, 2).properties.get(&"Part1".into()),
            Some(&Variant::Ref(other))
        );
    }

    #[test]
    fn a_kept_id_is_written_again_whatever_its_target_is_named() {
        let dom = kart();
        let body = dom.root().children()[0];

        let written = written(
            &dom,
            dom.root_ref(),
            "Kart",
            &HashMap::from([(body, "Chassis".to_string())]),
        )
        .unwrap();
        let text = String::from_utf8(written.bytes).unwrap();

        assert!(text.contains(r#""id": "Chassis""#), "{text}");
        assert!(text.contains(r#""id": "Body""#), "{text}");
        assert!(written.ids.contains(&(body, "Chassis".to_string())));
    }

    #[test]
    fn a_root_named_otherwise_than_its_file_keeps_its_name() {
        let dom = WeakDom::new(InstanceBuilder::new("Folder").with_name("a/b"));

        let written = written(&dom, dom.root_ref(), "a_b", &HashMap::new()).unwrap();

        let read = WeakDom::new(read(&written.bytes, "a_b").unwrap().root);
        assert_eq!(read.root().name, "a/b");
    }

    #[test]
    fn a_reference_to_an_id_no_instance_has_is_refused() {
        let problem = read(
            br#"{ "className": "ObjectValue", "properties": { "Value": { "Ref": "Gone" } } }"#,
            "Pointer",
        )
        .err()
        .unwrap();

        assert!(problem.contains("`Gone`"), "{problem}");
        assert!(read(br#"{ "children": [] }"#, "Car").is_err());
    }
}
