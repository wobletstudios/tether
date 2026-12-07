use crate::binary::{self, Lost, Packing};
use crate::files::names;
use rbx_dom_weak::types::Ref;
use rbx_dom_weak::{Instance, InstanceBuilder, Ustr, WeakDom};
use std::collections::HashMap;

pub const ENDING: &str = ".rbxm";

pub struct Model {
    pub root: InstanceBuilder,
    pub class: Ustr,
    pub unknown: Vec<(Ref, Vec<Ustr>)>,
    pub lost: Vec<Lost>,
}

pub fn read(bytes: &[u8], stem: &str) -> Result<Model, String> {
    let read = binary::read(bytes)?;
    let (holder, mut instances) = read.dom.into_raw();
    let roots = instances
        .get(&holder)
        .map(|holder| holder.children().to_vec())
        .unwrap_or_default();
    let &[root] = roots.as_slice() else {
        return Err(format!(
            "holds {} top-level instances; a model file holds one",
            roots.len()
        ));
    };
    let stored = instances.get(&root).ok_or("the file's root is missing")?;
    let class = stored.class;
    let stored_name_fits = names::stem(&stored.name) == names::unnumbered(stem);

    let mut unreadable: HashMap<Ustr, Vec<Ustr>> = HashMap::new();
    for lost in &read.lost {
        unreadable
            .entry(lost.class.as_str().into())
            .or_default()
            .push(lost.property.as_str().into());
    }
    let mut unknown = Vec::new();
    let root = built(&mut instances, root, &unreadable, &mut unknown)
        .ok_or("the file's root is missing")?;
    Ok(Model {
        root: if stored_name_fits {
            root
        } else {
            root.with_name(stem)
        },
        class,
        unknown,
        lost: read.lost,
    })
}

pub fn written(dom: &WeakDom, root: Ref) -> Result<Vec<u8>, String> {
    binary::write(dom, &[root], Packing::Compressed)
}

fn built<Hasher: std::hash::BuildHasher>(
    instances: &mut HashMap<Ref, Instance, Hasher>,
    referent: Ref,
    unreadable: &HashMap<Ustr, Vec<Ustr>>,
    unknown: &mut Vec<(Ref, Vec<Ustr>)>,
) -> Option<InstanceBuilder> {
    let instance = instances.remove(&referent)?;
    let children = instance.children().to_vec();
    if let Some(properties) = unreadable.get(&instance.class) {
        unknown.push((referent, properties.clone()));
    }
    let mut builder = InstanceBuilder::new(instance.class)
        .with_referent(referent)
        .with_name(instance.name)
        .with_properties(instance.properties);
    for child in children {
        builder.add_child(built(instances, child, unreadable, unknown)?);
    }
    Some(builder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::tests::retyped;
    use rbx_dom_weak::types::Variant;

    fn house() -> WeakDom {
        let door = InstanceBuilder::new("Part").with_name("Door");
        let pointed = door.referent();
        WeakDom::new(
            InstanceBuilder::new("Model")
                .with_name("House")
                .with_property("PrimaryPart", pointed)
                .with_child(door.with_property("Locked", true))
                .with_child(InstanceBuilder::new("Part").with_name("Roof")),
        )
    }

    fn bytes(dom: &WeakDom) -> Vec<u8> {
        written(dom, dom.root_ref()).unwrap()
    }

    #[test]
    fn a_model_reads_back_with_its_children_in_order_and_its_refs_intact() {
        let model = read(&bytes(&house()), "House").unwrap();

        let dom = WeakDom::new(model.root);
        let names: Vec<&str> = dom
            .root()
            .children()
            .iter()
            .map(|&child| dom.get_by_ref(child).unwrap().name.as_str())
            .collect();
        assert_eq!(dom.root().name, "House");
        assert_eq!(names, ["Door", "Roof"]);
        assert_eq!(
            dom.root().properties[&Ustr::from("PrimaryPart")],
            Variant::Ref(dom.root().children()[0])
        );
        assert!(model.unknown.is_empty());
    }

    #[test]
    fn a_renamed_file_renames_its_instance() {
        let model = read(&bytes(&house()), "Cottage").unwrap();

        assert_eq!(WeakDom::new(model.root).root().name, "Cottage");
    }

    #[test]
    fn a_stem_that_only_stands_in_for_the_name_keeps_the_stored_name() {
        let dom = WeakDom::new(InstanceBuilder::new("Model").with_name("a/b"));

        let escaped = read(&bytes(&dom), "a_b").unwrap();
        let numbered = read(&bytes(&dom), "a_b.__2").unwrap();

        assert_eq!(WeakDom::new(escaped.root).root().name, "a/b");
        assert_eq!(WeakDom::new(numbered.root).root().name, "a/b");
    }

    #[test]
    fn a_file_with_two_top_level_instances_is_refused() {
        let dom = house();
        let two = binary::write(&dom, dom.root().children(), Packing::Plain).unwrap();

        assert_eq!(
            read(&two, "House").err(),
            Some("holds 2 top-level instances; a model file holds one".to_string())
        );
    }

    #[test]
    fn what_could_not_be_read_is_marked_on_each_instance_of_that_class() {
        let dom = house();
        let plain = binary::write(&dom, &[dom.root_ref()], Packing::Plain).unwrap();

        let model = read(&retyped(&plain, "Part", "Locked", 0x7f), "House").unwrap();

        assert_eq!(model.unknown.len(), 2);
        assert!(
            model
                .unknown
                .iter()
                .all(|(_, properties)| properties == &[Ustr::from("Locked")])
        );
        assert_eq!(model.lost.len(), 1);
    }
}
