use std::collections::HashMap;
use std::fmt;
use std::fs;

pub const FILE_START: &[u8] = b"<roblox!\x89\xff\x0d\x0a\x1a\x0a";
const HEADER_LENGTH: usize = 32;
const ZSTD_START: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd];

#[derive(Debug, PartialEq)]
pub struct Chunk {
    pub name: String,
    pub compression: Compression,
    pub stored: usize,
    pub length: usize,
    pub detail: Detail,
}

pub struct Unpacked {
    pub name: String,
    pub compression: Compression,
    pub stored: usize,
    pub data: Vec<u8>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Compression {
    None,
    Lz4,
    Zstd,
}

#[derive(Debug, PartialEq)]
pub enum Detail {
    Class {
        class: String,
        count: u32,
    },
    Property {
        class: String,
        property: String,
        type_id: Option<u8>,
    },
    Other,
}

pub fn run(arguments: &[String]) -> Result<(), String> {
    let [file] = arguments else {
        return Err("chunks needs one file".to_string());
    };
    let bytes = fs::read(file).map_err(|error| format!("{file}: {error}"))?;
    for chunk in list(&bytes)? {
        println!("{chunk}");
    }
    Ok(())
}

pub fn list(bytes: &[u8]) -> Result<Vec<Chunk>, String> {
    let mut classes = HashMap::new();
    unpacked(bytes)?
        .into_iter()
        .map(|chunk| {
            Ok(Chunk {
                detail: detail(&chunk.name, &chunk.data, &mut classes)?,
                length: chunk.data.len(),
                name: chunk.name,
                compression: chunk.compression,
                stored: chunk.stored,
            })
        })
        .collect()
}

pub fn unpacked(bytes: &[u8]) -> Result<Vec<Unpacked>, String> {
    if !bytes.starts_with(FILE_START) || bytes.len() < HEADER_LENGTH {
        return Err("not a Roblox binary file".to_string());
    }
    let mut reader = Reader::new(&bytes[HEADER_LENGTH..]);
    let mut chunks = Vec::new();
    loop {
        let name = String::from_utf8_lossy(reader.take(4)?)
            .trim_end_matches('\0')
            .to_string();
        let compressed = reader.u32()? as usize;
        let length = reader.u32()? as usize;
        reader.take(4)?;

        let (compression, stored, data) = if compressed == 0 {
            (Compression::None, length, reader.take(length)?.to_vec())
        } else {
            let stored = reader.take(compressed)?;
            if stored.starts_with(ZSTD_START) {
                let data = zstd::bulk::decompress(stored, length)
                    .map_err(|error| format!("{name} chunk: {error}"))?;
                (Compression::Zstd, compressed, data)
            } else {
                let data = lz4_flex::block::decompress(stored, length)
                    .map_err(|error| format!("{name} chunk: {error}"))?;
                (Compression::Lz4, compressed, data)
            }
        };

        let last = name == "END";
        chunks.push(Unpacked {
            name,
            compression,
            stored,
            data,
        });
        if last {
            return Ok(chunks);
        }
    }
}

fn detail(name: &str, data: &[u8], classes: &mut HashMap<u32, String>) -> Result<Detail, String> {
    let mut reader = Reader::new(data);
    match name {
        "INST" => {
            let index = reader.u32()?;
            let class = reader.string()?;
            reader.take(1)?;
            let count = reader.u32()?;
            classes.insert(index, class.clone());
            Ok(Detail::Class { class, count })
        }
        "PROP" => {
            let index = reader.u32()?;
            let class = classes.get(&index).ok_or_else(|| {
                format!("PROP chunk for a class index {index} no INST chunk gave")
            })?;
            Ok(Detail::Property {
                class: class.clone(),
                property: reader.string()?,
                type_id: reader.take(1).ok().map(|byte| byte[0]),
            })
        }
        _ => Ok(Detail::Other),
    }
}

pub struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes }
    }

    pub fn rest(self) -> &'a [u8] {
        self.bytes
    }

    pub fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        if self.bytes.len() < count {
            return Err("the file ends inside a chunk".to_string());
        }
        let (taken, rest) = self.bytes.split_at(count);
        self.bytes = rest;
        Ok(taken)
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn string(&mut self) -> Result<String, String> {
        let length = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(length)?).into_owned())
    }
}

impl fmt::Display for Chunk {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let compression = match self.compression {
            Compression::None => "none",
            Compression::Lz4 => "lz4",
            Compression::Zstd => "zstd",
        };
        write!(
            formatter,
            "{:<4} {:>9} {:>9}  {:<4}",
            self.name, self.stored, self.length, compression
        )?;
        match &self.detail {
            Detail::Class { class, count } => write!(formatter, "  {class} x{count}"),
            Detail::Property {
                class,
                property,
                type_id: Some(type_id),
            } => write!(formatter, "  {class}.{property} type {type_id:#04x}"),
            Detail::Property {
                class,
                property,
                type_id: None,
            } => write!(formatter, "  {class}.{property} with no type"),
            Detail::Other => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::{self, tests::recipe};
    use rbx_binary::CompressionType;

    fn model(compression: CompressionType) -> Vec<u8> {
        let word = match compression {
            CompressionType::Lz4 => "compression=lz4",
            CompressionType::Zstd => "compression=zstd",
            CompressionType::None => "compression=none",
        };
        generate::model(&recipe(&["Part=3", word])).unwrap()
    }

    #[test]
    fn a_model_lists_its_classes_and_properties_and_ends_with_end() {
        let chunks = list(&model(CompressionType::Lz4)).unwrap();

        let details: Vec<&Detail> = chunks.iter().map(|chunk| &chunk.detail).collect();
        assert!(details.contains(&&Detail::Class {
            class: "Part".to_string(),
            count: 3
        }));
        assert!(details.iter().any(|detail| matches!(
            detail,
            Detail::Property { class, property, type_id: Some(_) } if class == "Part" && property == "CFrame"
        )));
        assert_eq!(chunks.last().unwrap().name, "END");
    }

    #[test]
    fn each_compression_is_read_and_named() {
        let cases = [
            (CompressionType::Lz4, Compression::Lz4),
            (CompressionType::Zstd, Compression::Zstd),
            (CompressionType::None, Compression::None),
        ];
        for (written, read) in cases {
            let chunks = list(&model(written)).unwrap();
            let class = chunks.iter().find(|chunk| chunk.name == "INST").unwrap();

            assert_eq!(class.compression, read);
        }
    }

    #[test]
    fn a_chunk_prints_as_one_line() {
        let chunk = Chunk {
            name: "PROP".to_string(),
            compression: Compression::Lz4,
            stored: 40,
            length: 96,
            detail: Detail::Property {
                class: "Part".to_string(),
                property: "CFrame".to_string(),
                type_id: Some(0x10),
            },
        };

        assert_eq!(
            chunk.to_string(),
            "PROP        40        96  lz4   Part.CFrame type 0x10"
        );
    }

    #[test]
    fn a_file_of_another_kind_is_refused() {
        assert_eq!(
            list(b"<roblox xmlns").unwrap_err(),
            "not a Roblox binary file"
        );
    }

    #[test]
    fn a_file_cut_short_is_refused() {
        let bytes = model(CompressionType::Lz4);

        let refusal = list(&bytes[..bytes.len() - 20]).unwrap_err();

        assert_eq!(refusal, "the file ends inside a chunk");
    }
}
