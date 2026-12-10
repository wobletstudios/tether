//! Reads model files and Studio's payloads into what tether keeps of them, and records what it
//! could not read.

pub mod chunks;
pub mod patch;
pub mod split;

use crate::core::tree::Fragment;
use crate::core::values;
use crate::reflection;
use rbx_binary::{CompressionType, Deserializer, Serializer};
use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{Ustr, WeakDom};
use rbx_reflection::{PropertyKind, ReflectionDatabase};
use std::collections::HashMap;
use std::sync::Mutex;

pub const TYPES_RBX_BINARY_KNOWS: [u8; 31] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x10, 0x12,
    0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1e, 0x1f, 0x20, 0x21, 0x22,
];

const MOST_READS_OF_ONE_FILE: usize = 64;

const MISMATCH_START: &str = "Type mismatch: Property ";
const MISMATCH_END: &str = " should be ";

static REMEMBERED: Mutex<Remembered> = Mutex::new(Remembered {
    forgotten: Vec::new(),
    stripped: Vec::new(),
    database: None,
});

pub struct Read {
    pub dom: WeakDom,
    pub lost: Vec<Lost>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Lost {
    pub class: String,
    pub property: String,
    pub why: Why,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Why {
    UnknownType(u8),
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Packing {
    Compressed,
    Plain,
}

#[derive(Debug, Clone, PartialEq)]
struct Named {
    class: String,
    property: String,
}

struct Remembered {
    forgotten: Vec<Named>,
    stripped: Vec<Named>,
    database: Option<&'static ReflectionDatabase<'static>>,
}

const ATTRIBUTES: &str = "Attributes";

pub fn read(bytes: &[u8]) -> Result<Read, String> {
    let file = chunks::parse(bytes)?;
    let mut lost = of_unknown_types(&file)?;

    let stripped = remembered().stripped.clone();
    let mut current = without(&file, &stripped, &mut lost)?.unwrap_or_else(|| bytes.to_vec());

    for _ in 0..MOST_READS_OF_ONE_FILE {
        let database = database();
        let attempt = Deserializer::new()
            .reflection_database(database)
            .deserialize(current.as_slice());
        let refusal = match attempt {
            Ok(mut dom) => {
                read_attribute_text_as_text(&mut dom);
                without_remade_on_load(&mut dom);
                return Ok(Read { dom, lost });
            }
            Err(error) => error.to_string(),
        };
        let Some(named) = named_in(&refusal) else {
            return Err(refusal);
        };

        if forget(&named) {
            continue;
        }
        if !strip(&named) {
            return Err(refusal);
        }
        let file = chunks::parse(&current)?;
        match without(&file, std::slice::from_ref(&named), &mut lost)? {
            Some(smaller) => current = smaller,
            None => return Err(refusal),
        }
    }
    Err("the file kept being refused, one property after another".to_string())
}

pub fn fragment(read: Read) -> Fragment {
    let mut fragment = Fragment::holding(read.dom);
    if read.lost.is_empty() {
        return fragment;
    }
    let mut unreadable: HashMap<Ustr, Vec<Ustr>> = HashMap::new();
    for lost in &read.lost {
        unreadable
            .entry(lost.class.as_str().into())
            .or_default()
            .push(lost.property.as_str().into());
    }
    for instance in fragment.dom.descendants() {
        if let Some(properties) = unreadable.get(&instance.class) {
            fragment
                .unknown
                .insert(instance.referent(), properties.clone());
        }
    }
    fragment
}

/// Removes the properties Studio makes anew on load, which a file may hold but tether never keeps.
fn without_remade_on_load(dom: &mut WeakDom) {
    let referents: Vec<Ref> = dom
        .descendants()
        .filter(|instance| {
            instance
                .properties
                .keys()
                .any(|name| values::is_remade_on_load(&instance.class, name))
        })
        .map(|instance| instance.referent())
        .collect();
    for referent in referents {
        let instance = dom.get_by_ref_mut(referent).unwrap();
        let class = instance.class;
        instance
            .properties
            .retain(|name, _| !values::is_remade_on_load(&class, name));
    }
}

fn read_attribute_text_as_text(dom: &mut WeakDom) {
    let referents: Vec<Ref> = dom
        .descendants()
        .map(|instance| instance.referent())
        .collect();
    for referent in referents {
        let Some(Variant::Attributes(attributes)) = dom
            .get_by_ref_mut(referent)
            .and_then(|instance| instance.properties.get_mut(&ATTRIBUTES.into()))
        else {
            continue;
        };
        let holds_bytes = attributes
            .iter()
            .any(|(_, value)| matches!(value, Variant::BinaryString(_)));
        if !holds_bytes {
            continue;
        }
        *attributes = std::mem::take(attributes)
            .into_iter()
            .map(|(name, value)| match value {
                Variant::BinaryString(bytes) => match String::from_utf8(bytes.into()) {
                    Ok(text) => (name, Variant::String(text)),
                    Err(not_text) => (name, Variant::BinaryString(not_text.into_bytes().into())),
                },
                other => (name, other),
            })
            .collect();
    }
}

pub fn write(dom: &WeakDom, roots: &[Ref], packing: Packing) -> Result<Vec<u8>, String> {
    let compression = match packing {
        Packing::Compressed => CompressionType::Lz4,
        Packing::Plain => CompressionType::None,
    };
    let split = split::of(dom, roots);
    if split.is_empty() {
        return serialized(dom, roots, reflection::database(), compression);
    }
    split.written(dom, roots, compression)
}

/// The roots and everything under them as one rbx-binary file, defaults taken from `database`.
fn serialized(
    dom: &WeakDom,
    roots: &[Ref],
    database: &ReflectionDatabase,
    compression: CompressionType,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    Serializer::new()
        .reflection_database(database)
        .compression_type(compression)
        .serialize(&mut bytes, dom, roots)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

impl Lost {
    pub fn says(&self) -> String {
        match self.why {
            Why::UnknownType(type_id) => format!(
                "{}.{} is saved as type {type_id:#04x}, which this tether cannot read",
                self.class, self.property
            ),
            Why::Refused => format!(
                "{}.{} is saved in a form this tether cannot read",
                self.class, self.property
            ),
        }
    }
}

fn of_unknown_types(file: &chunks::File) -> Result<Vec<Lost>, String> {
    let classes = chunks::classes(file)?;
    let mut lost = Vec::new();
    for chunk in file
        .chunks
        .iter()
        .filter(|chunk| chunk.name == chunks::PROPERTY)
    {
        let property = chunks::property(chunk)?;
        if TYPES_RBX_BINARY_KNOWS.contains(&property.type_id) {
            continue;
        }
        let class = classes
            .get(&property.class)
            .ok_or("a property belongs to a class the file never lists")?;
        lost.push(Lost {
            property: reflection::canonical_name(&class.name, &property.name).to_string(),
            class: class.name.clone(),
            why: Why::UnknownType(property.type_id),
        });
    }
    Ok(lost)
}

fn without(
    file: &chunks::File,
    stripped: &[Named],
    lost: &mut Vec<Lost>,
) -> Result<Option<Vec<u8>>, String> {
    if stripped.is_empty() {
        return Ok(None);
    }
    let classes = chunks::classes(file)?;
    let mut kept = Vec::with_capacity(file.chunks.len());
    let mut removed = false;
    for chunk in &file.chunks {
        if chunk.name == chunks::PROPERTY {
            let property = chunks::property(chunk)?;
            let class = classes
                .get(&property.class)
                .map(|class| class.name.as_str());
            let named = stripped.iter().find(|named| {
                class.is_some_and(|class| {
                    class == named.class
                        && (property.name == named.property
                            || reflection::canonical_name(class, &property.name) == named.property)
                })
            });
            if let Some(named) = named {
                removed = true;
                lost.push(Lost {
                    class: named.class.clone(),
                    property: named.property.clone(),
                    why: Why::Refused,
                });
                continue;
            }
        }
        kept.push(chunk.clone());
    }
    if !removed {
        return Ok(None);
    }
    Ok(Some(chunks::written(&chunks::File {
        header: file.header.clone(),
        chunks: kept,
    })))
}

fn named_in(refusal: &str) -> Option<Named> {
    let rest = refusal.strip_prefix(MISMATCH_START)?;
    let (named, _) = rest.split_once(MISMATCH_END)?;
    let (class, property) = named.split_once('.')?;
    Some(Named {
        class: class.to_string(),
        property: property.to_string(),
    })
}

fn remembered() -> std::sync::MutexGuard<'static, Remembered> {
    REMEMBERED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn forget(named: &Named) -> bool {
    let mut remembered = remembered();
    if remembered.forgotten.contains(named) {
        return false;
    }
    remembered.forgotten.push(named.clone());
    remembered.database = None;
    true
}

fn strip(named: &Named) -> bool {
    let mut remembered = remembered();
    if remembered.stripped.contains(named) {
        return false;
    }
    remembered.stripped.push(named.clone());
    true
}

fn database() -> &'static ReflectionDatabase<'static> {
    let mut remembered = remembered();
    if remembered.forgotten.is_empty() {
        return reflection::database();
    }
    if let Some(database) = remembered.database {
        return database;
    }

    let mut copy = reflection::database().clone();
    for named in &remembered.forgotten {
        let mut next = Some(named.class.clone());
        while let Some(class) = next {
            let Some(descriptor) = copy.classes.get_mut(class.as_str()) else {
                break;
            };
            descriptor.properties.retain(|&name, found| {
                name != named.property
                    && !matches!(&found.kind, PropertyKind::Alias { alias_for } if *alias_for == named.property)
            });
            next = descriptor.superclass.map(str::to_string);
        }
    }
    let database: &'static ReflectionDatabase<'static> = Box::leak(Box::new(copy));
    remembered.database = Some(database);
    database
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use rbx_dom_weak::InstanceBuilder;
    use rbx_dom_weak::types::Variant;

    pub fn renamed(mut bytes: Vec<u8>, stand_in: &str, name: &str) -> Vec<u8> {
        assert_eq!(stand_in.len(), name.len());
        let prefixed = |text: &str| [&(text.len() as u32).to_le_bytes(), text.as_bytes()].concat();
        let from = prefixed(stand_in);
        let at = bytes
            .windows(from.len())
            .position(|window| window == from)
            .expect("the stand-in is in the bytes");
        bytes[at..at + from.len()].copy_from_slice(&prefixed(name));
        bytes
    }

    pub fn retyped(bytes: &[u8], class: &str, property: &str, type_id: u8) -> Vec<u8> {
        let mut file = chunks::parse(bytes).unwrap();
        let classes = chunks::classes(&file).unwrap();
        for chunk in &mut file.chunks {
            if chunk.name != chunks::PROPERTY {
                continue;
            }
            let found = chunks::property(chunk).unwrap();
            if found.name == property && classes[&found.class].name == class {
                let at = chunk.data.len() - found.values.len() - 1;
                chunk.data[at] = type_id;
            }
        }
        chunks::written(&file)
    }

    fn parts() -> WeakDom {
        WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_name("Holder")
                .with_child(
                    InstanceBuilder::new("Part")
                        .with_name("First")
                        .with_property("Anchored", true)
                        .with_property("Locked", true),
                )
                .with_child(InstanceBuilder::new("Part").with_name("Second")),
        )
    }

    fn written(dom: &WeakDom) -> Vec<u8> {
        write(dom, &[dom.root_ref()], Packing::Plain).unwrap()
    }

    fn first_part(read: &Read) -> &rbx_dom_weak::Instance {
        let holder = read.dom.get_by_ref(read.dom.root().children()[0]).unwrap();
        read.dom.get_by_ref(holder.children()[0]).unwrap()
    }

    #[test]
    fn what_was_written_reads_back_with_nothing_lost() {
        let read = read(&written(&parts())).unwrap();

        assert_eq!(read.lost, []);
        assert_eq!(
            first_part(&read).properties.get(&"Anchored".into()),
            Some(&Variant::Bool(true))
        );
    }

    #[test]
    fn what_studio_remakes_on_load_is_left_out_and_the_rest_is_read() {
        let nil = || Variant::UniqueId(rbx_dom_weak::types::UniqueId::nil());
        let dom = WeakDom::new(
            InstanceBuilder::new("Model")
                .with_property("UniqueId", nil())
                .with_child(
                    InstanceBuilder::new("MeshPart")
                        .with_property("UnscaledVolume", 2.0f32)
                        .with_property(
                            "UnscaledCofm",
                            rbx_dom_weak::types::Vector3::new(0.0, 1.0, 0.0),
                        )
                        .with_property("UniqueId", nil())
                        .with_property("Anchored", true),
                ),
        );

        let read = read(&written(&dom)).unwrap();

        for instance in read.dom.descendants() {
            for property in ["UnscaledVolume", "UnscaledCofm", "UniqueId", "HistoryId"] {
                assert!(
                    !instance.properties.contains_key(&property.into()),
                    "{} kept {property}",
                    instance.class
                );
            }
        }
        let part = read
            .dom
            .descendants()
            .find(|instance| instance.class == "MeshPart");
        assert_eq!(
            part.unwrap().properties.get(&"Anchored".into()),
            Some(&Variant::Bool(true))
        );
    }

    #[test]
    fn text_in_an_attribute_reads_back_as_text() {
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder").with_property(
                ATTRIBUTES,
                rbx_dom_weak::types::Attributes::new()
                    .with("Word", Variant::String("yes".to_string()))
                    .with("Bytes", Variant::BinaryString(vec![0xff, 0xfe].into())),
            ),
        );

        let read = read(&written(&dom)).unwrap();

        let folder = read.dom.get_by_ref(read.dom.root().children()[0]).unwrap();
        let Some(Variant::Attributes(attributes)) = folder.properties.get(&ATTRIBUTES.into())
        else {
            panic!("no attributes");
        };
        assert_eq!(
            attributes.get("Word"),
            Some(&Variant::String("yes".to_string()))
        );
        assert_eq!(
            attributes.get("Bytes"),
            Some(&Variant::BinaryString(vec![0xff, 0xfe].into()))
        );
    }

    #[test]
    fn both_packings_read_back_the_same() {
        let dom = parts();

        let compressed = write(&dom, &[dom.root_ref()], Packing::Compressed).unwrap();
        let plain = write(&dom, &[dom.root_ref()], Packing::Plain).unwrap();

        assert_eq!(
            chunks::parse(&compressed).unwrap(),
            chunks::parse(&plain).unwrap()
        );
    }

    #[test]
    fn a_property_of_an_unknown_type_is_lost_by_name_and_the_rest_is_read() {
        let bytes = retyped(&written(&parts()), "Part", "Locked", 0x7f);

        let read = read(&bytes).unwrap();

        assert_eq!(
            read.lost,
            [Lost {
                class: "Part".to_string(),
                property: "Locked".to_string(),
                why: Why::UnknownType(0x7f),
            }]
        );
        let part = first_part(&read);
        assert_eq!(part.properties.get(&"Locked".into()), None);
        assert_eq!(
            part.properties.get(&"Anchored".into()),
            Some(&Variant::Bool(true))
        );
    }

    #[test]
    fn the_wording_rbx_binary_refuses_a_retyped_property_with_is_the_one_read_looks_for() {
        let dom = WeakDom::new(InstanceBuilder::new("Part").with_property("Massl3ss", "yes"));
        let bytes = renamed(written(&dom), "Massl3ss", "Massless");

        let refusal = rbx_binary::from_reader(bytes.as_slice())
            .unwrap_err()
            .to_string();

        assert_eq!(
            named_in(&refusal),
            Some(Named {
                class: "Part".to_string(),
                property: "Massless".to_string(),
            }),
            "{refusal}"
        );
    }

    #[test]
    fn a_property_saved_as_another_type_keeps_its_value_in_that_type() {
        let dom = WeakDom::new(
            InstanceBuilder::new("Part")
                .with_property("CastShad0w", "yes")
                .with_property("Anchored", true),
        );
        let bytes = renamed(written(&dom), "CastShad0w", "CastShadow");

        let read = read(&bytes).unwrap();

        let part = read.dom.get_by_ref(read.dom.root().children()[0]).unwrap();
        assert_eq!(
            part.properties.get(&"CastShadow".into()),
            Some(&Variant::BinaryString(b"yes".to_vec().into()))
        );
        assert_eq!(
            part.properties.get(&"Anchored".into()),
            Some(&Variant::Bool(true))
        );
        assert_eq!(read.lost, []);
    }

    #[test]
    fn stripping_a_property_removes_only_its_chunk_and_says_so() {
        let file = chunks::parse(&written(&parts())).unwrap();
        let named = Named {
            class: "Part".to_string(),
            property: "Locked".to_string(),
        };
        let mut lost = Vec::new();

        let smaller = without(&file, &[named], &mut lost).unwrap().unwrap();

        let reread = rbx_binary::from_reader(smaller.as_slice()).unwrap();
        let holder = reread.get_by_ref(reread.root().children()[0]).unwrap();
        let part = reread.get_by_ref(holder.children()[0]).unwrap();
        assert_eq!(part.properties.get(&"Locked".into()), None);
        assert_eq!(
            part.properties.get(&"Anchored".into()),
            Some(&Variant::Bool(true))
        );
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].why, Why::Refused);
    }

    #[test]
    fn bytes_that_are_not_a_model_are_refused() {
        assert_eq!(
            read(b"<roblox xmlns").err(),
            Some("not a Roblox binary file".to_string())
        );
    }

    #[test]
    fn a_loss_says_which_property_and_why() {
        let lost = Lost {
            class: "Terrain".to_string(),
            property: "Voxels".to_string(),
            why: Why::UnknownType(0x23),
        };

        assert_eq!(
            lost.says(),
            "Terrain.Voxels is saved as type 0x23, which this tether cannot read"
        );
    }
}
