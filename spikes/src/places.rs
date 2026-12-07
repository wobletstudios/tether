//! Compares two place files instance by instance: which instances only one holds, which
//! properties differ, and which siblings are in a different order. A property one place
//! leaves out counts as equal when the other holds it at its default or empty value.

use rbx_dom_weak::types::{Attributes, CFrame, Ref, Variant};
use rbx_dom_weak::{Instance, WeakDom};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;

const EXAMPLES_KEPT: usize = 3;
const LONGEST_VALUE_SHOWN: usize = 160;
const ROTATION_SNAP: f32 = 1e-5;

struct Place {
    name: String,
    dom: WeakDom,
    paths: HashMap<Ref, String>,
}

#[derive(Default)]
struct Kind {
    count: usize,
    examples: Vec<String>,
}

#[derive(Default)]
struct Tally {
    paired: usize,
    kinds: BTreeMap<String, Kind>,
}

/// Reads the two places named in the arguments and prints how they differ.
pub fn run(arguments: &[String]) -> Result<(), String> {
    let [first, second] = arguments else {
        return Err("usage: harness places <first.rbxl> <second.rbxl>".to_string());
    };
    let first = read(first)?;
    let second = read(second)?;
    let mut tally = Tally::default();
    pair(
        &first,
        &second,
        first.dom.root_ref(),
        second.dom.root_ref(),
        &mut tally,
    );
    println!(
        "{} and {}: {} instances paired",
        first.name, second.name, tally.paired
    );
    for (kind, seen) in &tally.kinds {
        println!("{:>8}  {kind}", seen.count);
        for example in &seen.examples {
            println!("            {example}");
        }
    }
    Ok(())
}

/// Decodes a place file and records each instance's path.
fn read(file: &str) -> Result<Place, String> {
    let bytes = fs::read(file).map_err(|error| format!("{file}: {error}"))?;
    let dom =
        rbx_binary::from_reader(bytes.as_slice()).map_err(|error| format!("{file}: {error}"))?;
    let mut paths = HashMap::new();
    let mut waiting = vec![(dom.root_ref(), String::new())];
    while let Some((referent, path)) = waiting.pop() {
        let instance = dom.get_by_ref(referent).expect("a child is in the dom");
        for child in instance.children() {
            let name = &dom.get_by_ref(*child).expect("a child is in the dom").name;
            let child_path = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}.{name}")
            };
            waiting.push((*child, child_path));
        }
        paths.insert(referent, path);
    }
    Ok(Place {
        name: file.rsplit('/').next().unwrap_or(file).to_string(),
        dom,
        paths,
    })
}

/// Compares one paired instance with its counterpart, then pairs their children by name
/// and class in order.
fn pair(first: &Place, second: &Place, a: Ref, b: Ref, tally: &mut Tally) {
    tally.paired += 1;
    let one = first
        .dom
        .get_by_ref(a)
        .expect("a paired instance is in the dom");
    let other = second
        .dom
        .get_by_ref(b)
        .expect("a paired instance is in the dom");
    let path = &first.paths[&a];
    if a != first.dom.root_ref() {
        compare_properties(first, second, one, other, path, tally);
    }

    let mut unmatched: BTreeMap<(String, String), Vec<Ref>> = BTreeMap::new();
    for child in other.children() {
        unmatched
            .entry(identity(&second.dom, *child))
            .or_default()
            .push(*child);
    }
    for list in unmatched.values_mut() {
        list.reverse();
    }
    let mut first_order = Vec::new();
    let mut matched = Vec::new();
    for child in one.children() {
        let key = identity(&first.dom, *child);
        let closest = unmatched.get_mut(&key).and_then(|candidates| {
            let shape = shape(&first.dom, *child);
            let (index, _) = candidates
                .iter()
                .enumerate()
                .rev()
                .min_by_key(|(_, candidate)| {
                    shape
                        .symmetric_difference(&self::shape(&second.dom, **candidate))
                        .count()
                })?;
            Some(candidates.remove(index))
        });
        match closest {
            Some(counterpart) => {
                first_order.push(*child);
                matched.push((*child, counterpart));
            }
            None => note(
                tally,
                &format!("instance only in {} ({})", first.name, key.1),
                &first.paths[child],
            ),
        }
    }
    for list in unmatched.values() {
        for child in list {
            note(
                tally,
                &format!(
                    "instance only in {} ({})",
                    second.name,
                    identity(&second.dom, *child).1
                ),
                &second.paths[child],
            );
        }
    }
    let second_order: Vec<Ref> = other
        .children()
        .iter()
        .filter(|child| matched.iter().any(|(_, counterpart)| counterpart == *child))
        .copied()
        .collect();
    let counterparts: Vec<Ref> = first_order
        .iter()
        .map(|child| {
            matched
                .iter()
                .find(|(one, _)| one == child)
                .expect("matched")
                .1
        })
        .collect();
    if counterparts != second_order {
        note(tally, "children in another order", path);
    }
    for (child, counterpart) in matched {
        pair(first, second, child, counterpart, tally);
    }
}

/// Describes an instance's subtree as lines of relative path, property and value, leaving out
/// references and Rojo's link attributes, so that two copies can be told apart by content.
fn shape(dom: &WeakDom, root: Ref) -> BTreeSet<String> {
    let mut lines = BTreeSet::new();
    let mut waiting = vec![(root, String::new())];
    while let Some((referent, path)) = waiting.pop() {
        let instance = dom.get_by_ref(referent).expect("an instance is in the dom");
        for (property, value) in &instance.properties {
            if !matches!(value, Variant::Ref(_)) {
                lines.insert(format!("{path}.{property}={:?}", without_rojo_links(value)));
            }
        }
        for child in instance.children() {
            let name = &dom.get_by_ref(*child).expect("a child is in the dom").name;
            waiting.push((*child, format!("{path}/{name}")));
        }
    }
    lines
}

