//! XML events are checked throughout. Only selected, bounded-depth subtrees are retained.
use crate::{Result, corrupt, invalid, unsupported};
use quick_xml::{
    NsReader, XmlVersion,
    events::{BytesStart, Event},
    name::ResolveResult,
};
use std::borrow::Cow;

pub const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub const DOC: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const VERSION: XmlVersion = XmlVersion::Implicit1_0;

#[derive(Default)]
pub struct Node {
    pub ns: String,
    pub tag: String,
    attrs: Vec<(String, String, String)>,
    pub text: String,
    pub children: Vec<Node>,
    child_seen: bool,
    keep: usize,
}
impl Node {
    pub fn is(&self, ns: &str, tag: &str) -> bool {
        self.ns == ns && self.tag == tag
    }
    pub fn attr_ns(&self, ns: &str, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, k, _)| n == ns && k == key)
            .map(|(_, _, v)| v.as_str())
    }
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attr_ns("", key)
    }
    pub fn named<'a>(&'a self, ns: &'a str, key: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |child| child.is(ns, key))
    }
    pub fn child(&self, key: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.is(MAIN, key))
    }
}

fn xml_chars(text: &str) -> bool {
    text.chars().all(|c| matches!(c,'\t'|'\r'|'\n'|' '..='\u{d7ff}'|'\u{e000}'..='\u{fffd}'|'\u{10000}'..='\u{10ffff}'))
}
fn ncname(name: &str) -> bool {
    fn first(c: char) -> bool {
        matches!(c,'a'..='z'|'A'..='Z'|'_'|'\u{c0}'..='\u{d6}'|'\u{d8}'..='\u{f6}'|'\u{f8}'..='\u{2ff}'|'\u{370}'..='\u{37d}'|'\u{37f}'..='\u{1fff}'|'\u{200c}'..='\u{200d}'|'\u{2070}'..='\u{218f}'|'\u{2c00}'..='\u{2fef}'|'\u{3001}'..='\u{d7ff}'|'\u{f900}'..='\u{fdcf}'|'\u{fdf0}'..='\u{fffd}'|'\u{10000}'..='\u{effff}')
    }
    let mut chars = name.chars();
    chars.next().is_some_and(first) && chars.all(|c| {
        first(c)
            || matches!(c,'-'|'.'|'0'..='9'|'\u{b7}'|'\u{300}'..='\u{36f}'|'\u{203f}'..='\u{2040}')
    })
}
fn qname(name: &str) -> bool {
    match name.split_once(':') {
        Some((p, n)) => ncname(p) && ncname(n),
        None => ncname(name),
    }
}
fn namespace(ns: ResolveResult<'_>) -> Result<String> {
    match ns {
        ResolveResult::Bound(n) => quick_xml::escape::unescape(n.0)
            .map(Cow::into_owned)
            .map_err(|_| corrupt()),
        ResolveResult::Unbound => Ok(String::new()),
        ResolveResult::Unknown(_) => Err(corrupt()),
    }
}
fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}
// XML requires whitespace between attributes, including in a declaration.
fn separated(tag: &BytesStart<'_>) -> Result<()> {
    let mut attributes = &tag[tag.name().0.len()..];
    while !attributes.is_empty() {
        let trimmed = attributes.trim_start_matches(xml_space);
        if trimmed.len() == attributes.len() {
            return Err(corrupt());
        }
        if trimmed.is_empty() {
            break;
        }
        let (_, value) = trimmed.split_once('=').ok_or_else(corrupt)?;
        let value = value.trim_start_matches(xml_space);
        let quote = value
            .chars()
            .next()
            .filter(|c| matches!(c, '\'' | '"'))
            .ok_or_else(corrupt)?;
        let (_, rest) = value[1..].split_once(quote).ok_or_else(corrupt)?;
        attributes = rest;
    }
    Ok(())
}
fn valid_declaration(text: &str) -> Result<()> {
    let tag = BytesStart::from_content(text, 3);
    separated(&tag)?;
    let mut attrs = tag.attributes();
    let version = attrs
        .next()
        .transpose()
        .map_err(|_| corrupt())?
        .ok_or_else(corrupt)?;
    if version.key.0 != "version" {
        return Err(corrupt());
    }
    let mut previous = 0;
    for a in attrs {
        let a = a.map_err(|_| corrupt())?;
        previous = match (a.key.0, previous) {
            ("encoding", 0)
                if a.value
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphabetic)
                    && a.value
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_')) =>
            {
                1
            }
            ("standalone", 0 | 1) if a.value == "yes" || a.value == "no" => 2,
            _ => return Err(corrupt()),
        };
    }
    Ok(())
}
fn element(reader: &NsReader<&[u8]>, tag: &BytesStart<'_>) -> Result<Node> {
    separated(tag)?;
    if !qname(tag.name().0) {
        return Err(corrupt());
    }
    let (ns, name) = reader.resolver().resolve_element(tag.name());
    let mut node = Node {
        ns: namespace(ns)?,
        tag: name.into_inner().into(),
        ..Default::default()
    };
    for attr in tag.attributes() {
        let attr = attr.map_err(|_| corrupt())?;
        if !qname(attr.key.0) || attr.value.contains('<') {
            return Err(corrupt());
        }
        let value = attr.normalized_value(VERSION).map_err(|_| corrupt())?;
        if !xml_chars(&value) {
            return Err(corrupt());
        }
        if attr.key.0 == "xmlns" || attr.key.0.starts_with("xmlns:") {
            continue;
        }
        let (ns, name) = reader.resolver().resolve_attribute(attr.key);
        let ns = namespace(ns)?;
        if node.attr_ns(&ns, name.into_inner()).is_some() {
            return Err(corrupt());
        }
        node.attrs
            .push((ns, name.into_inner().into(), value.into_owned()));
    }
    Ok(node)
}
fn declared_encoding(header: &str) -> Result<Option<String>> {
    let mut reader = NsReader::from_str(header);
    match reader.read_event().map_err(|_| corrupt())? {
        Event::Decl(d) => d
            .encoding()
            .transpose()
            .map(|e| e.map(|s| s.to_ascii_lowercase()))
            .map_err(|_| corrupt()),
        _ => Ok(None),
    }
}
fn declaration(text: &str) -> Option<&str> {
    if !text.starts_with("<?xml") || !text.as_bytes().get(5).is_some_and(u8::is_ascii_whitespace) {
        return None;
    }
    text.find("?>").map(|end| &text[..end + 2])
}
fn malformed_encoding(prefix: &str) -> crate::XlsxError {
    // Expat rejects a declaration of a DTD before reading a later malformed character.
    let mut reader = NsReader::from_str(prefix);
    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => return unsupported("DOCTYPE 선언은 지원하지 않습니다"),
            Ok(Event::Decl(_) | Event::Comment(_) | Event::PI(_)) => {}
            Ok(Event::Text(s)) if s.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) => {}
            _ => return corrupt(),
        }
    }
}
fn single_byte(raw: &[u8], encoding: &str) -> Result<String> {
    let name = encoding.replace('-', "_");
    let map = include_str!("xml_codecs.tsv")
        .lines()
        .filter_map(|row| row.split_once('\t'))
        .find(|(names, _)| names.split(',').any(|n| n == name))
        .map(|(_, map)| map)
        .ok_or_else(corrupt)?;
    let mut chars = ['\0'; 256];
    for (slot, entry) in chars.iter_mut().zip(map.as_bytes().as_chunks::<4>().0) {
        let s = std::str::from_utf8(entry).map_err(|_| corrupt())?;
        *slot = char::from_u32(u32::from_str_radix(s, 16).map_err(|_| corrupt())?)
            .ok_or_else(corrupt)?;
    }
    let mut result = String::new();
    for &byte in raw {
        let c = chars[byte as usize];
        if c == '\u{fffd}' {
            return Err(malformed_encoding(&result));
        }
        result.push(c);
    }
    Ok(result)
}
fn decode(raw: &[u8]) -> Result<Cow<'_, str>> {
    let utf16 = if raw.starts_with(&[0xff, 0xfe]) {
        Some((true, 2))
    } else if raw.starts_with(&[0xfe, 0xff]) {
        Some((false, 2))
    } else if raw.starts_with(b"<\0") {
        Some((true, 0))
    } else if raw.starts_with(b"\0<") {
        Some((false, 0))
    } else {
        None
    };
    if let Some((little, start)) = utf16 {
        let (chunks, rest) = raw[start..].as_chunks::<2>();
        let words = chunks.iter().map(|p| {
            if little {
                u16::from_le_bytes([p[0], p[1]])
            } else {
                u16::from_be_bytes([p[0], p[1]])
            }
        });
        let mut result = String::new();
        for c in char::decode_utf16(words) {
            result.push(c.map_err(|_| malformed_encoding(&result))?);
        }
        if !rest.is_empty() {
            return Err(malformed_encoding(&result));
        }
        if let Some(header) = declaration(&result)
            && let Some(enc) = declared_encoding(header)?
        {
            let endian = if little { "utf-16le" } else { "utf-16be" };
            if enc != "utf-16" && enc != endian {
                return Err(corrupt());
            }
        }
        return Ok(Cow::Owned(result));
    }
    let raw = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw);
    if raw.starts_with(b"<?xml")
        && raw.get(5).is_some_and(u8::is_ascii_whitespace)
        && let Some(end) = raw.windows(2).position(|w| w == b"?>")
        && let Some(enc) =
            declared_encoding(std::str::from_utf8(&raw[..end + 2]).map_err(|_| corrupt())?)?
        && enc != "utf-8"
    {
        return single_byte(raw, &enc).map(Cow::Owned);
    }
    std::str::from_utf8(raw).map(Cow::Borrowed).map_err(|e| {
        malformed_encoding(std::str::from_utf8(&raw[..e.valid_up_to()]).unwrap_or_default())
    })
}

