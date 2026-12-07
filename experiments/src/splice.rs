use crate::chunks::{self, Reader};
use rbx_dom_weak::types::{Attributes, Variant};
use std::collections::{HashMap, HashSet};

const STRING: u8 = 0x01;
const REF: u8 = 0x13;
const SHARED_STRING: u8 = 0x1c;
const CONTENT: u8 = 0x22;

const TYPES_RBX_BINARY_KNOWS: [u8; 31] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x10, 0x12,
    0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1e, 0x1f, 0x20, 0x21, 0x22,
];

const NO_INSTANCE: i32 = -1;

const ATTRIBUTES: &str = "AttributesSerialize";

const ID_ATTRIBUTE: &str = "Rojo_Id";

const TARGET_ATTRIBUTE_START: &str = "Rojo_Target_";

const BYTES_OF_A_NUMBER: usize = 4;

pub struct Graft {
    pub under: Vec<String>,
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
struct File {
    meta: Option<Vec<u8>>,
    strings: Vec<Shared>,
    classes: Vec<Class>,
    properties: Vec<Property>,
    links: Vec<Link>,
}

struct Shared {
    hash: [u8; 16],
    data: Vec<u8>,
}

struct Class {
    index: u32,
    name: String,
    format: u8,
    instances: Vec<i32>,
    service_markers: Vec<u8>,
}

struct Property {
    class: u32,
    name: String,
    type_id: u8,
    values: Vec<u8>,
}

struct Link {
    child: i32,
    parent: i32,
}

struct Pointer {
    class: u32,
    at: usize,
    property: String,
    id: Vec<u8>,
}

struct Root<'a> {
    name: &'a str,
    parent: i32,
}

#[derive(Default)]
struct Joined {
    file: File,
    index_of_string: HashMap<Vec<u8>, u32>,
}

pub fn splice(base: &[u8], grafts: &[Graft]) -> Result<Vec<u8>, String> {
    let mut joined = Joined::default();
    joined.add(parse(base)?, None)?;

    let named = names(&joined.file)?;
    let mut parents = Vec::with_capacity(grafts.len());
    for graft in grafts {
        parents.push(found(&joined.file, &named, &graft.under)?);
    }

    for (graft, parent) in grafts.iter().zip(parents) {
        let root = Root {
            name: &graft.name,
            parent,
        };
        joined
            .add(parse(&graft.bytes)?, Some(root))
            .map_err(|refusal| format!("{}: {refusal}", graft.name))?;
    }
    point_across_files(&mut joined.file)?;
    written(&joined.file)
}

pub fn describe(bytes: &[u8]) -> Result<String, String> {
    let file = parse(bytes)?;
    let counts: HashMap<u32, usize> = file
        .classes
        .iter()
        .map(|class| (class.index, class.instances.len()))
        .collect();
    let numbered: Vec<i32> = file
        .classes
        .iter()
        .flat_map(|class| class.instances.iter().copied())
        .collect();
    let in_the_file: HashSet<i32> = numbered.iter().copied().collect();
    let in_order = numbered
        .iter()
        .enumerate()
        .all(|(at, &number)| number == at as i32);

    let mut set = 0;
    let mut outside = 0;
    let mut objects = 0;
    let mut unknown = Vec::new();
    for property in &file.properties {
        let count = counts.get(&property.class).copied().unwrap_or(0);
        match property.type_id {
            REF => {
                for target in numbers(&property.values) {
                    if target != NO_INSTANCE {
                        set += 1;
                    }
                    if target != NO_INSTANCE && !in_the_file.contains(&target) {
                        outside += 1;
                    }
                }
            }
            CONTENT => objects += content(&property.values, count, &|number| number)?.objects,
            other if !TYPES_RBX_BINARY_KNOWS.contains(&other) => {
                let class = file
                    .classes
                    .iter()
                    .find(|class| class.index == property.class)
                    .map_or("?", |class| class.name.as_str());
                unknown.push(format!("{class}.{} ({other:#04x})", property.name));
            }
            _ => {}
        }
    }

    Ok(format!(
        "{} bytes, {} classes, {} instances numbered {}, {} property chunks, {} shared strings; \
         {set} references are set, {outside} of them to an instance outside the file; \
         {objects} content values hold an object; types rbx_binary does not know: {}",
        bytes.len(),
        file.classes.len(),
        numbered.len(),
        if in_order {
            "from 0 in order"
        } else {
            "out of order"
        },
        file.properties.len(),
        file.strings.len(),
        if unknown.is_empty() {
            "none".to_string()
        } else {
            unknown.join(", ")
        }
    ))
}

