use crate::reflection;
use rbx_dom_weak::InstanceBuilder;
use rbx_dom_weak::types::{Enum, Variant};

pub const SOURCE: &str = "Source";
pub const RUN_CONTEXT: &str = "RunContext";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Script {
    Module,
    Server,
    Client,
    Plugin,
    Local,
    Legacy,
}

impl Script {
    pub fn ending(self) -> &'static str {
        match self {
            Script::Module => ".luau",
            Script::Server => ".server.luau",
            Script::Client => ".client.luau",
            Script::Plugin => ".plugin.luau",
            Script::Local => ".local.luau",
            Script::Legacy => ".legacy.luau",
        }
    }

    pub fn class(self, emits_legacy: bool) -> &'static str {
        match (self, emits_legacy) {
            (Script::Module, _) => "ModuleScript",
            (Script::Local, _) | (Script::Client, true) => "LocalScript",
            _ => "Script",
        }
    }

    pub fn run_context(self, emits_legacy: bool) -> Option<&'static str> {
        match (self, emits_legacy) {
            (Script::Server, false) => Some("Server"),
            (Script::Client, false) => Some("Client"),
            (Script::Plugin, _) => Some("Plugin"),
            _ => None,
        }
    }

    pub fn of(class: &str, run_context: Option<&Variant>, emits_legacy: bool) -> Option<Script> {
        let context = match run_context {
            Some(Variant::Enum(item)) => reflection::enum_item_name(RUN_CONTEXT, item.to_u32()),
            _ => None,
        };
        Some(match (class, context, emits_legacy) {
            ("ModuleScript", _, _) => Script::Module,
            ("LocalScript", _, true) => Script::Client,
            ("LocalScript", _, false) => Script::Local,
            ("Script", Some("Plugin"), _) => Script::Plugin,
            ("Script", Some("Client"), false) => Script::Client,
            ("Script", Some("Server"), false) => Script::Server,
            ("Script", _, true) => Script::Server,
            ("Script", _, false) => Script::Legacy,
            _ => return None,
        })
    }
}

pub fn read(script: Script, name: &str, bytes: &[u8], emits_legacy: bool) -> InstanceBuilder {
    let mut builder = InstanceBuilder::new(script.class(emits_legacy))
        .with_name(name)
        .with_property(SOURCE, text(bytes));
    if let Some(item) = script
        .run_context(emits_legacy)
        .and_then(|context| reflection::enum_item(RUN_CONTEXT, context))
    {
        builder.add_property(RUN_CONTEXT, Enum::from_u32(item));
    }
    builder
}

pub fn text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    text.replace("\r\n", "\n")
}

pub fn written(source: &str, existing: Option<&[u8]>) -> Vec<u8> {
    let ends_lines_with_crlf =
        existing.is_some_and(|bytes| bytes.windows(2).any(|pair| pair == b"\r\n"));
    if ends_lines_with_crlf {
        source
            .replace("\r\n", "\n")
            .replace('\n', "\r\n")
            .into_bytes()
    } else {
        source.as_bytes().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(name: &str) -> Variant {
        Enum::from_u32(reflection::enum_item(RUN_CONTEXT, name).unwrap()).into()
    }

    #[test]
    fn each_ending_gives_a_class_by_whether_legacy_scripts_are_emitted() {
        assert_eq!(Script::Server.class(true), "Script");
        assert_eq!(Script::Client.class(true), "LocalScript");
        assert_eq!(Script::Client.class(false), "Script");
        assert_eq!(Script::Client.run_context(false), Some("Client"));
        assert_eq!(Script::Server.run_context(true), None);
        assert_eq!(Script::Module.class(false), "ModuleScript");
    }

    #[test]
    fn a_script_gets_the_ending_that_reads_back_as_itself() {
        for emits_legacy in [true, false] {
            for script in [
                Script::Module,
                Script::Server,
                Script::Client,
                Script::Plugin,
            ] {
                let built = read(script, "S", b"", emits_legacy);
                let class = script.class(emits_legacy);
                let run_context = script.run_context(emits_legacy).map(context);

                assert_eq!(
                    Script::of(class, run_context.as_ref(), emits_legacy),
                    Some(script),
                    "{script:?} with legacy {emits_legacy}"
                );
                assert_eq!(built.has_property(RUN_CONTEXT), run_context.is_some());
            }
        }
        assert_eq!(Script::of("LocalScript", None, false), Some(Script::Local));
        assert_eq!(Script::of("Script", None, false), Some(Script::Legacy));
        assert_eq!(Script::of("Part", None, true), None);
    }

    #[test]
    fn reading_turns_crlf_into_lf_and_touches_nothing_else() {
        assert_eq!(text(b"a\r\nb\n\n"), "a\nb\n\n");
        assert_eq!(text(b"\xef\xbb\xbfreturn 1"), "return 1");
        assert_eq!(text(b"no newline"), "no newline");
    }

    #[test]
    fn writing_keeps_the_line_endings_the_file_already_has() {
        assert_eq!(written("a\nb\n", Some(b"x\r\ny\r\n")), b"a\r\nb\r\n");
        assert_eq!(written("a\nb\n", Some(b"x\ny\n")), b"a\nb\n");
        assert_eq!(written("a\nb\n", None), b"a\nb\n");
    }
}
