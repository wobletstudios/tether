use std::collections::HashMap;

pub const FILE_START: &[u8] = b"<roblox!\x89\xff\x0d\x0a\x1a\x0a";
const HEADER_LENGTH: usize = 32;
const ZSTD_START: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd];
const NO_COMPRESSION: u32 = 0;
const RESERVED: [u8; 4] = [0; 4];
const ZSTD_LEVEL: i32 = 0;

pub const CLASS: &str = "INST";
pub const PROPERTY: &str = "PROP";
pub const PARENTS: &str = "PRNT";
pub const END: &str = "END";

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub header: Vec<u8>,
    pub chunks: Vec<Chunk>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    pub index: u32,
    pub name: String,
    pub instances: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Property<'a> {
    pub class: u32,
    pub name: String,
    pub type_id: u8,
    pub values: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Compression {
    Plain,
    Lz4,
    Zstd,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stored<'a> {
    pub file: File,
    pub raw: Vec<Raw<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Raw<'a> {
    pub compression: Compression,
    pub bytes: &'a [u8],
}

pub fn parse(bytes: &[u8]) -> Result<File, String> {
    stored(bytes).map(|stored| stored.file)
}

pub fn stored(bytes: &[u8]) -> Result<Stored<'_>, String> {
    if !bytes.starts_with(FILE_START) || bytes.len() < HEADER_LENGTH {
        return Err("not a Roblox binary file".to_string());
    }
    let mut reader = Reader::new(&bytes[HEADER_LENGTH..]);
    let mut chunks = Vec::new();
    let mut raw = Vec::new();
    loop {
        let start = reader.bytes;
        let name = String::from_utf8_lossy(reader.take(4)?)
            .trim_end_matches('\0')
            .to_string();
        let compressed = reader.u32()? as usize;
        let length = reader.u32()? as usize;
        reader.take(RESERVED.len())?;

        let plain = compressed == NO_COMPRESSION as usize;
        let stored = reader.take(if plain { length } else { compressed })?;
        let compression = if plain {
            Compression::Plain
        } else if stored.starts_with(ZSTD_START) {
            Compression::Zstd
        } else {
            Compression::Lz4
        };
        let data = match compression {
            Compression::Plain => stored.to_vec(),
            Compression::Zstd => zstd::bulk::decompress(stored, length)
                .map_err(|error| format!("{name} chunk: {error}"))?,
            Compression::Lz4 => lz4_flex::block::decompress(stored, length)
                .map_err(|error| format!("{name} chunk: {error}"))?,
        };
        raw.push(Raw {
            compression,
            bytes: &start[..start.len() - reader.bytes.len()],
        });

        let last = name == END;
        chunks.push(Chunk { name, data });
        if last {
            return Ok(Stored {
                file: File {
                    header: bytes[..HEADER_LENGTH].to_vec(),
                    chunks,
                },
                raw,
            });
        }
    }
}

pub fn packed(chunk: &Chunk, compression: Compression) -> Result<Vec<u8>, String> {
    let payload = match compression {
        Compression::Plain => chunk.data.clone(),
        Compression::Lz4 => lz4_flex::block::compress(&chunk.data),
        Compression::Zstd => zstd::bulk::compress(&chunk.data, ZSTD_LEVEL)
            .map_err(|error| format!("{} chunk: {error}", chunk.name))?,
    };
    let compressed_length = match compression {
        Compression::Plain => NO_COMPRESSION,
        Compression::Lz4 | Compression::Zstd => payload.len() as u32,
    };
    let mut name = [0; 4];
    name[..chunk.name.len()].copy_from_slice(chunk.name.as_bytes());
    let mut bytes = name.to_vec();
    bytes.extend(compressed_length.to_le_bytes());
    bytes.extend((chunk.data.len() as u32).to_le_bytes());
    bytes.extend(RESERVED);
    bytes.extend(payload);
    Ok(bytes)
}

pub fn written(file: &File) -> Vec<u8> {
    let mut bytes = file.header.clone();
    for chunk in &file.chunks {
        let mut name = [0; 4];
        name[..chunk.name.len()].copy_from_slice(chunk.name.as_bytes());
        bytes.extend(name);
        bytes.extend(NO_COMPRESSION.to_le_bytes());
        bytes.extend((chunk.data.len() as u32).to_le_bytes());
        bytes.extend(RESERVED);
        bytes.extend(&chunk.data);
    }
    bytes
}

pub fn class(chunk: &Chunk) -> Result<Class, String> {
    let mut reader = Reader::new(&chunk.data);
    let index = reader.u32()?;
    let name = reader.string()?;
    reader.take(1)?;
    let count = reader.u32()? as usize;
    let instances = numbers(reader.take(count * BYTES_OF_A_NUMBER)?);
    Ok(Class {
        index,
        name,
        instances,
    })
}

/// The `INST` chunk with its class named otherwise, everything after the name kept.
pub fn class_renamed(chunk: &Chunk, name: &str) -> Result<Chunk, String> {
    let mut reader = Reader::new(&chunk.data);
    let index = reader.u32()?;
    reader.string()?;
    let mut data = index.to_le_bytes().to_vec();
    data.extend(counted(name.as_bytes()));
    data.extend(reader.rest());
    Ok(Chunk {
        name: CLASS.to_string(),
        data,
    })
}

