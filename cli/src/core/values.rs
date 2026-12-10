//! Decides when two values of a property are the same. Studio reports some values in another
//! form than the files store them, fills some itself and regenerates others; this is the one place
//! that knows those differences, so comparisons, writes that would change nothing and meta files
//! all judge values alike.

use crate::reflection;
use rbx_dom_weak::types::{
    BinaryString, BrickColor, CFrame, Color3, Color3uint8, Content, ContentId, Enum, Matrix3,
    Variant, VariantType, Vector3,
};
use serde_json::Value;
use std::borrow::Cow;

const CLOSE_ENOUGH: f64 = 1e-6;

const NEVER_COMPARED: [Member; 4] = [
    Member {
        class: "Instance",
        property: "ScriptGuid",
    },
    Member {
        class: "Instance",
        property: "SerializedOverrides",
    },
    Member {
        class: "Instance",
        property: "ExplorerIconContent",
    },
    Member {
        class: "MaterialVariant",
        property: "TexturePackContent",
    },
];

const FILLED_BY_THE_ENGINE: [Member; 1] = [Member {
    class: "Model",
    property: "WorldPivotData",
}];

/// Properties Studio makes anew when it loads a place: the caches it computes from a part's shape,
/// and the ids it gives every instance that lacks one. A file holding them changes whenever Studio
/// remakes them, and rbx-dom gives every repeated nil `UniqueId` a random one as it reads. Places
/// built without them load as before: Rojo's builds never held them.
const REMADE_ON_LOAD: [Member; 6] = [
    Member {
        class: "Instance",
        property: "UniqueId",
    },
    Member {
        class: "Instance",
        property: "HistoryId",
    },
    Member {
        class: "BasePart",
        property: "UnscaledCofm",
    },
    Member {
        class: "BasePart",
        property: "UnscaledVolume",
    },
    Member {
        class: "BasePart",
        property: "UnscaledVolInertiaDiags",
    },
    Member {
        class: "BasePart",
        property: "UnscaledVolInertiaOffDiags",
    },
];

struct Member {
    class: &'static str,
    property: &'static str,
}

/// Whether the property's values are compared at all: not one the engine keeps to itself or
/// regenerates on its own.
pub fn is_compared(class: &str, property: &str) -> bool {
    !is_listed(&NEVER_COMPARED, class, property) && !is_remade_on_load(class, property)
}

/// Whether tether leaves a property out of everything it reads, as one Studio makes anew on load.
pub fn is_remade_on_load(class: &str, property: &str) -> bool {
    is_listed(&REMADE_ON_LOAD, class, property)
}

/// Whether the files' value and Studio's value of one property agree, either side absent when it
/// does not hold the property. An absent value agrees with the class default, with anything the
/// engine fills in itself, and, for a property the reflection database gives no default, with its
/// type's zero, which is what Studio reports for a property newer than the file.
pub fn agree(
    class: &str,
    property: &str,
    ours: Option<&Variant>,
    theirs: Option<&Variant>,
) -> bool {
    if !is_compared(class, property) {
        return true;
    }
    match (ours, theirs) {
        (Some(ours), Some(theirs)) => same(ours, theirs),
        (Some(only), None) | (None, Some(only)) => {
            is_listed(&FILLED_BY_THE_ENGINE, class, property)
                || match reflection::default_of(class, property) {
                    Some(default) => same(default, only),
                    None => is_zero(only),
                }
        }
        (None, None) => true,
    }
}

/// Whether two values are the same, counting values a rounding apart, a value in another stored
/// type that converts without loss, and the forms Studio reports in place of what a file stores.
pub fn same(one: &Variant, other: &Variant) -> bool {
    stored_alike(&reported(one), &reported(other))
}

