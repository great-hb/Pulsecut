//! Read Unity asset bundles without running anything in them.
use anyhow::{bail, ensure, Context, Result};
use std::{collections::HashMap, ops::Index};

const BLOCK_LIMIT: usize = 128 << 20;
const TOTAL_LIMIT: usize = 256 << 20;

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let rest = self.data.get(self.at..).unwrap_or_default();
        let part = rest.get(..n).context("Damaged game file")?;
        self.at += n;
        Ok(part)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into()?)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    /// Bundles use big-endian numbers and the files inside little-endian ones.
    fn big(&mut self) -> Result<usize> {
        Ok(u32::from_be_bytes(self.array()?) as usize)
    }
    fn big_long(&mut self) -> Result<usize> {
        Ok(u64::from_be_bytes(self.array()?) as usize)
    }
    fn small(&mut self) -> Result<usize> {
        Ok(u32::from_le_bytes(self.array()?) as usize)
    }
    fn long(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.array()?))
    }
    fn align(&mut self, n: usize) {
        self.at = self.at.next_multiple_of(n);
    }
    fn string(&mut self) -> Result<String> {
        let rest = self.data.get(self.at..).unwrap_or_default();
        let end = rest.iter().position(|&b| b == 0);
        let text = self.take(end.context("Damaged game file")?)?;
        self.at += 1;
        Ok(String::from_utf8_lossy(text).into())
    }
}

fn lz4(data: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut r = Reader::new(data);
    let mut out = Vec::with_capacity(size);
    let length = |r: &mut Reader, first: u8| -> Result<usize> {
        let mut n = first as usize;
        if n == 15 {
            loop {
                let more = r.byte()?;
                n += more as usize;
                if more != 255 {
                    break;
                }
            }
        }
        Ok(n)
    };
    while r.at < data.len() {
        let token = r.byte()?;
        let count = length(&mut r, token >> 4)?;
        out.extend_from_slice(r.take(count)?);
        if r.at == data.len() {
            break;
        }
        let back = u16::from_le_bytes(r.array()?) as usize;
        let count = length(&mut r, token & 15)? + 4;
        ensure!(
            back > 0 && back <= out.len() && out.len() + count <= size,
            "Damaged game file"
        );
        let start = out.len() - back;
        if back >= count {
            out.extend_from_within(start..start + count);
        } else {
            for i in start..start + count {
                out.push(out[i]);
            }
        }
    }
    ensure!(out.len() == size, "Damaged game file");
    Ok(out)
}
fn unpack(data: &[u8], size: usize, kind: usize) -> Result<Vec<u8>> {
    ensure!(size <= BLOCK_LIMIT, "Game file is too large");
    match kind & 63 {
        0 => Ok(data.into()),
        1 => {
            use lzma_rs::decompress::{Options, UnpackedSize};
            let options = Options {
                unpacked_size: UnpackedSize::UseProvided(Some(size as u64)),
                ..Options::default()
            };
            let mut out = Vec::with_capacity(size);
            lzma_rs::lzma_decompress_with_options(&mut &data[..], &mut out, &options)
                .ok()
                .context("Damaged game file")?;
            Ok(out)
        }
        2 | 3 => lz4(data, size),
        _ => bail!("Unknown compression"),
    }
}