pub fn classes(file: &File) -> Result<HashMap<u32, Class>, String> {
    file.chunks
        .iter()
        .filter(|chunk| chunk.name == CLASS)
        .map(|chunk| class(chunk).map(|class| (class.index, class)))
        .collect()
}

pub fn property(chunk: &Chunk) -> Result<Property<'_>, String> {
    let mut reader = Reader::new(&chunk.data);
    let class = reader.u32()?;
    let name = reader.string()?;
    let type_id = reader.take(1)?[0];
    Ok(Property {
        class,
        name,
        type_id,
        values: reader.rest(),
    })
}

pub fn property_chunk(class: u32, name: &str, type_id: u8, values: &[u8]) -> Chunk {
    let mut data = class.to_le_bytes().to_vec();
    data.extend(counted(name.as_bytes()));
    data.push(type_id);
    data.extend(values);
    Chunk {
        name: PROPERTY.to_string(),
        data,
    }
}

pub const BYTES_OF_A_NUMBER: usize = 4;

pub fn counted(bytes: &[u8]) -> Vec<u8> {
    let mut counted = (bytes.len() as u32).to_le_bytes().to_vec();
    counted.extend(bytes);
    counted
}

pub fn interleaved(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let count = bytes.len() / BYTES_OF_A_NUMBER;
    (0..count).map(move |at| {
        u32::from_be_bytes([
            bytes[at],
            bytes[at + count],
            bytes[at + 2 * count],
            bytes[at + 3 * count],
        ])
    })
}

pub fn numbers(bytes: &[u8]) -> Vec<i32> {
    let mut last: i32 = 0;
    interleaved(bytes)
        .map(|zigzag| {
            let step = (zigzag >> 1) as i32 ^ -((zigzag & 1) as i32);
            last = last.wrapping_add(step);
            last
        })
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::{InstanceBuilder, WeakDom};

    fn interleave(values: &[u32]) -> Vec<u8> {
        let mut bytes = vec![0; values.len() * BYTES_OF_A_NUMBER];
        for (at, value) in values.iter().enumerate() {
            for (place, byte) in value.to_be_bytes().into_iter().enumerate() {
                bytes[at + place * values.len()] = byte;
            }
        }
        bytes
    }

    fn folded(numbers: &[i32]) -> Vec<u8> {
        let mut last: i32 = 0;
        let zigzag: Vec<u32> = numbers
            .iter()
            .map(|&number| {
                let step = number.wrapping_sub(last);
                last = number;
                ((step << 1) ^ (step >> 31)) as u32
            })
            .collect();
        interleave(&zigzag)
    }

    fn model() -> Vec<u8> {
        let dom = WeakDom::new(
            InstanceBuilder::new("Folder")
                .with_name("Holder")
                .with_child(InstanceBuilder::new("Part").with_property("Anchored", true))
                .with_child(InstanceBuilder::new("Part").with_property("Anchored", false)),
        );
        let mut bytes = Vec::new();
        rbx_binary::to_writer(&mut bytes, &dom, &[dom.root_ref()]).unwrap();
        bytes
    }

    #[test]
    fn a_file_parses_into_its_chunks_and_ends_with_end() {
        let file = parse(&model()).unwrap();

        assert_eq!(file.chunks.last().unwrap().name, END);
        let classes = classes(&file).unwrap();
        let part = classes.values().find(|class| class.name == "Part").unwrap();
        assert_eq!(part.instances.len(), 2);
    }

    #[test]
    fn a_property_chunk_gives_its_class_name_type_and_values() {
        let file = parse(&model()).unwrap();
        let classes = classes(&file).unwrap();

        let anchored = file
            .chunks
            .iter()
            .filter(|chunk| chunk.name == PROPERTY)
            .map(|chunk| property(chunk).unwrap())
            .find(|property| property.name == "Anchored")
            .unwrap();

        assert_eq!(classes[&anchored.class].name, "Part");
        assert_eq!(anchored.type_id, 0x02);
        assert_eq!(anchored.values, [1, 0]);
    }

    #[test]
    fn a_file_written_back_reads_as_the_same_instances() {
        let bytes = model();

        let rewritten = written(&parse(&bytes).unwrap());

        let dom = rbx_binary::from_reader(rewritten.as_slice()).unwrap();
        let holder = dom.get_by_ref(dom.root().children()[0]).unwrap();
        assert_eq!(holder.children().len(), 2);
        assert_eq!(parse(&rewritten).unwrap(), parse(&bytes).unwrap());
    }

    #[test]
    fn a_file_of_another_kind_is_refused() {
        assert_eq!(
            parse(b"<roblox xmlns").unwrap_err(),
            "not a Roblox binary file"
        );
    }

    #[test]
    fn a_file_cut_short_is_refused() {
        let bytes = model();

        let refusal = parse(&bytes[..bytes.len() - 20]).unwrap_err();

        assert_eq!(refusal, "the file ends inside a chunk");
    }

    #[test]
    fn numbers_survive_folding() {
        let numbers_in = [0, 5, -1, 70_000, -1, 3, i32::MAX, i32::MIN];

        assert_eq!(numbers(&folded(&numbers_in)), numbers_in);
    }
}
