//! Writes what a Studio window is sent: the tree's changes as one patch frame, with the instances
//! it adds serialized in segments and every property a plugin cannot set carried on a copy.

use crate::binary::{self, Packing};
use crate::core::journal::Revision;
use crate::core::texture_pack;
use crate::core::tree::{Applied, Id, Tree};
use crate::reflection;
use crate::server::segments;
use crate::wire::{self, ToPlugin};
use rbx_dom_weak::types::{Ref, Variant};
use rbx_dom_weak::{InstanceBuilder, Ustr, WeakDom};
use std::collections::{HashMap, HashSet};

const SOURCE: &str = "Source";
const TAGS: &str = "Tags";
const ATTRIBUTES: &str = "Attributes";
const HOLDER_CLASS: &str = "Folder";

/// What a window is to be sent: instances by their ids in the tree, which `patch` reads as the
/// tree holds them when it writes the frame.
#[derive(Default)]
pub struct Sent {
    pub added: Vec<Id>,
    pub removed: Vec<Id>,
    pub destroyed: Vec<i64>,
    pub moved: Vec<(Id, Id)>,
    pub updated: Vec<SentUpdate>,
}

pub struct SentUpdate {
    pub id: Id,
    pub renamed: bool,
    pub properties: Vec<Ustr>,
}

impl Sent {
    /// What a window is sent of a change the tree took.
    pub fn of(applied: &Applied) -> Sent {
        Sent {
            added: applied.added.clone(),
            removed: applied.removed.iter().map(|removed| removed.id).collect(),
            destroyed: Vec::new(),
            moved: applied
                .moved
                .iter()
                .map(|moved| (moved.id, moved.to))
                .collect(),
            updated: applied
                .updated
                .iter()
                .map(|changed| SentUpdate {
                    id: changed.id,
                    renamed: changed.renamed_from.is_some(),
                    properties: changed.properties.clone(),
                })
                .collect(),
        }
    }
}

