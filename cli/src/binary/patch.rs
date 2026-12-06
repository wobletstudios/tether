use crate::binary::{self, Lost, Packing, Read, chunks};
use crate::reflection;
use rbx_dom_weak::types::{Ref, Variant, VariantType};
use rbx_dom_weak::{InstanceBuilder, UstrMap, WeakDom, ustr};
use std::collections::HashMap;

const NAME: &str = "Name";
const HOLDER_CLASS: &str = "DataModel";
const NO_PARENT: i32 = -1;
const PARENTS_VERSION: u8 = 0;
const WRITTEN_AGAINST_OTHER_CHUNKS: [VariantType; 4] = [
    VariantType::Ref,
    VariantType::SharedString,
    VariantType::NetAssetRef,
    VariantType::Content,
];

pub struct Edit {
    pub at: Vec<usize>,
    pub property: String,
    pub value: Variant,
}

pub fn patched(original: &[u8], edits: &[Edit]) -> Result<Vec<u8>, String> {
    let stored = chunks::stored(original)?;
    let classes = chunks::classes(&stored.file)?;
    let mut expected = binary::read(original)?;
    let pairing = paired(&expected.dom, &stored.file, &classes)?;
    let columns = columns(&expected.dom, &pairing, &classes, edits)?;

    let mut replacements: Vec<Replacement> = Vec::with_capacity(columns.len());
    for column in &columns {
        let replacement = replacement(&stored, &classes, &mut expected, &pairing, column)?;
        if replacements
            .iter()
            .any(|earlier| earlier.class == replacement.class && earlier.name == replacement.name)
        {
            return Err(format!(
                "two edited properties are both stored as {}",
                replacement.name
            ));
        }
        replacements.push(replacement);
    }

    let bytes = spliced(original, &stored, &replacements)?;
    confirmed(&bytes, &expected)?;
    Ok(bytes)
}

struct Pairing {
    referent_of: HashMap<Ref, i32>,
    instance_of: HashMap<i32, Ref>,
}

struct Pair {
    instance: Ref,
    referent: i32,
}

struct Parents {
    roots: Vec<i32>,
    children: HashMap<i32, Vec<i32>>,
}

struct Column {
    class: u32,
    property: String,
    edited: HashMap<i32, Variant>,
}

struct Written {
    name: String,
    type_id: u8,
    values: Vec<u8>,
    read_back: Vec<Variant>,
}

struct Replacement {
    place: Place,
    class: u32,
    name: String,
    chunk: chunks::Chunk,
    compression: chunks::Compression,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    Instead(usize),
    After(usize),
}

impl Place {
    fn at(self) -> usize {
        match self {
            Place::Instead(at) | Place::After(at) => at,
        }
    }
}

fn paired(
    dom: &WeakDom,
    file: &chunks::File,
    classes: &HashMap<u32, chunks::Class>,
) -> Result<Pairing, String> {
    let class_of: HashMap<i32, &chunks::Class> = classes
        .values()
        .flat_map(|class| {
            class
                .instances
                .iter()
                .map(move |&referent| (referent, class))
        })
        .collect();
    let parents = parents(file)?;
    let tops = dom.root().children();
    if tops.len() != 1 || parents.roots.len() != 1 {
        return Err("the file does not hold exactly one top-level instance".to_string());
    }

    let mut pairing = Pairing {
        referent_of: HashMap::new(),
        instance_of: HashMap::new(),
    };
    let mut pending = vec![Pair {
        instance: tops[0],
        referent: parents.roots[0],
    }];
    while let Some(pair) = pending.pop() {
        let instance = dom
            .get_by_ref(pair.instance)
            .ok_or("the dom lost one of its own instances")?;
        let class = class_of
            .get(&pair.referent)
            .ok_or("an instance in the PRNT chunk has no INST chunk")?;
        let children = parents
            .children
            .get(&pair.referent)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if class.name != instance.class.as_str() || children.len() != instance.children().len() {
            return Err("the file and the dom it reads as do not line up".to_string());
        }
        pending.extend(
            instance
                .children()
                .iter()
                .zip(children)
                .map(|(&instance, &referent)| Pair { instance, referent }),
        );
        pairing.referent_of.insert(pair.instance, pair.referent);
        pairing.instance_of.insert(pair.referent, pair.instance);
    }
    Ok(pairing)
}

