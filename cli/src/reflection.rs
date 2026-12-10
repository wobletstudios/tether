use rbx_dom_weak::types::{Variant, VariantType};
use rbx_reflection::{
    ClassDescriptor, ClassTag, PropertyDescriptor, PropertyKind, PropertySerialization,
    ReflectionDatabase, Scriptability,
};
use std::collections::BTreeMap;

const PARENT: &str = "Parent";

pub const TERRAIN: &str = "Terrain";

const FIXED_IN_PLACE: [&str; 3] = [
    "DataModel",
    "StarterPlayerScripts",
    "StarterCharacterScripts",
];

const PROVIDED: [Provided; 3] = [
    Provided {
        parent: "StarterPlayer",
        child: "StarterPlayerScripts",
    },
    Provided {
        parent: "StarterPlayer",
        child: "StarterCharacterScripts",
    },
    Provided {
        parent: "Workspace",
        child: TERRAIN,
    },
];

/// Properties the reflection database says a script cannot write that a plugin can, as
/// `harness run writable` in `experiments/` found them in Studio.
const WRITABLE_FROM_A_PLUGIN: [Member; 33] = [
    Member {
        class: "AnimationNodeDefinition",
        property: "NodeId",
    },
    Member {
        class: "AnimationValueNodeDefinition",
        property: "NodeId",
    },
    Member {
        class: "AvatarAccessoryRules",
        property: "AccessoryMode",
    },
    Member {
        class: "AvatarAccessoryRules",
        property: "EnableEmissives",
    },
    Member {
        class: "AvatarAccessoryRules",
        property: "EnableSound",
    },
    Member {
        class: "AvatarAccessoryRules",
        property: "EnableVFX",
    },
    Member {
        class: "AvatarAccessoryRules",
        property: "LimitBounds",
    },
    Member {
        class: "AvatarAccessoryRules",
        property: "LimitMethod",
    },
    Member {
        class: "AvatarAnimationRules",
        property: "AnimationPacksMode",
    },
    Member {
        class: "AvatarBodyRules",
        property: "BuildMode",
    },
    Member {
        class: "AvatarBodyRules",
        property: "ScaleMode",
    },
    Member {
        class: "AvatarClothingRules",
        property: "ClothingMode",
    },
    Member {
        class: "AvatarClothingRules",
        property: "LimitBounds",
    },
    Member {
        class: "AvatarCollisionRules",
        property: "CollisionMode",
    },
    Member {
        class: "AvatarCollisionRules",
        property: "SingleColliderSize",
    },
    Member {
        class: "Chat",
        property: "LoadDefaultChat",
    },
    Member {
        class: "HumanoidRigDescription",
        property: "OriginOffset",
    },
    Member {
        class: "Instance",
        property: "Capabilities",
    },
    Member {
        class: "ModuleScript",
        property: "Source",
    },
    Member {
        class: "Players",
        property: "BanningEnabled",
    },
    Member {
        class: "Players",
        property: "UseStrafingAnimations",
    },
    Member {
        class: "Script",
        property: "Source",
    },
    Member {
        class: "StarterPlayer",
        property: "CreateDefaultPlayerModule",
    },
    Member {
        class: "StarterPlayer",
        property: "PlaceAvatarRules",
    },
    Member {
        class: "StateMachineTransitionDefinition",
        property: "TransitionId",
    },
    Member {
        class: "Terrain",
        property: "Decoration",
    },
    Member {
        class: "Terrain",
        property: "GrassLength",
    },
    Member {
        class: "Workspace",
        property: "AuthorityMode",
    },
    Member {
        class: "Workspace",
        property: "PredictiveStreamingMode",
    },
    Member {
        class: "Workspace",
        property: "StreamOutBehavior",
    },
    Member {
        class: "Workspace",
        property: "StreamingIntegrityMode",
    },
    Member {
        class: "Workspace",
        property: "StreamingMinRadius",
    },
    Member {
        class: "Workspace",
        property: "StreamingTargetRadius",
    },
];

