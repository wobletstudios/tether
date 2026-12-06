use rbx_dom_weak::types::{
    BinaryString, BrickColor, Color3, Color3uint8, Content, ContentId, Enum, Variant, VariantType,
};
use serde_json::Value;

const CLOSE_ENOUGH: f64 = 1e-6;

pub fn same(one: &Variant, other: &Variant) -> bool {
    if one == other {
        return true;
    }
    let other = if one.ty() == other.ty() {
        other.clone()
    } else {
        match coerced(other.clone(), one.ty()) {
            Some(other) => other,
            None => return false,
        }
    };
    match (serde_json::to_value(one), serde_json::to_value(&other)) {
        (Ok(one), Ok(other)) => close(&one, &other),
        _ => false,
    }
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
    use rbx_dom_weak::types::{CFrame, Matrix3, Vector3};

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
