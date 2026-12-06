use crate::binary::{self, Packing};
use crate::core::tree::Tree;
use rbx_dom_weak::types::{Attributes, Variant};
use rbx_dom_weak::{InstanceBuilder, WeakDom};

pub const PLACE: &str = "DataModel";

const LAUNCH_KEY: &str = "TetherLaunch";
const HOLDS_THE_LAUNCH_KEY: &str = "ServerStorage";
const ATTRIBUTES: &str = "Attributes";

pub fn built(tree: &Tree) -> Result<Vec<u8>, String> {
    let root = tree.root().ok_or("the project describes no instances")?;
    let instance = tree.instance(root).ok_or("the project's root is missing")?;
    let roots = if instance.class == PLACE {
        instance.children().to_vec()
    } else {
        vec![instance.referent()]
    };
    binary::write(tree.dom(), &roots, Packing::Compressed)
}

pub fn built_to_launch(tree: &Tree, key: &str) -> Result<Vec<u8>, String> {
    let root = tree.root().ok_or("the project describes no instances")?;
    let instance = tree.instance(root).ok_or("the project's root is missing")?;
    let mut place = WeakDom::new(InstanceBuilder::new(PLACE));
    let mut services = tree
        .dom()
        .clone_multiple_into_external(instance.children(), &mut place);
    let holder = services.iter().copied().find(|&service| {
        place
            .get_by_ref(service)
            .is_some_and(|service| service.class == HOLDS_THE_LAUNCH_KEY)
    });
    let holder = holder.unwrap_or_else(|| {
        let added = place.insert(place.root_ref(), InstanceBuilder::new(HOLDS_THE_LAUNCH_KEY));
        services.push(added);
        added
    });
    let holder = place
        .get_by_ref_mut(holder)
        .ok_or("the launch key has nowhere to go")?;
    let mut attributes = match holder.properties.remove(&ATTRIBUTES.into()) {
        Some(Variant::Attributes(attributes)) => attributes,
        _ => Attributes::new(),
    };
    attributes.insert(LAUNCH_KEY.to_string(), Variant::String(key.to_string()));
    holder
        .properties
        .insert(ATTRIBUTES.into(), Variant::Attributes(attributes));
    binary::write(&place, &services, Packing::Compressed)
}

pub fn ending(tree: &Tree) -> &'static str {
    let is_a_place = tree
        .root()
        .and_then(|root| tree.instance(root))
        .is_some_and(|root| root.class == PLACE);
    if is_a_place { "rbxl" } else { "rbxm" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tree::tests::grown;

    #[test]
    fn a_place_built_to_launch_carries_its_key_on_server_storage() {
        let with_storage = grown(
            InstanceBuilder::new("DataModel")
                .with_child(InstanceBuilder::new("ServerStorage").with_property(
                    "Attributes",
                    Attributes::new().with("Kept", Variant::Bool(true)),
                ))
                .with_child(InstanceBuilder::new("Workspace")),
        );
        let without =
            grown(InstanceBuilder::new("DataModel").with_child(InstanceBuilder::new("Workspace")));

        for (tree, services) in [(with_storage, 2), (without, 2)] {
            let place = binary::read(&built_to_launch(&tree, "abc").unwrap())
                .unwrap()
                .dom;
            let children = place.root().children();
            assert_eq!(children.len(), services);
            let storage = children
                .iter()
                .map(|&child| place.get_by_ref(child).unwrap())
                .find(|child| child.class == "ServerStorage")
                .unwrap();
            let Some(Variant::Attributes(attributes)) =
                storage.properties.get(&"Attributes".into())
            else {
                panic!("no attributes");
            };
            assert_eq!(
                attributes.get("TetherLaunch"),
                Some(&Variant::String("abc".to_string()))
            );
        }
    }

    #[test]
    fn a_place_holds_the_services_and_not_the_data_model() {
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_child(InstanceBuilder::new("Workspace"))
                .with_child(
                    InstanceBuilder::new("ReplicatedStorage")
                        .with_child(InstanceBuilder::new("ModuleScript")),
                ),
        );

        let read = binary::read(&built(&tree).unwrap()).unwrap();

        let classes: Vec<&str> = read
            .dom
            .root()
            .children()
            .iter()
            .map(|&child| read.dom.get_by_ref(child).unwrap().class.as_str())
            .collect();
        assert_eq!(classes, ["Workspace", "ReplicatedStorage"]);
        assert_eq!(ending(&tree), "rbxl");
    }

    #[test]
    fn a_project_rooted_anywhere_else_builds_as_a_model() {
        let tree = grown(InstanceBuilder::new("Folder").with_name("Library"));

        let read = binary::read(&built(&tree).unwrap()).unwrap();

        let root = read.dom.get_by_ref(read.dom.root().children()[0]).unwrap();
        assert_eq!(root.name, "Library");
        assert_eq!(ending(&tree), "rbxm");
    }

    #[test]
    fn an_empty_tree_has_nothing_to_build() {
        assert_eq!(
            built(&Tree::new()),
            Err("the project describes no instances".to_string())
        );
    }
}