/// Writes the patch frame that sends `sent` at `revision`, or nothing when there is nothing to
/// send. A changed texture pack is not sent by itself, since only Studio makes them.
pub fn patch(sent: &Sent, revision: Revision, tree: &Tree) -> Option<Vec<u8>> {
    let mut patch = wire::Patch {
        revision,
        removed: sent
            .removed
            .iter()
            .map(|&id| id as i64)
            .chain(sent.destroyed.iter().copied())
            .collect(),
        moved: sent
            .moved
            .iter()
            .copied()
            .filter(|&(id, to)| tree.holds(id) && tree.holds(to))
            .collect(),
        ..wire::Patch::default()
    };

    let added: Vec<Id> = sent
        .added
        .iter()
        .copied()
        .filter(|&id| tree.instance(id).is_some())
        .collect();
    let cut = segments::cut(tree, &added, segments::MOST_INSTANCES);
    let mut refs: Vec<(Id, String, Id)> = Vec::new();
    let mut within: HashSet<Id> = HashSet::new();
    let mut whole_in: HashMap<Id, usize> = HashMap::new();
    let mut delivered: Vec<i64> = Vec::new();
    for (segment, pieces) in cut.iter().enumerate() {
        for piece in pieces {
            let ids = if piece.alone {
                vec![piece.id]
            } else {
                tree.subtree(piece.id)
            };
            if !piece.alone {
                whole_in.extend(ids.iter().map(|&id| (id, segment)));
            }
            within.extend(&ids);
            patch.delivery.pieces.push(wire::Placed {
                at: delivered.len(),
                under: tree.parent(piece.id).unwrap_or_default() as wire::Address,
            });
            delivered.extend(ids.iter().map(|&id| id as i64));
        }
    }
    for &id in &within {
        let Some(instance) = tree.instance(id) else {
            continue;
        };
        for (property, value) in &instance.properties {
            if let Variant::Ref(target) = value
                && let Some(target) = tree.id_of(*target)
                && !whole_in
                    .get(&id)
                    .is_some_and(|segment| whole_in.get(&target) == Some(segment))
            {
                refs.push((id, property.to_string(), target));
            }
        }
    }
    refs.sort();

    let mut parts: Vec<Part> = cut.iter().map(|pieces| part_of(tree, pieces)).collect();
    let mut carriers = Part::new();

    for update in &sent.updated {
        let Some(instance) = tree.instance(update.id) else {
            continue;
        };
        if within.contains(&update.id) {
            continue;
        }
        let class = instance.class.as_str();
        let properties: Vec<Ustr> = update
            .properties
            .iter()
            .copied()
            .filter(|property| !texture_pack::is_one(class, property))
            .collect();
        if properties.is_empty() && !update.renamed {
            continue;
        }
        let mut out = wire::UpdatedOut {
            id: update.id,
            name: update.renamed.then(|| instance.name.clone()),
            ..wire::UpdatedOut::default()
        };
        for property in properties {
            let value = instance
                .properties
                .get(&property)
                .or_else(|| reflection::default_of(class, &property));
            let Some(value) = value else {
                continue;
            };
            let known = reflection::property(class, &property).is_some();
            match value {
                Variant::String(text) if property == SOURCE && reflection::is_script(class) => {
                    out.source = Some(text.clone());
                }
                Variant::Tags(tags) if property == TAGS => {
                    out.tags = Some(tags.iter().map(str::to_string).collect());
                }
                Variant::Attributes(attributes)
                    if property == ATTRIBUTES
                        && !reflection::is_fixed_in_place(class)
                        && !attributes
                            .iter()
                            .all(|(_, value)| wire::is_tagged_plainly(value)) =>
                {
                    out.carried.push(property.to_string());
                }
                Variant::Attributes(attributes) if property == ATTRIBUTES => {
                    out.attributes = Some(
                        attributes
                            .iter()
                            .filter(|(_, value)| wire::is_tagged_plainly(value))
                            .filter_map(|(name, value)| {
                                Some((name.clone(), serde_json::to_value(value).ok()?))
                            })
                            .collect(),
                    );
                }
                Variant::Ref(target) => {
                    let target = tree.id_of(*target).unwrap_or_default();
                    refs.push((update.id, property.to_string(), target));
                }
                _ if known
                    && !reflection::plugin_can_write(class, &property)
                    && !reflection::is_fixed_in_place(class) =>
                {
                    out.replace = true;
                }
                value if wire::is_tagged_plainly(value) => {
                    if let Ok(tagged) = serde_json::to_value(value) {
                        out.values.insert(property.to_string(), tagged);
                    }
                }
                _ if !reflection::is_fixed_in_place(class) => {
                    out.carried.push(property.to_string());
                }
                _ => {}
            }
        }

        if out.replace || !out.carried.is_empty() {
            let copy = InstanceBuilder::new(instance.class)
                .with_name(instance.name.as_str())
                .with_properties(
                    instance
                        .properties
                        .iter()
                        .filter(|(_, value)| !matches!(value, Variant::Ref(_)))
                        .map(|(name, value)| (*name, value.clone())),
                );
            let holder = carriers.dom.root_ref();
            out.carrier = Some(delivered.len());
            patch.delivery.pieces.push(wire::Placed {
                at: delivered.len(),
                under: 0,
            });
            delivered.push(0);
            carriers.roots.push(carriers.dom.insert(holder, copy));
        }
        if out.replace {
            for (property, value) in &instance.properties {
                if let Variant::Ref(target) = value
                    && let Some(target) = tree.id_of(*target)
                {
                    refs.push((update.id, property.to_string(), target));
                }
            }
        }
        patch.updated.push(out);
    }
    let replaced: Vec<Id> = patch
        .updated
        .iter()
        .filter(|out| out.replace)
        .map(|out| out.id)
        .collect();
    for &target in &replaced {
        for (referrer, property) in tree.referrers(target) {
            refs.push((referrer, property.to_string(), target));
        }
    }
    if !replaced.is_empty() {
        refs.sort();
        refs.dedup();
    }
    patch.delivery.refs = refs
        .into_iter()
        .map(|(from, property, to)| wire::Pointed {
            from: from as wire::Address,
            property,
            to: to as wire::Address,
        })
        .collect();
    patch.delivery.count = delivered.len();
    patch.ids = wire::runs(&delivered);

    let nothing = patch.removed.is_empty()
        && patch.delivery.pieces.is_empty()
        && patch.moved.is_empty()
        && patch.updated.is_empty()
        && patch.delivery.refs.is_empty();
    if nothing {
        return None;
    }
    parts.push(carriers);
    let mut bytes = Vec::new();
    for part in parts.iter().filter(|part| !part.roots.is_empty()) {
        let written = binary::write(&part.dom, &part.roots, Packing::Plain).ok()?;
        patch.delivery.segments.push(written.len());
        bytes.extend(written);
    }
    Some(wire::encoded(&ToPlugin::Patch(patch), &bytes))
}