struct Member {
    class: &'static str,
    property: &'static str,
}

struct Provided {
    parent: &'static str,
    child: &'static str,
}

pub fn database() -> &'static ReflectionDatabase<'static> {
    rbx_reflection_database::get().unwrap_or_else(|_| rbx_reflection_database::get_bundled())
}

pub fn class(name: &str) -> Option<&'static ClassDescriptor<'static>> {
    database().classes.get(name)
}

pub fn is_a(class_name: &str, ancestor: &str) -> bool {
    lineage(class_name).any(|descriptor| descriptor.name == ancestor)
}

/// Properties Studio saves as a cache of what the engine computes again from a part's shape when
/// it loads one. The reflection database does not know them, so nothing else leaves them out, and
/// a file holding them would change whenever Studio recomputes them.
const DERIVED: [(&str, &str); 4] = [
    ("BasePart", "UnscaledCofm"),
    ("BasePart", "UnscaledVolume"),
    ("BasePart", "UnscaledVolInertiaDiags"),
    ("BasePart", "UnscaledVolInertiaOffDiags"),
];

/// Whether tether leaves a property out of everything it reads, as one the engine derives.
pub fn is_derived(class_name: &str, property: &str) -> bool {
    DERIVED
        .iter()
        .any(|&(class, name)| name == property && is_a(class_name, class))
}

pub fn is_service(class_name: &str) -> bool {
    class(class_name).is_some_and(|descriptor| descriptor.tags.contains(&ClassTag::Service))
}

pub fn is_fixed_in_place(class_name: &str) -> bool {
    is_service(class_name) || FIXED_IN_PLACE.contains(&class_name)
}

/// Returns the classes of the children Studio always makes under an instance of a class, each
/// named for its class, which nothing can create or remove.
pub fn provided_under(class_name: &str) -> impl Iterator<Item = &'static str> {
    PROVIDED
        .iter()
        .filter(move |provided| provided.parent == class_name)
        .map(|provided| provided.child)
}

/// For each class that declares any, the properties whose changes the plugin ignores: those
/// Studio never saves and only the engine can set, such as a sound's `IsLoaded` or a GUI's
/// `AbsoluteSize`, which change on their own after a load. A subclass inherits them. An unsaved
/// property a plugin can set is not among them, since Studio reports a real edit under such a
/// name alone (`Model.WorldPivot`).
pub fn changes_to_ignore() -> BTreeMap<&'static str, Vec<&'static str>> {
    database()
        .classes
        .iter()
        .map(|(&class, descriptor)| {
            let mut names: Vec<&'static str> = descriptor
                .properties
                .values()
                .filter(|found| {
                    matches!(
                        found.kind,
                        PropertyKind::Canonical {
                            serialization: PropertySerialization::DoesNotSerialize
                        }
                    ) && found.name != PARENT
                        && !plugin_can_write(class, found.name)
                })
                .map(|found| found.name)
                .collect();
            names.sort_unstable();
            (class, names)
        })
        .filter(|(_, names)| !names.is_empty())
        .collect()
}

pub fn classes_with_references() -> BTreeMap<&'static str, Vec<&'static str>> {
    database()
        .classes
        .keys()
        .map(|&class| (class, reference_properties(class)))
        .filter(|(_, properties)| !properties.is_empty())
        .collect()
}

pub fn is_script(class_name: &str) -> bool {
    is_a(class_name, "LuaSourceContainer")
}

pub fn property(class_name: &str, name: &str) -> Option<&'static PropertyDescriptor<'static>> {
    let found = as_saved(class_name, name)?;
    match &found.kind {
        PropertyKind::Alias { alias_for } => as_saved(class_name, alias_for),
        _ => Some(found),
    }
}