fn parents(file: &chunks::File) -> Result<Parents, String> {
    let mut found = file
        .chunks
        .iter()
        .filter(|chunk| chunk.name == chunks::PARENTS);
    let chunk = found.next().ok_or("the file has no PRNT chunk")?;
    if found.next().is_some() {
        return Err("the file has more than one PRNT chunk".to_string());
    }

    let mut reader = chunks::Reader::new(&chunk.data);
    if reader.take(1)?[0] != PARENTS_VERSION {
        return Err("the PRNT chunk is of an unknown version".to_string());
    }
    let count = reader.u32()? as usize;
    let subjects = chunks::numbers(reader.take(count * chunks::BYTES_OF_A_NUMBER)?);
    let parents = chunks::numbers(reader.take(count * chunks::BYTES_OF_A_NUMBER)?);

    let mut tree = Parents {
        roots: Vec::new(),
        children: HashMap::new(),
    };
    for (subject, parent) in subjects.into_iter().zip(parents) {
        if parent == NO_PARENT {
            tree.roots.push(subject);
        } else {
            tree.children.entry(parent).or_default().push(subject);
        }
    }
    Ok(tree)
}

fn columns(
    dom: &WeakDom,
    pairing: &Pairing,
    classes: &HashMap<u32, chunks::Class>,
    edits: &[Edit],
) -> Result<Vec<Column>, String> {
    let mut columns: Vec<Column> = Vec::new();
    for edit in edits {
        refuse_written_against_other_chunks(&edit.property, &edit.value)?;
        let instance = reached(dom, &edit.at)?;
        let referent = *pairing
            .referent_of
            .get(&instance)
            .ok_or("an edited instance is not in the file's tree")?;
        let class = classes
            .values()
            .find(|class| class.instances.contains(&referent))
            .ok_or("an edited instance has no INST chunk")?
            .index;
        match columns
            .iter_mut()
            .find(|column| column.class == class && column.property == edit.property)
        {
            Some(column) => {
                column.edited.insert(referent, edit.value.clone());
            }
            None => columns.push(Column {
                class,
                property: edit.property.clone(),
                edited: HashMap::from([(referent, edit.value.clone())]),
            }),
        }
    }
    Ok(columns)
}

fn reached(dom: &WeakDom, at: &[usize]) -> Result<Ref, String> {
    let top = *dom
        .root()
        .children()
        .first()
        .ok_or("the file holds no instance")?;
    at.iter().try_fold(top, |instance, &index| {
        dom.get_by_ref(instance)
            .and_then(|found| found.children().get(index).copied())
            .ok_or_else(|| format!("{at:?} does not lead to an instance"))
    })
}

fn refuse_written_against_other_chunks(property: &str, value: &Variant) -> Result<(), String> {
    if WRITTEN_AGAINST_OTHER_CHUNKS.contains(&value.ty()) {
        return Err(format!(
            "{property} holds a {:?}, which is written against other chunks of the file",
            value.ty()
        ));
    }
    Ok(())
}

