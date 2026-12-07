use crate::chunks::{self, Compression};
use log::{Level, LevelFilter, Log, Metadata, Record};
use rbx_dom_weak::WeakDom;
use rbx_dom_weak::types::{Ref, Variant};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;

const LONGEST_VALUE_SHOWN: usize = 160;

thread_local! {
    static HEARD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct Listener;

struct Read {
    dom: Result<WeakDom, rbx_binary::DecodeError>,
    heard: Vec<String>,
}

pub fn run(arguments: &[String]) -> Result<(), String> {
    let [file] = arguments else {
        return Err("dump needs one file".to_string());
    };
    let bytes = fs::read(file).map_err(|error| format!("{file}: {error}"))?;
    let dumped = serde_json::to_string_pretty(&dump(&bytes)).map_err(|error| error.to_string())?;
    println!("{dumped}");
    Ok(())
}

pub fn describe(bytes: &[u8]) -> Vec<String> {
    let mut lines = vec![format!(
        "{} bytes, sha256 {:x}",
        bytes.len(),
        Sha256::digest(bytes)
    )];
    lines.push(match chunks::list(bytes) {
        Ok(chunks) => format!("chunks: {}", compressions(&chunks)),
        Err(refusal) => format!("chunks: {refusal}"),
    });

    let read = read(bytes);
    lines.push(match &read.dom {
        Ok(dom) => format!("rbx_binary read {}", classes(dom)),
        Err(error) => format!("rbx_binary could not read it: {error}"),
    });
    lines.extend(read.heard);
    lines
}

pub fn dump(bytes: &[u8]) -> Value {
    let read = read(bytes);
    match &read.dom {
        Ok(dom) => json!({
            "roots": nodes(dom, dom.root().children()),
            "heard": read.heard,
        }),
        Err(error) => json!({ "error": error.to_string(), "heard": read.heard }),
    }
}

/// Reads a model with rbx_binary and writes what was read back out as a model.
pub fn rewritten(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let dom = rbx_binary::from_reader(bytes).map_err(|error| error.to_string())?;
    let mut written = Vec::new();
    rbx_binary::to_writer(&mut written, &dom, dom.root().children())
        .map_err(|error| error.to_string())?;
    Ok(written)
}

fn nodes(dom: &WeakDom, referents: &[Ref]) -> Vec<Value> {
    referents
        .iter()
        .filter_map(|&referent| dom.get_by_ref(referent))
        .map(|instance| {
            let properties: BTreeMap<String, String> = instance
                .properties
                .iter()
                .map(|(name, value)| (name.to_string(), shown(dom, value)))
                .collect();
            json!({
                "name": instance.name,
                "class": instance.class.as_str(),
                "properties": properties,
                "children": nodes(dom, instance.children()),
            })
        })
        .collect()
}

fn shown(dom: &WeakDom, value: &Variant) -> String {
    if let Variant::Ref(target) = value {
        return match dom.get_by_ref(*target) {
            Some(instance) => format!("-> {}", instance.name),
            None => "-> nothing".to_string(),
        };
    }
    let text = format!("{value:?}");
    if text.chars().count() <= LONGEST_VALUE_SHOWN {
        return text;
    }
    let start: String = text.chars().take(LONGEST_VALUE_SHOWN).collect();
    format!("{start}... ({} characters)", text.chars().count())
}

fn read(bytes: &[u8]) -> Read {
    let _ = log::set_logger(&Listener);
    log::set_max_level(LevelFilter::Debug);

    HEARD.with(|heard| heard.borrow_mut().clear());
    let dom = rbx_binary::from_reader(bytes);
    Read {
        dom,
        heard: HEARD.take(),
    }
}

fn compressions(chunks: &[chunks::Chunk]) -> String {
    let count = |compression| {
        chunks
            .iter()
            .filter(|chunk| chunk.compression == compression)
            .count()
    };
    [
        (Compression::Lz4, "lz4"),
        (Compression::Zstd, "zstd"),
        (Compression::None, "uncompressed"),
    ]
    .into_iter()
    .filter(|&(compression, _)| count(compression) > 0)
    .map(|(compression, name)| format!("{} {name}", count(compression)))
    .collect::<Vec<String>>()
    .join(", ")
}

fn classes(dom: &WeakDom) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for instance in dom.descendants().skip(1) {
        *counts.entry(instance.class.as_str()).or_default() += 1;
    }
    let total: usize = counts.values().sum();
    let each: Vec<String> = counts
        .iter()
        .map(|(class, count)| format!("{class} x{count}"))
        .collect();
    format!("{total} instances: {}", each.join(", "))
}