impl Joined {
    fn add(&mut self, mut file: File, root: Option<Root>) -> Result<(), String> {
        if let Some(root) = &root {
            rename_root(&mut file, root.name)?;
        }

        let mut next = self
            .file
            .classes
            .iter()
            .map(|class| class.instances.len())
            .sum::<usize>() as i32;
        let mut number_of: HashMap<i32, i32> = HashMap::new();
        let mut class_of: HashMap<u32, (u32, usize)> = HashMap::new();
        for mut class in file.classes {
            let index = self.file.classes.len() as u32;
            class_of.insert(class.index, (index, class.instances.len()));
            class.index = index;
            for instance in &mut class.instances {
                if number_of.insert(*instance, next).is_some() {
                    return Err(format!("two instances are numbered {instance}"));
                }
                *instance = next;
                next += 1;
            }
            self.file.classes.push(class);
        }
        let renumbered = |number: i32| number_of.get(&number).copied().unwrap_or(NO_INSTANCE);

        let string_of: Vec<u32> = file
            .strings
            .into_iter()
            .map(|shared| self.string(shared))
            .collect();

        for mut property in file.properties {
            let &(index, count) = class_of.get(&property.class).ok_or(format!(
                "{} is a property of a class the file never lists",
                property.name
            ))?;
            property.class = index;
            match property.type_id {
                REF => {
                    let targets: Vec<i32> = numbers(&property.values)
                        .into_iter()
                        .map(renumbered)
                        .collect();
                    property.values = folded(&targets);
                }
                SHARED_STRING => {
                    let moved: Result<Vec<u32>, String> = interleaved(&property.values)
                        .map(|index| {
                            string_of.get(index as usize).copied().ok_or(format!(
                                "{} points at shared string {index}, which the file does not hold",
                                property.name
                            ))
                        })
                        .collect();
                    property.values = interleave(&moved?);
                }
                CONTENT => property.values = content(&property.values, count, &renumbered)?.values,
                _ => {}
            }
            self.file.properties.push(property);
        }

        for link in file.links {
            let parent = match &root {
                Some(root) if link.parent == NO_INSTANCE => root.parent,
                _ => renumbered(link.parent),
            };
            self.file.links.push(Link {
                child: renumbered(link.child),
                parent,
            });
        }
        if root.is_none() {
            self.file.meta = file.meta;
        }
        Ok(())
    }

    fn string(&mut self, shared: Shared) -> u32 {
        if let Some(&index) = self.index_of_string.get(&shared.data) {
            return index;
        }
        let index = self.file.strings.len() as u32;
        self.index_of_string.insert(shared.data.clone(), index);
        self.file.strings.push(shared);
        index
    }
}