pub fn canonical_name<'a>(class_name: &str, name: &'a str) -> &'a str {
    match as_saved(class_name, name).map(|found| &found.kind) {
        Some(PropertyKind::Alias { alias_for }) => alias_for,
        _ => name,
    }
}

pub fn stored_type(class_name: &str, name: &str) -> Option<VariantType> {
    let found = property(class_name, name)?;
    if let PropertyKind::Canonical {
        serialization: PropertySerialization::SerializesAs(saved),
    } = &found.kind
        && let Some(saved) = as_saved(class_name, saved)
    {
        return Some(saved.data_type.ty());
    }
    Some(found.data_type.ty())
}

pub fn enum_of(class_name: &str, name: &str) -> Option<&'static str> {
    match &property(class_name, name)?.data_type {
        rbx_reflection::DataType::Enum(enumeration) => Some(enumeration),
        _ => None,
    }
}

pub fn enum_item(enumeration: &str, item: &str) -> Option<u32> {
    database().enums.get(enumeration)?.items.get(item).copied()
}

pub fn enum_item_name(enumeration: &str, value: u32) -> Option<&'static str> {
    database()
        .enums
        .get(enumeration)?
        .items
        .iter()
        .find(|&(_, &number)| number == value)
        .map(|(&name, _)| name)
}

pub fn is_saved(class_name: &str, name: &str) -> bool {
    !matches!(
        property(class_name, name).map(|found| &found.kind),
        Some(PropertyKind::Canonical {
            serialization: PropertySerialization::DoesNotSerialize
        })
    )
}

pub fn default_of(class_name: &str, name: &str) -> Option<&'static Variant> {
    lineage(class_name).find_map(|descriptor| descriptor.default_properties.get(name))
}

/// Whether a plugin can set the property, which holds where the database says scripts can, and
/// for the properties Studio was found to let a plugin set besides.
pub fn plugin_can_write(class_name: &str, name: &str) -> bool {
    property(class_name, name)
        .is_some_and(|found| matches!(found.scriptability, Scriptability::ReadWrite))
        || WRITABLE_FROM_A_PLUGIN
            .iter()
            .any(|writable| writable.property == name && is_a(class_name, writable.class))
}

pub fn reference_properties(class_name: &str) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = lineage(class_name)
        .flat_map(|descriptor| descriptor.properties.values())
        .filter(|found| {
            matches!(
                found.kind,
                PropertyKind::Canonical {
                    serialization: PropertySerialization::Serializes
                        | PropertySerialization::SerializesAs(_)
                }
            )
        })
        .filter(|found| found.data_type.ty() == VariantType::Ref && found.name != PARENT)
        .filter(|found| {
            matches!(
                found.scriptability,
                Scriptability::ReadWrite | Scriptability::Read
            )
        })
        .map(|found| found.name)
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

fn as_saved(class_name: &str, name: &str) -> Option<&'static PropertyDescriptor<'static>> {
    lineage(class_name).find_map(|descriptor| descriptor.properties.get(name))
}

