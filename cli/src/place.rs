use crate::binary::{self, Packing};
use crate::core::compare::{Anchored, Pair};
use crate::core::tree::{Fragment, Id, Tree};
use crate::reflection;
use crate::server::join::anchors;
use crate::wire::Step;
use rbx_dom_weak::types::{Attributes, Ref, Variant};
use rbx_dom_weak::{Instance, InstanceBuilder, WeakDom};

pub const PLACE: &str = "DataModel";

const LAUNCH_KEY: &str = "TetherLaunch";
const LAUNCH_PORT: &str = "TetherLaunchPort";
const HOLDS_THE_LAUNCH_KEY: &str = "ServerStorage";
const ATTRIBUTES: &str = "Attributes";
const ARCHIVABLE: &str = "Archivable";
const WORKSPACE: &str = "Workspace";
const CURRENT_CAMERA: &str = "CurrentCamera";
const CLASSES_NEVER_SYNCED_LUAU_LEAVES_OUT: [&str; 4] = [
    reflection::TERRAIN,
    "StarterPlayerScripts",
    "StarterCharacterScripts",
    "TouchTransmitter",
];

pub struct Walk {
    pub anchored: Vec<Anchored>,
    pub bound: Vec<Pair>,
    pub absent: Vec<Id>,
}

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

pub fn built_to_launch(tree: &Tree, key: &str, port: u16) -> Result<Vec<u8>, String> {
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
    attributes.insert(LAUNCH_PORT.to_string(), Variant::Float64(f64::from(port)));
    holder
        .properties
        .insert(ATTRIBUTES.into(), Variant::Attributes(attributes));
    binary::write(&place, &services, Packing::Compressed)
}

pub fn walk(tree: &Tree, place: &mut Fragment) -> Walk {
    let camera = current_camera(&place.dom);
    let mut walk = Walk {
        anchored: Vec::new(),
        bound: Vec::new(),
        absent: Vec::new(),
    };
    for anchor in anchors(tree) {
        let Some(found) = resolved(&place.dom, &anchor.path) else {
            walk.absent.push(anchor.id);
            continue;
        };
        walk.bound.push(Pair {
            id: anchor.id,
            node: found,
        });
        let is_the_place = found == place.dom.root_ref();
        let Some(instance) = place.dom.get_by_ref(found) else {
            continue;
        };
        let roots: Vec<Ref> = instance
            .children()
            .iter()
            .copied()
            .filter(|&child| {
                let Some(child_instance) = place.dom.get_by_ref(child) else {
                    return false;
                };
                let is_a_service = is_the_place && reflection::is_service(&child_instance.class);
                let is_unnamed = anchor.open && !anchor.names.contains(&child_instance.name);
                let is_synced_terrain =
                    anchor.terrain && child_instance.class == reflection::TERRAIN;
                !is_a_service
                    && !is_unnamed
                    && (is_synced_terrain || !is_never_synced(&place.dom, child, camera))
            })
            .collect();
        for &root in &roots {
            prune(place, root, camera);
        }
        walk.anchored.push(Anchored {
            id: anchor.id,
            roots,
        });
    }
    walk
}

fn resolved(dom: &WeakDom, path: &[Step]) -> Option<Ref> {
    let mut at = dom.root_ref();
    for step in path {
        let children = dom.get_by_ref(at)?.children();
        let with = |matches: &dyn Fn(&Instance) -> bool| {
            children
                .iter()
                .copied()
                .find(|&child| dom.get_by_ref(child).is_some_and(matches))
        };
        at = with(&|child| child.class == step.class.as_str())
            .or_else(|| with(&|child| child.name == step.name))?;
    }
    Some(at)
}

fn prune(place: &mut Fragment, root: Ref, camera: Option<Ref>) {
    let mut waiting = vec![root];
    while let Some(next) = waiting.pop() {
        let Some(instance) = place.dom.get_by_ref(next) else {
            continue;
        };
        for child in instance.children().to_vec() {
            if is_never_synced(&place.dom, child, camera) {
                place.dom.destroy(child);
            } else {
                waiting.push(child);
            }
        }
    }
}

fn is_never_synced(dom: &WeakDom, referent: Ref, camera: Option<Ref>) -> bool {
    let Some(instance) = dom.get_by_ref(referent) else {
        return true;
    };
    let is_archivable = instance.properties.get(&ARCHIVABLE.into()) != Some(&Variant::Bool(false));
    !is_archivable
        || CLASSES_NEVER_SYNCED_LUAU_LEAVES_OUT.contains(&instance.class.as_str())
        || camera == Some(referent)
}

