use crate::core::values;
use crate::reflection;
use rbx_dom_weak::types::{
    Attributes, CFrame, Color3, Enum, Matrix3, Tags, Variant, VariantType, Vector2, Vector3,
};
use serde_json::{Map, Value, json};

pub fn resolved(class: &str, property: &str, written: &Value) -> Result<Variant, String> {
    let refusal = |why: &str| format!("{class}.{property}: {why}");
    if written.is_object() && property != ATTRIBUTES {
        return serde_json::from_value(written.clone())
            .map_err(|error| refusal(&format!("{error}")));
    }

    let Some(stored) = reflection::stored_type(class, property) else {
        return unambiguous(written)
            .ok_or_else(|| refusal("tether does not know this property, so its value needs its type, as in { \"Vector3\": [1, 2, 3] }"));
    };
    short(class, property, stored, written)
        .ok_or_else(|| refusal(&format!("{written} is not a {stored:?}")))
}

pub fn written(class: &str, property: &str, value: &Variant) -> Value {
    let short = match value {
        Variant::Bool(flag) => Some(json!(flag)),
        Variant::Float32(number) => Some(float(*number)),
        Variant::Float64(number) => Some(json!(number)),
        Variant::Int32(number) => Some(json!(number)),
        Variant::Int64(number) => Some(json!(number)),
        Variant::String(text) => Some(json!(text)),
        Variant::ContentId(content) => Some(json!(content.as_str())),
        Variant::Content(content) => content.as_uri().map(|uri| json!(uri)),
        Variant::Enum(item) => reflection::enum_of(class, property)
            .and_then(|enumeration| reflection::enum_item_name(enumeration, item.to_u32()))
            .map(|name| json!(name)),
        Variant::Vector2(vector) => Some(json!([float(vector.x), float(vector.y)])),
        Variant::Vector3(vector) => {
            Some(json!([float(vector.x), float(vector.y), float(vector.z)]))
        }
        Variant::Color3(color) => Some(json!([float(color.r), float(color.g), float(color.b)])),
        Variant::Tags(tags) => Some(json!(tags.iter().collect::<Vec<&str>>())),
        _ => None,
    };
    match short {
        Some(short) if resolved(class, property, &short).as_ref() == Ok(value) => short,
        _ => explicit(value),
    }
}

pub fn attributes(written: &Map<String, Value>) -> Result<Attributes, String> {
    let mut attributes = Attributes::new();
    for (name, written) in written {
        let value = if written.is_object() {
            serde_json::from_value(written.clone()).map_err(|error| format!("{name}: {error}"))?
        } else {
            unambiguous(written).ok_or_else(|| {
                format!("attribute {name} needs its type, as in {{ \"Vector3\": [1, 2, 3] }}")
            })?
        };
        attributes.insert(name.clone(), value);
    }
    Ok(attributes)
}

pub fn attributes_written(attributes: &Attributes) -> Map<String, Value> {
    attributes
        .iter()
        .map(|(name, value)| {
            let short = match value {
                Variant::Bool(flag) => json!(flag),
                Variant::Float64(number) if number.is_finite() => json!(number),
                Variant::String(text) => json!(text),
                other => explicit(other),
            };
            (name.clone(), short)
        })
        .collect()
}

const ATTRIBUTES: &str = "Attributes";

fn float(number: f32) -> Value {
    number
        .to_string()
        .parse::<f64>()
        .ok()
        .and_then(serde_json::Number::from_f64)
        .map_or(Value::Null, Value::Number)
}

fn explicit(value: &Variant) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn unambiguous(written: &Value) -> Option<Variant> {
    match written {
        Value::Bool(flag) => Some(Variant::Bool(*flag)),
        Value::Number(number) => Some(Variant::Float64(number.as_f64()?)),
        Value::String(text) => Some(Variant::String(text.clone())),
        _ => None,
    }
}