fn parse(bytes: &[u8]) -> Result<File, String> {
    let mut file = File::default();
    for chunk in chunks::unpacked(bytes)? {
        let mut reader = Reader::new(&chunk.data);
        match chunk.name.as_str() {
            "META" => file.meta = Some(chunk.data.clone()),
            "SSTR" => {
                let version = reader.u32()?;
                if version != 0 {
                    return Err(format!("shared strings of version {version}"));
                }
                for _ in 0..reader.u32()? {
                    let mut hash = [0; 16];
                    hash.copy_from_slice(reader.take(16)?);
                    let length = reader.u32()? as usize;
                    file.strings.push(Shared {
                        hash,
                        data: reader.take(length)?.to_vec(),
                    });
                }
            }
            "INST" => {
                let index = reader.u32()?;
                let name = reader.string()?;
                let format = reader.take(1)?[0];
                let count = reader.u32()? as usize;
                let instances = numbers(reader.take(count * BYTES_OF_A_NUMBER)?);
                file.classes.push(Class {
                    index,
                    name,
                    format,
                    instances,
                    service_markers: reader.rest().to_vec(),
                });
            }
            "PROP" => {
                let class = reader.u32()?;
                let name = reader.string()?;
                let type_id = reader.take(1)?[0];
                file.properties.push(Property {
                    class,
                    name,
                    type_id,
                    values: reader.rest().to_vec(),
                });
            }
            "PRNT" => {
                let version = reader.take(1)?[0];
                if version != 0 {
                    return Err(format!("parents of version {version}"));
                }
                let count = reader.u32()? as usize;
                let children = numbers(reader.take(count * BYTES_OF_A_NUMBER)?);
                let parents = numbers(reader.take(count * BYTES_OF_A_NUMBER)?);
                file.links.extend(
                    children
                        .into_iter()
                        .zip(parents)
                        .map(|(child, parent)| Link { child, parent }),
                );
            }
            "END" => {}
            other => return Err(format!("a {other} chunk, which the splice does not know")),
        }
    }
    Ok(file)
}

