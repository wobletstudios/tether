//! Writes a class whose instances disagree on a property the reflection database has no default
//! for as several classes, one for each set of such properties its instances hold, so that an
//! instance is saved without the properties it does not have. rbx_binary writes one class as one
//! group and fills a value missing from it with the database's default, or, with none, with a
//! value of its own (`Enum` 4294967295), which Studio would load in place of its real default.
//! Each group is written under a stand-in class the database knows as a copy of the real one, and
//! its `INST` chunk is then renamed back, since a file may list one class in several chunks.

use super::chunks;
use crate::reflection;
use rbx_binary::CompressionType;
use rbx_dom_weak::types::Ref;
use rbx_dom_weak::{InstanceBuilder, Ustr, WeakDom, ustr};
use rbx_reflection::ReflectionDatabase;
use std::collections::HashMap;
use std::sync::Mutex;

const STAND_IN_MARK: char = '#';
const HOLDER_CLASS: &str = "DataModel";

static STAND_INS: Mutex<Option<StandIns>> = Mutex::new(None);

pub struct Split {
    stand_in_of: HashMap<Ref, Ustr>,
    class_of: HashMap<Ustr, Ustr>,
}

struct StandIns {
    class_of: HashMap<Ustr, Ustr>,
    database: &'static ReflectionDatabase<'static>,
}

/// Finds the instances under the roots that must be written under a stand-in class.
pub fn of(dom: &WeakDom, roots: &[Ref]) -> Split {
    let mut instances_of: HashMap<Ustr, Vec<Ref>> = HashMap::new();
    for &root in roots {
        for instance in dom.descendants_of(root) {
            instances_of
                .entry(instance.class)
                .or_default()
                .push(instance.referent());
        }
    }

    let mut split = Split {
        stand_in_of: HashMap::new(),
        class_of: HashMap::new(),
    };
    for (class, instances) in &instances_of {
        let gaps = gaps(dom, *class, instances);
        if gaps.is_empty() {
            continue;
        }
        let mut sets: Vec<Vec<bool>> = Vec::new();
        for &referent in instances {
            let properties = &dom.get_by_ref(referent).unwrap().properties;
            let set: Vec<bool> = gaps
                .iter()
                .map(|gap| properties.contains_key(gap))
                .collect();
            let group = match sets.iter().position(|seen| *seen == set) {
                Some(group) => group,
                None => {
                    sets.push(set);
                    sets.len() - 1
                }
            };
            if group == 0 {
                continue;
            }
            let stand_in = ustr(&format!("{class}{STAND_IN_MARK}{group}"));
            split.stand_in_of.insert(referent, stand_in);
            split.class_of.insert(stand_in, *class);
        }
    }
    split
}

/// The properties some instances of the class hold and others do not, that are saved and have no
/// default, in name order.
fn gaps(dom: &WeakDom, class: Ustr, instances: &[Ref]) -> Vec<Ustr> {
    let mut holders: HashMap<Ustr, usize> = HashMap::new();
    for &referent in instances {
        for &property in dom.get_by_ref(referent).unwrap().properties.keys() {
            *holders.entry(property).or_default() += 1;
        }
    }
    let mut gaps: Vec<Ustr> = holders
        .into_iter()
        .filter(|&(property, count)| {
            count < instances.len()
                && reflection::is_saved(&class, &property)
                && reflection::default_of(&class, &property).is_none()
        })
        .map(|(property, _)| property)
        .collect();
    gaps.sort_by(|one, other| one.as_str().cmp(other.as_str()));
    gaps
}

impl Split {
    /// Whether every class can be written as one group.
    pub fn is_empty(&self) -> bool {
        self.stand_in_of.is_empty()
    }

    /// Writes the roots with each group under its own `INST` chunk of the real class.
    pub fn written(
        &self,
        dom: &WeakDom,
        roots: &[Ref],
        compression: CompressionType,
    ) -> Result<Vec<u8>, String> {
        let mut copy = WeakDom::new(InstanceBuilder::new(HOLDER_CLASS));
        let copied = dom.clone_multiple_into_external(roots, &mut copy);
        let mut pending: Vec<(Ref, Ref)> =
            roots.iter().copied().zip(copied.iter().copied()).collect();
        while let Some((original, copied)) = pending.pop() {
            let children = dom.get_by_ref(original).unwrap().children();
            let instance = copy.get_by_ref_mut(copied).unwrap();
            if let Some(&stand_in) = self.stand_in_of.get(&original) {
                instance.class = stand_in;
            }
            pending.extend(
                children
                    .iter()
                    .copied()
                    .zip(instance.children().iter().copied()),
            );
        }

        let bytes = super::serialized(&copy, &copied, self.database(), compression)?;
        renamed(&bytes, &self.class_of)
    }

