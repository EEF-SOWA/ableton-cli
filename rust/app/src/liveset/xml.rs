//! Mutable XML DOM over `quick-xml` + gzip helpers for `.als` Live Sets.

use std::io::Read;

use flate2::read::MultiGzDecoder;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::errors::{AppError, Stop};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlNode {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub text: Option<String>,
    pub tail: Option<String>,
    pub children: Vec<XmlNode>,
}

impl XmlNode {
    pub fn new(tag: impl Into<String>) -> Self {
        Self {
            tag: tag.into(),
            attrs: Vec::new(),
            text: None,
            tail: None,
            children: Vec::new(),
        }
    }

    pub fn with_attrs(tag: impl Into<String>, attrs: Vec<(String, String)>) -> Self {
        Self {
            tag: tag.into(),
            attrs,
            text: None,
            tail: None,
            children: Vec::new(),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        let value = value.into();
        if let Some((_, existing)) = self.attrs.iter_mut().find(|(k, _)| *k == key) {
            *existing = value;
        } else {
            self.attrs.push((key, value));
        }
    }

    pub fn sub_element(&mut self, tag: impl Into<String>) -> &mut XmlNode {
        self.children.push(XmlNode::new(tag));
        // INFALLIBLE: just pushed one element.
        self.children.last_mut().unwrap()
    }

    pub fn child(&self, tag: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.tag == tag)
    }

    /// Child indices from `self` down to `target`, a descendant (or self) found through `&self`.
    pub fn path_to(&self, target: &XmlNode) -> Option<Vec<usize>> {
        if std::ptr::eq(self, target) {
            return Some(Vec::new());
        }
        self.children.iter().enumerate().find_map(|(index, child)| {
            let mut path = child.path_to(target)?;
            path.insert(0, index);
            Some(path)
        })
    }

    /// The descendant at the child indices `path_to` returned.
    pub fn at_mut(&mut self, path: &[usize]) -> Option<&mut XmlNode> {
        path.iter()
            .try_fold(self, |node, &index| node.children.get_mut(index))
    }

    pub fn child_mut(&mut self, tag: &str) -> Option<&mut XmlNode> {
        self.children.iter_mut().find(|c| c.tag == tag)
    }

    /// Finds the first matching node for a slash-separated path (`a/b/c`, `*`, or `.//a/b`).
    pub fn find(&self, path: &str) -> Option<&XmlNode> {
        if let Some(rest) = path.strip_prefix(".//") {
            let parts: Vec<&str> = rest.split('/').collect();
            return find_descendant_first(self, &parts);
        }
        let mut current = self;
        for seg in path.split('/') {
            if seg.is_empty() || seg == "." {
                continue;
            }
            current = if seg == "*" {
                current.children.first()?
            } else {
                current.child(seg)?
            };
        }
        Some(current)
    }

    pub fn find_mut(&mut self, path: &str) -> Option<&mut XmlNode> {
        if path.starts_with(".//") {
            return None;
        }
        let mut current = self;
        for seg in path.split('/') {
            if seg.is_empty() || seg == "." {
                continue;
            }
            current = if seg == "*" {
                current.children.first_mut()?
            } else {
                current.child_mut(seg)?
            };
        }
        Some(current)
    }

    /// Finds all matching nodes for a slash-separated path (`a/b/*` or `.//a/b`).
    pub fn findall(&self, path: &str) -> Vec<&XmlNode> {
        let mut out = Vec::new();
        if let Some(rest) = path.strip_prefix(".//") {
            let parts: Vec<&str> = rest.split('/').collect();
            collect_descendant_matches(self, &parts, &mut out);
            return out;
        }
        let parts: Vec<&str> = path
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        collect_path_matches(self, &parts, &mut out);
        out
    }

    /// Depth-first preorder traversal of this node and all descendants.
    pub fn iter_all(&self) -> Vec<&XmlNode> {
        let mut out = Vec::new();
        collect_all(self, &mut out);
        out
    }

    /// Depth-first preorder traversal of nodes with the given tag.
    pub fn iter_tag(&self, tag: &str) -> Vec<&XmlNode> {
        let mut out = Vec::new();
        collect_tag(self, tag, &mut out);
        out
    }

    pub fn to_xml_string(&self) -> String {
        let mut buf = String::new();
        write_xml_node(self, &mut buf, false);
        buf
    }
}

fn collect_all<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlNode>) {
    out.push(node);
    for child in &node.children {
        collect_all(child, out);
    }
}

fn collect_tag<'a>(node: &'a XmlNode, tag: &str, out: &mut Vec<&'a XmlNode>) {
    if node.tag == tag {
        out.push(node);
    }
    for child in &node.children {
        collect_tag(child, tag, out);
    }
}

fn collect_path_matches<'a>(node: &'a XmlNode, parts: &[&str], out: &mut Vec<&'a XmlNode>) {
    let Some((&first, rest)) = parts.split_first() else {
        out.push(node);
        return;
    };
    for child in &node.children {
        if first == "*" || child.tag == first {
            collect_path_matches(child, rest, out);
        }
    }
}