/// One separately serialized part of a patch's payload: Studio keeps a reference only between
/// instances deserialized in the same call.
struct Part {
    dom: WeakDom,
    roots: Vec<Ref>,
}

impl Part {
    fn new() -> Part {
        Part {
            dom: WeakDom::new(InstanceBuilder::new(HOLDER_CLASS)),
            roots: Vec::new(),
        }
    }
}

/// Copies a segment's pieces into a part, in order: a whole piece with everything below it and
/// the references among them, a piece alone as the instance without children or references.
fn part_of(tree: &Tree, pieces: &[segments::Piece]) -> Part {
    let mut part = Part::new();
    let whole: Vec<Ref> = pieces
        .iter()
        .filter(|piece| !piece.alone)
        .filter_map(|piece| tree.referent(piece.id))
        .collect();
    let mut cloned = tree
        .dom()
        .clone_multiple_into_external(&whole, &mut part.dom)
        .into_iter();
    for piece in pieces {
        if !piece.alone {
            part.roots.extend(cloned.next());
            continue;
        }
        let Some(instance) = tree.instance(piece.id) else {
            continue;
        };
        let alone = InstanceBuilder::new(instance.class)
            .with_name(instance.name.as_str())
            .with_properties(
                instance
                    .properties
                    .iter()
                    .filter(|(_, value)| !matches!(value, Variant::Ref(_)))
                    .map(|(name, value)| (*name, value.clone())),
            );
        let holder = part.dom.root_ref();
        part.roots.push(part.dom.insert(holder, alone));
    }
    part
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::texture_pack::tests::material;
    use crate::core::tree::tests::{grown, named};
    use rbx_dom_weak::types::Enum;
    use serde_json::{Value, json};

    #[test]
    fn an_addition_larger_than_a_segment_is_sent_in_parts_with_crossing_references_named() {
        let leaves = |folder: &str| -> Vec<InstanceBuilder> {
            (0..segments::MOST_INSTANCES * 2 / 5)
                .map(|index| InstanceBuilder::new("Part").with_name(format!("{folder}{index}")))
                .collect()
        };
        let far = InstanceBuilder::new("Part").with_name("Far");
        let near = InstanceBuilder::new("Part").with_name("Near");
        let big = InstanceBuilder::new("Folder").with_name("Big");
        let pointers = InstanceBuilder::new("Folder")
            .with_name("A")
            .with_children(leaves("A"))
            .with_child(
                InstanceBuilder::new("ObjectValue")
                    .with_name("ToFar")
                    .with_property("Value", Variant::Ref(far.referent())),
            )
            .with_child(
                InstanceBuilder::new("ObjectValue")
                    .with_name("ToNear")
                    .with_property("Value", Variant::Ref(near.referent())),
            )
            .with_child(
                InstanceBuilder::new("ObjectValue")
                    .with_name("ToBig")
                    .with_property("Value", Variant::Ref(big.referent())),
            );
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    big.with_child(pointers)
                        .with_child(
                            InstanceBuilder::new("Folder")
                                .with_name("B")
                                .with_children(leaves("B"))
                                .with_child(near),
                        )
                        .with_child(
                            InstanceBuilder::new("Folder")
                                .with_name("C")
                                .with_children(leaves("C"))
                                .with_child(far),
                        ),
                ),
        );
        let big = named(&tree, "game.Big");
        let id = |path: &str| named(&tree, &format!("game.Big.{path}"));
        let sent = Sent {
            added: vec![big],
            ..Sent::default()
        };

        let frame: wire::Frame<Value> = wire::decoded(&patch(&sent, 1, &tree).unwrap()).unwrap();

        let delivery = &frame.header["delivery"];
        let pieces = delivery["pieces"].as_array().unwrap();
        let parents: Vec<i64> = pieces
            .iter()
            .map(|piece| piece["under"].as_i64().unwrap())
            .collect();
        let game = tree.parent(big).unwrap() as i64;
        let big_id = big as i64;
        assert_eq!(parents, [game, big_id, big_id, big_id]);
        assert_eq!(pieces[0]["at"], 0);
        assert_eq!(pieces[1]["at"], 1);
        assert_eq!(frame.header["ids"][0], big);
        assert_eq!(delivery["count"], tree.subtree(big).len());
        let lengths: Vec<usize> = delivery["segments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|length| length.as_u64().unwrap() as usize)
            .collect();
        assert_eq!(lengths.len(), 2);
        assert_eq!(lengths.iter().sum::<usize>(), frame.payload.len());
        let first = binary::read(&frame.payload[..lengths[0]]).unwrap().dom;
        let second = binary::read(&frame.payload[lengths[0]..]).unwrap().dom;
        let names = |dom: &WeakDom| -> Vec<String> {
            dom.root()
                .children()
                .iter()
                .map(|&root| dom.get_by_ref(root).unwrap().name.clone())
                .collect()
        };
        assert_eq!(names(&first), ["Big", "A", "B"]);
        assert_eq!(names(&second), ["C"]);
        assert!(
            first
                .get_by_ref(first.root().children()[0])
                .unwrap()
                .children()
                .is_empty()
        );
        assert_eq!(
            delivery["refs"],
            json!([
                { "from": id("A.ToFar"), "property": "Value", "to": id("C.Far") },
                { "from": id("A.ToBig"), "property": "Value", "to": big },
            ])
        );
    }

    #[test]
    fn a_texture_pack_that_changed_alone_is_not_sent() {
        let tree = grown(material("map", "new"));
        let sent = Sent {
            updated: vec![SentUpdate {
                id: 1,
                renamed: false,
                properties: vec!["TexturePackContent".into()],
            }],
            ..Sent::default()
        };

        assert!(patch(&sent, 1, &tree).is_none());
    }

    #[test]
    fn a_property_scripts_cannot_write_replaces_the_whole_instance() {
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    InstanceBuilder::new("Workspace").with_child(
                        InstanceBuilder::new("Part")
                            .with_name("Brick")
                            .with_property("FormFactor", Enum::from_u32(1)),
                    ),
                ),
        );
        let sent = Sent {
            updated: vec![SentUpdate {
                id: named(&tree, "game.Workspace.Brick"),
                renamed: false,
                properties: vec!["Anchored".into(), "FormFactor".into()],
            }],
            ..Sent::default()
        };

        let frame: wire::Frame<Value> = wire::decoded(&patch(&sent, 1, &tree).unwrap()).unwrap();

        let updated = &frame.header["updated"][0];
        if reflection::plugin_can_write("Part", "FormFactor") {
            return;
        }
        assert_eq!(updated["replace"], true);
        assert_eq!(updated["carrier"], 0);
        let carrier = binary::read(&frame.payload).unwrap().dom;
        assert_eq!(
            carrier
                .get_by_ref(carrier.root().children()[0])
                .unwrap()
                .name,
            "Brick"
        );
    }

    #[test]
    fn a_terrain_whose_voxels_changed_is_sent_whole_with_its_other_changes_as_values() {
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    InstanceBuilder::new("Workspace").with_child(
                        InstanceBuilder::new("Terrain")
                            .with_property(
                                "SmoothGrid",
                                Variant::BinaryString(vec![1, 5, 255].into()),
                            )
                            .with_property(
                                "WaterColor",
                                Variant::Color3(rbx_dom_weak::types::Color3::new(0.1, 0.2, 0.3)),
                            ),
                    ),
                ),
        );
        let terrain = named(&tree, "game.Workspace.Terrain");
        let sent = Sent {
            updated: vec![SentUpdate {
                id: terrain,
                renamed: false,
                properties: vec!["SmoothGrid".into(), "WaterColor".into()],
            }],
            ..Sent::default()
        };

        let frame: wire::Frame<Value> = wire::decoded(&patch(&sent, 1, &tree).unwrap()).unwrap();

        let updated = &frame.header["updated"][0];
        assert_eq!(updated["replace"], true);
        assert_eq!(updated["carrier"], 0);
        assert!(updated["values"]["WaterColor"].is_object());
        let carrier = binary::read(&frame.payload).unwrap().dom;
        let copy = carrier.get_by_ref(carrier.root().children()[0]).unwrap();
        assert_eq!(copy.class, "Terrain");
        assert_eq!(
            copy.properties.get(&"SmoothGrid".into()),
            Some(&Variant::BinaryString(vec![1, 5, 255].into()))
        );
    }

    #[test]
    fn a_terrain_whose_only_change_a_plugin_can_set_is_sent_without_its_voxels() {
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    InstanceBuilder::new("Workspace").with_child(
                        InstanceBuilder::new("Terrain")
                            .with_property(
                                "SmoothGrid",
                                Variant::BinaryString(vec![1, 5, 255].into()),
                            )
                            .with_property("Decoration", Variant::Bool(true)),
                    ),
                ),
        );
        let terrain = named(&tree, "game.Workspace.Terrain");
        let sent = Sent {
            updated: vec![SentUpdate {
                id: terrain,
                renamed: false,
                properties: vec!["Decoration".into()],
            }],
            ..Sent::default()
        };

        let frame: wire::Frame<Value> = wire::decoded(&patch(&sent, 1, &tree).unwrap()).unwrap();

        let updated = &frame.header["updated"][0];
        assert!(updated.get("carrier").is_none_or(Value::is_null));
        assert_ne!(updated["replace"], true);
        assert!(updated["values"]["Decoration"].is_object());
    }

    #[test]
    fn a_replaced_instance_is_pointed_at_again_by_everything_that_referred_to_it() {
        let wheel = InstanceBuilder::new("MeshPart")
            .with_name("Wheel")
            .with_property("MeshId", Variant::ContentId("rbxassetid://1".into()));
        let wheel_ref = wheel.referent();
        let tree = grown(
            InstanceBuilder::new("DataModel")
                .with_name("game")
                .with_child(
                    InstanceBuilder::new("Workspace")
                        .with_child(wheel)
                        .with_child(
                            InstanceBuilder::new("ObjectValue")
                                .with_name("Spare")
                                .with_property("Value", Variant::Ref(wheel_ref)),
                        )
                        .with_child(
                            InstanceBuilder::new("Model")
                                .with_name("Car")
                                .with_property("PrimaryPart", Variant::Ref(wheel_ref)),
                        ),
                ),
        );
        let wheel = named(&tree, "game.Workspace.Wheel");
        let sent = Sent {
            updated: vec![SentUpdate {
                id: wheel,
                renamed: false,
                properties: vec!["MeshId".into()],
            }],
            ..Sent::default()
        };

        let frame: wire::Frame<Value> = wire::decoded(&patch(&sent, 1, &tree).unwrap()).unwrap();

        assert_eq!(frame.header["updated"][0]["replace"], true);
        let refs = frame.header["delivery"]["refs"].as_array().unwrap();
        assert!(refs.contains(&json!({
            "from": named(&tree, "game.Workspace.Spare"), "property": "Value", "to": wheel
        })));
        assert!(refs.contains(&json!({
            "from": named(&tree, "game.Workspace.Car"), "property": "PrimaryPart", "to": wheel
        })));
    }

    #[test]
    fn attributes_json_cannot_hold_travel_on_the_carrier() {
        use rbx_dom_weak::types::{Attributes, NumberSequence, NumberSequenceKeypoint};
        let fade = NumberSequence {
            keypoints: vec![
                NumberSequenceKeypoint::new(0.0, 1.0, 0.0),
                NumberSequenceKeypoint::new(1.0, 0.0, 0.0),
            ],
        };
        let with = |attributes: Attributes| {
            grown(
                InstanceBuilder::new("DataModel")
                    .with_name("game")
                    .with_child(
                        InstanceBuilder::new("Workspace").with_child(
                            InstanceBuilder::new("Part")
                                .with_name("Glow")
                                .with_property("Attributes", attributes),
                        ),
                    ),
            )
        };
        let sent_for = |tree: &Tree| -> wire::Frame<Value> {
            let sent = Sent {
                updated: vec![SentUpdate {
                    id: named(tree, "game.Workspace.Glow"),
                    renamed: false,
                    properties: vec!["Attributes".into()],
                }],
                ..Sent::default()
            };
            wire::decoded(&patch(&sent, 1, tree).unwrap()).unwrap()
        };
        let plain = with(Attributes::new().with("Speed", 2.0f64));
        let mixed = with(
            Attributes::new()
                .with("Speed", 2.0f64)
                .with("Fade", fade.clone()),
        );

        let plainly = sent_for(&plain);
        let carried = sent_for(&mixed);

        assert!(plainly.header["updated"][0]["attributes"]["Speed"].is_object());
        assert!(plainly.payload.is_empty());
        let updated = &carried.header["updated"][0];
        assert_eq!(updated["carried"], json!(["Attributes"]));
        assert!(updated.get("attributes").is_none_or(Value::is_null));
        let carrier = binary::read(&carried.payload).unwrap().dom;
        let copy = carrier.get_by_ref(carrier.root().children()[0]).unwrap();
        let Some(Variant::Attributes(attributes)) = copy.properties.get(&"Attributes".into())
        else {
            panic!("the carrier holds no attributes");
        };
        assert_eq!(attributes.get("Fade"), Some(&Variant::NumberSequence(fade)));
    }
}