/// Whether two values mean the same in a file: `same` without the forms Studio reports, which
/// would mean something else there.
pub fn stored_alike(one: &Variant, other: &Variant) -> bool {
    let one = settled(one);
    let other = settled(other);
    if one == other {
        return true;
    }
    let other = if one.ty() == other.ty() {
        other.into_owned()
    } else {
        match coerced(other.into_owned(), one.ty()) {
            Some(other) => other,
            None => return false,
        }
    };
    match (serde_json::to_value(&*one), serde_json::to_value(&other)) {
        (Ok(one), Ok(other)) => close(&one, &other),
        _ => false,
    }
}

/// The form Studio reports a value in where it differs from the file's: the identity for a pivot
/// that was never set, which in a file would move the pivot of a model holding parts.
fn reported(value: &Variant) -> Cow<'_, Variant> {
    match value {
        Variant::OptionalCFrame(None) => Cow::Owned(Variant::OptionalCFrame(Some(CFrame::new(
            Vector3::new(0.0, 0.0, 0.0),
            Matrix3::identity(),
        )))),
        _ => Cow::Borrowed(value),
    }
}

/// One form for values that mean the same: no content for an empty URI.
fn settled(value: &Variant) -> Cow<'_, Variant> {
    match value {
        Variant::Content(content) if content.as_uri() == Some("") => {
            Cow::Owned(Content::none().into())
        }
        _ => Cow::Borrowed(value),
    }
}

fn is_zero(value: &Variant) -> bool {
    match &*settled(value) {
        Variant::Bool(flag) => !flag,
        Variant::Int32(number) => *number == 0,
        Variant::Int64(number) => *number == 0,
        Variant::Float32(number) => *number == 0.0,
        Variant::Float64(number) => *number == 0.0,
        Variant::Enum(item) => item.to_u32() == 0,
        Variant::String(text) => text.is_empty(),
        Variant::BinaryString(bytes) => AsRef::<[u8]>::as_ref(bytes).is_empty(),
        Variant::SharedString(shared) => shared.data().is_empty(),
        Variant::ContentId(content) => content.as_str().is_empty(),
        Variant::Content(content) => *content == Content::none(),
        Variant::Tags(tags) => tags.is_empty(),
        Variant::Attributes(attributes) => attributes.is_empty(),
        _ => false,
    }
}

fn is_listed(members: &[Member], class: &str, property: &str) -> bool {
    members
        .iter()
        .any(|member| member.property == property && reflection::is_a(class, member.class))
}