    /// The reflection database with every stand-in this split needs, as a copy of its class.
    fn database(&self) -> &'static ReflectionDatabase<'static> {
        let mut remembered = STAND_INS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(known) = remembered.as_ref()
            && self
                .class_of
                .keys()
                .all(|stand_in| known.class_of.contains_key(stand_in))
        {
            return known.database;
        }

        let mut class_of = remembered
            .take()
            .map(|known| known.class_of)
            .unwrap_or_default();
        class_of.extend(
            self.class_of
                .iter()
                .map(|(&stand_in, &class)| (stand_in, class)),
        );
        let original = reflection::database();
        let mut database = original.clone();
        for (stand_in, class) in &class_of {
            if let Some(descriptor) = original.classes.get(class.as_str()) {
                let mut copied = descriptor.clone();
                copied.name = stand_in.as_str();
                database.classes.insert(stand_in.as_str(), copied);
            }
        }
        let database: &'static ReflectionDatabase<'static> = Box::leak(Box::new(database));
        *remembered = Some(StandIns { class_of, database });
        database
    }
}

/// The file with each stand-in's `INST` chunk renamed to its real class, every other chunk kept
/// as it was stored.
fn renamed(bytes: &[u8], class_of: &HashMap<Ustr, Ustr>) -> Result<Vec<u8>, String> {
    let stored = chunks::stored(bytes)?;
    let mut renamed = stored.file.header.clone();
    for (chunk, raw) in stored.file.chunks.iter().zip(&stored.raw) {
        let class = if chunk.name == chunks::CLASS {
            class_of.get(&ustr(&chunks::class(chunk)?.name))
        } else {
            None
        };
        match class {
            Some(class) => renamed.extend(chunks::packed(
                &chunks::class_renamed(chunk, class)?,
                raw.compression,
            )?),
            None => renamed.extend(raw.bytes),
        }
    }
    let read_through =
        stored.file.header.len() + stored.raw.iter().map(|raw| raw.bytes.len()).sum::<usize>();
    renamed.extend(&bytes[read_through..]);
    Ok(renamed)
}

#[cfg(test)]
mod tests {
    use super::super::{Packing, read, write};
    use super::*;
    use rbx_dom_weak::types::{Enum, Variant};

    const NEWER: &str = "ResampleMode";

    fn decals() -> WeakDom {
        WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_child(
                    InstanceBuilder::new("Decal")
                        .with_name("Newer")
                        .with_property(NEWER, Enum::from_u32(0)),
                )
                .with_child(InstanceBuilder::new("Decal").with_name("Older"))
                .with_child(
                    InstanceBuilder::new("ObjectValue")
                        .with_name("Pointer")
                        .with_property("Value", Ref::none()),
                ),
        )
    }

    fn child<'a>(dom: &'a WeakDom, name: &str) -> &'a rbx_dom_weak::Instance {
        let folder = dom.get_by_ref(dom.root().children()[0]).unwrap();
        folder
            .children()
            .iter()
            .map(|&referent| dom.get_by_ref(referent).unwrap())
            .find(|instance| instance.name == name)
            .unwrap()
    }

    fn decal_chunks(bytes: &[u8]) -> usize {
        let file = chunks::parse(bytes).unwrap();
        chunks::classes(&file)
            .unwrap()
            .values()
            .filter(|class| class.name == "Decal")
            .count()
    }

    #[test]
    fn a_property_with_no_default_stays_missing_where_it_was_missing() {
        assert!(reflection::default_of("Decal", NEWER).is_none());
        let dom = decals();

        let bytes = write(&dom, &[dom.root_ref()], Packing::Plain).unwrap();

        let read = read(&bytes).unwrap();
        assert_eq!(
            child(&read.dom, "Newer").properties.get(&ustr(NEWER)),
            Some(&Variant::Enum(Enum::from_u32(0)))
        );
        assert_eq!(child(&read.dom, "Older").properties.get(&ustr(NEWER)), None);
        assert_eq!(child(&read.dom, "Older").class.as_str(), "Decal");
        assert_eq!(decal_chunks(&bytes), 2);
    }

    #[test]
    fn a_property_with_a_default_is_written_as_one_class() {
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_child(InstanceBuilder::new("Decal").with_property("Transparency", 0.5f32))
                .with_child(InstanceBuilder::new("Decal")),
        );

        assert!(of(&dom, &[dom.root_ref()]).is_empty());
        assert_eq!(
            decal_chunks(&write(&dom, &[dom.root_ref()], Packing::Plain).unwrap()),
            1
        );
    }

    #[test]
    fn a_reference_to_an_instance_in_another_group_still_points_at_it() {
        let mut dom = decals();
        let older = dom
            .descendants()
            .find(|instance| instance.name == "Older")
            .unwrap()
            .referent();
        let pointer = dom
            .descendants()
            .find(|instance| instance.name == "Pointer")
            .unwrap()
            .referent();
        dom.get_by_ref_mut(pointer)
            .unwrap()
            .properties
            .insert(ustr("Value"), Variant::Ref(older));

        let read = read(&write(&dom, &[dom.root_ref()], Packing::Compressed).unwrap()).unwrap();

        let Some(Variant::Ref(target)) = child(&read.dom, "Pointer").properties.get(&ustr("Value"))
        else {
            panic!("no reference");
        };
        assert_eq!(read.dom.get_by_ref(*target).unwrap().name, "Older");
    }

    #[test]
    fn both_packings_read_back_the_same_instances() {
        let dom = decals();

        let compressed = write(&dom, &[dom.root_ref()], Packing::Compressed).unwrap();
        let plain = write(&dom, &[dom.root_ref()], Packing::Plain).unwrap();

        assert_eq!(
            chunks::parse(&compressed).unwrap(),
            chunks::parse(&plain).unwrap()
        );
    }
}