struct Part {
    name: String,
    start: usize,
    length: usize,
}
/// A bundle whose content is still compressed.
pub struct Bundle<'a> {
    packed: Reader<'a>,
    blocks: Vec<(usize, usize, usize)>,
    parts: Vec<Part>,
}
impl<'a> Bundle<'a> {
    pub fn new(data: &'a [u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        ensure!(r.string()? == "UnityFS", "Not a readable game file");
        let version = r.big()?;
        r.string()?;
        r.string()?;
        let (total, packed, size, flags) = (r.big_long()?, r.big()?, r.big()?, r.big()?);
        if version >= 7 {
            r.align(16);
        }
        let info = if flags & 0x80 != 0 {
            let start = total.checked_sub(packed).context("Damaged game file")?;
            data.get(start..total).context("Damaged game file")?
        } else {
            r.take(packed)?
        };
        if flags & 0x200 != 0 {
            r.align(16);
        }
        let info = unpack(info, size, flags)?;
        let mut info = Reader {
            data: &info,
            at: 16,
        };
        let mut blocks = Vec::new();
        for _ in 0..info.big()? {
            let kind = |v: [u8; 2]| u16::from_be_bytes(v) as usize;
            blocks.push((info.big()?, info.big()?, kind(info.array()?)));
        }
        let mut parts = Vec::new();
        for _ in 0..info.big()? {
            let (start, length, _) = (info.big_long()?, info.big_long()?, info.big()?);
            let name = info.string()?;
            parts.push(Part {
                name,
                start,
                length,
            });
        }
        Ok(Self {
            packed: r,
            blocks,
            parts,
        })
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|p| &*p.name)
    }
    /// Unpack everything and read the objects of the first serialized file.
    pub fn open(mut self) -> Result<Opened> {
        let size: usize = self.blocks.iter().map(|b| b.0).sum();
        ensure!(size <= TOTAL_LIMIT, "Game file is too large");
        let mut data = Vec::with_capacity(size);
        for (size, packed, kind) in self.blocks {
            data.extend(unpack(self.packed.take(packed)?, size, kind)?);
        }
        let mut files = HashMap::new();
        let mut main = None;
        for p in self.parts {
            let end = p.start.checked_add(p.length);
            let part = end.and_then(|end| data.get(p.start..end));
            let part = part.context("Damaged game file")?.to_vec();
            let lower = p.name.to_lowercase();
            let resource = lower.ends_with(".ress") || lower.ends_with(".resource");
            if main.is_none() && !resource {
                main = Some(Asset::new(part)?);
            } else {
                files.insert(p.name, part);
            }
        }
        let asset = main.context("Not a readable game file")?;
        Ok(Opened { files, asset })
    }
}
pub struct Opened {
    files: HashMap<String, Vec<u8>>,
    pub asset: Asset,
}
impl Opened {
    /// Data an object keeps in another file of the bundle.
    pub fn slice(&self, source: &str, offset: usize, size: usize) -> Result<&[u8]> {
        let name = source.rsplit('/').next().unwrap_or(source);
        let file = self.files.get(name).context("Game file is incomplete")?;
        let part = file.get(offset..).and_then(|rest| rest.get(..size));
        part.context("Game file is incomplete")
    }
}

/// Names Unity stores by offset instead of repeating them in every file.
const COMMON: &str = "AABB\0AnimationClip\0AnimationCurve\0AnimationState\0Array\0Base\0BitField\0\
bitset\0bool\0char\0ColorRGBA\0Component\0data\0deque\0double\0dynamic_array\0FastPropertyName\0\
first\0float\0Font\0GameObject\0Generic Mono\0GradientNEW\0GUID\0GUIStyle\0int\0list\0long long\0\
map\0Matrix4x4f\0MdFour\0MonoBehaviour\0MonoScript\0m_ByteSize\0m_Curve\0m_EditorClassIdentifier\0\
m_EditorHideFlags\0m_Enabled\0m_ExtensionPtr\0m_GameObject\0m_Index\0m_IsArray\0m_IsStatic\0\
m_MetaFlag\0m_Name\0m_ObjectHideFlags\0m_PrefabInternal\0m_PrefabParentObject\0m_Script\0\
m_StaticEditorFlags\0m_Type\0m_Version\0Object\0pair\0PPtr<Component>\0PPtr<GameObject>\0\
PPtr<Material>\0PPtr<MonoBehaviour>\0PPtr<MonoScript>\0PPtr<Object>\0PPtr<Prefab>\0PPtr<Sprite>\0\
PPtr<TextAsset>\0PPtr<Texture>\0PPtr<Texture2D>\0PPtr<Transform>\0Prefab\0Quaternionf\0Rectf\0\
RectInt\0RectOffset\0second\0set\0short\0size\0SInt16\0SInt32\0SInt64\0SInt8\0staticvector\0\
string\0TextAsset\0TextMesh\0Texture\0Texture2D\0Transform\0TypelessData\0UInt16\0UInt32\0\
UInt64\0UInt8\0unsigned int\0unsigned long long\0unsigned short\0vector\0Vector2f\0Vector3f\0\
Vector4f\0m_ScriptingClassIdentifier\0Gradient\0Type*\0int2_storage\0int3_storage\0BoundsInt\0\
m_CorrespondingSourceObject\0m_PrefabInstance\0m_PrefabAsset\0FileSize\0Hash128\0\
RenderingLayerMask\0";

struct Node {
    kind: String,
    name: String,
    aligned: bool,
    children: Vec<usize>,
}
struct Type {
    class: i32,
    tree: Vec<Node>,
}
struct Object {
    key: i64,
    start: usize,
    size: usize,
    kind: usize,
}
/// One serialized file with its objects, read through their type trees.
pub struct Asset {
    data: Vec<u8>,
    types: Vec<Type>,
    objects: Vec<Object>,
    places: HashMap<i64, usize>,
    /// Other files that references with a file number point to.
    pub links: Vec<String>,
}

