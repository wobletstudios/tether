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

#[derive(Debug, Clone, PartialEq)]
pub struct Unresolved {
    pub node: Ref,
    pub property: String,
    pub holders: usize,
}

pub struct Resolved {
    pub links: Vec<Link>,
    pub unresolved: Vec<Unresolved>,
}

struct Named {
    node: Ref,
    property: String,
    id: String,
}

struct Pointing {
    node: Ref,
    property: String,
    holders: usize,
    target: Option<Ref>,
}

pub fn resolved(dom: &mut WeakDom, elsewhere: &dyn Fn(&str) -> Option<Ref>) -> Resolved {
    let mut links: Vec<Link> = Vec::new();
    let mut named: Vec<Named> = Vec::new();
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
                named.push(Named {
                    node: instance.referent(),
                    property: property.to_string(),
                    id,
                });
            }
        }
    }

    let mut holding: HashMap<&str, Vec<Ref>> = HashMap::new();
    for link in &links {
        holding.entry(link.id.as_str()).or_default().push(link.node);
    }
    let pointing: Vec<Pointing> = named
        .into_iter()
        .map(|named| {
            let nearest = holding
                .get(named.id.as_str())
                .map(|holders| nearest(dom, named.node, holders))
                .unwrap_or_default();
            Pointing {
                node: named.node,
                property: named.property,
                holders: nearest.len(),
                target: match nearest.as_slice() {
                    [] => elsewhere(&named.id),
                    [only] => Some(*only),
                    _ => None,
                },
            }
        })
        .collect();

    let mut unresolved: Vec<Unresolved> = Vec::new();
    for pointing in pointing {
        let (Some(target), Some(instance)) = (pointing.target, dom.get_by_ref_mut(pointing.node))
        else {
            unresolved.push(Unresolved {
                node: pointing.node,
                property: pointing.property,
                holders: pointing.holders,
            });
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
    Resolved { links, unresolved }
}

fn nearest(dom: &WeakDom, from: Ref, holders: &[Ref]) -> Vec<Ref> {
    if holders.len() < 2 {
        return holders.to_vec();
    }
    let upward = |from: Ref| {
        std::iter::successors(Some(from), |&at| {
            dom.get_by_ref(at)
                .map(Instance::parent)
                .filter(Ref::is_some)
        })
    };
    upward(from)
        .map(|ancestor| -> Vec<Ref> {
            holders
                .iter()
                .copied()
                .filter(|&holder| upward(holder).any(|at| at == ancestor))
                .collect()
        })
        .find(|within| !within.is_empty())
        .unwrap_or_default()
}

pub fn mark(instance: &mut Instance, id: &str) {
    with_attribute(instance, ID.to_string(), id);
}

pub fn point(instance: &mut Instance, property: Ustr, id: &str) {
    instance.properties.remove(&property);
    with_attribute(instance, format!("{TARGET}{property}"), id);
}

pub fn unpoint(instance: &mut Instance, property: &str) {
    without_attribute(instance, &format!("{TARGET}{property}"));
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

        let links = resolved(&mut dom, &|_| None).links;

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

    fn car(wheels: &[Ref]) -> InstanceBuilder {
        wheels.iter().fold(
            InstanceBuilder::new("Model")
                .with_name("Car")
                .with_property(
                    "Attributes",
                    attributes(&[("Rojo_Target_PrimaryPart", "w1")]),
                ),
            |car, &wheel| {
                car.with_child(
                    InstanceBuilder::new("Part")
                        .with_name("Wheel")
                        .with_referent(wheel)
                        .with_property("Attributes", attributes(&[("Rojo_Id", "w1")])),
                )
            },
        )
    }

    #[test]
    fn an_id_two_copies_share_leads_each_pointer_to_the_holder_nearest_it() {
        let (first, second) = (Ref::new(), Ref::new());
        let (original, copy) = (car(&[first]), car(&[second]));
        let (original_car, copied_car) = (original.referent(), copy.referent());
        let mut dom = WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_child(original)
                .with_child(copy),
        );

        let resolved = resolved(&mut dom, &|_| None);

        let primary_part = |car: Ref| {
            dom.get_by_ref(car)
                .unwrap()
                .properties
                .get(&"PrimaryPart".into())
                .cloned()
        };
        assert_eq!(primary_part(original_car), Some(Variant::Ref(first)));
        assert_eq!(primary_part(copied_car), Some(Variant::Ref(second)));
        assert_eq!(resolved.unresolved, []);
    }

    #[test]
    fn an_id_two_equally_near_instances_share_is_left_unresolved() {
        let mut dom = WeakDom::new(car(&[Ref::new(), Ref::new()]));
        let pointing = dom.root_ref();

        let resolved = resolved(&mut dom, &|_| Some(Ref::new()));

        assert_eq!(dom.root().properties.get(&"PrimaryPart".into()), None);
        assert_eq!(
            resolved.unresolved,
            [Unresolved {
                node: pointing,
                property: "PrimaryPart".to_string(),
                holders: 2,
            }]
        );
        assert_eq!(
            dom.root().properties.get(&"Attributes".into()),
            Some(&Variant::Attributes(attributes(&[(
                "Rojo_Target_PrimaryPart",
                "w1"
            )])))
        );
    }

    #[test]
    fn unpointing_takes_the_attribute_of_a_link_that_leads_nowhere() {
        let mut dom = WeakDom::new(
            InstanceBuilder::new("ObjectValue")
                .with_property("Attributes", attributes(&[("Rojo_Target_Value", "gone")])),
        );
        let root = dom.root_ref();

        let unresolved = resolved(&mut dom, &|_| None).unresolved;
        unpoint(dom.get_by_ref_mut(root).unwrap(), &unresolved[0].property);

        assert_eq!(unresolved[0].holders, 0);
        assert_eq!(dom.root().properties.get(&"Attributes".into()), None);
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