fn lineage(class_name: &str) -> impl Iterator<Item = &'static ClassDescriptor<'static>> {
    let database = database();
    std::iter::successors(database.classes.get(class_name), move |descriptor| {
        descriptor
            .superclass
            .and_then(|name| database.classes.get(name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_is_itself_and_each_class_above_it() {
        assert!(is_a("WedgePart", "WedgePart"));
        assert!(is_a("WedgePart", "BasePart"));
        assert!(!is_a("Folder", "BasePart"));
        assert!(!is_a("NoSuchClass", "Instance"));
    }

    #[test]
    fn services_and_scripts_are_told_apart_from_the_rest() {
        assert!(is_service("Workspace"));
        assert!(!is_service("Folder"));
        assert!(is_script("ModuleScript"));
        assert!(!is_script("Part"));
    }

    #[test]
    fn a_property_is_found_on_the_class_that_declares_it() {
        assert_eq!(property("Part", "Anchored").unwrap().name, "Anchored");
        assert!(property("Part", "NoSuchProperty").is_none());
    }

    #[test]
    fn a_saved_name_leads_to_the_name_scripts_use() {
        assert_eq!(canonical_name("Part", "Color3uint8"), "Color");
        assert_eq!(canonical_name("Part", "Color"), "Color");
        assert_eq!(canonical_name("Part", "Made up"), "Made up");
    }

    #[test]
    fn the_stored_type_is_the_one_files_hold() {
        assert_eq!(stored_type("Part", "Color"), Some(VariantType::Color3uint8));
        assert_eq!(stored_type("Part", "Anchored"), Some(VariantType::Bool));
        assert_eq!(stored_type("Part", "NoSuchProperty"), None);
    }

    #[test]
    fn a_default_comes_from_the_nearest_class_that_gives_one() {
        assert_eq!(default_of("Part", "Anchored"), Some(&Variant::Bool(false)));
        assert_eq!(default_of("Part", "NoSuchProperty"), None);
    }

    #[test]
    fn an_enum_item_is_found_by_name_and_by_value() {
        let enumeration = enum_of("Part", "Material").unwrap();

        assert_eq!(enumeration, "Material");
        let plastic = enum_item(enumeration, "Plastic").unwrap();
        assert_eq!(enum_item_name(enumeration, plastic), Some("Plastic"));
        assert_eq!(enum_item(enumeration, "NoSuchItem"), None);
    }

    #[test]
    fn changes_studio_makes_on_its_own_are_ignored_and_edits_are_not() {
        let ignored = changes_to_ignore();
        let declares = |class: &str, name: &str| {
            ignored
                .get(class)
                .is_some_and(|names| names.contains(&name))
        };

        assert!(declares("Sound", "IsLoaded"));
        assert!(declares("Sound", "TimeLength"));
        assert!(declares("GuiBase2d", "AbsoluteSize"));
        assert!(declares("InputAction", "PreferredBinding"));
        assert!(!declares("Model", "WorldPivot"));
        assert!(!declares("BasePart", "Position"));
        assert!(!declares("BasePart", "CFrame"));
        assert!(!declares("GuiObject", "Size"));
        assert!(ignored.values().flatten().all(|name| *name != PARENT));
    }

    #[test]
    fn reference_properties_include_inherited_ones_scripts_can_read() {
        assert!(reference_properties("Model").contains(&"PrimaryPart"));
        assert!(reference_properties("WeldConstraint").contains(&"Part0"));
        assert!(reference_properties("Folder").is_empty());
    }

    #[test]
    fn reference_properties_leave_out_what_the_engine_derives() {
        assert!(!reference_properties("Part").contains(&"AssemblyRootPart"));
        assert!(!reference_properties("Humanoid").contains(&"RootPart"));
        assert!(!reference_properties("Workspace").contains(&"Terrain"));
    }

    #[test]
    fn services_and_the_place_itself_are_fixed_in_place() {
        assert!(is_fixed_in_place("DataModel"));
        assert!(is_fixed_in_place("ReplicatedStorage"));
        assert!(is_fixed_in_place("StarterPlayerScripts"));
        assert!(!is_fixed_in_place("Folder"));
        assert!(classes_with_references().contains_key("ObjectValue"));
        assert!(!classes_with_references().contains_key("Folder"));
    }

    #[test]
    fn a_plugin_cannot_write_what_the_engine_keeps_to_itself() {
        assert!(plugin_can_write("Part", "Anchored"));
        assert!(!plugin_can_write("MeshPart", "MeshId"));
    }

    #[test]
    fn a_plugin_can_write_what_studio_allows_though_the_database_says_scripts_cannot() {
        assert!(plugin_can_write("Terrain", "Decoration"));
        assert!(plugin_can_write("Folder", "Capabilities"));
        assert!(!plugin_can_write("Terrain", "SmoothGrid"));
    }
}