fn replacement(
    stored: &chunks::Stored,
    classes: &HashMap<u32, chunks::Class>,
    expected: &mut Read,
    pairing: &Pairing,
    column: &Column,
) -> Result<Replacement, String> {
    let class = &classes[&column.class];
    let named = format!("{}.{}", class.name, column.property);
    let canonical = reflection::canonical_name(&class.name, &column.property);
    if expected.lost.iter().any(|lost| {
        lost.class == class.name && (lost.property == column.property || lost.property == canonical)
    }) {
        return Err(format!(
            "{named} could not be read, so it cannot be patched"
        ));
    }
    let instances = class
        .instances
        .iter()
        .map(|referent| {
            pairing
                .instance_of
                .get(referent)
                .copied()
                .ok_or_else(|| format!("an instance of {} is outside the tree", class.name))
        })
        .collect::<Result<Vec<Ref>, String>>()?;
    let before: Vec<Option<Variant>> = instances
        .iter()
        .map(|&instance| held(&expected.dom, instance, &column.property))
        .collect();
    let after = class
        .instances
        .iter()
        .zip(&before)
        .map(|(referent, held)| {
            column
                .edited
                .get(referent)
                .or(held.as_ref())
                .or_else(|| reflection::default_of(&class.name, &column.property))
                .cloned()
                .ok_or_else(|| format!("{named} has no default for the instances not edited"))
        })
        .collect::<Result<Vec<Variant>, String>>()?;
    for value in &after {
        refuse_written_against_other_chunks(&column.property, value)?;
    }

    let wanted = written(&class.name, &column.property, &after)?;
    let existing: Vec<usize> = stored
        .file
        .chunks
        .iter()
        .enumerate()
        .filter(|(_, chunk)| {
            chunk.name == chunks::PROPERTY
                && chunks::property(chunk)
                    .is_ok_and(|found| found.class == class.index && found.name == wanted.name)
        })
        .map(|(at, _)| at)
        .collect();
    let place = match existing.as_slice() {
        [] => {
            if before.iter().any(Option::is_some) {
                return Err(format!(
                    "{named} is stored under a name other than {}",
                    wanted.name
                ));
            }
            Place::After(last_chunk_of(&stored.file, class.index)?)
        }
        &[at] => {
            let found = chunks::property(&stored.file.chunks[at])?;
            if found.type_id != wanted.type_id {
                return Err(format!(
                    "{named} is stored as type {:#04x}, not the {:#04x} it would be written as",
                    found.type_id, wanted.type_id
                ));
            }
            let unedited = before
                .iter()
                .cloned()
                .collect::<Option<Vec<Variant>>>()
                .ok_or_else(|| format!("{named} is missing from some instances"))?;
            if written(&class.name, &column.property, &unedited)?.values != found.values {
                return Err(format!(
                    "{named} would not be written back as it was stored, so patching would lose data"
                ));
            }
            Place::Instead(at)
        }
        _ => return Err(format!("{named} is stored in more than one chunk")),
    };

    for (&instance, value) in instances.iter().zip(wanted.read_back) {
        hold(&mut expected.dom, instance, &column.property, value)?;
    }
    Ok(Replacement {
        place,
        class: class.index,
        chunk: chunks::property_chunk(class.index, &wanted.name, wanted.type_id, &wanted.values),
        name: wanted.name,
        compression: stored.raw[place.at()].compression,
    })
}

fn last_chunk_of(file: &chunks::File, class: u32) -> Result<usize, String> {
    file.chunks
        .iter()
        .rposition(|chunk| {
            (chunk.name == chunks::CLASS
                && chunks::class(chunk).is_ok_and(|found| found.index == class))
                || (chunk.name == chunks::PROPERTY
                    && chunks::property(chunk).is_ok_and(|found| found.class == class))
        })
        .ok_or_else(|| "an edited class has no INST chunk".to_string())
}

fn written(class: &str, property: &str, values: &[Variant]) -> Result<Written, String> {
    let named = format!("{class}.{property}");
    let mut dom = WeakDom::new(InstanceBuilder::new(HOLDER_CLASS));
    let holder = dom.root_ref();
    let mut instances = Vec::with_capacity(values.len());
    for value in values {
        let builder = InstanceBuilder::new(class);
        let builder = if property == NAME {
            match value {
                Variant::String(name) => builder.with_name(name.clone()),
                _ => return Err(format!("{named} takes a String")),
            }
        } else {
            builder.with_property(property, value.clone())
        };
        instances.push(dom.insert(holder, builder));
    }

    let bytes = binary::write(&dom, &instances, Packing::Plain)?;
    let file = chunks::parse(&bytes)?;
    let classes = chunks::classes(&file)?;
    let in_order: Vec<i32> = (0..values.len() as i32).collect();
    if classes.len() != 1 || classes.values().any(|only| only.instances != in_order) {
        return Err(format!("{named} was not written as one column in order"));
    }
    let properties = file
        .chunks
        .iter()
        .filter(|chunk| chunk.name == chunks::PROPERTY)
        .map(chunks::property)
        .collect::<Result<Vec<_>, String>>()?;
    let [column] = properties
        .iter()
        .filter(|found| (found.name == NAME) == (property == NAME))
        .collect::<Vec<_>>()[..]
    else {
        return Err(format!("{named} is not written as exactly one chunk"));
    };

    let read = binary::read(&bytes)?;
    let read_back = read
        .dom
        .root()
        .children()
        .iter()
        .map(|&instance| held(&read.dom, instance, property))
        .collect::<Option<Vec<Variant>>>()
        .filter(|read_back| read.lost.is_empty() && read_back.len() == values.len())
        .ok_or_else(|| format!("{named} does not read back from what it is written as"))?;

    Ok(Written {
        name: column.name.clone(),
        type_id: column.type_id,
        values: column.values.to_vec(),
        read_back,
    })
}