fn written(file: &File) -> Result<Vec<u8>, String> {
    let instances: usize = file.classes.iter().map(|class| class.instances.len()).sum();
    let mut packer = zstd::bulk::Compressor::new(0).map_err(|error| error.to_string())?;
    let mut bytes = chunks::FILE_START.to_vec();
    bytes.extend(0u16.to_le_bytes());
    bytes.extend((file.classes.len() as u32).to_le_bytes());
    bytes.extend((instances as u32).to_le_bytes());
    bytes.extend([0; 8]);

    let mut chunk = |name: &[u8; 4], data: &[u8]| -> Result<(), String> {
        let packed = packer.compress(data).map_err(|error| error.to_string())?;
        bytes.extend(name);
        bytes.extend((packed.len() as u32).to_le_bytes());
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend([0; 4]);
        bytes.extend(packed);
        Ok(())
    };

    if let Some(meta) = &file.meta {
        chunk(b"META", meta)?;
    }
    if !file.strings.is_empty() {
        let mut data = 0u32.to_le_bytes().to_vec();
        data.extend((file.strings.len() as u32).to_le_bytes());
        for shared in &file.strings {
            data.extend(shared.hash);
            data.extend(counted(&shared.data));
        }
        chunk(b"SSTR", &data)?;
    }
    for class in &file.classes {
        let mut data = class.index.to_le_bytes().to_vec();
        data.extend(counted(class.name.as_bytes()));
        data.push(class.format);
        data.extend((class.instances.len() as u32).to_le_bytes());
        data.extend(folded(&class.instances));
        data.extend(&class.service_markers);
        chunk(b"INST", &data)?;
    }
    for property in &file.properties {
        let mut data = property.class.to_le_bytes().to_vec();
        data.extend(counted(property.name.as_bytes()));
        data.push(property.type_id);
        data.extend(&property.values);
        chunk(b"PROP", &data)?;
    }

    let children: Vec<i32> = file.links.iter().map(|link| link.child).collect();
    let parents: Vec<i32> = file.links.iter().map(|link| link.parent).collect();
    let mut data = vec![0];
    data.extend((file.links.len() as u32).to_le_bytes());
    data.extend(folded(&children));
    data.extend(folded(&parents));
    chunk(b"PRNT", &data)?;

    let end = b"</roblox>";
    bytes.extend(b"END\0");
    bytes.extend(0u32.to_le_bytes());
    bytes.extend((end.len() as u32).to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(end);
    Ok(bytes)
}

fn rename_root(file: &mut File, name: &str) -> Result<(), String> {
    let roots: Vec<i32> = file
        .links
        .iter()
        .filter(|link| link.parent == NO_INSTANCE)
        .map(|link| link.child)
        .collect();
    let [root] = roots[..] else {
        return Err(format!(
            "a model file holds one root, and this holds {}",
            roots.len()
        ));
    };
    let (class, at) = file
        .classes
        .iter()
        .find_map(|class| {
            let at = class
                .instances
                .iter()
                .position(|&instance| instance == root)?;
            Some((class.index, at))
        })
        .ok_or("the root is in no class")?;
    let property = file
        .properties
        .iter_mut()
        .find(|property| property.class == class && property.name == "Name")
        .ok_or("the root's class saves no Name")?;
    if property.type_id != STRING {
        return Err(format!("Name is saved as type {:#04x}", property.type_id));
    }

    let mut each = strings(&property.values)?;
    let Some(old) = each.get_mut(at) else {
        return Err("the root has no Name".to_string());
    };
    *old = name.as_bytes();
    let renamed: Vec<u8> = each.into_iter().flat_map(counted).collect();
    property.values = renamed;
    Ok(())
}

fn point_across_files(file: &mut File) -> Result<(), String> {
    let mut targets: HashMap<Vec<u8>, i32> = HashMap::new();
    let mut pointers = Vec::new();
    for property in &file.properties {
        if property.name != ATTRIBUTES || property.type_id != STRING {
            continue;
        }
        let class = &file.classes[property.class as usize];
        for (at, saved) in strings(&property.values)?.into_iter().enumerate() {
            let Ok(attributes) = Attributes::from_reader(saved) else {
                continue;
            };
            for (name, value) in attributes.iter() {
                let id = match value {
                    Variant::String(id) => id.as_bytes().to_vec(),
                    Variant::BinaryString(id) => {
                        let id: &[u8] = id.as_ref();
                        id.to_vec()
                    }
                    _ => continue,
                };
                if name == ID_ATTRIBUTE {
                    targets.insert(id, class.instances[at]);
                } else if let Some(property) = name.strip_prefix(TARGET_ATTRIBUTE_START) {
                    pointers.push(Pointer {
                        class: class.index,
                        at,
                        property: property.to_string(),
                        id,
                    });
                }
            }
        }
    }

    for pointer in pointers {
        let Some(&target) = targets.get(&pointer.id) else {
            continue;
        };
        let saved = file.properties.iter_mut().find(|property| {
            property.class == pointer.class
                && property.name == pointer.property
                && property.type_id == REF
        });
        match saved {
            Some(property) => {
                let mut pointed = numbers(&property.values);
                pointed[pointer.at] = target;
                property.values = folded(&pointed);
            }
            None => {
                let count = file.classes[pointer.class as usize].instances.len();
                let mut pointed = vec![NO_INSTANCE; count];
                pointed[pointer.at] = target;
                file.properties.push(Property {
                    class: pointer.class,
                    name: pointer.property,
                    type_id: REF,
                    values: folded(&pointed),
                });
            }
        }
    }
    Ok(())
}

fn names(file: &File) -> Result<HashMap<i32, Vec<u8>>, String> {
    let mut named = HashMap::new();
    for property in &file.properties {
        if property.name != "Name" || property.type_id != STRING {
            continue;
        }
        let class = &file.classes[property.class as usize];
        for (&instance, name) in class.instances.iter().zip(strings(&property.values)?) {
            named.insert(instance, name.to_vec());
        }
    }
    Ok(named)
}

fn found(file: &File, named: &HashMap<i32, Vec<u8>>, path: &[String]) -> Result<i32, String> {
    let mut at = NO_INSTANCE;
    for name in path {
        at = file
            .links
            .iter()
            .find(|link| {
                link.parent == at
                    && named
                        .get(&link.child)
                        .is_some_and(|found| found == name.as_bytes())
            })
            .map(|link| link.child)
            .ok_or(format!("{}: nothing is named {name} there", path.join("/")))?;
    }
    Ok(at)
}

struct Content {
    values: Vec<u8>,
    objects: usize,
}

fn content(
    values: &[u8],
    count: usize,
    renumbered: &dyn Fn(i32) -> i32,
) -> Result<Content, String> {
    let mut reader = Reader::new(values);
    let mut moved = reader.take(count * BYTES_OF_A_NUMBER)?.to_vec();

    let uris = reader.u32()?;
    moved.extend(uris.to_le_bytes());
    for _ in 0..uris {
        let length = reader.u32()? as usize;
        moved.extend(counted(reader.take(length)?));
    }

    let objects = reader.u32()? as usize;
    let targets: Vec<i32> = numbers(reader.take(objects * BYTES_OF_A_NUMBER)?)
        .into_iter()
        .map(renumbered)
        .collect();
    moved.extend((objects as u32).to_le_bytes());
    moved.extend(folded(&targets));

    let external = reader.u32()?;
    if external != 0 {
        return Err(format!(
            "a content property lists {external} external objects, and nothing says what those are"
        ));
    }
    moved.extend(external.to_le_bytes());
    moved.extend(reader.rest());
    Ok(Content {
        values: moved,
        objects,
    })
}

fn strings(values: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut reader = Reader::new(values);
    let mut each = Vec::new();
    let mut left = values.len();
    while left > 0 {
        let length = reader.u32()? as usize;
        each.push(reader.take(length)?);
        left -= BYTES_OF_A_NUMBER + length;
    }
    Ok(each)
}

fn counted(bytes: &[u8]) -> Vec<u8> {
    let mut counted = (bytes.len() as u32).to_le_bytes().to_vec();
    counted.extend(bytes);
    counted
}

fn interleaved(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let count = bytes.len() / BYTES_OF_A_NUMBER;
    (0..count).map(move |at| {
        u32::from_be_bytes([
            bytes[at],
            bytes[at + count],
            bytes[at + 2 * count],
            bytes[at + 3 * count],
        ])
    })
}

fn interleave(values: &[u32]) -> Vec<u8> {
    let mut bytes = vec![0; values.len() * BYTES_OF_A_NUMBER];
    for (at, value) in values.iter().enumerate() {
        for (place, byte) in value.to_be_bytes().into_iter().enumerate() {
            bytes[at + place * values.len()] = byte;
        }
    }
    bytes
}

fn numbers(bytes: &[u8]) -> Vec<i32> {
    let mut last: i32 = 0;
    interleaved(bytes)
        .map(|zigzag| {
            let step = (zigzag >> 1) as i32 ^ -((zigzag & 1) as i32);
            last = last.wrapping_add(step);
            last
        })
        .collect()
}

fn folded(numbers: &[i32]) -> Vec<u8> {
    let mut last: i32 = 0;
    let zigzag: Vec<u32> = numbers
        .iter()
        .map(|&number| {
            let step = number.wrapping_sub(last);
            last = number;
            ((step << 1) ^ (step >> 31)) as u32
        })
        .collect();
    interleave(&zigzag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::{Ref, SharedString};
    use rbx_dom_weak::{Instance, InstanceBuilder, WeakDom};

    fn file(root: InstanceBuilder) -> Vec<u8> {
        let dom = WeakDom::new(root);
        let mut bytes = Vec::new();
        rbx_binary::to_writer(&mut bytes, &dom, &[dom.root_ref()]).unwrap();
        bytes
    }

    fn place() -> Vec<u8> {
        let dom = WeakDom::new(
            InstanceBuilder::new("DataModel")
                .with_child(
                    InstanceBuilder::new("Workspace")
                        .with_name("Workspace")
                        .with_child(InstanceBuilder::new("Folder").with_name("Models")),
                )
                .with_child(
                    InstanceBuilder::new("ReplicatedStorage").with_name("ReplicatedStorage"),
                ),
        );
        let mut bytes = Vec::new();
        rbx_binary::to_writer(&mut bytes, &dom, dom.root().children()).unwrap();
        bytes
    }

    fn pointing() -> Vec<u8> {
        let target = InstanceBuilder::new("Part").with_name("Target");
        let pointer = InstanceBuilder::new("ObjectValue")
            .with_name("Pointer")
            .with_property("Value", target.referent());
        file(
            InstanceBuilder::new("Model")
                .with_name("Pointing")
                .with_property("PrimaryPart", target.referent())
                .with_child(InstanceBuilder::new("Part").with_name("Other"))
                .with_child(target)
                .with_child(pointer),
        )
    }

    fn graft(under: &[&str], name: &str, bytes: &[u8]) -> Graft {
        Graft {
            under: under.iter().map(|name| name.to_string()).collect(),
            name: name.to_string(),
            bytes: bytes.to_vec(),
        }
    }

    fn at<'a>(dom: &'a WeakDom, path: &[&str]) -> &'a Instance {
        let mut at = dom.root();
        for name in path {
            at = at
                .children()
                .iter()
                .filter_map(|&child| dom.get_by_ref(child))
                .find(|child| child.name == *name)
                .unwrap_or_else(|| panic!("nothing is named {name}"));
        }
        at
    }

    fn target(instance: &Instance, property: &str) -> Ref {
        match instance.properties.get(&property.into()) {
            Some(Variant::Ref(target)) => *target,
            other => panic!("{property} is {other:?}"),
        }
    }

    #[test]
    fn a_model_lands_under_the_named_parent_with_the_name_it_was_given() {
        let spliced = splice(
            &place(),
            &[graft(&["Workspace", "Models"], "Renamed", &pointing())],
        )
        .unwrap();

        let dom = rbx_binary::from_reader(spliced.as_slice()).unwrap();
        let model = at(&dom, &["Workspace", "Models", "Renamed"]);
        assert_eq!(model.class, "Model");
        assert_eq!(model.children().len(), 3);
        assert_eq!(at(&dom, &["ReplicatedStorage"]).children().len(), 0);
    }

    #[test]
    fn each_copy_of_a_model_keeps_its_references_inside_itself() {
        let model = pointing();
        let spliced = splice(
            &place(),
            &[
                graft(&["Workspace"], "First", &model),
                graft(&["ReplicatedStorage"], "Second", &model),
            ],
        )
        .unwrap();

        let dom = rbx_binary::from_reader(spliced.as_slice()).unwrap();
        for path in [["Workspace", "First"], ["ReplicatedStorage", "Second"]] {
            let model = at(&dom, &path);
            let own_target = at(&dom, &[path[0], path[1], "Target"]).referent();
            let pointer = at(&dom, &[path[0], path[1], "Pointer"]);
            assert_eq!(target(pointer, "Value"), own_target);
            assert_eq!(target(model, "PrimaryPart"), own_target);
        }
    }

    #[test]
    fn shared_strings_follow_their_models_and_equal_ones_are_held_once() {
        let mesh = |name: &str, data: &[u8]| {
            file(
                InstanceBuilder::new("MeshPart")
                    .with_name(name)
                    .with_property("PhysicalConfigData", SharedString::new(data.to_vec())),
            )
        };
        let spliced = splice(
            &place(),
            &[
                graft(&["Workspace"], "One", &mesh("One", b"first shape")),
                graft(&["Workspace"], "Two", &mesh("Two", b"second shape")),
                graft(&["Workspace"], "Three", &mesh("Three", b"first shape")),
            ],
        )
        .unwrap();

        let dom = rbx_binary::from_reader(spliced.as_slice()).unwrap();
        let data = |name: &str| match at(&dom, &["Workspace", name])
            .properties
            .get(&"PhysicalConfigData".into())
        {
            Some(Variant::SharedString(shared)) => shared.data().to_vec(),
            other => panic!("PhysicalConfigData is {other:?}"),
        };
        assert_eq!(data("One"), b"first shape");
        assert_eq!(data("Two"), b"second shape");
        assert_eq!(data("Three"), b"first shape");
        let held = parse(&spliced).unwrap().strings;
        let copies = held
            .iter()
            .filter(|shared| shared.data == b"first shape")
            .count();
        assert_eq!(copies, 1);
    }

    #[test]
    fn a_reference_out_of_its_file_points_at_nothing_once_spliced() {
        let mut model = parse(&pointing()).unwrap();
        let value = model
            .properties
            .iter_mut()
            .find(|property| property.name == "Value")
            .unwrap();
        value.values = folded(&[999]);
        let dangling = written(&model).unwrap();
        assert!(
            describe(&dangling)
                .unwrap()
                .contains("1 of them to an instance outside")
        );

        let spliced = splice(
            &place(),
            &[
                graft(&["Workspace"], "First", &dangling),
                graft(&["Workspace"], "Second", &pointing()),
            ],
        )
        .unwrap();

        let dom = rbx_binary::from_reader(spliced.as_slice()).unwrap();
        let pointer = at(&dom, &["Workspace", "First", "Pointer"]);
        assert_eq!(target(pointer, "Value"), Ref::none());
    }

    #[test]
    fn a_spliced_place_keeps_what_the_base_held() {
        let base = place();
        let before = rbx_binary::from_reader(base.as_slice()).unwrap();

        let spliced = splice(&base, &[graft(&["Workspace"], "Model", &pointing())]).unwrap();

        let after = rbx_binary::from_reader(spliced.as_slice()).unwrap();
        let services = |dom: &WeakDom| -> Vec<String> {
            dom.root()
                .children()
                .iter()
                .map(|&service| dom.get_by_ref(service).unwrap().class.to_string())
                .collect()
        };
        assert_eq!(services(&after), services(&before));
        assert_eq!(at(&after, &["Workspace"]).children().len(), 2);
    }

    #[test]
    fn a_parent_the_base_does_not_hold_is_refused() {
        let refusal = splice(
            &place(),
            &[graft(&["Workspace", "Missing"], "Model", &pointing())],
        );

        assert_eq!(
            refusal.unwrap_err(),
            "Workspace/Missing: nothing is named Missing there"
        );
    }

    #[test]
    fn a_pointer_finds_its_target_in_another_file_by_the_id_both_carry() {
        let pointer = file(
            InstanceBuilder::new("Model")
                .with_name("Pointer")
                .with_child(
                    InstanceBuilder::new("ObjectValue")
                        .with_name("Link")
                        .with_property(
                            "Attributes",
                            Attributes::new().with("Rojo_Target_Value", "an id".to_string()),
                        ),
                ),
        );
        let aimed_at = file(
            InstanceBuilder::new("Model")
                .with_name("AimedAt")
                .with_child(InstanceBuilder::new("Part").with_name("Aim").with_property(
                    "Attributes",
                    Attributes::new().with("Rojo_Id", "an id".to_string()),
                )),
        );

        let spliced = splice(
            &place(),
            &[
                graft(&["Workspace"], "Pointer", &pointer),
                graft(&["ReplicatedStorage"], "AimedAt", &aimed_at),
            ],
        )
        .unwrap();

        let dom = rbx_binary::from_reader(spliced.as_slice()).unwrap();
        let link = at(&dom, &["Workspace", "Pointer", "Link"]);
        let aim = at(&dom, &["ReplicatedStorage", "AimedAt", "Aim"]);
        assert_eq!(target(link, "Value"), aim.referent());
    }

    #[test]
    fn only_the_root_is_renamed_among_instances_of_its_class() {
        let nested = file(
            InstanceBuilder::new("Folder")
                .with_name("Same")
                .with_child(InstanceBuilder::new("Folder").with_name("Same")),
        );

        let spliced = splice(&place(), &[graft(&["Workspace"], "Модель 🙂", &nested)]).unwrap();

        let dom = rbx_binary::from_reader(spliced.as_slice()).unwrap();
        assert_eq!(
            at(&dom, &["Workspace", "Модель 🙂", "Same"]).class,
            "Folder"
        );
    }

    #[test]
    fn a_file_of_several_roots_is_refused_as_a_model() {
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_child(InstanceBuilder::new("Part"))
                .with_child(InstanceBuilder::new("Part")),
        );
        let mut two_roots = Vec::new();
        rbx_binary::to_writer(&mut two_roots, &dom, dom.root().children()).unwrap();

        let refusal = splice(&place(), &[graft(&["Workspace"], "Model", &two_roots)]);

        assert_eq!(
            refusal.unwrap_err(),
            "Model: a model file holds one root, and this holds 2"
        );
    }

    #[test]
    fn numbers_survive_folding_and_unfolding() {
        let numbers_in = [0, 5, 3, -1, 70_000, -1, 2];

        assert_eq!(numbers(&folded(&numbers_in)), numbers_in);
    }
}
