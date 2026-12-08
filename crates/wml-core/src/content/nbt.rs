use std::io::Read;

use flate2::read::GzDecoder;

use crate::error::{Result, WmlError};

/// Pure-Rust Minecraft NBT value supporting all standard Java Edition tag types (0..=12).
#[derive(Debug, Clone, PartialEq)]
pub enum NbtTag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    List { elem_type: u8, items: Vec<NbtTag> },
    Compound(Vec<(String, NbtTag)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl NbtTag {
    pub fn tag_id(&self) -> u8 {
        match self {
            Self::Byte(_) => 1,
            Self::Short(_) => 2,
            Self::Int(_) => 3,
            Self::Long(_) => 4,
            Self::Float(_) => 5,
            Self::Double(_) => 6,
            Self::ByteArray(_) => 7,
            Self::String(_) => 8,
            Self::List { .. } => 9,
            Self::Compound(_) => 10,
            Self::IntArray(_) => 11,
            Self::LongArray(_) => 12,
        }
    }

    pub fn as_compound(&self) -> Option<&[(String, NbtTag)]> {
        match self {
            Self::Compound(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&NbtTag> {
        self.as_compound()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_byte(&self) -> Option<i8> {
        match self {
            Self::Byte(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i32> {
        match self {
            Self::Int(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_long(&self) -> Option<i64> {
        match self {
            Self::Long(v) => Some(*v),
            _ => None,
        }
    }
}

/// Parses raw (uncompressed) NBT bytes into `(root_name, root_compound)`.
pub fn parse_nbt(bytes: &[u8]) -> Result<(String, NbtTag)> {
    let mut cursor = NbtCursor { data: bytes, pos: 0 };
    let root_type = cursor.read_u8()?;
    if root_type != 10 {
        return Err(WmlError::Config(format!(
            "Invalid NBT root tag type {root_type} (expected 10/Compound)"
        )));
    }
    let root_name = cursor.read_string()?;
    let root_val = cursor.read_payload(10)?;
    Ok((root_name, root_val))
}

/// Parses GZip-compressed NBT bytes (such as `level.dat`), falling back to raw NBT if uncompressed.
pub fn parse_gzipped_nbt(bytes: &[u8]) -> Result<(String, NbtTag)> {
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut decoder = GzDecoder::new(bytes);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| WmlError::Config(format!("Failed to decompress gzipped NBT: {e}")))?;
        parse_nbt(&out)
    } else {
        parse_nbt(bytes)
    }
}

/// Encodes `(root_name, root_compound)` into uncompressed Minecraft NBT bytes.
pub fn write_nbt(root_name: &str, root: &NbtTag) -> Result<Vec<u8>> {
    if root.tag_id() != 10 {
        return Err(WmlError::Config(
            "NBT root must be a Compound tag".into(),
        ));
    }
    let mut out = Vec::new();
    out.push(10);
    write_string(&mut out, root_name);
    write_payload(&mut out, root);
    Ok(out)
}

struct NbtCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> NbtCursor<'a> {
    fn read_exact(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.pos + n > self.data.len() {
            return Err(WmlError::Config("Unexpected EOF while parsing NBT".into()));
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_exact(1)?[0])
    }

    fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    fn read_i16(&mut self) -> Result<i16> {
        let b = self.read_exact(2)?;
        Ok(i16::from_be_bytes([b[0], b[1]]))
    }

    fn read_u16(&mut self) -> Result<u16> {
        let b = self.read_exact(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn read_i32(&mut self) -> Result<i32> {
        let b = self.read_exact(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i64(&mut self) -> Result<i64> {
        let b = self.read_exact(8)?;
        Ok(i64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_f32(&mut self) -> Result<f32> {
        let b = self.read_exact(4)?;
        Ok(f32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f64(&mut self) -> Result<f64> {
        let b = self.read_exact(8)?;
        Ok(f64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_string(&mut self) -> Result<String> {
        let len = self.read_u16()? as usize;
        let bytes = self.read_exact(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_payload(&mut self, tag_type: u8) -> Result<NbtTag> {
        match tag_type {
            1 => Ok(NbtTag::Byte(self.read_i8()?)),
            2 => Ok(NbtTag::Short(self.read_i16()?)),
            3 => Ok(NbtTag::Int(self.read_i32()?)),
            4 => Ok(NbtTag::Long(self.read_i64()?)),
            5 => Ok(NbtTag::Float(self.read_f32()?)),
            6 => Ok(NbtTag::Double(self.read_f64()?)),
            7 => {
                let len = self.read_i32()?.max(0) as usize;
                let raw = self.read_exact(len)?;
                Ok(NbtTag::ByteArray(raw.iter().map(|&b| b as i8).collect()))
            }
            8 => Ok(NbtTag::String(self.read_string()?)),
            9 => {
                let elem_type = self.read_u8()?;
                let len = self.read_i32()?.max(0) as usize;
                let mut items = Vec::with_capacity(len.min(1024));
                for _ in 0..len {
                    items.push(self.read_payload(elem_type)?);
                }
                Ok(NbtTag::List { elem_type, items })
            }
            10 => {
                let mut entries = Vec::new();
                loop {
                    let t = self.read_u8()?;
                    if t == 0 {
                        break;
                    }
                    let name = self.read_string()?;
                    let val = self.read_payload(t)?;
                    entries.push((name, val));
                }
                Ok(NbtTag::Compound(entries))
            }
            11 => {
                let len = self.read_i32()?.max(0) as usize;
                let mut arr = Vec::with_capacity(len.min(1024));
                for _ in 0..len {
                    arr.push(self.read_i32()?);
                }
                Ok(NbtTag::IntArray(arr))
            }
            12 => {
                let len = self.read_i32()?.max(0) as usize;
                let mut arr = Vec::with_capacity(len.min(1024));
                for _ in 0..len {
                    arr.push(self.read_i64()?);
                }
                Ok(NbtTag::LongArray(arr))
            }
            other => Err(WmlError::Config(format!("Unknown NBT tag type {other}"))),
        }
    }
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(u16::MAX as usize) as u16;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&bytes[..len as usize]);
}

fn write_payload(out: &mut Vec<u8>, tag: &NbtTag) {
    match tag {
        NbtTag::Byte(v) => out.push(*v as u8),
        NbtTag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtTag::ByteArray(arr) => {
            out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
            out.extend(arr.iter().map(|&b| b as u8));
        }
        NbtTag::String(s) => write_string(out, s),
        NbtTag::List { elem_type, items } => {
            out.push(*elem_type);
            out.extend_from_slice(&(items.len() as i32).to_be_bytes());
            for item in items {
                write_payload(out, item);
            }
        }
        NbtTag::Compound(entries) => {
            for (k, v) in entries {
                out.push(v.tag_id());
                write_string(out, k);
                write_payload(out, v);
            }
            out.push(0); // TAG_End
        }
        NbtTag::IntArray(arr) => {
            out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
            for v in arr {
                out.extend_from_slice(&v.to_be_bytes());
            }
        }
        NbtTag::LongArray(arr) => {
            out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
            for v in arr {
                out.extend_from_slice(&v.to_be_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn nbt_roundtrip_and_gzip_level_dat_parsing() {
        let root = NbtTag::Compound(vec![(
            "servers".into(),
            NbtTag::List {
                elem_type: 10,
                items: vec![NbtTag::Compound(vec![
                    ("name".into(), NbtTag::String("Hypixel".into())),
                    ("ip".into(), NbtTag::String("mc.hypixel.net".into())),
                    ("acceptTextures".into(), NbtTag::Byte(1)),
                ])],
            },
        )]);

        let encoded = write_nbt("", &root).expect("encode");
        let (name, decoded) = parse_nbt(&encoded).expect("decode");
        assert_eq!(name, "");
        assert_eq!(decoded, root);

        // Gzipped level.dat roundtrip
        let level = NbtTag::Compound(vec![(
            "Data".into(),
            NbtTag::Compound(vec![
                ("LevelName".into(), NbtTag::String("My Survival".into())),
                ("GameType".into(), NbtTag::Int(0)),
                ("hardcore".into(), NbtTag::Byte(0)),
                ("LastPlayed".into(), NbtTag::Long(1_733_600_000_000)),
                (
                    "Version".into(),
                    NbtTag::Compound(vec![("Name".into(), NbtTag::String("1.21.4".into()))]),
                ),
            ]),
        )]);
        let raw_level = write_nbt("", &level).expect("encode level");
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&raw_level).expect("gz write");
        let compressed = gz.finish().expect("gz finish");

        let (_, parsed_level) = parse_gzipped_nbt(&compressed).expect("parse gz");
        let data = parsed_level.get("Data").expect("Data");
        assert_eq!(data.get("LevelName").and_then(NbtTag::as_str), Some("My Survival"));
        assert_eq!(
            data.get("Version")
                .and_then(|v| v.get("Name"))
                .and_then(NbtTag::as_str),
            Some("1.21.4")
        );
    }
}