pub enum Visit<'a> {
    Start(&'a [Node], &'a Node),
    End(&'a [Node], &'a Node),
}

/// The callback's start result specifies how many levels of children this element needs.
pub fn walk(
    raw: &[u8],
    expected: Option<(&str, &str)>,
    mut visit: impl FnMut(Visit<'_>) -> Result<usize>,
) -> Result<Node> {
    let text = decode(raw)?;
    let mut reader = NsReader::from_str(&text);
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().check_comments = true;
    let mut stack: Vec<Node> = Vec::new();
    let mut root = None;
    let mut first = true;
    loop {
        let event = reader.read_event().map_err(|_| corrupt())?;
        if !xml_chars(&event) {
            return Err(corrupt());
        }
        match event {
            Event::Start(tag) => {
                let mut node = element(&reader, &tag)?;
                if stack.is_empty() {
                    if root.is_some() {
                        return Err(corrupt());
                    }
                    if expected.is_some_and(|(ns, key)| !node.is(ns, key)) {
                        return Err(invalid("XML 뿌리 요소 또는 이름공간이 올바르지 않습니다"));
                    }
                }
                node.keep = visit(Visit::Start(&stack, &node))?;
                if let Some(parent) = stack.last_mut() {
                    parent.child_seen = true;
                    node.keep = node.keep.max(parent.keep.saturating_sub(1));
                }
                stack.push(node);
            }
            Event::End(_) => {
                let node = stack.pop().ok_or_else(corrupt)?;
                visit(Visit::End(&stack, &node))?;
                match stack.last_mut() {
                    Some(parent) if parent.keep > 0 => parent.children.push(node),
                    None => root = Some(node),
                    _ => {}
                }
            }
            Event::Text(t) => {
                if t.contains("]]>") {
                    return Err(corrupt());
                }
                if let Some(node) = stack.last_mut() {
                    if !node.child_seen {
                        node.text.push_str(&t.xml_content(VERSION));
                    }
                } else if !t.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) {
                    return Err(corrupt());
                }
            }
            Event::CData(t) => {
                let node = stack.last_mut().ok_or_else(corrupt)?;
                if !node.child_seen {
                    node.text.push_str(&t.xml_content(VERSION));
                }
            }
            Event::GeneralRef(r) => {
                let node = stack.last_mut().ok_or_else(corrupt)?;
                let c = match &*r {
                    "lt" => '<',
                    "gt" => '>',
                    "amp" => '&',
                    "quot" => '"',
                    "apos" => '\'',
                    _ => r
                        .resolve_char_ref()
                        .map_err(|_| corrupt())?
                        .ok_or_else(corrupt)?,
                };
                if !xml_chars(c.encode_utf8(&mut [0; 4])) {
                    return Err(corrupt());
                }
                if !node.child_seen {
                    node.text.push(c);
                }
            }
            Event::DocType(_) if root.is_none() && stack.is_empty() => {
                return Err(unsupported("DOCTYPE 선언은 지원하지 않습니다"));
            }
            Event::Decl(d) if first => {
                valid_declaration(&d)?;
            }
            Event::PI(pi) if !pi.target().eq_ignore_ascii_case("xml") => {}
            Event::Comment(_) => {}
            Event::Eof if stack.is_empty() => return root.ok_or_else(corrupt),
            _ => return Err(corrupt()),
        }
        first = false;
    }
}
pub fn tree(raw: &[u8], expected: Option<(&str, &str)>, depth: usize) -> Result<Node> {
    walk(raw, expected, |event| {
        Ok(match event {
            Visit::Start([], _) => depth,
            _ => 0,
        })
    })
}