fn name(strings: &[u8], at: usize) -> String {
    let (strings, at) = match at >> 31 {
        0 => (strings, at),
        _ => (COMMON.as_bytes(), at & 0x7fff_ffff),
    };
    // Newer Unity names missing from the list only occur in unused types.
    let rest = strings.get(at..).unwrap_or_default();
    let text = rest.split(|&b| b == 0).next().unwrap_or_default();
    String::from_utf8_lossy(text).into()
}
impl Type {
    fn read(r: &mut Reader, version: usize) -> Result<Self> {
        let class = r.small()? as i32;
        r.take(3)?;
        r.take(if class == 114 { 32 } else { 16 })?;
        let (count, text) = (r.small()?, r.small()?);
        let size = if version >= 19 { 32 } else { 24 };
        let nodes = r.take(count.checked_mul(size).context("Damaged game file")?)?;
        let strings = r.take(text)?;
        if version >= 21 {
            let extra = r.small()?;
            r.take(extra.checked_mul(4).context("Damaged game file")?)?;
        }
        let mut tree: Vec<Node> = Vec::with_capacity(count);
        let mut above: Vec<usize> = Vec::new();
        for (i, raw) in nodes.chunks_exact(size).enumerate() {
            let mut n = Reader { data: raw, at: 4 };
            let (kind, title) = (n.small()?, n.small()?);
            n.take(8)?;
            above.truncate(raw[2] as usize);
            if let Some(&parent) = above.last() {
                tree[parent].children.push(i);
            }
            above.push(i);
            tree.push(Node {
                kind: name(strings, kind),
                name: name(strings, title),
                aligned: n.small()? & 0x4000 != 0,
                children: vec![],
            });
        }
        Ok(Self { class, tree })
    }
    fn value(&self, i: usize, r: &mut Reader) -> Result<Field> {
        let node = self.tree.get(i).context("Damaged game file")?;
        let children = &node.children;
        let array = children.first().map(|&c| &self.tree[c]);
        let out = if let Some(array) = array.filter(|c| c.kind == "Array") {
            let size = r.small()?;
            let item = *array.children.get(1).context("Damaged game file")?;
            let out = if matches!(&*self.tree[item].kind, "UInt8" | "char") {
                let raw = r.take(size)?;
                match &*node.kind {
                    "string" => Field::Text(String::from_utf8_lossy(raw).into()),
                    _ => Field::Bytes(raw.into()),
                }
            } else {
                let mut out = Vec::new();
                for _ in 0..size {
                    ensure!(r.at < r.data.len(), "Damaged game file");
                    out.push(self.value(item, r)?);
                }
                Field::List(out)
            };
            if array.aligned {
                r.align(4);
            }
            out
        } else if node.kind == "TypelessData" {
            let size = r.small()?;
            let out = Field::Bytes(r.take(size)?.into());
            r.align(4);
            out
        } else if children.is_empty() {
            Field::number(&node.kind, r)?
        } else {
            let read = |&c: &usize| Ok((self.tree[c].name.clone(), self.value(c, r)?));
            Field::Map(children.iter().map(read).collect::<Result<_>>()?)
        };
        if node.aligned {
            r.align(4);
        }
        Ok(out)
    }
}
impl Asset {
    fn new(data: Vec<u8>) -> Result<Self> {
        let mut r = Reader::new(&data);
        let (_, _, version, mut base) = (r.big()?, r.big()?, r.big()?, r.big()?);
        ensure!(version >= 17 && r.byte()? == 0, "Unknown game file version");
        r.take(3)?;
        if version >= 22 {
            let (_, _) = (r.big()?, r.big_long()?);
            base = r.big_long()?;
            r.take(8)?;
        }
        r.string()?;
        r.take(4)?;
        ensure!(r.byte()? != 0, "Game file has no type information");
        let mut types = Vec::new();
        for _ in 0..r.small()? {
            types.push(Type::read(&mut r, version)?);
        }
        let mut objects = Vec::new();
        for _ in 0..r.small()? {
            r.align(4);
            let key = r.long()?;
            let start = if version >= 22 {
                r.long()? as usize
            } else {
                r.small()?
            };
            let (size, kind) = (r.small()?, r.small()?);
            ensure!(kind < types.len(), "Damaged game file");
            let start = base.checked_add(start).context("Damaged game file")?;
            objects.push(Object {
                key,
                start,
                size,
                kind,
            });
        }
        let mut links = Vec::new();
        for _ in 0..r.small()? {
            r.take(4)?;
            r.align(4);
            r.take(8)?;
        }
        for _ in 0..r.small()? {
            r.string()?;
            r.take(20)?;
            links.push(r.string()?);
        }
        let places = objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.key, i))
            .collect();
        Ok(Self {
            data,
            types,
            objects,
            places,
            links,
        })
    }
    /// Key and class of every object.
    pub fn objects(&self) -> impl Iterator<Item = (i64, i32)> + '_ {
        let class = |o: &Object| (o.key, self.types[o.kind].class);
        self.objects.iter().map(class)
    }
    fn body(&self, key: i64) -> Result<(&Type, Reader<'_>)> {
        let &place = self.places.get(&key).context("Game file is incomplete")?;
        let o = &self.objects[place];
        let body = self.data.get(o.start..).and_then(|rest| rest.get(..o.size));
        let body = Reader::new(body.context("Damaged game file")?);
        Ok((&self.types[o.kind], body))
    }
    /// Whether objects of this type have a field with this name.
    pub fn has(&self, key: i64, field: &str) -> bool {
        self.body(key)
            .is_ok_and(|(t, _)| t.tree.iter().any(|n| n.name == field))
    }
    pub fn value(&self, key: i64) -> Result<Field> {
        let (kind, mut body) = self.body(key)?;
        kind.value(0, &mut body)
    }
    /// The content of a text object, which may hold any bytes.
    pub fn text(&self, key: i64) -> Result<&[u8]> {
        let (_, mut r) = self.body(key)?;
        let size = r.small()?;
        r.take(size)?;
        r.align(4);
        let size = r.small()?;
        r.take(size)
    }
}