pub fn coerced(value: Variant, to: VariantType) -> Option<Variant> {
    if value.ty() == to {
        return Some(value);
    }
    Some(match (value, to) {
        (Variant::Color3(color), VariantType::Color3uint8) => {
            let channel = |part: f32| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
            Color3uint8::new(channel(color.r), channel(color.g), channel(color.b)).into()
        }
        (Variant::Color3uint8(color), VariantType::Color3) => {
            let channel = |part: u8| f32::from(part) / 255.0;
            Color3::new(channel(color.r), channel(color.g), channel(color.b)).into()
        }

        (Variant::Float64(number), VariantType::Float32) => Variant::Float32(number as f32),
        (Variant::Float32(number), VariantType::Float64) => Variant::Float64(f64::from(number)),
        (Variant::Int32(number), VariantType::Int64) => Variant::Int64(i64::from(number)),
        (Variant::Int64(number), VariantType::Int32) => Variant::Int32(i32::try_from(number).ok()?),
        (Variant::Int32(number), VariantType::Float32) => Variant::Float32(number as f32),
        (Variant::Int32(number), VariantType::Float64) => Variant::Float64(f64::from(number)),
        (Variant::Int64(number), VariantType::Float32) => Variant::Float32(number as f32),
        (Variant::Int64(number), VariantType::Float64) => Variant::Float64(number as f64),
        (Variant::Float64(number), VariantType::Int32) => Variant::Int32(whole(number)? as i32),
        (Variant::Float64(number), VariantType::Int64) => Variant::Int64(whole(number)?),
        (Variant::Float32(number), VariantType::Int32) => {
            Variant::Int32(whole(f64::from(number))? as i32)
        }
        (Variant::Float32(number), VariantType::Int64) => Variant::Int64(whole(f64::from(number))?),

        (Variant::Float64(number), VariantType::Enum) => {
            Enum::from_u32(whole(number)? as u32).into()
        }
        (Variant::Int32(number), VariantType::Enum) => {
            Enum::from_u32(u32::try_from(number).ok()?).into()
        }
        (Variant::Int64(number), VariantType::Enum) => {
            Enum::from_u32(u32::try_from(number).ok()?).into()
        }
        (Variant::EnumItem(item), VariantType::Enum) => Enum::from_u32(item.value).into(),
        (Variant::Float64(number), VariantType::BrickColor) => {
            BrickColor::from_number(whole(number)? as u16)?.into()
        }
        (Variant::Int32(number), VariantType::BrickColor) => {
            BrickColor::from_number(u16::try_from(number).ok()?)?.into()
        }

        (Variant::String(text), VariantType::ContentId) => ContentId::from(text).into(),
        (Variant::String(text), VariantType::Content) => Content::from_uri(text).into(),
        (Variant::String(text), VariantType::BinaryString) => {
            BinaryString::from(text.into_bytes()).into()
        }
        (Variant::ContentId(content), VariantType::String) => {
            Variant::String(content.into_string())
        }
        (Variant::ContentId(content), VariantType::Content) => {
            Content::from_uri(content.into_string()).into()
        }
        (Variant::Content(content), VariantType::ContentId) => {
            ContentId::from(content.as_uri()?.to_string()).into()
        }
        (Variant::Content(content), VariantType::String) => {
            Variant::String(content.as_uri()?.to_string())
        }
        (Variant::BinaryString(bytes), VariantType::String) => {
            Variant::String(String::from_utf8(bytes.into()).ok()?)
        }
        _ => return None,
    })
}

fn whole(number: f64) -> Option<i64> {
    (number.fract() == 0.0 && number.abs() < 9.0e15).then_some(number as i64)
}

