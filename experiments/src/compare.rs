use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{Instance, WeakDom};
use rbx_reflection::ReflectionDatabase;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const MOST_LISTED: usize = 30;
const LONGEST_VALUE_SHOWN: usize = 70;

#[derive(Default)]
struct Tally {
    paired: usize,
    unpaired: usize,
    equal: usize,
    engine_only_default: usize,
    differing: BTreeMap<String, Seen>,
    engine_only_changed: BTreeMap<String, Seen>,
    engine_only_unknown: BTreeMap<String, Seen>,
    built_only: BTreeMap<String, Seen>,
}

#[derive(Default)]
struct Seen {
    count: usize,
    example: String,
}

pub fn against(built: &WeakDom, service: &str, uploaded: &[u8]) -> Vec<String> {
    let engine = match rbx_binary::from_reader(uploaded) {
        Ok(engine) => engine,
        Err(error) => {
            return vec![format!(
                "{service}: rbx_binary could not read the upload: {error}"
            )];
        }
    };
    let Some(built_root) =
        child(built, built.root(), service).and_then(|found| child(built, found, "Generated"))
    else {
        return vec![format!("{service}: nothing was built under that service")];
    };
    let Some(engine_root) = engine
        .root()
        .children()
        .first()
        .and_then(|&root| engine.get_by_ref(root))
    else {
        return vec![format!("{service}: the upload holds no instance")];
    };

    let mut tally = Tally::default();
    pair(built, built_root, &engine, engine_root, &mut tally);

    let mut lines = vec![format!(
        "{service}.Generated: {} instances paired, {} unpaired",
        tally.paired, tally.unpaired
    )];
    lines.push(format!(
        "  properties both sides hold: {} equal, {} different",
        tally.equal,
        total(&tally.differing)
    ));
    list(&mut lines, &tally.differing);
    lines.push(format!(
        "  properties only the engine wrote: {} equal to the class default, {} different from it, {} with no default known",
        tally.engine_only_default,
        total(&tally.engine_only_changed),
        total(&tally.engine_only_unknown)
    ));
    list(&mut lines, &tally.engine_only_changed);
    list(&mut lines, &tally.engine_only_unknown);
    if !tally.built_only.is_empty() {
        lines.push(format!(
            "  properties only the build wrote: {}",
            total(&tally.built_only)
        ));
        list(&mut lines, &tally.built_only);
    }
    lines
}

fn pair(built: &WeakDom, ours: &Instance, engine: &WeakDom, theirs: &Instance, tally: &mut Tally) {
    tally.paired += 1;
    properties(ours, theirs, tally);

    let mut by_name: HashMap<&str, Ref> = HashMap::new();
    for &referent in theirs.children() {
        if let Some(instance) = engine.get_by_ref(referent) {
            by_name.insert(instance.name.as_str(), referent);
        }
    }
    for &referent in ours.children() {
        let Some(mine) = built.get_by_ref(referent) else {
            continue;
        };
        match by_name
            .remove(mine.name.as_str())
            .and_then(|found| engine.get_by_ref(found))
        {
            Some(match_) => pair(built, mine, engine, match_, tally),
            None => tally.unpaired += 1,
        }
    }
    tally.unpaired += by_name.len();
}

fn properties(ours: &Instance, theirs: &Instance, tally: &mut Tally) {
    let database = rbx_reflection_database::get_bundled();
    let names: BTreeSet<&str> = ours
        .properties
        .keys()
        .chain(theirs.properties.keys())
        .map(|name| name.as_str())
        .collect();

    for name in names {
        let key = format!("{}.{name}", ours.class);
        match (
            ours.properties.get(&name.into()),
            theirs.properties.get(&name.into()),
        ) {
            (Some(mine), Some(engine)) if mine == engine => tally.equal += 1,
            (Some(mine), Some(engine)) => record(
                &mut tally.differing,
                key,
                format!("built {}, engine {}", shown(mine), shown(engine)),
            ),
            (None, Some(engine)) => match default(database, ours.class.as_str(), name) {
                Some(expected) if expected == engine => tally.engine_only_default += 1,
                Some(expected) => record(
                    &mut tally.engine_only_changed,
                    key,
                    format!("default {}, engine {}", shown(expected), shown(engine)),
                ),
                None => record(
                    &mut tally.engine_only_unknown,
                    key,
                    format!("engine {}", shown(engine)),
                ),
            },
            (Some(mine), None) => {
                record(&mut tally.built_only, key, format!("built {}", shown(mine)))
            }
            (None, None) => {}
        }
    }
}