/// A value of an object. Missing fields read as null, 0 or empty.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    Null,
    Whole(i64),
    Real(f64),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<Field>),
    Map(Vec<(String, Field)>),
}
impl Field {
    fn number(kind: &str, r: &mut Reader) -> Result<Self> {
        Ok(match kind {
            "bool" | "char" | "UInt8" => Self::Whole(r.byte()? as i64),
            "SInt8" => Self::Whole(r.byte()? as i8 as i64),
            "short" | "SInt16" => Self::Whole(i16::from_le_bytes(r.array()?) as i64),
            "unsigned short" | "UInt16" => Self::Whole(u16::from_le_bytes(r.array()?) as i64),
            "int" | "SInt32" => Self::Whole(i32::from_le_bytes(r.array()?) as i64),
            "unsigned int" | "UInt32" | "Type*" => Self::Whole(r.small()? as i64),
            "long long" | "SInt64" | "unsigned long long" | "UInt64" | "FileSize" => {
                Self::Whole(r.long()?)
            }
            "float" => Self::Real(f32::from_le_bytes(r.array()?) as f64),
            "double" => Self::Real(f64::from_le_bytes(r.array()?)),
            // An object type without fields of its own.
            _ => Self::Null,
        })
    }
    pub fn whole(&self) -> i64 {
        match self {
            Self::Whole(n) => *n,
            _ => 0,
        }
    }
    pub fn size(&self) -> usize {
        self.whole().max(0) as usize
    }
    pub fn real(&self) -> f64 {
        match self {
            Self::Real(n) => *n,
            Self::Whole(n) => *n as f64,
            _ => 0.,
        }
    }
    pub fn text(&self) -> &str {
        match self {
            Self::Text(s) => s,
            _ => "",
        }
    }
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Bytes(b) => b,
            _ => &[],
        }
    }
    pub fn list(&self) -> &[Field] {
        match self {
            Self::List(l) => l,
            _ => &[],
        }
    }
    /// The object a reference points to, or 0 for none.
    pub fn target(&self) -> i64 {
        self["m_PathID"].whole()
    }
}
impl Index<&str> for Field {
    type Output = Field;
    fn index(&self, name: &str) -> &Field {
        let fields = match self {
            Self::Map(fields) => &fields[..],
            _ => &[],
        };
        let found = fields.iter().find(|(key, _)| key == name);
        found.map_or(&Self::Null, |(_, v)| v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lz4_repeats_overlapping_matches_and_rejects_damage() {
        // Two literals, then a match of 8 bytes from 2 bytes back.
        let packed = [0x24, b'a', b'b', 2, 0];
        assert_eq!(lz4(&packed, 10).unwrap(), b"ababababab");
        assert!(lz4(&packed, 9).is_err());
        assert!(lz4(&[0x24, b'a', b'b', 3, 0], 10).is_err());
        assert!(lz4(&[0x24, b'a', b'b', 2], 10).is_err());
    }
}