fn close(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Number(one), Value::Number(other)) => match (one.as_f64(), other.as_f64()) {
            (Some(one), Some(other)) => {
                one == other
                    || (one - other).abs() <= CLOSE_ENOUGH * one.abs().max(other.abs()).max(1.0)
            }
            _ => one == other,
        },
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len() && one.iter().zip(other).all(|(one, other)| close(one, other))
        }
        (Value::Object(one), Value::Object(other)) => {
            one.len() == other.len()
                && one
                    .iter()
                    .all(|(key, one)| other.get(key).is_some_and(|other| close(one, other)))
        }
        _ => one == other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::SharedString;

    #[test]
    fn engine_owned_properties_are_not_compared() {
        assert!(!is_compared("Part", "ScriptGuid"));
        assert!(!is_compared("MaterialVariant", "TexturePackContent"));
        assert!(is_compared("Texture", "TexturePackContent"));
        assert!(is_compared("Part", "Anchored"));
        assert!(agree(
            "MaterialVariant",
            "TexturePackContent",
            Some(&Content::from_uri("rbxassetid://1").into()),
            Some(&Content::from_uri("rbxassetid://2").into()),
        ));
    }

    #[test]
    fn an_empty_uri_is_the_same_as_no_content() {
        let empty: Variant = Content::from_uri("").into();
        let none: Variant = Content::none().into();

        assert!(same(&empty, &none));
        assert!(same(&none, &empty));
        assert!(!same(&Content::from_uri("rbxassetid://1").into(), &none));
    }

    #[test]
    fn a_pivot_never_set_is_the_same_as_the_identity_but_not_in_a_file() {
        let identity = Variant::OptionalCFrame(Some(CFrame::new(
            Vector3::new(0.0, 0.0, 0.0),
            Matrix3::identity(),
        )));
        let moved = Variant::OptionalCFrame(Some(CFrame::new(
            Vector3::new(0.0, 1.0, 0.0),
            Matrix3::identity(),
        )));

        assert!(same(&Variant::OptionalCFrame(None), &identity));
        assert!(!same(&Variant::OptionalCFrame(None), &moved));
        assert!(!stored_alike(&Variant::OptionalCFrame(None), &identity));
    }

    #[test]
    fn an_absent_value_agrees_with_the_default_and_with_what_the_engine_fills() {
        assert!(agree("Part", "Anchored", None, Some(&Variant::Bool(false))));
        assert!(!agree("Part", "Anchored", None, Some(&Variant::Bool(true))));
        assert!(agree(
            "Model",
            "WorldPivotData",
            Some(&Variant::OptionalCFrame(None)),
            None
        ));
        assert!(agree("Part", "Anchored", None, None));
    }

    #[test]
    fn an_absent_value_without_a_default_agrees_only_with_its_types_zero() {
        assert!(agree(
            "Atmosphere",
            "NoSuchProperty",
            None,
            Some(&Variant::Float32(0.0))
        ));
        assert!(!agree(
            "Atmosphere",
            "NoSuchProperty",
            None,
            Some(&Variant::Float32(2.0))
        ));
        assert!(agree(
            "Actor",
            "NoSuchProperty",
            Some(&Variant::SharedString(SharedString::new(Vec::new()))),
            None
        ));
        assert!(agree(
            "Texture",
            "NoSuchProperty",
            None,
            Some(&Content::none().into())
        ));
    }

    #[test]
    fn equal_values_are_the_same() {
        assert!(same(&Variant::Bool(true), &Variant::Bool(true)));
        assert!(!same(&Variant::Bool(true), &Variant::Bool(false)));
        assert!(!same(&Variant::Bool(true), &Variant::Int32(1)));
    }

    #[test]
    fn numbers_that_differ_only_by_rounding_are_the_same() {
        let turned = |nudge: f32| {
            Variant::CFrame(CFrame::new(
                Vector3::new(1.0, 2.0 + nudge, 3.0),
                Matrix3::identity(),
            ))
        };

        assert!(same(&turned(0.0), &turned(0.000_000_2)));
        assert!(!same(&turned(0.0), &turned(0.001)));
    }

    #[test]
    fn a_number_that_is_not_a_number_is_the_same_as_itself() {
        assert!(same(
            &Variant::Float32(f32::NAN),
            &Variant::Float32(f32::NAN)
        ));
        assert!(!same(&Variant::Float32(f32::NAN), &Variant::Float32(0.0)));
    }

    #[test]
    fn a_colour_is_the_same_in_either_of_its_stored_types() {
        let bytes = Variant::Color3uint8(Color3uint8::new(255, 128, 0));
        let fractions = Variant::Color3(Color3::new(1.0, 128.0 / 255.0, 0.0));

        assert!(same(&bytes, &fractions));
        assert!(same(&fractions, &bytes));
        assert_eq!(coerced(fractions, VariantType::Color3uint8), Some(bytes));
    }

    #[test]
    fn a_number_becomes_the_stored_number_type_only_when_nothing_is_lost() {
        assert_eq!(
            coerced(Variant::Float64(3.0), VariantType::Int32),
            Some(Variant::Int32(3))
        );
        assert_eq!(coerced(Variant::Float64(3.5), VariantType::Int32), None);
        assert_eq!(
            coerced(Variant::Float64(0.5), VariantType::Float32),
            Some(Variant::Float32(0.5))
        );
        assert_eq!(
            coerced(Variant::Float64(256.0), VariantType::Enum),
            Some(Enum::from_u32(256).into())
        );
    }

    #[test]
    fn text_becomes_each_stored_kind_of_text() {
        let text = || Variant::String("rbxassetid://1".to_string());

        assert_eq!(
            coerced(text(), VariantType::ContentId),
            Some(ContentId::from("rbxassetid://1").into())
        );
        assert_eq!(
            coerced(text(), VariantType::Content),
            Some(Content::from_uri("rbxassetid://1").into())
        );
        assert_eq!(coerced(text(), VariantType::Vector3), None);
    }
}