/// Notes each property the two instances do not hold alike.
fn compare_properties(
    first: &Place,
    second: &Place,
    one: &Instance,
    other: &Instance,
    path: &str,
    tally: &mut Tally,
) {
    let class = &one.class;
    let database = rbx_reflection_database::get_bundled();
    let default = |property: &str| {
        database
            .classes
            .get(class.as_str())
            .and_then(|described| database.find_default_property(described, property))
    };
    let empty = Variant::Attributes(Attributes::new());
    for (property, value) in &one.properties {
        let value = &without_rojo_links(value);
        let counterpart = other
            .properties
            .get(property)
            .map(without_rojo_links)
            .or_else(|| (property.as_str() == "Attributes").then(|| empty.clone()));
        match counterpart {
            None if is_default(default(property), value) => {}
            None => note(
                tally,
                &format!("property only in {}: {class}.{property}", first.name),
                &format!("{path} = {}", shown(first, value)),
            ),
            Some(counterpart) => {
                let kind = match (value, &counterpart) {
                    (Variant::Ref(a), Variant::Ref(b)) => {
                        (first.paths.get(a) != second.paths.get(b)).then_some("property differs")
                    }
                    _ if value == &counterpart => None,
                    _ if format!("{value:?}") == format!("{counterpart:?}") => None,
                    _ if is_snapped(value, &counterpart) => Some("rotation snapped"),
                    _ => Some("property differs"),
                };
                if let Some(kind) = kind {
                    note(
                        tally,
                        &format!("{kind}: {class}.{property}"),
                        &format!(
                            "{path}: {} vs {}",
                            shown(first, value),
                            shown(second, &counterpart)
                        ),
                    );
                }
            }
        }
    }
    for (property, value) in &other.properties {
        if one.properties.contains_key(property) {
            continue;
        }
        let value = &without_rojo_links(value);
        if is_default(default(property), value) {
            continue;
        }
        note(
            tally,
            &format!("property only in {}: {class}.{property}", second.name),
            &format!("{path} = {}", shown(second, value)),
        );
    }
}

/// Tells whether a value is its property's default, or the empty value a place may write in
/// place of leaving the property out.
fn is_default(default: Option<&Variant>, value: &Variant) -> bool {
    if default == Some(value) {
        return true;
    }
    match value {
        Variant::Ref(referent) => referent.is_none(),
        Variant::BinaryString(bytes) => AsRef::<[u8]>::as_ref(bytes).is_empty(),
        Variant::String(text) => text.is_empty(),
        Variant::Content(content) => content.as_uri().is_none() && content.as_object().is_none(),
        Variant::SharedString(shared) => shared.data().is_empty(),
        Variant::Attributes(attributes) => attributes.is_empty(),
        Variant::Tags(tags) => tags.is_empty(),
        _ => false,
    }
}

/// Returns a value with Rojo's link attributes taken out, which tether turns into
/// references.
fn without_rojo_links(value: &Variant) -> Variant {
    match value {
        Variant::Attributes(attributes) => Variant::Attributes(
            attributes
                .iter()
                .filter(|(name, _)| *name != "Rojo_Id" && !name.starts_with("Rojo_Target_"))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Tells whether two transforms differ only by a rotation rounded to a right angle.
fn is_snapped(one: &Variant, other: &Variant) -> bool {
    let close = |a: &CFrame, b: &CFrame| {
        a.position == b.position
            && [
                (a.orientation.x, b.orientation.x),
                (a.orientation.y, b.orientation.y),
                (a.orientation.z, b.orientation.z),
            ]
            .iter()
            .all(|(p, q)| {
                (p.x - q.x).abs() < ROTATION_SNAP
                    && (p.y - q.y).abs() < ROTATION_SNAP
                    && (p.z - q.z).abs() < ROTATION_SNAP
            })
    };
    match (one, other) {
        (Variant::CFrame(a), Variant::CFrame(b)) => close(a, b),
        (Variant::OptionalCFrame(Some(a)), Variant::OptionalCFrame(Some(b))) => close(a, b),
        _ => false,
    }
}

/// Returns the name and class an instance is paired by.
fn identity(dom: &WeakDom, referent: Ref) -> (String, String) {
    let instance = dom.get_by_ref(referent).expect("a child is in the dom");
    (instance.name.clone(), instance.class.to_string())
}

/// Shows a value briefly, with a reference as the path it points at.
fn shown(place: &Place, value: &Variant) -> String {
    let text = match value {
        Variant::Ref(referent) if referent.is_none() => "nil".to_string(),
        Variant::Ref(referent) => match place.paths.get(referent) {
            Some(path) => format!("-> {path}"),
            None => "-> (outside the place)".to_string(),
        },
        other => format!("{other:?}"),
    };
    if text.chars().count() > LONGEST_VALUE_SHOWN {
        let cut: String = text.chars().take(LONGEST_VALUE_SHOWN).collect();
        format!("{cut}...")
    } else {
        text
    }
}

/// Counts one occurrence of a kind of difference, keeping the first few examples.
fn note(tally: &mut Tally, kind: &str, example: &str) {
    let seen = tally.kinds.entry(kind.to_string()).or_default();
    seen.count += 1;
    if seen.examples.len() < EXAMPLES_KEPT {
        seen.examples.push(example.to_string());
    }
}