impl Log for Listener {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Debug && metadata.target().starts_with("rbx_binary")
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            let line = format!(
                "rbx_binary {}: {}",
                record.level().as_str().to_lowercase(),
                record.args()
            );
            HEARD.with(|heard| heard.borrow_mut().push(line));
        }
    }

    fn flush(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::{self, tests::recipe};

    fn model() -> Vec<u8> {
        generate::model(&recipe(&["Part=3", "Script=2", "compression=zstd"])).unwrap()
    }

    #[test]
    fn a_model_is_described_by_size_chunks_and_what_was_read() {
        let lines = describe(&model());

        assert!(lines[0].contains(" bytes, sha256 "), "{}", lines[0]);
        assert!(lines[1].starts_with("chunks: "), "{}", lines[1]);
        assert!(lines[1].contains(" zstd"), "{}", lines[1]);
        assert_eq!(
            &lines[2..],
            ["rbx_binary read 6 instances: Folder x1, Part x3, Script x2"]
        );
    }

    #[test]
    fn a_dump_shows_each_instance_with_its_properties_and_children() {
        let dumped = dump(&model());

        let folder = &dumped["roots"][0];
        assert_eq!(folder["name"], "Generated");
        assert_eq!(folder["children"][3]["name"], "Script1");
        assert_eq!(
            folder["children"][3]["properties"]["Source"],
            "String(\"return 1\\n\")"
        );
    }

    #[test]
    fn a_dump_of_unreadable_bytes_says_why() {
        let dumped = dump(b"<roblox xmlns");

        assert!(dumped["error"].is_string(), "{dumped}");
    }

    #[test]
    fn the_same_bytes_give_the_same_hash() {
        assert_eq!(describe(&model())[0], describe(&model())[0]);
    }

    #[test]
    fn bytes_rbx_binary_cannot_read_say_why() {
        let lines = describe(b"<roblox xmlns");

        assert_eq!(lines[1], "chunks: not a Roblox binary file");
        assert!(
            lines[2].starts_with("rbx_binary could not read it: "),
            "{}",
            lines[2]
        );
    }

    #[test]
    fn a_property_type_rbx_binary_does_not_know_is_heard() {
        let mut bytes = generate::model(&recipe(&["Part=1", "compression=none"])).unwrap();
        let name = b"\x08\x00\x00\x00Anchored";
        let at = bytes
            .windows(name.len())
            .position(|window| window == name)
            .unwrap();
        bytes[at + name.len()] = 0x7f;

        let lines = describe(&bytes);

        assert!(
            lines[3..]
                .iter()
                .any(|line| line.starts_with("rbx_binary warn: ")),
            "{lines:?}"
        );
    }

    #[test]
    fn only_what_rbx_binary_says_is_heard() {
        HEARD.with(|heard| heard.borrow_mut().clear());

        for target in ["rbx_reflection_database", "rbx_binary::deserializer::state"] {
            Listener.log(
                &Record::builder()
                    .target(target)
                    .level(Level::Debug)
                    .args(format_args!("said by {target}"))
                    .build(),
            );
        }

        assert_eq!(
            HEARD.take(),
            ["rbx_binary debug: said by rbx_binary::deserializer::state"]
        );
    }
}
