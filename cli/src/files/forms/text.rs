//! Reads a `.txt` file as a StringValue whose `Value` is the file's text.

use super::script;
use rbx_dom_weak::InstanceBuilder;

pub const ENDING: &str = ".txt";
pub const CLASS: &str = "StringValue";
pub const VALUE: &str = "Value";

/// Builds the StringValue a `.txt` file describes, its line endings read as LF.
pub fn read(bytes: &[u8], name: &str) -> InstanceBuilder {
    InstanceBuilder::new(CLASS)
        .with_name(name)
        .with_property(VALUE, script::text(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::Variant;

    #[test]
    fn a_text_file_becomes_a_string_value_holding_its_text() {
        let built = read(b"{\"code\": 1}\r\n", "Codes");
        let dom = rbx_dom_weak::WeakDom::new(built);
        let value = dom.root();

        assert_eq!(value.class, CLASS);
        assert_eq!(value.name, "Codes");
        assert_eq!(
            value.properties.get(&VALUE.into()),
            Some(&Variant::String("{\"code\": 1}\n".to_string()))
        );
    }
}