fn short(class: &str, property: &str, stored: VariantType, written: &Value) -> Option<Variant> {
    let numbers = || -> Option<Vec<f32>> {
        written
            .as_array()?
            .iter()
            .map(|number| Some(number.as_f64()? as f32))
            .collect()
    };
    match (stored, written) {
        (VariantType::Enum, Value::String(item)) => {
            let enumeration = reflection::enum_of(class, property)?;
            Some(Enum::from_u32(reflection::enum_item(enumeration, item)?).into())
        }
        (VariantType::Vector2, Value::Array(_)) => match numbers()?.as_slice() {
            &[x, y] => Some(Vector2::new(x, y).into()),
            _ => None,
        },
        (VariantType::Vector3, Value::Array(_)) => match numbers()?.as_slice() {
            &[x, y, z] => Some(Vector3::new(x, y, z).into()),
            _ => None,
        },
        (VariantType::Color3 | VariantType::Color3uint8, Value::Array(_)) => {
            match numbers()?.as_slice() {
                &[r, g, b] => values::coerced(Color3::new(r, g, b).into(), stored),
                _ => None,
            }
        }
        (VariantType::CFrame, Value::Array(_)) => match numbers()?.as_slice() {
            &[x, y, z, r00, r01, r02, r10, r11, r12, r20, r21, r22] => Some(
                CFrame::new(
                    Vector3::new(x, y, z),
                    Matrix3::new(
                        Vector3::new(r00, r01, r02),
                        Vector3::new(r10, r11, r12),
                        Vector3::new(r20, r21, r22),
                    ),
                )
                .into(),
            ),
            _ => None,
        },
        (VariantType::Tags, Value::Array(tags)) => {
            let tags: Option<Vec<String>> = tags
                .iter()
                .map(|tag| tag.as_str().map(str::to_string))
                .collect();
            Some(Variant::Tags(Tags::from(tags?)))
        }
        (VariantType::Attributes, Value::Object(map)) => attributes(map).ok().map(Variant::from),
        _ => values::coerced(unambiguous(written)?, stored),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::{Color3uint8, ContentId, UDim};

    fn round_trip(class: &str, property: &str, value: Variant) -> Value {
        let written = written(class, property, &value);
        assert_eq!(resolved(class, property, &written), Ok(value), "{written}");
        written
    }

    #[test]
    fn plain_values_are_written_in_the_short_form() {
        assert_eq!(
            round_trip("Part", "Anchored", Variant::Bool(true)),
            json!(true)
        );
        assert_eq!(
            round_trip("Part", "Transparency", Variant::Float32(0.1)),
            json!(0.1)
        );
        assert_eq!(
            round_trip("Part", "Size", Vector3::new(4.0, 1.0, 2.5).into()),
            json!([4.0, 1.0, 2.5])
        );
        assert_eq!(
            round_trip("Part", "Material", Enum::from_u32(256).into()),
            json!("Plastic")
        );
        assert_eq!(
            round_trip("Decal", "Texture", ContentId::from("rbxassetid://5").into()),
            json!("rbxassetid://5")
        );
        assert_eq!(
            round_trip(
                "Part",
                "Tags",
                Variant::Tags(vec!["Lit".to_string(), "Hot".to_string()].into())
            ),
            json!(["Lit", "Hot"])
        );
    }

    #[test]
    fn a_tenth_is_written_as_a_tenth() {
        let written = written("Part", "Transparency", &Variant::Float32(0.1));

        assert_eq!(written.to_string(), "0.1");
    }

    #[test]
    fn a_value_with_no_short_form_names_its_type() {
        assert_eq!(
            round_trip("Part", "Color", Color3uint8::new(255, 128, 0).into()),
            json!({ "Color3uint8": [255, 128, 0] })
        );
        assert_eq!(
            round_trip("UICorner", "CornerRadius", UDim::new(0.5, 4).into()),
            json!({ "UDim": [0.5, 4] })
        );
    }

    #[test]
    fn an_enum_item_the_database_does_not_name_is_written_as_its_number() {
        assert_eq!(
            round_trip("Part", "Material", Enum::from_u32(99_999).into()),
            json!({ "Enum": 99_999 })
        );
    }

    #[test]
    fn rojos_short_forms_are_read() {
        assert_eq!(
            resolved("Part", "Color", &json!([1, 0.5, 0])),
            Ok(Color3uint8::new(255, 128, 0).into())
        );
        assert_eq!(
            resolved("Lighting", "Brightness", &json!(2)),
            Ok(Variant::Float32(2.0))
        );
        assert_eq!(
            resolved(
                "Part",
                "CFrame",
                &json!([1, 2, 3, 1, 0, 0, 0, 1, 0, 0, 0, 1])
            ),
            Ok(CFrame::new(Vector3::new(1.0, 2.0, 3.0), Matrix3::identity()).into())
        );
    }

    #[test]
    fn a_property_the_database_does_not_know_keeps_the_type_it_names() {
        assert_eq!(
            round_trip(
                "Part",
                "NotInTheDatabase",
                Vector3::new(1.0, 2.0, 3.0).into()
            ),
            json!({ "Vector3": [1.0, 2.0, 3.0] })
        );
        assert_eq!(
            resolved("Part", "NotInTheDatabase", &json!(true)),
            Ok(Variant::Bool(true))
        );
        assert!(
            resolved("Part", "NotInTheDatabase", &json!([1, 2, 3]))
                .unwrap_err()
                .starts_with("Part.NotInTheDatabase: tether does not know this property")
        );
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_refused_with_the_property_named() {
        assert_eq!(
            resolved("Part", "Anchored", &json!("yes")),
            Err("Part.Anchored: \"yes\" is not a Bool".to_string())
        );
        assert_eq!(
            resolved("Part", "Material", &json!("Cheese")),
            Err("Part.Material: \"Cheese\" is not a Enum".to_string())
        );
    }

    #[test]
    fn attributes_round_trip_with_plain_ones_written_plainly() {
        let attributes = Attributes::new()
            .with("Cost", 12.5f64)
            .with("Owned", true)
            .with("Tint", Color3::new(1.0, 0.0, 0.0))
            .with("Label", "Cannon");

        let written = attributes_written(&attributes);

        assert_eq!(written["Cost"], json!(12.5));
        assert_eq!(written["Tint"], json!({ "Color3": [1.0, 0.0, 0.0] }));
        assert_eq!(super::attributes(&written), Ok(attributes));
    }
}