fn held(dom: &WeakDom, instance: Ref, property: &str) -> Option<Variant> {
    let instance = dom.get_by_ref(instance)?;
    if property == NAME {
        return Some(Variant::String(instance.name.clone()));
    }
    instance.properties.get(&ustr(property)).cloned()
}

fn hold(dom: &mut WeakDom, instance: Ref, property: &str, value: Variant) -> Result<(), String> {
    let instance = dom
        .get_by_ref_mut(instance)
        .ok_or("the dom lost one of its own instances")?;
    if property == NAME {
        let Variant::String(name) = value else {
            return Err("Name takes a String".to_string());
        };
        instance.name = name;
    } else {
        instance.properties.insert(ustr(property), value);
    }
    Ok(())
}

fn spliced(
    original: &[u8],
    stored: &chunks::Stored,
    replacements: &[Replacement],
) -> Result<Vec<u8>, String> {
    let mut bytes = stored.file.header.clone();
    for (at, raw) in stored.raw.iter().enumerate() {
        match replacements
            .iter()
            .find(|replacement| replacement.place == Place::Instead(at))
        {
            Some(replacement) => {
                bytes.extend(chunks::packed(&replacement.chunk, replacement.compression)?)
            }
            None => bytes.extend(raw.bytes),
        }
        for replacement in replacements
            .iter()
            .filter(|replacement| replacement.place == Place::After(at))
        {
            bytes.extend(chunks::packed(&replacement.chunk, replacement.compression)?);
        }
    }
    let read_through =
        stored.file.header.len() + stored.raw.iter().map(|raw| raw.bytes.len()).sum::<usize>();
    bytes.extend(&original[read_through..]);
    Ok(bytes)
}

fn confirmed(bytes: &[u8], expected: &Read) -> Result<(), String> {
    let reread = binary::read(bytes)?;
    if !same_instances(&reread.dom, &expected.dom) {
        return Err("the patched file would not read back as edited".to_string());
    }
    if !same_losses(&reread.lost, &expected.lost) {
        return Err("the patched file would lose different properties on reading".to_string());
    }
    Ok(())
}

fn same_instances(left: &WeakDom, right: &WeakDom) -> bool {
    let mut counterpart = HashMap::new();
    let mut pending = vec![(left.root_ref(), right.root_ref())];
    while let Some((left_ref, right_ref)) = pending.pop() {
        let (Some(left_instance), Some(right_instance)) =
            (left.get_by_ref(left_ref), right.get_by_ref(right_ref))
        else {
            return false;
        };
        if left_instance.name != right_instance.name
            || left_instance.class != right_instance.class
            || left_instance.children().len() != right_instance.children().len()
        {
            return false;
        }
        counterpart.insert(left_ref, right_ref);
        pending.extend(
            left_instance
                .children()
                .iter()
                .copied()
                .zip(right_instance.children().iter().copied()),
        );
    }
    counterpart.iter().all(|(&left_ref, &right_ref)| {
        same_properties(
            &left.get_by_ref(left_ref).unwrap().properties,
            &right.get_by_ref(right_ref).unwrap().properties,
            &counterpart,
        )
    })
}