fn find_descendant_first<'a>(node: &'a XmlNode, parts: &[&str]) -> Option<&'a XmlNode> {
    let (&first, rest) = parts.split_first()?;
    if first == "*" || node.tag == first {
        let mut hits = Vec::new();
        collect_path_matches(node, rest, &mut hits);
        if let Some(hit) = hits.into_iter().next() {
            return Some(hit);
        }
    }
    for child in &node.children {
        if let Some(hit) = find_descendant_first(child, parts) {
            return Some(hit);
        }
    }
    None
}

fn collect_descendant_matches<'a>(node: &'a XmlNode, parts: &[&str], out: &mut Vec<&'a XmlNode>) {
    let Some((&first, rest)) = parts.split_first() else {
        return;
    };
    if first == "*" || node.tag == first {
        collect_path_matches(node, rest, out);
    }
    for child in &node.children {
        collect_descendant_matches(child, parts, out);
    }
}

fn write_xml_node(node: &XmlNode, buf: &mut String, include_tail: bool) {
    buf.push('<');
    buf.push_str(&node.tag);
    for (k, v) in &node.attrs {
        buf.push(' ');
        buf.push_str(k);
        buf.push_str("=\"");
        escape_attr(v, buf);
        buf.push('"');
    }
    let has_text = node.text.as_deref().is_some_and(|t| !t.is_empty());
    if node.children.is_empty() && !has_text {
        buf.push_str(" />");
    } else {
        buf.push('>');
        if let Some(text) = &node.text {
            escape_text(text, buf);
        }
        for child in &node.children {
            write_xml_node(child, buf, true);
        }
        buf.push_str("</");
        buf.push_str(&node.tag);
        buf.push('>');
    }
    if include_tail && let Some(tail) = &node.tail {
        escape_text(tail, buf);
    }
}

fn escape_text(text: &str, buf: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => buf.push_str("&amp;"),
            '<' => buf.push_str("&lt;"),
            '>' => buf.push_str("&gt;"),
            _ => buf.push(ch),
        }
    }
}

fn escape_attr(text: &str, buf: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => buf.push_str("&amp;"),
            '<' => buf.push_str("&lt;"),
            '>' => buf.push_str("&gt;"),
            '"' => buf.push_str("&quot;"),
            '\r' => buf.push_str("&#13;"),
            '\n' => buf.push_str("&#10;"),
            '\t' => buf.push_str("&#09;"),
            _ => buf.push(ch),
        }
    }
}

/// XML 1.0 `Char`; the writer escapes markup only, so anything else makes a file expat rejects.
fn is_xml_char(ch: char) -> bool {
    matches!(ch, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

/// expat's verdict on a character, raw or referenced, that XML 1.0 does not allow.
fn require_xml_chars(text: &str) -> Result<(), String> {
    if text.chars().all(is_xml_char) {
        Ok(())
    } else {
        Err("not well-formed (invalid token)".to_string())
    }
}

/// Refuses a value the saved `.als` could not hold. Python writes it and only fails on reload.
pub fn require_xml_text(field: &str, value: &str) -> Result<(), Stop> {
    match value.chars().find(|ch| !is_xml_char(*ch)) {
        Some(ch) => Err(AppError::invalid_argument(
            format!(
                "{field} contains a character XML cannot store: U+{:04X}",
                u32::from(ch)
            ),
            "Remove control characters and other non-XML characters from the value.",
        )
        .into()),
        None => Ok(()),
    }
}

pub fn decompress_gzip(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut decoder = MultiGzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|err| err.to_string())?;
    Ok(out)
}

pub fn parse_xml(bytes: &[u8]) -> Result<XmlNode, String> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if root.is_some() && stack.is_empty() {
                    return Err("multiple root elements".to_string());
                }
                let node = build_node(&reader, &e)?;
                stack.push(node);
            }
            Ok(Event::Empty(e)) => {
                let node = build_node(&reader, &e)?;
                attach_node(node, &mut stack, &mut root)?;
            }
            Ok(Event::End(_)) => {
                let node = stack
                    .pop()
                    .ok_or_else(|| "unexpected closing tag".to_string())?;
                attach_node(node, &mut stack, &mut root)?;
            }
            Ok(Event::Text(e)) => {
                let text = e.unescape().map_err(|err| err.to_string())?;
                require_xml_chars(&text)?;
                if let Some(top) = stack.last_mut() {
                    append_text(top, &text);
                } else if !text.trim().is_empty() {
                    return Err("unexpected text outside root element".to_string());
                }
            }
            Ok(Event::CData(e)) => {
                let text = std::str::from_utf8(e.as_ref()).map_err(|err| err.to_string())?;
                require_xml_chars(text)?;
                if let Some(top) = stack.last_mut() {
                    append_text(top, text);
                } else {
                    return Err("unexpected CDATA outside root element".to_string());
                }
            }
            Ok(Event::Decl(_) | Event::Comment(_) | Event::PI(_) | Event::DocType(_)) => {}
            Ok(Event::Eof) => break,
            Err(err) => return Err(err.to_string()),
        }
    }

    if !stack.is_empty() {
        return Err("unclosed XML element".to_string());
    }
    root.ok_or_else(|| "empty XML document".to_string())
}

