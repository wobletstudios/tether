//! Knows how a material's texture pack relates to its maps. Studio makes the pack from the maps,
//! and a live game loads only the pack, so the files keep the one Studio made, but never beside
//! maps it was not made from.

use super::values;
use rbx_dom_weak::types::Variant;
use rbx_dom_weak::{Instance, Ustr};

const CLASS: &str = "MaterialVariant";
const PACK: &str = "TexturePackContent";
const MAPS: [&str; 5] = [
    "ColorMapContent",
    "EmissiveMaskContent",
    "MetalnessMapContent",
    "NormalMapContent",
    "RoughnessMapContent",
];

/// Whether a property holds a texture pack.
pub fn is_one(class: &str, property: &str) -> bool {
    class == CLASS && property == PACK
}

/// The pack a material should hold once it takes what another copy of it describes. With the
/// same maps it keeps its own when the copy has none, since Studio has yet to make that one. With
/// other maps its own is out of date, so it goes even when the copy still holds it.
pub fn taken<'a>(ours: &'a Instance, theirs: &'a Instance) -> Option<&'a Variant> {
    let (held, described) = (pack(ours), pack(theirs));
    if have_the_same_maps(ours, theirs) {
        described.or(held)
    } else {
        described.filter(|_| !are_the_same(held, described))
    }
}

/// Whether a material's pack is still right once it takes what another copy of it describes.
pub fn stays(ours: &Instance, theirs: &Instance) -> bool {
    are_the_same(pack(ours), taken(ours, theirs))
}

/// Whether two copies of a material hold the same maps.
pub fn have_the_same_maps(ours: &Instance, theirs: &Instance) -> bool {
    MAPS.iter().all(|&map| {
        let map = Ustr::from(map);
        let (ours, theirs) = (ours.properties.get(&map), theirs.properties.get(&map));
        values::agree(CLASS, &map, ours, theirs)
    })
}

fn pack(material: &Instance) -> Option<&Variant> {
    material
        .properties
        .get(&Ustr::from(PACK))
        .filter(|pack| !values::is_zero(pack))
}

fn are_the_same(one: Option<&Variant>, other: Option<&Variant>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => values::same(one, other),
        (None, None) => true,
        _ => false,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use rbx_dom_weak::types::Content;
    use rbx_dom_weak::{InstanceBuilder, WeakDom};

    /// A material with one map and, unless it is empty, one texture pack.
    pub fn material(map: &str, pack: &str) -> InstanceBuilder {
        let material = InstanceBuilder::new(CLASS)
            .with_name("Brick")
            .with_property("ColorMapContent", Content::from_uri(map));
        if pack.is_empty() {
            return material;
        }
        material.with_property(PACK, Content::from_uri(pack))
    }

    fn taken_from(ours: InstanceBuilder, theirs: InstanceBuilder) -> Option<Variant> {
        let (ours, theirs) = (WeakDom::new(ours), WeakDom::new(theirs));
        taken(ours.root(), theirs.root()).cloned()
    }

    fn pack_of(uri: &str) -> Option<Variant> {
        Some(Content::from_uri(uri).into())
    }

    #[test]
    fn with_the_same_maps_a_pack_gives_way_only_to_another_pack() {
        assert_eq!(
            taken_from(material("map", "old"), material("map", "new")),
            pack_of("new")
        );
        assert_eq!(
            taken_from(material("map", ""), material("map", "new")),
            pack_of("new")
        );
        assert_eq!(
            taken_from(material("map", "old"), material("map", "")),
            pack_of("old")
        );
    }

    #[test]
    fn with_other_maps_a_pack_made_from_the_old_ones_is_never_kept() {
        assert_eq!(
            taken_from(material("map", "old"), material("other", "")),
            None
        );
        assert_eq!(
            taken_from(material("map", "old"), material("other", "old")),
            None
        );
        assert_eq!(
            taken_from(material("map", "old"), material("other", "new")),
            pack_of("new")
        );
    }

    #[test]
    fn an_empty_pack_is_no_pack() {
        let empty = || material("map", "").with_property(PACK, Content::none());

        assert_eq!(taken_from(material("map", "old"), empty()), pack_of("old"));
        assert_eq!(taken_from(empty(), material("map", "")), None);
    }
}