fn same_properties(
    left: &UstrMap<Variant>,
    right: &UstrMap<Variant>,
    counterpart: &HashMap<Ref, Ref>,
) -> bool {
    left.len() == right.len()
        && left.iter().all(|(name, value)| {
            right
                .get(name)
                .is_some_and(|other| same_value(value, other, counterpart))
        })
}

fn same_value(left: &Variant, right: &Variant, counterpart: &HashMap<Ref, Ref>) -> bool {
    let referred = |value: &Variant| match value {
        Variant::Ref(referent) => Some(*referent),
        Variant::Content(content) => content.as_object(),
        _ => None,
    };
    match referred(left).zip(referred(right)) {
        Some((left_ref, right_ref)) if left.ty() == right.ty() => {
            if left_ref.is_none() {
                right_ref.is_none()
            } else {
                counterpart.get(&left_ref) == Some(&right_ref)
            }
        }
        _ => left == right,
    }
}

fn same_losses(left: &[Lost], right: &[Lost]) -> bool {
    let count = |losses: &[Lost], lost: &Lost| losses.iter().filter(|other| *other == lost).count();
    left.len() == right.len()
        && left
            .iter()
            .all(|lost| count(left, lost) == count(right, lost))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::Why;
    use crate::binary::tests::retyped;
    use rbx_dom_weak::types::{
        CFrame, Color3, Color3uint8, Enum, Matrix3, Region3, SharedString, UDim, UDim2, Vector3,
    };

    const HOLDER: [usize; 0] = [];
    const FIRST: [usize; 1] = [0];
    const SECOND: [usize; 1] = [1];
    const THIRD: [usize; 1] = [2];
    const DEEP: [usize; 2] = [3, 0];
    const LABEL: [usize; 2] = [3, 1];
    const FRAME: [usize; 1] = [4];
    const PLASTIC: u32 = 256;
    const GLASS: u32 = 1568;
    const UNKNOWN_TYPE: u8 = 0x7f;

    fn part(name: &str, anchored: bool) -> InstanceBuilder {
        InstanceBuilder::new("Part")
            .with_name(name)
            .with_property("Anchored", anchored)
            .with_property("Locked", true)
            .with_property("Transparency", 0.25f32)
            .with_property("Size", Vector3::new(1.0, 2.0, 3.0))
            .with_property(
                "CFrame",
                CFrame::new(Vector3::new(4.0, 5.0, 6.0), Matrix3::identity()),
            )
            .with_property("Color", Color3::from(Color3uint8::new(10, 20, 30)))
            .with_property("Material", Enum::from_u32(PLASTIC))
    }

    fn model() -> WeakDom {
        WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_name("Holder")
                .with_child(part("First", true))
                .with_child(part("Second", false))
                .with_child(part("Third", true))
                .with_child(
                    InstanceBuilder::new("Folder")
                        .with_name("Inner")
                        .with_child(part("Deep", false))
                        .with_child(
                            InstanceBuilder::new("StringValue")
                                .with_name("Label")
                                .with_property("Value", "hello"),
                        ),
                )
                .with_child(
                    InstanceBuilder::new("Frame")
                        .with_name("Frame")
                        .with_property("Size", UDim2::new(UDim::new(0.5, 10), UDim::new(0.25, 20))),
                ),
        )
    }

    fn saved(dom: &WeakDom, packing: Packing) -> Vec<u8> {
        binary::write(dom, &[dom.root_ref()], packing).unwrap()
    }

    fn zstd_packed(plain: &[u8]) -> Vec<u8> {
        let stored = chunks::stored(plain).unwrap();
        let mut bytes = stored.file.header.clone();
        for chunk in &stored.file.chunks {
            let compression = if chunk.name == chunks::END {
                chunks::Compression::Plain
            } else {
                chunks::Compression::Zstd
            };
            bytes.extend(chunks::packed(chunk, compression).unwrap());
        }
        bytes
    }

    fn edit(at: &[usize], property: &str, value: impl Into<Variant>) -> Edit {
        Edit {
            at: at.to_vec(),
            property: property.to_string(),
            value: value.into(),
        }
    }

    fn value_at(bytes: &[u8], at: &[usize], property: &str) -> Option<Variant> {
        let read = binary::read(bytes).unwrap();
        held(&read.dom, reached(&read.dom, at).unwrap(), property)
    }

    fn chunk_of(bytes: &[u8], class: &str, property: &str) -> usize {
        let file = chunks::parse(bytes).unwrap();
        let classes = chunks::classes(&file).unwrap();
        file.chunks
            .iter()
            .position(|chunk| {
                chunk.name == chunks::PROPERTY
                    && chunks::property(chunk).is_ok_and(|found| {
                        found.name == property && classes[&found.class].name == class
                    })
            })
            .unwrap()
    }

    fn reads_as_edited(original: &[u8], edits: &[Edit]) {
        let patched = patched(original, edits).unwrap();

        let mut expected = binary::read(original).unwrap();
        for edit in edits {
            let instance = reached(&expected.dom, &edit.at).unwrap();
            hold(
                &mut expected.dom,
                instance,
                &edit.property,
                edit.value.clone(),
            )
            .unwrap();
        }
        let reread = binary::read(&patched).unwrap();
        let properties: Vec<&str> = edits.iter().map(|edit| edit.property.as_str()).collect();
        assert!(same_instances(&reread.dom, &expected.dom), "{properties:?}");
        assert_eq!(reread.lost, expected.lost, "{properties:?}");
        for edit in edits {
            assert_eq!(
                value_at(&patched, &edit.at, &edit.property),
                Some(edit.value.clone())
            );
        }
    }

    fn turned() -> CFrame {
        CFrame::new(
            Vector3::new(-1.5, 0.0, 100.25),
            Matrix3::new(
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(-1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ),
        )
    }

    fn tilted() -> CFrame {
        let (sine, cosine) = 0.3f32.sin_cos();
        CFrame::new(
            Vector3::new(7.0, 8.0, 9.0),
            Matrix3::new(
                Vector3::new(cosine, -sine, 0.0),
                Vector3::new(sine, cosine, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ),
        )
    }

    fn edits_of_every_type() -> Vec<Edit> {
        vec![
            edit(&FIRST, "Anchored", false),
            edit(&SECOND, "Anchored", true),
            edit(&THIRD, "Transparency", 0.5f32),
            edit(&DEEP, "Size", Vector3::new(7.0, 8.5, -9.0)),
            edit(&FIRST, "CFrame", turned()),
            edit(&SECOND, "CFrame", tilted()),
            edit(&SECOND, "Color", Color3uint8::new(200, 100, 0)),
            edit(&THIRD, "Material", Enum::from_u32(GLASS)),
            edit(&LABEL, "Value", "goodbye"),
            edit(&THIRD, "Name", "Renamed"),
            edit(
                &FRAME,
                "Size",
                UDim2::new(UDim::new(-0.125, -3), UDim::new(1.0, 400)),
            ),
        ]
    }

    #[test]
    fn an_edit_to_one_instance_among_several_changes_only_its_value_and_its_chunk() {
        let original = saved(&model(), Packing::Plain);

        let patched = patched(&original, &[edit(&SECOND, "Anchored", true)]).unwrap();

        assert_eq!(
            value_at(&patched, &SECOND, "Anchored"),
            Some(Variant::Bool(true))
        );
        assert_eq!(
            value_at(&patched, &FIRST, "Anchored"),
            Some(Variant::Bool(true))
        );
        assert_eq!(
            value_at(&patched, &THIRD, "Anchored"),
            Some(Variant::Bool(true))
        );
        assert_eq!(
            value_at(&patched, &DEEP, "Anchored"),
            Some(Variant::Bool(false))
        );
        let anchored = chunk_of(&original, "Part", "Anchored");
        let before = chunks::parse(&original).unwrap();
        let after = chunks::parse(&patched).unwrap();
        assert_eq!(before.header, after.header);
        assert_eq!(before.chunks.len(), after.chunks.len());
        for (at, (old, new)) in before.chunks.iter().zip(&after.chunks).enumerate() {
            if at == anchored {
                assert_ne!(old, new);
            } else {
                assert_eq!(old, new);
            }
        }
    }

    #[test]
    fn an_edit_that_keeps_the_value_gives_back_the_same_bytes() {
        let original = saved(&model(), Packing::Plain);

        let patched = patched(&original, &[edit(&FIRST, "Anchored", true)]).unwrap();

        assert_eq!(patched, original);
    }

    #[test]
    fn a_chunk_of_an_unknown_type_is_kept_byte_for_byte_and_still_lost() {
        let original = retyped(
            &saved(&model(), Packing::Plain),
            "Part",
            "Locked",
            UNKNOWN_TYPE,
        );

        let patched = patched(&original, &[edit(&FIRST, "Anchored", false)]).unwrap();

        let locked = chunk_of(&original, "Part", "Locked");
        assert_eq!(
            chunks::stored(&patched).unwrap().raw[locked].bytes,
            chunks::stored(&original).unwrap().raw[locked].bytes
        );
        assert_eq!(
            binary::read(&patched).unwrap().lost,
            [Lost {
                class: "Part".to_string(),
                property: "Locked".to_string(),
                why: Why::UnknownType(UNKNOWN_TYPE),
            }]
        );
        assert_eq!(
            value_at(&patched, &FIRST, "Anchored"),
            Some(Variant::Bool(false))
        );
    }

    #[test]
    fn a_name_edit_renames_only_that_instance() {
        let original = saved(&model(), Packing::Plain);

        let patched = patched(&original, &[edit(&THIRD, "Name", "Renamed")]).unwrap();

        assert_eq!(
            value_at(&patched, &THIRD, "Name"),
            Some(Variant::String("Renamed".to_string()))
        );
        assert_eq!(
            value_at(&patched, &SECOND, "Name"),
            Some(Variant::String("Second".to_string()))
        );
        assert_eq!(
            value_at(&patched, &DEEP, "Name"),
            Some(Variant::String("Deep".to_string()))
        );
    }

    #[test]
    fn an_edit_to_a_property_with_no_chunk_adds_one_and_gives_the_rest_their_default() {
        let original = saved(&model(), Packing::Plain);

        let patched = patched(&original, &[edit(&FIRST, "CanCollide", false)]).unwrap();

        assert_eq!(
            value_at(&patched, &FIRST, "CanCollide"),
            Some(Variant::Bool(false))
        );
        assert_eq!(
            value_at(&patched, &SECOND, "CanCollide"),
            reflection::default_of("Part", "CanCollide").cloned()
        );
        let before = chunks::parse(&original).unwrap();
        let mut after = chunks::parse(&patched).unwrap();
        after
            .chunks
            .remove(chunk_of(&patched, "Part", "CanCollide"));
        assert_eq!(before, after);
    }

    #[test]
    fn a_nested_path_reaches_the_instance_it_names() {
        let original = saved(&model(), Packing::Plain);

        reads_as_edited(
            &original,
            &[
                edit(&DEEP, "Transparency", 0.75f32),
                edit(&LABEL, "Value", "bye"),
            ],
        );
    }

    #[test]
    fn a_compressed_original_stays_compressed_and_keeps_its_untouched_bytes() {
        let original = saved(&model(), Packing::Compressed);

        let patched = patched(&original, &[edit(&SECOND, "Anchored", true)]).unwrap();

        let anchored = chunk_of(&original, "Part", "Anchored");
        let before = chunks::stored(&original).unwrap();
        let after = chunks::stored(&patched).unwrap();
        assert_eq!(before.raw.len(), after.raw.len());
        for (at, (old, new)) in before.raw.iter().zip(&after.raw).enumerate() {
            assert_eq!(old.compression, new.compression);
            if at != anchored {
                assert_eq!(old.bytes, new.bytes);
            }
        }
        assert_eq!(after.raw[anchored].compression, chunks::Compression::Lz4);
        assert_eq!(
            value_at(&patched, &SECOND, "Anchored"),
            Some(Variant::Bool(true))
        );
    }

    #[test]
    fn a_zstd_original_keeps_zstd_for_the_patched_chunk() {
        let original = zstd_packed(&saved(&model(), Packing::Plain));

        let patched = patched(&original, &[edit(&FIRST, "Transparency", 1.0f32)]).unwrap();

        let transparency = chunk_of(&original, "Part", "Transparency");
        assert_eq!(
            chunks::stored(&patched).unwrap().raw[transparency].compression,
            chunks::Compression::Zstd
        );
        reads_as_edited(&original, &[edit(&FIRST, "Transparency", 1.0f32)]);
    }

    #[test]
    fn a_path_that_leads_nowhere_is_refused() {
        let original = saved(&model(), Packing::Plain);

        let refusal = patched(&original, &[edit(&[0, 9], "Anchored", true)]).unwrap_err();

        assert!(
            refusal.contains("does not lead to an instance"),
            "{refusal}"
        );
    }

    #[test]
    fn a_file_with_two_top_level_instances_is_refused() {
        let mut dom = WeakDom::new(InstanceBuilder::new("DataModel"));
        let root = dom.root_ref();
        let tops = [
            dom.insert(root, part("One", true)),
            dom.insert(root, part("Two", false)),
        ];
        let original = binary::write(&dom, &tops, Packing::Plain).unwrap();

        let refusal = patched(&original, &[edit(&HOLDER, "Anchored", false)]).unwrap_err();

        assert!(
            refusal.contains("exactly one top-level instance"),
            "{refusal}"
        );
    }

    #[test]
    fn a_reference_value_is_refused() {
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_child(InstanceBuilder::new("ObjectValue").with_name("Pointer")),
        );
        let original = saved(&dom, Packing::Plain);

        let refusal = patched(&original, &[edit(&[0], "Value", Ref::none())]).unwrap_err();

        assert!(
            refusal.contains("written against other chunks"),
            "{refusal}"
        );
    }

    #[test]
    fn a_shared_string_value_is_refused() {
        let original = saved(&model(), Packing::Plain);

        let refusal = patched(
            &original,
            &[edit(
                &FIRST,
                "PhysicalConfigData",
                SharedString::new(b"data".to_vec()),
            )],
        )
        .unwrap_err();

        assert!(
            refusal.contains("written against other chunks"),
            "{refusal}"
        );
    }

    #[test]
    fn a_property_that_could_not_be_read_is_refused() {
        let original = retyped(
            &saved(&model(), Packing::Plain),
            "Part",
            "Locked",
            UNKNOWN_TYPE,
        );

        let refusal = patched(&original, &[edit(&FIRST, "Locked", false)]).unwrap_err();

        assert!(refusal.contains("could not be read"), "{refusal}");
    }

    #[test]
    fn a_property_stored_as_another_type_is_refused() {
        let dom = WeakDom::new(InstanceBuilder::new("Folder").with_property("Note", "text"));
        let original = saved(&dom, Packing::Plain);

        let refusal = patched(&original, &[edit(&HOLDER, "Note", true)]).unwrap_err();

        assert!(refusal.contains("is stored as type 0x01"), "{refusal}");
    }

    #[test]
    fn a_new_property_with_no_default_for_the_rest_of_its_class_is_refused() {
        let original = saved(&model(), Packing::Plain);

        let refusal = patched(&original, &[edit(&HOLDER, "Note", "text")]).unwrap_err();

        assert!(refusal.contains("has no default"), "{refusal}");
    }

    #[test]
    fn a_type_rbx_binary_cannot_write_is_refused() {
        let original = saved(&model(), Packing::Plain);
        let area = Region3::new(Vector3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 1.0, 1.0));

        assert!(patched(&original, &[edit(&FRAME, "Area", area)]).is_err());
    }

    #[test]
    fn patching_then_reading_equals_reading_then_editing_across_property_types() {
        for original in [
            saved(&model(), Packing::Plain),
            saved(&model(), Packing::Compressed),
        ] {
            for edit in edits_of_every_type() {
                reads_as_edited(&original, &[edit]);
            }
            reads_as_edited(&original, &edits_of_every_type());
        }
    }
}
