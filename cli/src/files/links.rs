use rbx_dom_weak::types::{Attributes, Ref, Variant};
use rbx_dom_weak::{Instance, Ustr, WeakDom};
use std::collections::HashMap;

pub const ID: &str = "Rojo_Id";
pub const TARGET: &str = "Rojo_Target_";

const ATTRIBUTES: &str = "Attributes";

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub node: Ref,
    pub id: String,
}

struct Pointing {
    node: Ref,
    property: String,
    target: Option<Ref>,
}

pub fn resolved(dom: &mut WeakDom, elsewhere: &dyn Fn(&str) -> Option<Ref>) -> Vec<Link> {
    let mut links: Vec<Link> = Vec::new();
    let mut named: Vec<(Ref, String, String)> = Vec::new();
    for instance in dom.descendants() {
        let Some(Variant::Attributes(attributes)) = instance.properties.get(&ATTRIBUTES.into())
        else {
            continue;
        };
        if let Some(id) = attributes.get(ID).and_then(text) {
            links.push(Link {
                node: instance.referent(),
                id,
            });
        }
        for (name, value) in attributes.iter() {
            if let Some(property) = name.strip_prefix(TARGET)
                && let Some(id) = text(value)
            {
                named.push((instance.referent(), property.to_string(), id));
            }
        }
    }

    let here: HashMap<&str, Ref> = links
        .iter()
        .map(|link| (link.id.as_str(), link.node))
        .collect();
    let pointing: Vec<Pointing> = named
        .into_iter()
        .map(|(node, property, id)| Pointing {
            node,
            target: here.get(id.as_str()).copied().or_else(|| elsewhere(&id)),
            property,
        })
        .collect();

    for pointing in pointing {
        let (Some(target), Some(instance)) = (pointing.target, dom.get_by_ref_mut(pointing.node))
        else {
            continue;
        };
        instance
            .properties
            .insert(pointing.property.as_str().into(), Variant::Ref(target));
        without_attribute(instance, &format!("{TARGET}{}", pointing.property));
    }
    for link in &links {
        if let Some(instance) = dom.get_by_ref_mut(link.node) {
            without_attribute(instance, ID);
        }
    }
    links
}

pub fn mark(instance: &mut Instance, id: &str) {
    with_attribute(instance, ID.to_string(), id);
}

pub fn point(instance: &mut Instance, property: Ustr, id: &str) {
    instance.properties.remove(&property);
    with_attribute(instance, format!("{TARGET}{property}"), id);
}

pub fn marked(attributes: Option<&Variant>, id: &str) -> Variant {
    let mut attributes = match attributes {
        Some(Variant::Attributes(attributes)) => attributes.clone(),
        _ => Attributes::new(),
    };
    attributes.insert(ID.to_string(), Variant::String(id.to_string()));
    Variant::Attributes(attributes)
}

fn with_attribute(instance: &mut Instance, name: String, id: &str) {
    let key: Ustr = ATTRIBUTES.into();
    let mut attributes = match instance.properties.remove(&key) {
        Some(Variant::Attributes(attributes)) => attributes,
        _ => Attributes::new(),
    };
    attributes.insert(name, Variant::String(id.to_string()));
    instance
        .properties
        .insert(key, Variant::Attributes(attributes));
}

fn without_attribute(instance: &mut Instance, name: &str) {
    let key: Ustr = ATTRIBUTES.into();
    let Some(Variant::Attributes(attributes)) = instance.properties.get_mut(&key) else {
        return;
    };
    attributes.remove(name);
    if attributes.is_empty() {
        instance.properties.remove(&key);
    }
}

fn text(value: &Variant) -> Option<String> {
    match value {
        Variant::String(text) => Some(text.clone()),
        Variant::BinaryString(bytes) => {
            String::from_utf8(AsRef::<[u8]>::as_ref(bytes).to_vec()).ok()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::InstanceBuilder;

    fn attributes(pairs: &[(&str, &str)]) -> Attributes {
        pairs
            .iter()
            .fold(Attributes::new(), |attributes, (name, value)| {
                attributes.with(*name, Variant::String(value.to_string()))
            })
    }

    #[test]
    fn link_attributes_become_references_and_leave_the_instances() {
        let wheel = InstanceBuilder::new("Part")
            .with_name("Wheel")
            .with_property(
                "Attributes",
                attributes(&[("Rojo_Id", "w1"), ("Kept", "yes")]),
            );
        let pointed = wheel.referent();
        let mut dom = WeakDom::new(
            InstanceBuilder::new("Model")
                .with_property(
                    "Attributes",
                    attributes(&[("Rojo_Target_PrimaryPart", "w1")]),
                )
                .with_child(wheel),
        );

        let links = resolved(&mut dom, &|_| None);

        assert_eq!(
            links,
            [Link {
                node: pointed,
                id: "w1".to_string()
            }]
        );
        let root = dom.root();
        assert_eq!(
            root.properties.get(&"PrimaryPart".into()),
            Some(&Variant::Ref(pointed))
        );
        assert_eq!(root.properties.get(&"Attributes".into()), None);
        assert_eq!(
            dom.get_by_ref(pointed)
                .unwrap()
                .properties
                .get(&"Attributes".into()),
            Some(&Variant::Attributes(attributes(&[("Kept", "yes")])))
        );
    }

    #[test]
    fn a_link_to_an_instance_read_earlier_is_found_elsewhere() {
        let known = Ref::new();
        let mut dom = WeakDom::new(
            InstanceBuilder::new("ObjectValue")
                .with_property("Attributes", attributes(&[("Rojo_Target_Value", "far")])),
        );

        resolved(&mut dom, &|id| (id == "far").then_some(known));

        assert_eq!(
            dom.root().properties.get(&"Value".into()),
            Some(&Variant::Ref(known))
        );
    }

    #[test]
    fn a_link_that_leads_nowhere_stays_as_its_attribute() {
        let mut dom = WeakDom::new(
            InstanceBuilder::new("ObjectValue")
                .with_property("Attributes", attributes(&[("Rojo_Target_Value", "gone")])),
        );

        resolved(&mut dom, &|_| None);

        assert_eq!(dom.root().properties.get(&"Value".into()), None);
        assert_eq!(
            dom.root().properties.get(&"Attributes".into()),
            Some(&Variant::Attributes(attributes(&[(
                "Rojo_Target_Value",
                "gone"
            )])))
        );
    }

    #[test]
    fn marking_and_pointing_write_the_attributes_reading_resolves() {
        let wheel = InstanceBuilder::new("Part").with_name("Wheel");
        let pointed = wheel.referent();
        let mut dom = WeakDom::new(
            InstanceBuilder::new("Model")
                .with_property("PrimaryPart", pointed)
                .with_child(wheel),
        );
        let root = dom.root_ref();

        point(
            dom.get_by_ref_mut(root).unwrap(),
            "PrimaryPart".into(),
            "w1",
        );
        mark(dom.get_by_ref_mut(pointed).unwrap(), "w1");

        assert_eq!(dom.root().properties.get(&"PrimaryPart".into()), None);
        resolved(&mut dom, &|_| None);
        assert_eq!(
            dom.root().properties.get(&"PrimaryPart".into()),
            Some(&Variant::Ref(pointed))
        );
    }
}
