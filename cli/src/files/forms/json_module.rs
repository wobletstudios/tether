use super::script::SOURCE;
use crate::project::without_comments;
use rbx_dom_weak::InstanceBuilder;
use serde_json::Value;
use std::fmt::Write;

pub const ENDING: &str = ".json";
pub const CLASS: &str = "ModuleScript";

const KEYWORDS: [&str; 21] = [
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local",
    "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

pub fn read(bytes: &[u8], name: &str) -> Result<InstanceBuilder, String> {
    let text = String::from_utf8_lossy(bytes);
    let value: Value =
        serde_json::from_str(&without_comments(&text)).map_err(|error| error.to_string())?;
    Ok(InstanceBuilder::new(CLASS)
        .with_name(name)
        .with_property(SOURCE, source(&value)))
}

pub fn source(value: &Value) -> String {
    let mut lua = String::from("return ");
    write_value(&mut lua, value, 0);
    lua
}

fn write_value(lua: &mut String, value: &Value, depth: usize) {
    match value {
        Value::Null => lua.push_str("nil"),
        Value::Bool(flag) => lua.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => write_number(lua, number.as_f64().unwrap_or(f64::NAN)),
        Value::String(text) => write_string(lua, text),
        Value::Array(values) => {
            lua.push('{');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    lua.push_str(", ");
                }
                write_value(lua, value, depth);
            }
            lua.push('}');
        }
        Value::Object(entries) => {
            lua.push_str("{\n");
            for (key, value) in entries {
                lua.push_str(&"\t".repeat(depth + 1));
                if is_an_identifier(key) {
                    lua.push_str(key);
                } else {
                    lua.push('[');
                    write_string(lua, key);
                    lua.push(']');
                }
                lua.push_str(" = ");
                write_value(lua, value, depth + 1);
                lua.push_str(",\n");
            }
            lua.push_str(&"\t".repeat(depth));
            lua.push('}');
        }
    }
}

fn write_number(lua: &mut String, number: f64) {
    if number.is_nan() {
        lua.push_str("0/0");
    } else if number.is_infinite() {
        lua.push_str(if number > 0.0 {
            "math.huge"
        } else {
            "-math.huge"
        });
    } else {
        let _ = write!(lua, "{number}");
    }
}

fn write_string(lua: &mut String, text: &str) {
    lua.push('"');
    for character in text.chars() {
        match character {
            '"' => lua.push_str("\\\""),
            '\r' => lua.push_str("\\r"),
            '\n' => lua.push_str("\\n"),
            '\t' => lua.push_str("\\t"),
            '\\' => lua.push_str("\\\\"),
            other => lua.push(other),
        }
    }
    lua.push('"');
}

fn is_an_identifier(key: &str) -> bool {
    let mut characters = key.chars();
    let starts_well = characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_');
    starts_well
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
        && !KEYWORDS.contains(&key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_becomes_the_luau_rojo_generates() {
        let value = json!({
            "array": [1, 2.5, "x"],
            "object": { "hello": "world", "empty": {} },
            "true": true,
            "null": null,
            "1invalid": "a \"quoted\"\nline",
        });

        assert_eq!(
            source(&value),
            "return {\n\
             \tarray = {1, 2.5, \"x\"},\n\
             \tobject = {\n\
             \t\thello = \"world\",\n\
             \t\tempty = {\n\
             \t\t},\n\
             \t},\n\
             \t[\"true\"] = true,\n\
             \tnull = nil,\n\
             \t[\"1invalid\"] = \"a \\\"quoted\\\"\\nline\",\n\
             }"
        );
    }

    #[test]
    fn a_json_file_reads_as_a_module_script() {
        let module = rbx_dom_weak::WeakDom::new(
            read(br#"{ "on": true } // kept by Rojo too"#, "Flags").unwrap(),
        );

        assert_eq!(module.root().class, CLASS);
        assert_eq!(module.root().name, "Flags");
        assert!(read(b"{ nope", "Broken").is_err());
    }
}