fn build_node(
    reader: &Reader<&[u8]>,
    e: &quick_xml::events::BytesStart<'_>,
) -> Result<XmlNode, String> {
    let tag = std::str::from_utf8(e.name().as_ref())
        .map_err(|err| err.to_string())?
        .to_string();
    let mut attrs = Vec::new();
    for attr in e.attributes() {
        let attr = attr.map_err(|err| err.to_string())?;
        let key = std::str::from_utf8(attr.key.as_ref())
            .map_err(|err| err.to_string())?
            .to_string();
        let val = attr
            .decode_and_unescape_value(reader.decoder())
            .map_err(|err| err.to_string())?
            .into_owned();
        require_xml_chars(&val)?;
        attrs.push((key, val));
    }
    Ok(XmlNode::with_attrs(tag, attrs))
}

fn attach_node(
    node: XmlNode,
    stack: &mut [XmlNode],
    root: &mut Option<XmlNode>,
) -> Result<(), String> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
        Ok(())
    } else if root.is_none() {
        *root = Some(node);
        Ok(())
    } else {
        Err("multiple root elements".to_string())
    }
}

fn append_text(top: &mut XmlNode, chunk: &str) {
    if chunk.is_empty() {
        return;
    }
    if let Some(last_child) = top.children.last_mut() {
        last_child
            .tail
            .get_or_insert_with(String::new)
            .push_str(chunk);
    } else {
        top.text.get_or_insert_with(String::new).push_str(chunk);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mutates_and_serializes_xml_round_trip() {
        let src = br#"<?xml version="1.0" encoding="UTF-8"?>
<Ableton MajorVersion="5" MinorVersion="12.0_12402"><LiveSet><Manual Value="120" /></LiveSet></Ableton>"#;
        let mut root = parse_xml(src).unwrap();
        assert_eq!(root.tag, "Ableton");
        assert_eq!(
            root.find("LiveSet/Manual").and_then(|n| n.get("Value")),
            Some("120")
        );
        root.find_mut("LiveSet/Manual")
            .unwrap()
            .set("Value", "128 & \"more\"");
        let serialized = root.to_xml_string();
        assert!(serialized.contains("<Manual Value=\"128 &amp; &quot;more&quot;\" />"));
        assert_eq!(root.findall(".//Manual").len(), 1);
    }

    #[test]
    fn xml_text_refuses_characters_outside_xml_1_0() {
        for value in ["A\u{1}B", "\u{FFFE}", "\u{FFFF}", "\u{0}"] {
            match require_xml_text("locators[0].name", value) {
                Err(Stop::Error(error)) => {
                    assert_eq!(error.code, "INVALID_ARGUMENT");
                    assert!(
                        error.message.starts_with("locators[0].name contains"),
                        "{value:?}"
                    );
                }
                _ => panic!("expected INVALID_ARGUMENT for {value:?}"),
            }
        }
        match require_xml_text("name", "A\u{1}B") {
            Err(Stop::Error(error)) => assert_eq!(
                error.message,
                "name contains a character XML cannot store: U+0001"
            ),
            _ => panic!("expected INVALID_ARGUMENT"),
        }
        for value in [
            "tab\there",
            "a\nb\r",
            "\u{D7FF}\u{E000}\u{FFFD}\u{10000}\u{10FFFF}",
            "",
        ] {
            assert!(require_xml_text("name", value).is_ok(), "{value:?}");
        }
    }

    #[test]
    fn gzip_round_trip_and_invalid_inputs() {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use std::io::Write;

        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(b"<Ableton><LiveSet /></Ableton>").unwrap();
        let gz = enc.finish().unwrap();
        let out = decompress_gzip(&gz).unwrap();
        assert_eq!(out, b"<Ableton><LiveSet /></Ableton>");
        assert!(decompress_gzip(b"not gzip").is_err());
        assert!(parse_xml(b"<Ableton><LiveSet>").is_err());
        for bad in [
            "<A V=\"a\u{1}b\" />",
            "<A V=\"&#1;\" />",
            "<A>a\u{1}b</A>",
            "<A><![CDATA[\u{1}]]></A>",
        ] {
            assert_eq!(
                parse_xml(bad.as_bytes()).err().as_deref(),
                Some("not well-formed (invalid token)"),
                "{bad:?}"
            );
        }
        assert!(parse_xml("<A V=\"a&#9;b\">x&#10;y</A>".as_bytes()).is_ok());
    }
}
