use crate::{
    Limits, Result, corrupt, invalid, limit,
    xml::{self, DOC, PKG},
};
use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read},
};
use zip::ZipArchive;

pub struct Package<'a> {
    source: &'a [u8],
    zip: ZipArchive<Cursor<&'a [u8]>>,
    names: HashMap<String, usize>,
    original: Vec<String>,
}
fn raw_count(data: &[u8], offset: u64) -> Result<usize> {
    let mut tail = data
        .get(usize::try_from(offset).map_err(|_| corrupt())?..)
        .ok_or_else(corrupt)?;
    let mut count = 0;
    while tail.starts_with(b"PK\x01\x02") {
        let head = tail.get(..46).ok_or_else(corrupt)?;
        let size = |at: usize| usize::from(u16::from_le_bytes([head[at], head[at + 1]]));
        tail = tail
            .get(46 + size(28) + size(30) + size(32)..)
            .ok_or_else(corrupt)?;
        count += 1;
    }
    Ok(count)
}
impl<'a> Package<'a> {
    pub fn new(data: &'a [u8], limits: &Limits) -> Result<Self> {
        let zip = ZipArchive::new(Cursor::new(data)).map_err(|_| corrupt())?;
        let meta = zip.metadata();
        let count = if meta.has_duplicate_names() {
            raw_count(data, zip.central_directory_start())?
        } else {
            meta.len()
        };
        if count as u64 > limits.members {
            return Err(limit("압축 멤버 수 상한을 넘었습니다"));
        }
        if meta.has_duplicate_names() {
            return Err(invalid("압축 멤버 이름이 중복됩니다"));
        }
        let mut names = HashMap::new();
        let mut original = Vec::new();
        for (i, name) in zip.file_names().enumerate() {
            let name = name.map_err(|_| corrupt())?;
            let name = name
                .split('\0')
                .next()
                .unwrap_or_default()
                .replace(std::path::MAIN_SEPARATOR, "/");
            if names.insert(pytext::casefold(&name), i).is_some() {
                return Err(invalid("압축 멤버 이름이 중복됩니다"));
            }
            original.push(name);
        }
        let mut total = 0u128;
        for index in 0..meta.len() {
            let e = meta.entry(index).map_err(|_| corrupt())?;
            total += u128::from(e.size());
            if e.size() > limits.member_bytes || total > u128::from(limits.total_bytes) {
                return Err(limit("압축 전 크기 상한을 넘었습니다"));
            }
            if e.size() > 1 << 20
                && e.size() > limits.ratio.saturating_mul(e.compressed_size().max(1))
            {
                return Err(limit("압축 비율 상한을 넘었습니다"));
            }
        }
        Ok(Self {
            source: data,
            zip,
            names,
            original,
        })
    }
    pub fn find(&self, name: &str) -> Option<usize> {
        self.names.get(&pytext::casefold(name)).copied()
    }
    pub fn name(&self, index: usize) -> Result<&str> {
        self.original
            .get(index)
            .map(String::as_str)
            .ok_or_else(corrupt)
    }
    pub fn bytes(&mut self, index: usize) -> Result<Vec<u8>> {
        let meta = self.zip.metadata();
        let entry = meta.entry(index).map_err(|_| corrupt())?;
        // ZipFile opens by central-directory index. Python also checks the referenced local filename.
        let head = self
            .source
            .get(usize::try_from(entry.header_start()).map_err(|_| corrupt())?..)
            .ok_or_else(corrupt)?;
        let len = head.get(26..28).ok_or_else(corrupt)?;
        let len = usize::from(u16::from_le_bytes([len[0], len[1]]));
        if head.get(30..30 + len) != Some(entry.name_raw()) {
            return Err(corrupt());
        }
        let mut file = self.zip.by_index(index).map_err(|_| corrupt())?;
        let mut remaining = file.size();
        let mut bytes = Vec::new();
        let mut buf = [0u8; 64 * 1024];
        while remaining > 0 {
            let chunk = remaining.min(buf.len() as u64) as usize;
            let count = file.read(&mut buf[..chunk]).map_err(|_| corrupt())?;
            if count == 0 {
                return Err(invalid("압축 멤버의 실제 크기가 선언과 다릅니다"));
            }
            bytes.extend_from_slice(&buf[..count]);
            remaining -= count as u64;
        }
        if !bytes.is_empty() && crc32fast::hash(&bytes) != file.crc32() {
            return Err(corrupt());
        }
        Ok(bytes)
    }
    pub fn rels(&mut self, part: &str, required: bool) -> Result<Vec<Rel>> {
        let (dir, file) = split(part);
        let path = format!("{dir}_rels/{file}.rels");
        let Some(i) = self.find(&path) else {
            return if required {
                Err(invalid("패키지 관계 부분이 없습니다"))
            } else {
                Ok(Vec::new())
            };
        };
        let root = xml::tree(&self.bytes(i)?, Some((PKG, "Relationships")), 1)?;
        let mut ids = HashSet::new();
        root.named(PKG, "Relationship")
            .map(|node| {
                let id = node.attr("Id").unwrap_or_default();
                let kind = node.attr("Type").unwrap_or_default();
                let target = node.attr("Target");
                if id.is_empty() || kind.is_empty() || target.is_none() || !ids.insert(id) {
                    return Err(invalid("관계 속성이 없거나 관계 Id가 중복됩니다"));
                }
                Ok(Rel {
                    id: id.into(),
                    kind: kind.into(),
                    target: target.unwrap_or_default().into(),
                    external: node.attr("TargetMode") == Some("External"),
                })
            })
            .collect()
    }
    pub fn related(&self, part: &str, rel: Option<&Rel>) -> Option<usize> {
        rel.filter(|r| !r.external)
            .and_then(|r| self.find(&target(part, &r.target)))
    }
    pub fn required(&self, part: &str, rel: Option<&Rel>) -> Result<usize> {
        self.related(part, rel)
            .ok_or_else(|| invalid("관계 대상 부분이 없습니다"))
    }
}
fn split(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => path.split_at(i + 1),
        None => ("", path),
    }
}
pub fn target(part: &str, name: &str) -> String {
    let joined = if name.starts_with('/') {
        name.trim_start_matches('/').to_owned()
    } else {
        format!("{}{name}", split(part).0)
    };
    let mut parts = Vec::new();
    for item in joined.split('/') {
        match item {
            "" | "." => {}
            ".." if parts.last().is_some_and(|s| *s != "..") => {
                parts.pop();
            }
            ".." if joined.starts_with('/') => {}
            other => parts.push(other),
        }
    }
    let mut result = parts.join("/");
    if joined.starts_with('/') {
        result.insert(0, '/');
    }
    if result.is_empty() {
        ".".into()
    } else {
        result
    }
}
pub struct Rel {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub external: bool,
}
impl Rel {
    pub fn suffix(&self) -> Option<&str> {
        self.kind.strip_prefix(DOC)?.strip_prefix('/')
    }
}
pub fn first<'a>(rels: &'a [Rel], kind: &str) -> Option<&'a Rel> {
    rels.iter().find(|r| r.suffix() == Some(kind))
}