fn current_camera(dom: &WeakDom) -> Option<Ref> {
    dom.root().children().iter().find_map(|&child| {
        let instance = dom.get_by_ref(child)?;
        if instance.class != WORKSPACE {
            return None;
        }
        match instance.properties.get(&CURRENT_CAMERA.into()) {
            Some(Variant::Ref(camera)) if camera.is_some() => Some(*camera),
            _ => None,
        }
    })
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
    use crate::core::tree::tests::{grown, named};
    use crate::core::tree::{Patch, Updated};

    #[test]
    fn a_place_built_to_launch_carries_its_key_and_port_on_server_storage() {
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
            let place = binary::read(&built_to_launch(&tree, "abc", 34901).unwrap())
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
            assert_eq!(
                attributes.get("TetherLaunchPort"),
                Some(&Variant::Float64(34901.0))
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
    fn a_place_file_is_walked_the_way_the_plugin_walks_studio() {
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(InstanceBuilder::new("Workspace"))
                .with_child(InstanceBuilder::new("ReplicatedStorage")),
        );
        let camera = InstanceBuilder::new("Camera");
        let camera_ref = camera.referent();
        let mut place = Fragment::holding(WeakDom::new(
            InstanceBuilder::new("DataModel")
                .with_child(
                    InstanceBuilder::new("Workspace")
                        .with_property("CurrentCamera", Variant::Ref(camera_ref))
                        .with_child(camera)
                        .with_child(InstanceBuilder::new("Terrain"))
                        .with_child(
                            InstanceBuilder::new("Model")
                                .with_name("Car")
                                .with_child(InstanceBuilder::new("Part").with_name("Wheel"))
                                .with_child(
                                    InstanceBuilder::new("Part")
                                        .with_name("Ghost")
                                        .with_property("Archivable", false),
                                ),
                        ),
                )
                .with_child(InstanceBuilder::new("Lighting")),
        ));

        let walk = walk(&tree, &mut place);

        let workspace = named(&tree, "game.Workspace");
        let storage = named(&tree, "game.ReplicatedStorage");
        let roots_of = |id: Id| {
            walk.anchored
                .iter()
                .find(|anchored| anchored.id == id)
                .map(|anchored| {
                    anchored
                        .roots
                        .iter()
                        .map(|&root| place.dom.get_by_ref(root).unwrap().name.clone())
                        .collect::<Vec<String>>()
                })
        };
        assert_eq!(roots_of(tree.root().unwrap()), Some(vec![]));
        assert_eq!(roots_of(workspace), Some(vec!["Car".to_string()]));
        assert_eq!(walk.absent, [storage]);
        let car = walk.anchored[1].roots[0];
        let kept: Vec<&str> = place
            .dom
            .get_by_ref(car)
            .unwrap()
            .children()
            .iter()
            .map(|&child| place.dom.get_by_ref(child).unwrap().name.as_str())
            .collect();
        assert_eq!(kept, ["Wheel"]);
    }

    #[test]
    fn a_terrain_is_walked_only_when_the_project_names_one() {
        let workspace_roots = |tree: &Tree| -> Vec<String> {
            let mut place =
                Fragment::holding(WeakDom::new(InstanceBuilder::new("DataModel").with_child(
                    InstanceBuilder::new("Workspace").with_child(InstanceBuilder::new("Terrain")),
                )));
            let walk = walk(tree, &mut place);
            let workspace = named(tree, "game.Workspace");
            let anchored = walk
                .anchored
                .iter()
                .find(|anchored| anchored.id == workspace)
                .unwrap();
            anchored
                .roots
                .iter()
                .map(|&root| place.dom.get_by_ref(root).unwrap().class.to_string())
                .collect()
        };
        let without = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(InstanceBuilder::new("Workspace")),
        );
        let with = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    InstanceBuilder::new("Workspace").with_child(InstanceBuilder::new("Terrain")),
                ),
        );

        assert_eq!(workspace_roots(&without), Vec::<String>::new());
        assert_eq!(workspace_roots(&with), ["Terrain"]);
    }

    #[test]
    fn an_open_node_walks_only_the_children_the_tree_names() {
        let mut tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    InstanceBuilder::new("ServerStorage")
                        .with_child(InstanceBuilder::new("Folder").with_name("Kept")),
                ),
        );
        let storage = named(&tree, "game.ServerStorage");
        tree.apply(
            Patch {
                updated: vec![Updated {
                    open: Some(true),
                    ..Updated::of(storage)
                }],
                ..Patch::default()
            },
            &mut Fragment::empty(),
        );
        let mut place = Fragment::holding(WeakDom::new(
            InstanceBuilder::new("DataModel").with_child(
                InstanceBuilder::new("ServerStorage")
                    .with_child(InstanceBuilder::new("Folder").with_name("Kept"))
                    .with_child(InstanceBuilder::new("Folder").with_name("Theirs")),
            ),
        ));

        let walk = walk(&tree, &mut place);

        let storage_roots = &walk
            .anchored
            .iter()
            .find(|anchored| anchored.id == storage)
            .unwrap()
            .roots;
        assert_eq!(storage_roots.len(), 1);
        assert_eq!(place.dom.get_by_ref(storage_roots[0]).unwrap().name, "Kept");
    }

    #[test]
    fn an_empty_tree_has_nothing_to_build() {
        assert_eq!(
            built(&Tree::new()),
            Err("the project describes no instances".to_string())
        );
    }
}