fn default<'a>(
    database: &'a ReflectionDatabase<'a>,
    class: &str,
    property: &str,
) -> Option<&'a Variant> {
    database.find_default_property(database.classes.get(class)?, property)
}

fn child<'a>(dom: &'a WeakDom, parent: &Instance, name: &str) -> Option<&'a Instance> {
    parent
        .children()
        .iter()
        .filter_map(|&referent| dom.get_by_ref(referent))
        .find(|instance| instance.name == name)
}

fn record(seen: &mut BTreeMap<String, Seen>, key: String, example: String) {
    let entry = seen.entry(key).or_default();
    entry.count += 1;
    if entry.example.is_empty() {
        entry.example = example;
    }
}

fn total(seen: &BTreeMap<String, Seen>) -> usize {
    seen.values().map(|entry| entry.count).sum()
}

fn list(lines: &mut Vec<String>, seen: &BTreeMap<String, Seen>) {
    for (key, entry) in seen.iter().take(MOST_LISTED) {
        lines.push(format!("    {key}: {} ({})", entry.count, entry.example));
    }
    if seen.len() > MOST_LISTED {
        lines.push(format!("    and {} more", seen.len() - MOST_LISTED));
    }
}

fn shown(value: &Variant) -> String {
    let text = format!("{value:?}");
    if text.chars().count() <= LONGEST_VALUE_SHOWN {
        return text;
    }
    let start: String = text.chars().take(LONGEST_VALUE_SHOWN).collect();
    format!("{start}...")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::InstanceBuilder;

    fn place(transparency: f32) -> WeakDom {
        let part = InstanceBuilder::new("Part")
            .with_name("Part1")
            .with_property("Transparency", transparency);
        let generated = InstanceBuilder::new("Folder")
            .with_name("Generated")
            .with_child(part);
        let workspace = InstanceBuilder::new("Workspace")
            .with_name("Workspace")
            .with_child(generated);
        WeakDom::new(InstanceBuilder::new("DataModel").with_child(workspace))
    }

    fn upload(dom: &WeakDom) -> Vec<u8> {
        let workspace = dom.get_by_ref(dom.root().children()[0]).unwrap();
        let mut bytes = Vec::new();
        rbx_binary::to_writer(&mut bytes, dom, workspace.children()).unwrap();
        bytes
    }

    #[test]
    fn an_upload_equal_to_the_build_has_no_differences() {
        let built = place(0.5);

        let lines = against(&built, "Workspace", &upload(&built));

        assert_eq!(
            lines[0],
            "Workspace.Generated: 2 instances paired, 0 unpaired"
        );
        assert!(lines[1].ends_with(" equal, 0 different"), "{}", lines[1]);
    }

    #[test]
    fn a_property_the_engine_changed_is_listed_with_both_values() {
        let lines = against(&place(0.5), "Workspace", &upload(&place(0.25)));

        assert!(lines[1].ends_with(" equal, 1 different"), "{}", lines[1]);
        assert_eq!(
            lines[2],
            "    Part.Transparency: 1 (built Float32(0.5), engine Float32(0.25))"
        );
    }

    #[test]
    fn a_service_that_was_not_built_says_so() {
        let lines = against(&place(0.5), "Lighting", &upload(&place(0.5)));

        assert_eq!(lines, ["Lighting: nothing was built under that service"]);
    }
}
