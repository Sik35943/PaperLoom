//! Compact PDF font encoding (ToUnicode CMap + WinAnsi/MacRoman/Standard/Differences),
//! PDF text string decoding, and /Outlines TOC extraction — replaces lopdf's 435 KB
//! `Glyph::from_name` and 200 KB `encoding_rs` dependency so LTO dead-strips both.
use super::{LinkTarget, PdfLink, Rect, TocItem};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::HashMap;

pub(super) struct FontEncoding {
    to_unicode: HashMap<u32, String>,
    two_byte: bool,
    single: [Option<char>; 256],
    single_str: HashMap<u8, &'static str>,
}

impl FontEncoding {
    pub(super) fn parse(doc: &Document, dict: &Dictionary) -> Self {
        let mut enc = Self {
            to_unicode: HashMap::new(),
            two_byte: dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type0"),
            single: win_ansi_table(),
            single_str: HashMap::new(),
        };

        // 1. Base encoding & /Differences
        if let Ok(obj) = dict.get_deref(b"Encoding", doc) {
            match obj {
                Object::Name(name) => enc.apply_base(name),
                Object::Dictionary(ed) => {
                    if let Ok(base) = ed.get(b"BaseEncoding").and_then(Object::as_name) {
                        enc.apply_base(base);
                    }
                    if let Ok(diffs) = ed.get_deref(b"Differences", doc).and_then(Object::as_array)
                    {
                        let mut code = 0usize;
                        for item in diffs {
                            match item {
                                Object::Integer(n) if *n >= 0 => code = *n as usize,
                                Object::Name(gname) => {
                                    if code < 256 {
                                        if let Some(s) = glyph_name_to_str(gname) {
                                            let mut chars = s.chars();
                                            let first = chars.next();
                                            if chars.next().is_none() {
                                                enc.single[code] = first;
                                                enc.single_str.remove(&(code as u8));
                                            } else {
                                                enc.single[code] = None;
                                                enc.single_str.insert(code as u8, s);
                                            }
                                        } else if let Some(ch) = glyph_name_to_char(gname) {
                                            enc.single[code] = Some(ch);
                                            enc.single_str.remove(&(code as u8));
                                        }
                                    }
                                    code = code.saturating_add(1);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        // 2. /ToUnicode CMap stream
        if let Ok(obj) = dict.get_deref(b"ToUnicode", doc) {
            if let Ok(stream) = obj.as_stream() {
                if let Ok(raw) = stream.decompressed_content_with_limit(4 << 20) {
                    parse_cmap(&raw, &mut enc.to_unicode, &mut enc.two_byte);
                } else {
                    parse_cmap(&stream.content, &mut enc.to_unicode, &mut enc.two_byte);
                }
            }
        }

        enc
    }

    fn apply_base(&mut self, name: &[u8]) {
        self.single = match name {
            b"MacRomanEncoding" => mac_roman_table(),
            b"StandardEncoding" => standard_table(),
            b"PDFDocEncoding" => pdf_doc_table(),
            _ => win_ansi_table(),
        };
    }

    pub(super) fn decode(&self, bytes: &[u8]) -> String {
        if !self.to_unicode.is_empty() {
            let mut out = String::with_capacity(bytes.len());
            if self.two_byte && bytes.len() >= 2 {
                let mut i = 0;
                while i + 1 < bytes.len() {
                    let code = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as u32;
                    if let Some(s) = self.to_unicode.get(&code) {
                        out.push_str(s);
                        i += 2;
                    } else if let Some(s) = self.to_unicode.get(&(bytes[i] as u32)) {
                        out.push_str(s);
                        i += 1;
                    } else {
                        if let Some(ch) = char::from_u32(code).filter(|c| !c.is_control()) {
                            out.push(ch);
                        }
                        i += 2;
                    }
                }
                if i < bytes.len() {
                    if let Some(s) = self.to_unicode.get(&(bytes[i] as u32)) {
                        out.push_str(s);
                    }
                }
                return out;
            }
            for &b in bytes {
                if let Some(s) = self.to_unicode.get(&(b as u32)) {
                    out.push_str(s);
                } else if let Some(s) = self.single_str.get(&b) {
                    out.push_str(s);
                } else if let Some(ch) = self.single[b as usize] {
                    out.push(ch);
                }
            }
            return out;
        }
        if self.two_byte && bytes.len().is_multiple_of(2) {
            let mut out = String::with_capacity(bytes.len() / 2);
            for pair in bytes.as_chunks::<2>().0 {
                let code = u16::from_be_bytes([pair[0], pair[1]]);
                if let Some(ch) = char::from_u32(code as u32).filter(|c| !c.is_control()) {
                    out.push(ch);
                }
            }
            return out;
        }
        let mut out = String::with_capacity(bytes.len());
        for &b in bytes {
            if let Some(s) = self.single_str.get(&b) {
                out.push_str(s);
            } else if let Some(ch) = self.single[b as usize] {
                out.push(ch);
            }
        }
        out
    }
}

fn parse_hex(s: &[u8]) -> Option<u32> {
    let mut v = 0u32;
    let mut any = false;
    for &b in s {
        let d = match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'a'..=b'f' => (b - b'a' + 10) as u32,
            b'A'..=b'F' => (b - b'A' + 10) as u32,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        v = (v << 4) | d;
        any = true;
    }
    any.then_some(v)
}

fn decode_utf16be_hex(s: &[u8]) -> Option<String> {
    let mut bytes = Vec::with_capacity(s.len() / 2);
    let mut hi: Option<u8> = None;
    for &b in s {
        let d = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        if let Some(h) = hi.take() {
            bytes.push((h << 4) | d);
        } else {
            hi = Some(d);
        }
    }
    if bytes.is_empty() {
        return None;
    }
    if bytes.len() == 1 {
        return char::from_u32(bytes[0] as u32).map(|c| c.to_string());
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_be_bytes(*c))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn next_hex<'a>(data: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let rest = &data[*pos..];
    let start = rest.iter().position(|&b| b == b'<')?;
    let abs_start = *pos + start + 1;
    let end = data[abs_start..].iter().position(|&b| b == b'>')?;
    *pos = abs_start + end + 1;
    Some(&data[abs_start..abs_start + end])
}

fn parse_cmap(raw: &[u8], map: &mut HashMap<u32, String>, two_byte: &mut bool) {
    // Check codespacerange width
    if let Some(cs_start) = find_sub(raw, b"begincodespacerange") {
        let slice = &raw[cs_start..];
        let cs_end = find_sub(slice, b"endcodespacerange").unwrap_or(slice.len());
        let mut p = 0;
        while let (Some(a), Some(_b)) = (
            next_hex(&slice[..cs_end], &mut p),
            next_hex(&slice[..cs_end], &mut p),
        ) {
            if a.len() >= 4 {
                *two_byte = true;
            }
        }
    }

    // Parse beginbfchar ... endbfchar
    let mut offset = 0;
    while let Some(rel) = find_sub(&raw[offset..], b"beginbfchar") {
        let start = offset + rel + b"beginbfchar".len();
        let Some(end_rel) = find_sub(&raw[start..], b"endbfchar") else {
            break;
        };
        let block = &raw[start..start + end_rel];
        let mut p = 0;
        while let (Some(src), Some(dst)) = (next_hex(block, &mut p), next_hex(block, &mut p)) {
            if src.len() >= 4 {
                *two_byte = true;
            }
            if let (Some(code), Some(text)) = (parse_hex(src), decode_utf16be_hex(dst)) {
                map.insert(code, text);
            }
        }
        offset = start + end_rel + b"endbfchar".len();
    }

    // Parse beginbfrange ... endbfrange
    offset = 0;
    while let Some(rel) = find_sub(&raw[offset..], b"beginbfrange") {
        let start = offset + rel + b"beginbfrange".len();
        let Some(end_rel) = find_sub(&raw[start..], b"endbfrange") else {
            break;
        };
        let block = &raw[start..start + end_rel];
        let mut p = 0;
        while let (Some(lo_hex), Some(hi_hex)) = (next_hex(block, &mut p), next_hex(block, &mut p))
        {
            if lo_hex.len() >= 4 {
                *two_byte = true;
            }
            let (Some(lo), Some(hi)) = (parse_hex(lo_hex), parse_hex(hi_hex)) else {
                continue;
            };
            while p < block.len() && block[p].is_ascii_whitespace() {
                p += 1;
            }
            if p >= block.len() {
                break;
            }
            if block[p] == b'[' {
                p += 1;
                let arr_end = block[p..]
                    .iter()
                    .position(|&b| b == b']')
                    .map(|e| p + e)
                    .unwrap_or(block.len());
                let arr = &block[p..arr_end];
                let mut ap = 0;
                for code in lo..=hi.min(lo.saturating_add(1024)) {
                    let Some(dst) = next_hex(arr, &mut ap) else {
                        break;
                    };
                    if let Some(text) = decode_utf16be_hex(dst) {
                        map.insert(code, text);
                    }
                }
                p = (arr_end + 1).min(block.len());
            } else if let Some(dst_hex) = next_hex(block, &mut p) {
                if let Some(base_str) = decode_utf16be_hex(dst_hex) {
                    if base_str.chars().count() == 1 {
                        let base_cp = base_str.chars().next().unwrap() as u32;
                        for (delta, code) in (lo..=hi.min(lo.saturating_add(4096))).enumerate() {
                            if let Some(ch) = char::from_u32(base_cp + delta as u32) {
                                map.insert(code, ch.to_string());
                            }
                        }
                    } else if let Some(mut units) =
                        Some(base_str.encode_utf16().collect::<Vec<_>>())
                    {
                        for (delta, code) in (lo..=hi.min(lo.saturating_add(1024))).enumerate() {
                            if delta > 0 {
                                if let Some(last) = units.last_mut() {
                                    *last = last.wrapping_add(1);
                                }
                            }
                            map.insert(code, String::from_utf16_lossy(&units));
                        }
                    }
                }
            }
        }
        offset = start + end_rel + b"endbfrange".len();
    }
}

fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Decode a PDF text string (UTF-16BE BOM, UTF-8 BOM, or PDFDocEncoding).
pub(super) fn decode_text_string(obj: &Object) -> Option<String> {
    let bytes = obj.as_str().ok()?;
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some(String::from_utf8_lossy(&bytes[3..]).into_owned());
    }
    let tbl = pdf_doc_table();
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if let Some(ch) = tbl[b as usize] {
            out.push(ch);
        }
    }
    Some(out)
}

/// Extract multi-level PDF bookmarks from `/Catalog -> /Outlines`.
pub(super) fn extract_toc(doc: &Document, page_map: &[(u32, ObjectId)]) -> Vec<TocItem> {
    let page_by_id: HashMap<ObjectId, usize> =
        page_map.iter().map(|&(no, id)| (id, no as usize)).collect();
    let Ok(catalog) = doc.catalog() else {
        return vec![];
    };
    let Ok(outlines) = catalog
        .get_deref(b"Outlines", doc)
        .and_then(Object::as_dict)
    else {
        return vec![];
    };
    let Ok(first) = outlines.get(b"First").and_then(Object::as_reference) else {
        return vec![];
    };
    let mut toc = Vec::new();
    let mut visited = std::collections::HashSet::new();
    walk_outline(doc, catalog, &page_by_id, first, 0, &mut visited, &mut toc);
    toc
}

fn walk_outline(
    doc: &Document,
    catalog: &Dictionary,
    page_by_id: &HashMap<ObjectId, usize>,
    mut cur: ObjectId,
    level: usize,
    visited: &mut std::collections::HashSet<ObjectId>,
    out: &mut Vec<TocItem>,
) {
    if level > 12 {
        return;
    }
    while visited.insert(cur) && out.len() < 2000 {
        let Ok(dict) = doc.get_dictionary(cur) else {
            break;
        };
        let title = dict
            .get_deref(b"Title", doc)
            .ok()
            .and_then(decode_text_string)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if !title.is_empty() {
            let page = resolve_outline_page(doc, catalog, page_by_id, dict).unwrap_or(1);
            out.push(TocItem { level, title, page });
        }
        if let Ok(child) = dict.get(b"First").and_then(Object::as_reference) {
            walk_outline(doc, catalog, page_by_id, child, level + 1, visited, out);
        }
        match dict.get(b"Next").and_then(Object::as_reference) {
            Ok(next) => cur = next,
            Err(_) => break,
        }
    }
}

fn resolve_outline_page(
    doc: &Document,
    catalog: &Dictionary,
    page_by_id: &HashMap<ObjectId, usize>,
    dict: &Dictionary,
) -> Option<usize> {
    if let Ok(dest) = dict.get_deref(b"Dest", doc) {
        if let Some(p) = dest_to_page(doc, catalog, page_by_id, dest) {
            return Some(p);
        }
    }
    if let Ok(action) = dict.get_deref(b"A", doc).and_then(Object::as_dict) {
        if action.get(b"S").and_then(Object::as_name).ok() == Some(b"GoTo") {
            if let Ok(dest) = action.get_deref(b"D", doc) {
                return dest_to_page(doc, catalog, page_by_id, dest);
            }
        }
    }
    None
}

fn dest_to_page(
    doc: &Document,
    catalog: &Dictionary,
    page_by_id: &HashMap<ObjectId, usize>,
    dest: &Object,
) -> Option<usize> {
    match dest {
        Object::Array(arr) => match arr.first()? {
            Object::Reference(id) => page_by_id.get(id).copied(),
            Object::Integer(i) if *i >= 0 => Some(*i as usize + 1),
            _ => None,
        },
        Object::String(name, _) | Object::Name(name) => {
            if let Ok(dests) = catalog.get_deref(b"Dests", doc).and_then(Object::as_dict) {
                if let Ok(target) = dests.get_deref(name, doc) {
                    return match target {
                        Object::Dictionary(d) => {
                            dest_to_page(doc, catalog, page_by_id, d.get_deref(b"D", doc).ok()?)
                        }
                        other => dest_to_page(doc, catalog, page_by_id, other),
                    };
                }
            }
            if let Ok(names) = catalog.get_deref(b"Names", doc).and_then(Object::as_dict) {
                if let Ok(tree) = names.get_deref(b"Dests", doc).and_then(Object::as_dict) {
                    if let Some(target) = lookup_name_tree(doc, tree, name, 0) {
                        return match target {
                            Object::Dictionary(d) => {
                                dest_to_page(doc, catalog, page_by_id, d.get_deref(b"D", doc).ok()?)
                            }
                            other => dest_to_page(doc, catalog, page_by_id, other),
                        };
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn lookup_name_tree<'a>(
    doc: &'a Document,
    node: &'a Dictionary,
    key: &[u8],
    depth: usize,
) -> Option<&'a Object> {
    if depth > 16 {
        return None;
    }
    if let Ok(arr) = node.get_deref(b"Names", doc).and_then(Object::as_array) {
        for pair in arr.as_chunks::<2>().0 {
            let matches = pair[0].as_str().ok() == Some(key)
                || pair[0].as_name().ok() == Some(key);
            if matches {
                return doc.dereference(&pair[1]).ok().map(|(_, o)| o);
            }
        }
    }
    if let Ok(kids) = node.get_deref(b"Kids", doc).and_then(Object::as_array) {
        for kid in kids {
            let Ok((_, Object::Dictionary(kd))) = doc.dereference(kid) else {
                continue;
            };
            if let Ok(limits) = kd.get_deref(b"Limits", doc).and_then(Object::as_array) {
                if limits.len() == 2 {
                    if let (Ok(lo), Ok(hi)) = (limits[0].as_str(), limits[1].as_str()) {
                        if key < lo || key > hi {
                            continue;
                        }
                    }
                }
            }
            if let Some(found) = lookup_name_tree(doc, kd, key, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

pub(super) struct LinkContext {
    page_info: HashMap<ObjectId, (u32, [f32; 4])>,
    page_bounds: Vec<(u32, [f32; 4])>,
    base_uri: Option<String>,
    total_pages: u32,
}

impl LinkContext {
    pub(super) fn new(doc: &Document, pages: &[(u32, ObjectId)]) -> Self {
        let mut page_info = HashMap::with_capacity(pages.len());
        let mut page_bounds = Vec::with_capacity(pages.len());
        for &(no, id) in pages {
            let b = super::parser::bounds(doc, id);
            page_info.insert(id, (no, b));
            page_bounds.push((no, b));
        }
        let base_uri = doc
            .catalog()
            .ok()
            .and_then(|cat| cat.get_deref(b"URI", doc).ok())
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get_deref(b"Base", doc).ok())
            .and_then(decode_uri_string);
        Self {
            page_info,
            page_bounds,
            base_uri,
            total_pages: pages.len() as u32,
        }
    }

    fn bounds_for_page(&self, page_no: u32) -> Option<[f32; 4]> {
        self.page_bounds
            .iter()
            .find(|(no, _)| *no == page_no)
            .map(|(_, b)| *b)
    }
}

fn decode_uri_string(obj: &Object) -> Option<String> {
    let bytes = obj.as_str().ok()?;
    let raw = if bytes.starts_with(&[0xFE, 0xFF]) || bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        decode_text_string(obj)?
    } else if let Ok(s) = std::str::from_utf8(bytes) {
        s.to_owned()
    } else {
        decode_text_string(obj)?
    };
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|&c| c != '\r' && c != '\n')
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

pub(super) fn normalize_external_url(raw: &str, base: Option<&str>) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return Some(s.to_owned());
    }
    if let Some(rest) = s
        .strip_prefix("doi:")
        .or_else(|| s.strip_prefix("DOI:"))
        .or_else(|| s.strip_prefix("Doi:"))
    {
        let suffix = rest.trim().trim_start_matches('/');
        if !suffix.is_empty() {
            return Some(format!("https://doi.org/{suffix}"));
        }
        return None;
    }
    if lower.starts_with("www.") {
        return Some(format!("https://{s}"));
    }
    // Resolve relative URIs against catalog /URI /Base when safe.
    if let Some(base_uri) = base {
        let has_scheme = s
            .split_once(':')
            .is_some_and(|(scheme, _)| !scheme.contains('/') && !scheme.is_empty());
        if !has_scheme {
            let joined = if base_uri.ends_with('/') || s.starts_with('/') {
                format!("{}{}", base_uri.trim_end_matches('/'), if s.starts_with('/') { s.to_owned() } else { format!("/{s}") })
            } else {
                format!("{base_uri}/{s}")
            };
            let jlow = joined.to_ascii_lowercase();
            if jlow.starts_with("http://") || jlow.starts_with("https://") {
                return Some(joined);
            }
        }
    }
    None
}

fn pdf_rect_to_norm(x1: f32, y1: f32, x2: f32, y2: f32, page_bounds: [f32; 4]) -> Option<Rect> {
    let [bx, by, br, bb] = page_bounds;
    let pw = (br - bx).max(1.);
    let ph = (bb - by).max(1.);
    let left = (x1.min(x2) - bx) / pw;
    let right = (x1.max(x2) - bx) / pw;
    let top = (bb - y1.max(y2)) / ph;
    let bottom = (bb - y1.min(y2)) / ph;
    let rect = Rect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
    .clip();
    (rect.w > 0.0005 && rect.h > 0.0005).then_some(rect)
}

fn resolve_link_dest(
    doc: &Document,
    catalog: &Dictionary,
    ctx: &LinkContext,
    dest: &Object,
    depth: usize,
) -> Option<(u32, Option<f32>)> {
    if depth > 8 {
        return None;
    }
    match dest {
        Object::Reference(_) => {
            let (_, target) = doc.dereference(dest).ok()?;
            resolve_link_dest(doc, catalog, ctx, target, depth + 1)
        }
        Object::Array(arr) => {
            let (page_no, [_, py, _, pb]) = match arr.first()? {
                Object::Reference(id) => *ctx.page_info.get(id)?,
                Object::Integer(i) if *i >= 0 => {
                    let no = (*i as u32) + 1;
                    let b = ctx.bounds_for_page(no)?;
                    (no, b)
                }
                _ => return None,
            };
            let ph = (pb - py).max(1.);
            let top_pdf = match arr.get(1).and_then(|o| o.as_name().ok()) {
                Some(b"XYZ") => arr.get(3).and_then(|o| o.as_float().ok()),
                Some(b"FitH" | b"FitBH") => arr.get(2).and_then(|o| o.as_float().ok()),
                Some(b"FitR") => arr.get(5).and_then(|o| o.as_float().ok()),
                _ => None,
            };
            let y = top_pdf.map(|top| ((pb - top) / ph).clamp(0., 1.));
            Some((page_no, y))
        }
        Object::String(name, _) | Object::Name(name) => {
            if let Ok(dests) = catalog.get_deref(b"Dests", doc).and_then(Object::as_dict) {
                if let Ok(target) = dests.get_deref(name, doc) {
                    return match target {
                        Object::Dictionary(d) => resolve_link_dest(
                            doc,
                            catalog,
                            ctx,
                            d.get_deref(b"D", doc).ok()?,
                            depth + 1,
                        ),
                        other => resolve_link_dest(doc, catalog, ctx, other, depth + 1),
                    };
                }
            }
            if let Ok(names) = catalog.get_deref(b"Names", doc).and_then(Object::as_dict) {
                if let Ok(tree) = names.get_deref(b"Dests", doc).and_then(Object::as_dict) {
                    if let Some(target) = lookup_name_tree(doc, tree, name, 0) {
                        return match target {
                            Object::Dictionary(d) => resolve_link_dest(
                                doc,
                                catalog,
                                ctx,
                                d.get_deref(b"D", doc).ok()?,
                                depth + 1,
                            ),
                            other => resolve_link_dest(doc, catalog, ctx, other, depth + 1),
                        };
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// Extract clickable `/Subtype /Link` annotations (external URI & internal GoTo)
/// from a PDF page into normalized page coordinates.
pub(super) fn extract_page_links(
    doc: &Document,
    page_no: u32,
    page_id: ObjectId,
    page_bounds: [f32; 4],
    ctx: &LinkContext,
) -> Vec<PdfLink> {
    let Ok(page_dict) = doc.get_dictionary(page_id) else {
        return Vec::new();
    };
    let Ok(annots) = page_dict.get_deref(b"Annots", doc).and_then(Object::as_array) else {
        return Vec::new();
    };
    let catalog = doc.catalog().ok();
    let mut out = Vec::new();

    for annot_obj in annots {
        let Ok((_, Object::Dictionary(ad))) = doc.dereference(annot_obj) else {
            continue;
        };
        if ad.get_deref(b"Subtype", doc).and_then(Object::as_name).ok() != Some(b"Link") {
            continue;
        }
        // Skip explicitly hidden annotations (PDF flag bit 2 = Hidden).
        if let Ok(flags) = ad.get_deref(b"F", doc).and_then(Object::as_i64) {
            if (flags & 0x02) != 0 {
                continue;
            }
        }

        // Resolve link target from /A (action) or /Dest (direct destination).
        let target = if let Ok(action) = ad.get_deref(b"A", doc).and_then(Object::as_dict) {
            match action.get_deref(b"S", doc).and_then(Object::as_name).ok() {
                Some(b"URI") => action
                    .get_deref(b"URI", doc)
                    .ok()
                    .and_then(decode_uri_string)
                    .and_then(|u| normalize_external_url(&u, ctx.base_uri.as_deref()))
                    .map(LinkTarget::Uri),
                Some(b"GoTo") => catalog.and_then(|cat| {
                    let d = action.get_deref(b"D", doc).ok()?;
                    let (page, y) = resolve_link_dest(doc, cat, ctx, d, 0)?;
                    Some(LinkTarget::Page { page, y })
                }),
                Some(b"Named") => match action.get_deref(b"N", doc).and_then(Object::as_name).ok() {
                    Some(b"NextPage") => Some(LinkTarget::Page {
                        page: (page_no + 1).min(ctx.total_pages.max(1)),
                        y: None,
                    }),
                    Some(b"PrevPage") => Some(LinkTarget::Page {
                        page: page_no.saturating_sub(1).max(1),
                        y: None,
                    }),
                    Some(b"FirstPage") => Some(LinkTarget::Page { page: 1, y: None }),
                    Some(b"LastPage") => Some(LinkTarget::Page {
                        page: ctx.total_pages.max(1),
                        y: None,
                    }),
                    _ => None,
                },
                _ => None,
            }
        } else if let Ok(dest) = ad.get_deref(b"Dest", doc) {
            catalog.and_then(|cat| {
                let (page, y) = resolve_link_dest(doc, cat, ctx, dest, 0)?;
                Some(LinkTarget::Page { page, y })
            })
        } else {
            None
        };

        let Some(target) = target else {
            continue;
        };

        let mut rects = Vec::new();
        if let Ok(qp) = ad.get_deref(b"QuadPoints", doc).and_then(Object::as_array) {
            if qp.len() >= 8 && qp.len().is_multiple_of(8) {
                for chunk in qp.chunks_exact(8) {
                    let nums: Option<[f32; 8]> = (|| {
                        Some([
                            chunk[0].as_float().ok()?,
                            chunk[1].as_float().ok()?,
                            chunk[2].as_float().ok()?,
                            chunk[3].as_float().ok()?,
                            chunk[4].as_float().ok()?,
                            chunk[5].as_float().ok()?,
                            chunk[6].as_float().ok()?,
                            chunk[7].as_float().ok()?,
                        ])
                    })();
                    if let Some(q) = nums {
                        let min_x = q[0].min(q[2]).min(q[4]).min(q[6]);
                        let max_x = q[0].max(q[2]).max(q[4]).max(q[6]);
                        let min_y = q[1].min(q[3]).min(q[5]).min(q[7]);
                        let max_y = q[1].max(q[3]).max(q[5]).max(q[7]);
                        if let Some(r) = pdf_rect_to_norm(min_x, min_y, max_x, max_y, page_bounds) {
                            rects.push(r);
                        }
                    }
                }
            }
        }
        if rects.is_empty() {
            if let Ok(arr) = ad.get_deref(b"Rect", doc).and_then(Object::as_array) {
                if arr.len() >= 4 {
                    if let (Ok(x1), Ok(y1), Ok(x2), Ok(y2)) = (
                        arr[0].as_float(),
                        arr[1].as_float(),
                        arr[2].as_float(),
                        arr[3].as_float(),
                    ) {
                        if let Some(r) = pdf_rect_to_norm(x1, y1, x2, y2, page_bounds) {
                            rects.push(r);
                        }
                    }
                }
            }
        }
        for bbox in rects {
            out.push(PdfLink {
                bbox,
                target: target.clone(),
            });
        }
    }

    out
}

fn win_ansi_table() -> [Option<char>; 256] {
    let mut t = [None; 256];
    for b in 32u8..=126 {
        t[b as usize] = Some(b as char);
    }
    for b in 160u8..=255 {
        t[b as usize] = char::from_u32(b as u32);
    }
    const EXTRA: [(u8, char); 27] = [
        (0x80, '€'),
        (0x82, '‚'),
        (0x83, 'ƒ'),
        (0x84, '„'),
        (0x85, '…'),
        (0x86, '†'),
        (0x87, '‡'),
        (0x88, 'ˆ'),
        (0x89, '‰'),
        (0x8A, 'Š'),
        (0x8B, '‹'),
        (0x8C, 'Œ'),
        (0x8E, 'Ž'),
        (0x91, '‘'),
        (0x92, '’'),
        (0x93, '“'),
        (0x94, '”'),
        (0x95, '•'),
        (0x96, '–'),
        (0x97, '—'),
        (0x98, '˜'),
        (0x99, '™'),
        (0x9A, 'š'),
        (0x9B, '›'),
        (0x9C, 'œ'),
        (0x9E, 'ž'),
        (0x9F, 'Ÿ'),
    ];
    for (b, c) in EXTRA {
        t[b as usize] = Some(c);
    }
    t
}

fn pdf_doc_table() -> [Option<char>; 256] {
    let mut t = win_ansi_table();
    const OVER: [(u8, char); 16] = [
        (0x80, '•'),
        (0x81, '†'),
        (0x82, '‡'),
        (0x83, '…'),
        (0x84, '—'),
        (0x85, '–'),
        (0x86, 'ƒ'),
        (0x87, '⁄'),
        (0x88, '‹'),
        (0x89, '›'),
        (0x8A, '−'),
        (0x8B, '‰'),
        (0x8C, '„'),
        (0x8D, '“'),
        (0x8E, '”'),
        (0x8F, '‘'),
    ];
    for (b, c) in OVER {
        t[b as usize] = Some(c);
    }
    t[0x90] = Some('’');
    t[0x91] = Some('‚');
    t[0x92] = Some('™');
    t[0xA0] = Some('€');
    t
}

fn standard_table() -> [Option<char>; 256] {
    let mut t = win_ansi_table();
    t[0x27] = Some('’');
    t[0x60] = Some('‘');
    t[0xA4] = Some('⁄');
    t[0xA8] = Some('¤');
    t[0xA9] = Some('\'');
    t[0xAA] = Some('“');
    t[0xAB] = Some('«');
    t[0xAC] = Some('‹');
    t[0xAD] = Some('›');
    t[0xB1] = Some('–');
    t[0xB2] = Some('†');
    t[0xB3] = Some('‡');
    t[0xB4] = Some('·');
    t[0xB7] = Some('•');
    t[0xB8] = Some('‚');
    t[0xB9] = Some('„');
    t[0xBA] = Some('”');
    t[0xBB] = Some('»');
    t[0xBC] = Some('…');
    t[0xBD] = Some('‰');
    t[0xD0] = Some('—');
    t
}

fn mac_roman_table() -> [Option<char>; 256] {
    let mut t = [None; 256];
    for b in 32u8..=126 {
        t[b as usize] = Some(b as char);
    }
    const HIGH: [char; 128] = [
        'Ä', 'Å', 'Ç', 'É', 'Ñ', 'Ö', 'Ü', 'á', 'à', 'â', 'ä', 'ã', 'å', 'ç', 'é', 'è', 'ê', 'ë',
        'í', 'ì', 'î', 'ï', 'ñ', 'ó', 'ò', 'ô', 'ö', 'õ', 'ú', 'ù', 'û', 'ü', '†', '°', '¢', '£',
        '§', '•', '¶', 'ß', '®', '©', '™', '´', '¨', '≠', 'Æ', 'Ø', '∞', '±', '≤', '≥', '¥', 'µ',
        '∂', '∑', '∏', 'π', '∫', 'ª', 'º', 'Ω', 'æ', 'ø', '¿', '¡', '¬', '√', 'ƒ', '≈', '∆', '«',
        '»', '…', '\u{a0}', 'À', 'Ã', 'Õ', 'Œ', 'œ', '–', '—', '“', '”', '‘', '’', '÷', '◊', 'ÿ',
        'Ÿ', '⁄', '€', '‹', '›', 'ﬁ', 'ﬂ', '‡', '·', '‚', '„', '‰', 'Â', 'Ê', 'Á', 'Ë', 'È', 'Í',
        'Î', 'Ï', 'Ì', 'Ó', 'Ô', '\u{f8ff}', 'Ò', 'Ú', 'Û', 'Ù', 'ı', 'ˆ', '˜', '¯', '˘', '˙', '˚',
        '¸', '˝', '˛', 'ˇ',
    ];
    for (i, ch) in HIGH.into_iter().enumerate() {
        t[128 + i] = Some(ch);
    }
    t
}

fn glyph_name_to_str(name: &[u8]) -> Option<&'static str> {
    match name {
        b"fi" => Some("fi"),
        b"fl" => Some("fl"),
        b"ff" => Some("ff"),
        b"ffi" => Some("ffi"),
        b"ffl" => Some("ffl"),
        _ => None,
    }
}

fn glyph_name_to_char(name: &[u8]) -> Option<char> {
    if name.len() == 1 && name[0].is_ascii_graphic() {
        return Some(name[0] as char);
    }
    if let Some(hex) = name.strip_prefix(b"uni") {
        if hex.len() == 4 {
            return parse_hex(hex).and_then(char::from_u32);
        }
    }
    if let Some(hex) = name.strip_prefix(b"u") {
        if (4..=6).contains(&hex.len()) && hex.iter().all(u8::is_ascii_hexdigit) {
            return parse_hex(hex).and_then(char::from_u32);
        }
    }
    // Sorted ASCII glyph table searched via binary_search (~12 KB smaller than giant match)
    const GLYPHS: &[(&[u8], char)] = &[
        (b"Alpha", 'Α'),
        (b"Beta", 'Β'),
        (b"Chi", 'Χ'),
        (b"Delta", 'Δ'),
        (b"Epsilon", 'Ε'),
        (b"Eta", 'Η'),
        (b"Euro", '€'),
        (b"Gamma", 'Γ'),
        (b"Iota", 'Ι'),
        (b"Kappa", 'Κ'),
        (b"Lambda", 'Λ'),
        (b"Mu", 'Μ'),
        (b"Nu", 'Ν'),
        (b"Omega", 'Ω'),
        (b"Phi", 'Φ'),
        (b"Pi", 'Π'),
        (b"Psi", 'Ψ'),
        (b"Rho", 'Ρ'),
        (b"Sigma", 'Σ'),
        (b"Tau", 'Τ'),
        (b"Theta", 'Θ'),
        (b"Upsilon", 'Υ'),
        (b"Xi", 'Ξ'),
        (b"Zeta", 'Ζ'),
        (b"aacute", 'á'),
        (b"adieresis", 'ä'),
        (b"ae", 'æ'),
        (b"agrave", 'à'),
        (b"alpha", 'α'),
        (b"ampersand", '&'),
        (b"approxequal", '≈'),
        (b"aring", 'å'),
        (b"arrowleft", '←'),
        (b"arrowright", '→'),
        (b"asciicircum", '^'),
        (b"asciitilde", '~'),
        (b"asterisk", '*'),
        (b"at", '@'),
        (b"backslash", '\\'),
        (b"bar", '|'),
        (b"beta", 'β'),
        (b"braceleft", '{'),
        (b"braceright", '}'),
        (b"bracketleft", '['),
        (b"bracketright", ']'),
        (b"bullet", '•'),
        (b"ccedilla", 'ç'),
        (b"cent", '¢'),
        (b"chi", 'χ'),
        (b"circumflex", '^'),
        (b"colon", ':'),
        (b"comma", ','),
        (b"copyright", '©'),
        (b"dagger", '†'),
        (b"daggerdbl", '‡'),
        (b"degree", '°'),
        (b"delta", 'δ'),
        (b"divide", '÷'),
        (b"dollar", '$'),
        (b"dotlessi", 'ı'),
        (b"eacute", 'é'),
        (b"egrave", 'è'),
        (b"eight", '8'),
        (b"element", '∈'),
        (b"ellipsis", '…'),
        (b"emdash", '—'),
        (b"endash", '–'),
        (b"epsilon", 'ε'),
        (b"equal", '='),
        (b"equivalence", '≡'),
        (b"eta", 'η'),
        (b"exclam", '!'),
        (b"five", '5'),
        (b"four", '4'),
        (b"fraction", '/'),
        (b"gamma", 'γ'),
        (b"germandbls", 'ß'),
        (b"grave", '`'),
        (b"greater", '>'),
        (b"greaterequal", '≥'),
        (b"greaterorequal", '≥'),
        (b"hyphen", '-'),
        (b"infinity", '∞'),
        (b"integral", '∫'),
        (b"iota", 'ι'),
        (b"kappa", 'κ'),
        (b"lambda", 'λ'),
        (b"less", '<'),
        (b"lessequal", '≤'),
        (b"lessorequal", '≤'),
        (b"middot", '·'),
        (b"minus", '−'),
        (b"mu", 'μ'),
        (b"multiply", '×'),
        (b"nbspace", ' '),
        (b"nine", '9'),
        (b"notequal", '≠'),
        (b"ntilde", 'ñ'),
        (b"nu", 'ν'),
        (b"numbersign", '#'),
        (b"odieresis", 'ö'),
        (b"omega", 'ω'),
        (b"one", '1'),
        (b"oslash", 'ø'),
        (b"parenleft", '('),
        (b"parenright", ')'),
        (b"partialdiff", '∂'),
        (b"percent", '%'),
        (b"period", '.'),
        (b"periodcentered", '·'),
        (b"phi", 'φ'),
        (b"pi", 'π'),
        (b"plus", '+'),
        (b"plusminus", '±'),
        (b"product", '∏'),
        (b"proportional", '∝'),
        (b"psi", 'ψ'),
        (b"question", '?'),
        (b"quotedbl", '"'),
        (b"quotedblleft", '“'),
        (b"quotedblright", '”'),
        (b"quoteleft", '‘'),
        (b"quoteright", '’'),
        (b"quotesingle", '\''),
        (b"radical", '√'),
        (b"registered", '®'),
        (b"rho", 'ρ'),
        (b"section", '§'),
        (b"semicolon", ';'),
        (b"seven", '7'),
        (b"sfthyphen", '-'),
        (b"sigma", 'σ'),
        (b"similar", '∼'),
        (b"six", '6'),
        (b"slash", '/'),
        (b"space", ' '),
        (b"sterling", '£'),
        (b"summation", '∑'),
        (b"tau", 'τ'),
        (b"theta", 'θ'),
        (b"three", '3'),
        (b"tilde", '~'),
        (b"trademark", '™'),
        (b"two", '2'),
        (b"udieresis", 'ü'),
        (b"underscore", '_'),
        (b"upsilon", 'υ'),
        (b"xi", 'ξ'),
        (b"yen", '¥'),
        (b"zero", '0'),
        (b"zeta", 'ζ'),
    ];
    GLYPHS
        .binary_search_by_key(&name, |&(k, _)| k)
        .ok()
        .map(|i| GLYPHS[i].1)
}
