use super::*;
use lopdf::{content::Content, Dictionary, Document, Object, ObjectId};
use rayon::prelude::*;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy)]
struct Matrix(f32, f32, f32, f32, f32, f32);
const ID: Matrix = Matrix(1., 0., 0., 1., 0., 0.);
impl Matrix {
    #[inline]
    fn point(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.0 * x + self.2 * y + self.4,
            self.1 * x + self.3 * y + self.5,
        )
    }
    #[inline]
    fn mul(self, b: Self) -> Self {
        let (x, y) = self.point(b.4, b.5);
        Self(
            self.0 * b.0 + self.2 * b.1,
            self.1 * b.0 + self.3 * b.1,
            self.0 * b.2 + self.2 * b.3,
            self.1 * b.2 + self.3 * b.3,
            x,
            y,
        )
    }
    #[inline]
    fn offset(self, x: f32, y: f32) -> Self {
        self.mul(Self(1., 0., 0., 1., x, y))
    }
    #[inline]
    fn rect(self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let (a, b) = self.point(x, y);
        let (c, d) = self.point(x + w, y + h);
        Rect {
            x: a.min(c),
            y: b.min(d),
            w: (a - c).abs(),
            h: (b - d).abs(),
        }
    }
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    tm: Matrix,
    line: Matrix,
    font: Vec<u8>,
    size: f32,
    leading: f32,
    scale: f32,
    spacing: f32,
    word: f32,
    rise: f32,
    fill_rgb: [u8; 3],
    clip: Rect,
}

struct Font {
    encoding: super::codec::FontEncoding,
    widths: Vec<f32>,
    first: usize,
    math: bool,
    italic: bool,
    wide: bool,
    cid_widths: HashMap<u16, f32>,
    default_width: f32,
}

// Descendant CID fonts store advances as either [first [w...]] or
// [first last w]. The number of Unicode scalars is not the number of CIDs.
fn cid_metrics(doc: &Document, d: &Dictionary) -> (HashMap<u16, f32>, f32) {
    let mut widths = HashMap::new();
    let Some(desc) = d
        .get_deref(b"DescendantFonts", doc)
        .ok()
        .and_then(|a| a.as_array().ok())
        .and_then(|a| a.first())
        .and_then(|o| doc.dereference(o).ok())
        .and_then(|(_, o)| o.as_dict().ok())
    else {
        return (widths, 1.);
    };
    let default = desc.get(b"DW").and_then(Object::as_float).unwrap_or(1000.) / 1000.;
    if let Ok(ws) = desc.get_deref(b"W", doc).and_then(Object::as_array) {
        let mut it = ws.iter();
        let mut budget = 65536usize;
        while let (Some(start), Some(next)) = (it.next(), it.next()) {
            let Some(first) = start.as_i64().ok().and_then(|n| u16::try_from(n).ok()) else {
                break;
            };
            if budget == 0 {
                break;
            }
            if let Ok(array) = next.as_array() {
                for (cid, val) in (first..=u16::MAX).zip(array).take(budget) {
                    if let Ok(w) = val.as_float() {
                        widths.insert(cid, w / 1000.);
                    }
                    budget -= 1;
                }
            } else if let (Some(last), Some(w)) = (
                next.as_i64().ok().and_then(|n| u16::try_from(n).ok()),
                it.next().and_then(|n| n.as_float().ok()),
            ) {
                for cid in (first..=last).take(budget) {
                    widths.insert(cid, w / 1000.);
                    budget -= 1;
                }
            } else {
                break;
            }
        }
    }
    (widths, default)
}

#[inline]
fn bytes_contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn font(doc: &Document, d: &Dictionary) -> Font {
    let name = d
        .get(b"BaseFont")
        .and_then(Object::as_name)
        .unwrap_or_default();
    let math = [
        &b"CMMI"[..],
        b"CMSY",
        b"CMEX",
        b"Math",
        b"Symbol",
        b"STIXSize",
        b"STIXIntegrals",
        b"STIXNonUnicode",
        b"STIXVariants",
        b"MTMI",
        b"MTSY",
        b"MTEX",
        b"MSAM",
        b"MSBM",
        b"LMRomanMath",
        b"LMMath",
        b"NewTXMI",
        b"NewTXSY",
        b"MTExtra",
    ]
    .iter()
    .any(|v| bytes_contains(name, v));
    let widths = d
        .get_deref(b"Widths", doc)
        .and_then(Object::as_array)
        .map(|v| {
            v.iter()
                .map(|o| o.as_float().unwrap_or(500.) / 1000.)
                .collect()
        })
        .unwrap_or_default();
    let first = d.get(b"FirstChar").and_then(Object::as_i64).unwrap_or(0) as usize;
    let wide = d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type0");
    let (cid_widths, default_width) = cid_metrics(doc, d);
    Font {
        encoding: super::codec::FontEncoding::parse(doc, d),
        widths,
        first,
        math,
        italic: bytes_contains(name, b"Italic") || bytes_contains(name, b"Oblique"),
        wide,
        cid_widths,
        default_width,
    }
}

fn show(items: &[Object], s: &mut State, font: Option<&Font>, page: &mut Page, tagged_math: bool) {
    let (width, height) = (page.width, page.height);
    let m = s.ctm.mul(s.tm);
    let mut text = String::new();
    let mut dx = 0.;
    let mut origin = 0.;
    let mut ink_end = 0.;
    let mut advances = vec![0.];
    for obj in items {
        if let Ok(bytes) = obj.as_str() {
            if bytes.is_empty() {
                continue;
            }
            if text.is_empty() {
                // A leading TJ adjustment moves the pen *before* the glyph.
                // It can even be negative when drawing an accent over a base.
                origin = dx;
            }
            let value = match font {
                Some(f) => f.encoding.decode(bytes),
                None => String::from_utf8_lossy(bytes).into_owned(),
            };
            text.push_str(&value);
            if let Some(f) = font.filter(|f| f.wide) {
                for pair in bytes.as_chunks::<2>().0 {
                    let cid = u16::from_be_bytes([pair[0], pair[1]]);
                    dx += f.cid_widths.get(&cid).copied().unwrap_or(f.default_width) * s.size
                        + s.spacing;
                    advances.push(dx - origin);
                }
            } else {
                for &code in bytes {
                    let advance = font
                        .and_then(|f| f.widths.get((code as usize).wrapping_sub(f.first)))
                        .copied()
                        .unwrap_or(if code == 32 { 0.27 } else { 0.5 });
                    dx += advance * s.size + s.spacing + if code == 32 { s.word } else { 0. };
                    advances.push(dx - origin);
                }
            }
            ink_end = dx;
        } else if let Ok(k) = obj.as_float() {
            dx -= k * s.size / 1000.;
            if text.is_empty() {
                continue;
            }
            if k < -130. && !text.ends_with(' ') {
                text.push(' ');
                advances.push(dx - origin);
            } else if let Some(last) = advances.last_mut() {
                *last = dx - origin;
            }
        }
    }
    dx *= s.scale;
    s.tm = s.tm.offset(dx, 0.);
    let raw = text;
    let text = raw.trim();
    if text.is_empty() {
        return;
    }
    let size = (m.2 * width).hypot(m.3 * height) * s.size.abs();
    let trimmed = raw.trim_end();
    if advances.len() == raw.chars().count() + 1 {
        advances.truncate(trimmed.chars().count() + 1);
        if trimmed.len() == raw.len() {
            *advances.last_mut().unwrap() = ink_end - origin;
        } else {
            ink_end = origin + advances.last().copied().unwrap_or_default();
        }
        let from = trimmed.chars().take_while(|c| c.is_whitespace()).count();
        if from > 0 {
            let offset = advances[from];
            origin += offset;
            advances.drain(..from);
            for x in &mut advances {
                *x -= offset;
            }
        }
    }
    let bbox = m
        .rect(
            origin * s.scale,
            s.rise - 0.23 * s.size,
            (ink_end - origin) * s.scale,
            s.size * 1.08,
        )
        .clip();
    if bbox.w < 0.00001 || bbox.h < 0.00001 {
        return;
    }
    page.index_run(text, bbox, &advances);
    let blocks = &mut page.blocks;
    let protected = tagged_math
        || font.is_some_and(|f| {
            f.math
                || (f.italic && text.chars().count() == 1 && text.chars().all(char::is_alphabetic))
        })
        || s.rise.abs() > 0.2 * s.size.abs()
        || m.1.abs() > m.0.abs() * 0.1
        || size < 3.
        || bbox.y < 0.025
        || bbox.bottom() > 0.98
        || text.contains(['∑', '∫', '√', '∂', '∇', '∏']);
    if !protected {
        if let Some(nodes) = super::formula::split(text, bbox, size, &advances, None) {
            blocks.extend(nodes);
            return;
        }
    }
    if let Some(prev) = blocks.last_mut() {
        let gap = (bbox.x - prev.bbox.right()) * width;
        if !protected
            && (bbox.bottom() - prev.bbox.bottom()).abs() * height < 0.18 * size
            && gap >= -size * 0.6
            && gap < size * 0.85
            && prev.protected == protected
            && !math_piece(text)
            && !math_piece(&prev.text)
            && (size - prev.size).abs() < 0.25 * size
        {
            if gap > size * 0.14 {
                prev.text.push(' ');
            }
            prev.text.push_str(text);
            prev.bbox = prev.bbox.union(bbox);
            return;
        }
    }
    blocks.push(Block {
        bbox,
        text: text.into(),
        size,
        protected,
        bg: None,
    });
}

// A roman number, delimiter or operator between math-font runs can belong
// to either adjacent formula. Keep its boundary until we see the whole row.
fn math_piece(s: &str) -> bool {
    !s.chars().any(char::is_alphabetic)
        || s.starts_with(['=', '±', '≤', '≥', '≈', '∈', '∼'])
        || matches!(
            s,
            "cos" | "sin" | "tan" | "log" | "exp" | "ln" | "lim" | "max" | "min"
        )
}

pub(super) fn inherited<'a>(doc: &'a Document, mut id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    for _ in 0..64 {
        let d = doc.get_dictionary(id).ok()?;
        if let Ok(obj) = d.get_deref(key, doc) {
            return Some(obj);
        }
        id = d.get(b"Parent").and_then(Object::as_reference).ok()?;
    }
    None
}

pub(super) fn bounds(doc: &Document, id: ObjectId) -> [f32; 4] {
    let mut result = [0., 0., 612., 792.];
    if let Some(a) = inherited(doc, id, b"CropBox")
        .or_else(|| inherited(doc, id, b"MediaBox"))
        .and_then(|v| v.as_array().ok())
    {
        for (slot, v) in result.iter_mut().zip(a) {
            if let Ok(x) = v.as_float() {
                *slot = x;
            }
        }
    }
    result
}

#[inline]
fn rgb_u8(v: f32) -> u8 {
    (v.clamp(0., 1.) * 255.).round() as u8
}

struct Scan<'a> {
    doc: &'a Document,
    page: &'a mut Page,
    forms: Vec<Option<ObjectId>>,
    images: Vec<Rect>,
    paths: Vec<Rect>,
    fills: Vec<(Rect, [u8; 3])>,
    remaining: usize,
}

impl Scan<'_> {
    fn scan(
        &mut self,
        data: &[u8],
        mut s: State,
        resources: Option<&Dictionary>,
        fonts: &HashMap<Vec<u8>, Font>,
    ) -> Result<(), String> {
        let (no, width, height) = (self.page.no, self.page.width, self.page.height);
        self.remaining = self
            .remaining
            .checked_sub(data.len())
            .ok_or_else(|| format!("第 {no} 页嵌套内容超出解析上限"))?;
        let objects = resources
            .and_then(|r| r.get_deref(b"XObject", self.doc).ok())
            .and_then(|v| v.as_dict().ok());
        let mut stack = vec![];
        let mut tags = Vec::new();
        let mut tagged_math = false;
        let mut artifact = false;
        let mut pending_clip = false;
        let mut path: Option<Rect> = None;
        let content = Content::decode(data).map_err(|e| format!("第 {no} 页内容流: {e}"))?;
        for op in content.operations {
            let a = &op.operands;
            let n = |i: usize| a.get(i).and_then(|o| o.as_float().ok()).unwrap_or_default();
            let matrix = || Matrix(n(0), n(1), n(2), n(3), n(4), n(5));
            match op.operator.as_str() {
                "BMC" | "BDC" => {
                    tags.push((tagged_math, artifact));
                    match a.first().and_then(|v| v.as_name().ok()) {
                        Some(b"Formula" | b"Math") => tagged_math = true,
                        Some(b"Artifact") => artifact = true,
                        _ => {}
                    }
                }
                "EMC" => (tagged_math, artifact) = tags.pop().unwrap_or_default(),
                "q" => stack.push(s.clone()),
                "Q" => {
                    if let Some(state) = stack.pop() {
                        s = state
                    }
                    pending_clip = false;
                }
                "W" | "W*" => pending_clip = true,
                "cm" => s.ctm = s.ctm.mul(matrix()),
                "g" => {
                    let g = rgb_u8(n(0));
                    s.fill_rgb = [g, g, g];
                }
                "rg" => {
                    s.fill_rgb = [rgb_u8(n(0)), rgb_u8(n(1)), rgb_u8(n(2))];
                }
                "BT" => {
                    s.tm = ID;
                    s.line = ID;
                }
                "Tf" => {
                    s.font = a
                        .first()
                        .and_then(|o| o.as_name().ok())
                        .unwrap_or_default()
                        .into();
                    s.size = n(1);
                }
                "Tm" => {
                    s.line = matrix();
                    s.tm = s.line;
                }
                "Td" | "TD" => {
                    if op.operator == "TD" {
                        s.leading = -n(1);
                    }
                    s.line = s.line.offset(n(0), n(1));
                    s.tm = s.line;
                }
                "TL" => s.leading = n(0),
                "Tc" => s.spacing = n(0),
                "Tw" => s.word = n(0),
                "Ts" => s.rise = n(0),
                "Tz" => s.scale = n(0) / 100.,
                "T*" | "'" | "\"" | "Tj" | "TJ" => {
                    if matches!(op.operator.as_str(), "T*" | "'" | "\"") {
                        s.line = s.line.offset(0., -s.leading);
                        s.tm = s.line;
                    }
                    if op.operator == "\"" {
                        s.word = n(0);
                        s.spacing = n(1);
                    }
                    if let Some(last) = a.last() {
                        let font = fonts.get(&s.font);
                        let items = last
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or(std::slice::from_ref(last));
                        let start = self.page.blocks.len();
                        show(items, &mut s, font, self.page, tagged_math);
                        if artifact {
                            for b in &self.page.blocks[start..] {
                                if b.bbox.y < 0.055 || b.bbox.bottom() > 0.945 {
                                    self.page.obstacles.push(b.bbox);
                                }
                            }
                        }
                    }
                }
                "Do" => {
                    let Some(name) = a.first().and_then(|v| v.as_name().ok()) else {
                        continue;
                    };
                    let Some((object_id, obj)) = objects
                        .and_then(|d| d.get(name).ok())
                        .and_then(|o| self.doc.dereference(o).ok())
                    else {
                        continue;
                    };
                    let Ok(stream) = obj.as_stream() else {
                        continue;
                    };
                    match stream.dict.get(b"Subtype").and_then(Object::as_name).ok() {
                        Some(b"Image") => {
                            let rect = s.ctm.rect(0., 0., 1., 1.).clip().intersect(s.clip);
                            if rect.w * width > 30. && rect.h * height > 25. {
                                self.images.push(rect);
                            }
                        }
                        Some(b"Form") => {
                            if self.forms.len() >= 24 || self.forms.contains(&object_id) {
                                continue;
                            }
                            let mut state = s.clone();
                            if let Ok(values) = stream
                                .dict
                                .get_deref(b"Matrix", self.doc)
                                .and_then(Object::as_array)
                            {
                                if values.len() == 6 {
                                    let at = |i: usize| values[i].as_float().unwrap_or(0.);
                                    state.ctm =
                                        s.ctm.mul(Matrix(at(0), at(1), at(2), at(3), at(4), at(5)));
                                }
                            }
                            let local = stream
                                .dict
                                .get_deref(b"Resources", self.doc)
                                .and_then(Object::as_dict)
                                .ok()
                                .or(resources);
                            let mut nested_fonts = HashMap::new();
                            if let Some(d) = local
                                .and_then(|r| r.get_deref(b"Font", self.doc).ok())
                                .and_then(|o| o.as_dict().ok())
                            {
                                for (name, obj) in d.iter() {
                                    if let Ok(dictionary) =
                                        self.doc.dereference(obj).and_then(|(_, o)| o.as_dict())
                                    {
                                        nested_fonts
                                            .insert(name.clone(), font(self.doc, dictionary));
                                    }
                                }
                            }
                            let data = if stream.dict.has(b"Filter") {
                                std::borrow::Cow::Owned(
                                    stream
                                        .decompressed_content_with_limit(32 << 20)
                                        .map_err(err)?,
                                )
                            } else {
                                std::borrow::Cow::Borrowed(&stream.content)
                            };
                            self.forms.push(object_id);
                            self.scan(
                                &data,
                                state,
                                local,
                                if nested_fonts.is_empty() {
                                    fonts
                                } else {
                                    &nested_fonts
                                },
                            )?;
                            self.forms.pop();
                        }
                        _ => {}
                    }
                }
                "re" | "m" | "l" | "c" | "v" | "y" => {
                    let mut add = |r: Rect| path = Some(path.map_or(r, |p| p.union(r)));
                    if op.operator == "re" {
                        add(s.ctm.rect(n(0), n(1), n(2), n(3)));
                    } else {
                        for i in (0..a.len()).step_by(2) {
                            add(s.ctm.rect(n(i), n(i + 1), 0., 0.));
                        }
                    }
                }
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                    if let Some(r) = path.take() {
                        let raw = r.clip();
                        if pending_clip {
                            s.clip = s.clip.intersect(raw);
                            pending_clip = false;
                        }
                        let clipped = raw.intersect(s.clip);
                        if matches!(
                            op.operator.as_str(),
                            "f" | "F" | "f*" | "B" | "B*" | "b" | "b*"
                        ) {
                            let [cr, cg, cb] = s.fill_rgb;
                            // Record light non-white shaded callout/header boxes (luminance > 170 and not pure white)
                            let lum = (cr as u16 * 30 + cg as u16 * 59 + cb as u16 * 11) / 100;
                            if lum > 170
                                && (cr < 248 || cg < 248 || cb < 248)
                                && clipped.w > 0.08
                                && clipped.h > 0.014
                                && clipped.w * clipped.h < 0.75
                            {
                                self.fills.push((clipped, s.fill_rgb));
                            }
                        }
                        if (clipped.w > 0.0002 || clipped.h > 0.0002)
                            && !(clipped.w > 0.92 && clipped.h > 0.92)
                        {
                            self.paths.push(clipped);
                        }
                    } else {
                        pending_clip = false;
                    }
                }
                "n" => {
                    if let Some(r) = path.take() {
                        if pending_clip {
                            s.clip = s.clip.intersect(r.clip());
                        }
                    }
                    pending_clip = false;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn extract_plain_text_links(runs: &[Block], existing: &mut Vec<PdfLink>) {
    for run in runs {
        let text = run.text.as_str();
        let total_chars = text.chars().count();
        if total_chars < 8 || run.bbox.w <= 0.001 || run.bbox.h <= 0.001 {
            continue;
        }
        let lower = text.to_ascii_lowercase();
        let mut search_from = 0usize;
        while search_from < lower.len() {
            let next_http = lower[search_from..].find("http://").map(|i| search_from + i);
            let next_https = lower[search_from..].find("https://").map(|i| search_from + i);
            let next_www = lower[search_from..].find("www.").map(|i| search_from + i);
            let Some(start) = [next_http, next_https, next_www]
                .into_iter()
                .flatten()
                .min()
            else {
                break;
            };
            if start > 0 {
                let prev = text[..start].chars().next_back().unwrap_or(' ');
                if prev.is_alphanumeric() || prev == '/' || prev == '.' || prev == '@' {
                    search_from = start + 4;
                    continue;
                }
            }
            let tail = &text[start..];
            let raw_len = tail
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
                .unwrap_or(tail.len());
            let mut candidate = &tail[..raw_len];
            // Strip common sentence-ending punctuation while balancing parentheses.
            loop {
                let Some(last) = candidate.chars().next_back() else {
                    break;
                };
                let strip = match last {
                    '.' | ',' | ';' | ':' | '!' | '?' | ']' | '}' | '。' | '，' | '；' | '）' => {
                        true
                    }
                    ')' => {
                        let opens = candidate.bytes().filter(|&b| b == b'(').count();
                        let closes = candidate.bytes().filter(|&b| b == b')').count();
                        closes > opens
                    }
                    _ => false,
                };
                if strip {
                    candidate = &candidate[..candidate.len() - last.len_utf8()];
                } else {
                    break;
                }
            }
            search_from = start + raw_len.max(4);
            let Some(url) = super::codec::normalize_external_url(candidate, None) else {
                continue;
            };
            // Require a plausible host part after scheme.
            let after_scheme = url
                .split_once("://")
                .map(|(_, r)| r)
                .unwrap_or("");
            if !after_scheme.contains('.') || after_scheme.len() < 4 {
                continue;
            }
            let c_start = text[..start].chars().count();
            let c_len = candidate.chars().count();
            let rect = Rect {
                x: run.bbox.x + (c_start as f32 / total_chars as f32) * run.bbox.w,
                y: run.bbox.y,
                w: (c_len as f32 / total_chars as f32) * run.bbox.w,
                h: run.bbox.h,
            }
            .clip();
            if rect.w <= 0.001 || rect.h <= 0.001 {
                continue;
            }
            let cx = rect.x + rect.w * 0.5;
            let cy = rect.y + rect.h * 0.5;
            if existing.iter().any(|l| l.bbox.contains(cx, cy)) {
                continue;
            }
            existing.push(PdfLink {
                bbox: rect,
                target: LinkTarget::Uri(url),
            });
        }
    }
}

fn parse_page(
    doc: &Document,
    no: u32,
    id: ObjectId,
    link_ctx: &super::codec::LinkContext,
) -> Result<(Page, bool), String> {
    let page_bounds = bounds(doc, id);
    let [x, y, r, b] = page_bounds;
    let (width, height) = ((r - x).max(1.), (b - y).max(1.));
    let mut p = Page {
        no,
        width,
        height,
        ..Default::default()
    };
    let s = State {
        ctm: Matrix(1. / width, 0., 0., -1. / height, -x / width, b / height),
        tm: ID,
        line: ID,
        font: vec![],
        size: 12.,
        leading: 0.,
        scale: 1.,
        spacing: 0.,
        word: 0.,
        rise: 0.,
        fill_rgb: [255, 255, 255],
        clip: Rect::FULL,
    };
    let fonts = doc
        .get_page_fonts(id)
        .unwrap_or_default()
        .into_iter()
        .map(|(k, d)| (k, font(doc, d)))
        .collect::<HashMap<_, _>>();
    let resources = inherited(doc, id, b"Resources").and_then(|o| o.as_dict().ok());
    let data = doc.get_page_content_with_limit(id, 64 << 20).map_err(err)?;
    let mut scan = Scan {
        doc,
        page: &mut p,
        forms: vec![],
        images: vec![],
        paths: vec![],
        fills: vec![],
        remaining: 128 << 20,
    };
    scan.scan(&data, s, resources, &fonts)?;
    let Scan {
        images,
        paths,
        fills,
        ..
    } = scan;
    let scanned = !images.is_empty()
        && p.blocks
            .iter()
            .map(|b| b.text.chars().count())
            .sum::<usize>()
            < 25;
    if !scanned {
        p.figures = figures(&p, &images, &paths);
        p.obstacles.extend(p.figures.iter().map(|f| f.bbox));
        p.obstacles
            .extend(images.into_iter().filter(|r| r.w * r.h < 0.65));
    }
    for block in &mut p.blocks {
        let cx = block.bbox.x + block.bbox.w / 2.;
        let cy = block.bbox.y + block.bbox.h / 2.;
        if p.figures.iter().any(|f| f.bbox.contains(cx, cy)) {
            block.protected = true;
        }
        if !fills.is_empty() {
            if let Some((_, rgb)) = fills.iter().rev().find(|(r, _)| r.contains(cx, cy)) {
                block.bg = Some(*rgb);
            }
        }
    }
    p.runs = p.blocks.clone();
    p.links = super::codec::extract_page_links(doc, no, id, page_bounds, link_ctx);
    extract_plain_text_links(&p.runs, &mut p.links);
    // Fragments on the same baseline as a protected formula must not merge
    // with the next full-width line: its union would cover the formula.
    let mut boundaries = std::collections::HashSet::new();
    for (i, pair) in p.blocks.windows(2).enumerate() {
        if pair[0].protected != pair[1].protected
            && (pair[0].bbox.y - pair[1].bbox.y).abs() < pair[0].bbox.h.max(pair[1].bbox.h) * 0.8
        {
            boundaries.extend([i, i + 1]);
        }
    }
    p.sort_words();
    p.blocks = paragraphs(p.blocks, &boundaries);
    Ok((p, scanned))
}

/// Zero-regex match for `(?i)^\s*(fig(?:ure)?\.?|table|tab\.|algorithm|图|表)\s*\d+`
pub(crate) fn is_caption(text: &str) -> bool {
    let s = text.trim_start();
    if let Some(rest) = s.strip_prefix('图').or_else(|| s.strip_prefix('表')) {
        return rest
            .trim_start()
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit());
    }
    let bytes = s.as_bytes();
    let prefixes: [&[u8]; 6] = [b"figure", b"fig", b"table", b"tab", b"algorithm", b"fig."];
    for pref in prefixes {
        if bytes.len() > pref.len() && bytes[..pref.len()].eq_ignore_ascii_case(pref) {
            let mut rest = &s[pref.len()..];
            if rest.starts_with('.') {
                rest = &rest[1..];
            }
            if pref == b"tab" && !s[pref.len()..].starts_with('.') {
                continue;
            }
            if rest
                .trim_start()
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit)
            {
                return true;
            }
        }
    }
    false
}

/// Zero-regex scanner for `10.\d{4,9}/[-._;()/:a-zA-Z0-9]+`
fn find_doi(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut pos = 0;
    while let Some(rel) = text[pos..].find("10.") {
        let start = pos + rel;
        let mut p = start + 3;
        let digits_start = p;
        while p < bytes.len() && bytes[p].is_ascii_digit() {
            p += 1;
        }
        let dlen = p - digits_start;
        if (4..=9).contains(&dlen) && p < bytes.len() && bytes[p] == b'/' {
            p += 1;
            let suffix_start = p;
            while p < bytes.len()
                && (bytes[p].is_ascii_alphanumeric()
                    || matches!(
                        bytes[p],
                        b'-' | b'.' | b'_' | b';' | b'(' | b')' | b'/' | b':'
                    ))
            {
                p += 1;
            }
            if p > suffix_start {
                return Some(text[start..p].trim_end_matches('.').to_owned());
            }
        }
        pos = start + 3;
    }
    None
}

/// Zero-regex scanner for `(?i)(?:arxiv:\s*|arxiv\.org/(?:abs|pdf)/)(\d{4}\.\d{4,5}(?:v\d+)?)`
fn find_arxiv(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("arxiv") {
        let idx = pos + rel;
        let after = &lower[idx + 5..];
        let id_offset = if let Some(rest) = after.strip_prefix(':') {
            let trimmed = rest.trim_start();
            Some(idx + 5 + 1 + (rest.len() - trimmed.len()))
        } else if after.starts_with(".org/abs/") || after.starts_with(".org/pdf/") {
            Some(idx + 5 + 9)
        } else {
            None
        };
        if let Some(s) = id_offset {
            if s + 9 <= bytes.len()
                && bytes[s..s + 4].iter().all(u8::is_ascii_digit)
                && bytes[s + 4] == b'.'
            {
                let mut e = s + 5;
                while e < bytes.len() && bytes[e].is_ascii_digit() && e - (s + 5) < 5 {
                    e += 1;
                }
                let frac = e - (s + 5);
                if frac == 4 || frac == 5 {
                    if e + 1 < bytes.len() && bytes[e] == b'v' && bytes[e + 1].is_ascii_digit() {
                        e += 1;
                        while e < bytes.len() && bytes[e].is_ascii_digit() {
                            e += 1;
                        }
                    }
                    return Some(text[s..e].to_owned());
                }
            }
        }
        pos = idx + 5;
    }
    None
}

// Keep a caption intact across font changes, inline equations and wrapped
// lines. Its following table cells or body paragraph are distinct blocks.
fn caption_and_bbox(lines: &[Block], index: usize) -> (String, Rect) {
    let first = &lines[index];
    let mut last = first.bbox;
    let mut bbox = first.bbox;
    let mut text = first.text.clone();
    for next in &lines[index + 1..] {
        let r = next.bbox;
        let inline =
            (r.y - last.y).abs() < first.bbox.h * 0.6 && (r.x - last.right()).abs() < 0.035;
        let wrapped = (r.x - first.bbox.x).abs() < 0.025
            && (r.y - last.bottom()).abs() < first.bbox.h * 0.52
            && (next.size - first.size).abs() < 0.65;
        if !(inline || wrapped) || is_caption(&next.text) {
            break;
        }
        if wrapped && text.ends_with('-') {
            text.pop();
        } else {
            text.push(' ');
        }
        text.push_str(&next.text);
        last = r;
        bbox = bbox.union(r);
    }
    (text, bbox)
}

fn caption_prefix_fragment(text: &str) -> bool {
    let text = text.trim();
    ["figure", "fig", "table", "tab", "algorithm"]
        .iter()
        .any(|prefix| {
            text.eq_ignore_ascii_case(prefix) || text.eq_ignore_ascii_case(&format!("{prefix}."))
        })
        || matches!(text, "图" | "表")
}

fn figures(p: &Page, images: &[Rect], paths: &[Rect]) -> Vec<Figure> {
    let mut captions = vec![];
    for (index, block) in p.blocks.iter().enumerate() {
        if is_caption(&block.text) {
            let (text, rect) = caption_and_bbox(&p.blocks, index);
            captions.push((text, rect));
        } else if caption_prefix_fragment(&block.text) {
            let (text, rect) = caption_and_bbox(&p.blocks, index);
            if is_caption(&text) {
                captions.push((text, rect));
            }
        }
    }

    // Process tables before figures so claimed table regions act as hard ceilings
    // preventing lower figures from bleeding upward into preceding tables.
    let mut order: Vec<usize> = (0..captions.len()).collect();
    order.sort_by_key(|&idx| {
        let cap_text = &captions[idx].0;
        let table = cap_text.to_ascii_lowercase().starts_with("tab") || cap_text.starts_with('表');
        (!table, idx)
    });

    let mut slots: Vec<Option<Figure>> = vec![None; captions.len()];
    let mut claimed: Vec<Rect> = Vec::new();

    for idx in order {
        let (caption, cap) = &captions[idx];
        let caption = caption.clone();
        let cap = *cap;
        let lower = caption.to_ascii_lowercase();
        let table = lower.starts_with("tab") || caption.starts_with('表');
        let distance = |r: Rect| {
            if table {
                r.y - cap.bottom()
            } else {
                cap.y - r.bottom()
            }
        };

        // Compute vertical ceiling (for figures) or floor (for tables) from
        // other captions and already-claimed tables/figures in the same horizontal band.
        let horiz_band = |r: Rect| r.right() > cap.x - 0.04 && r.x < cap.right() + 0.04;
        let ceiling_y: Option<f32> = if table {
            None
        } else {
            let cap_ceil = captions
                .iter()
                .enumerate()
                .filter(|&(j, (_, oc))| j != idx && horiz_band(*oc) && oc.bottom() < cap.y)
                .map(|(_, (_, oc))| oc.bottom());
            let claim_ceil = claimed
                .iter()
                .filter(|&&cr| horiz_band(cr) && cr.bottom() < cap.y)
                .map(|cr| cr.bottom());
            cap_ceil.chain(claim_ceil).reduce(f32::max)
        };
        let floor_y: Option<f32> = if !table {
            None
        } else {
            let cap_floor = captions
                .iter()
                .enumerate()
                .filter(|&(j, (_, oc))| j != idx && horiz_band(*oc) && oc.y > cap.bottom())
                .map(|(_, (_, oc))| oc.y);
            let claim_floor = claimed
                .iter()
                .filter(|&&cr| horiz_band(cr) && cr.y > cap.bottom())
                .map(|cr| cr.y);
            cap_floor.chain(claim_floor).reduce(f32::min)
        };

        let is_candidate = |r: Rect| {
            let within_vertical_bounds = match (ceiling_y, floor_y) {
                (Some(cy), _) => r.y > cy + 0.001,
                (_, Some(fy)) => r.bottom() < fy - 0.001,
                _ => true,
            };
            within_vertical_bounds
                && distance(r) >= -0.015
                && distance(r) < 0.42
                && r.right() > cap.x - 0.04
                && r.x < cap.right() + 0.04
                && r.h < 0.92
                && r.bottom() > 0.03
        };

        // Explicit academic three-line table detection (top/header/bottom horizontal rules)
        let mut bbox = if table {
            let mut rules: Vec<Rect> = paths
                .iter()
                .copied()
                .filter(|r| {
                    r.h < 0.006
                        && r.w > 0.16
                        && r.y >= cap.bottom() - 0.01
                        && r.y < cap.bottom() + 0.58
                        && floor_y.is_none_or(|fy| r.bottom() < fy - 0.001)
                        && r.right() > cap.x
                        && r.x < cap.right()
                })
                .collect();
            rules.sort_by(|a, b| a.y.total_cmp(&b.y));
            if rules.len() >= 2 && (rules[0].y - cap.bottom()) < 0.08 {
                let top_rule = rules[0];
                let mut bottom_rule = rules[1];
                for &r in rules.iter().skip(2) {
                    if (r.x - top_rule.x).abs() < 0.06
                        && (r.w - top_rule.w).abs() < 0.08
                        && r.y - bottom_rule.y < 0.45
                    {
                        bottom_rule = r;
                    }
                }
                let tb = top_rule.union(bottom_rule);
                if tb.h >= 0.025 && tb.w >= 0.16 {
                    Some(tb)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        if bbox.is_none() {
            let mut regions: Vec<Rect> = images
                .iter()
                .copied()
                .chain(paths.iter().copied())
                .filter(|&r| is_candidate(r))
                .collect();
            regions.sort_by(|a, b| distance(*a).total_cmp(&distance(*b)));
            let Some(&first) = regions.first() else {
                continue;
            };
            if distance(first) > 0.12 {
                continue;
            }
            let mut used = vec![false; regions.len()];
            used[0] = true;
            let mut merged = first;
            loop {
                let mut changed = false;
                for (i, &r) in regions.iter().enumerate() {
                    if used[i] {
                        continue;
                    }
                    if r.x <= merged.right() + 0.035
                        && r.right() + 0.035 >= merged.x
                        && r.y <= merged.bottom() + 0.045
                        && r.bottom() + 0.045 >= merged.y
                    {
                        merged = merged.union(r);
                        used[i] = true;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }

            // Absorb in-figure (or fallback table-cell) text labels via fixed-point merging.
            let in_any_caption = |b: &Block| {
                let cx = b.bbox.x + b.bbox.w * 0.5;
                let cy = b.bbox.y + b.bbox.h * 0.5;
                is_caption(&b.text)
                    || caption_prefix_fragment(&b.text)
                    || captions.iter().any(|(_, cr)| cr.contains(cx, cy))
            };
            let labels: Vec<Rect> = p
                .blocks
                .iter()
                .filter(|b| {
                    if in_any_caption(b) {
                        return false;
                    }
                    if b.bbox.right() <= cap.x - 0.03 || b.bbox.x >= cap.right() + 0.03 {
                        return false;
                    }
                    if !(b.text.chars().count() <= 48 || b.protected || b.size < 9.5) {
                        return false;
                    }
                    if let Some(cy) = ceiling_y {
                        if b.bbox.y <= cy + 0.001 {
                            return false;
                        }
                    }
                    if let Some(fy) = floor_y {
                        if b.bbox.bottom() >= fy - 0.001 {
                            return false;
                        }
                    }
                    if table {
                        b.bbox.y > cap.bottom() + 0.002 && b.bbox.bottom() <= 0.945
                    } else {
                        b.bbox.bottom() < cap.y - 0.003
                            && b.bbox.y >= 0.052
                            && b.bbox.bottom() > 0.055
                    }
                })
                .map(|b| b.bbox)
                .collect();
            let mut label_used = vec![false; labels.len()];
            loop {
                let mut changed = false;
                for (i, &r) in labels.iter().enumerate() {
                    if label_used[i] {
                        continue;
                    }
                    let dy = if table { 0.01 } else { 0.025 };
                    if r.x <= merged.right() + 0.025
                        && r.right() + 0.025 >= merged.x
                        && r.y <= merged.bottom() + dy
                        && r.bottom() + dy >= merged.y
                    {
                        merged = merged.union(r);
                        label_used[i] = true;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }

            let (pad_x, pad_y) = (0.003, 0.003);
            let x0 = (merged.x - pad_x).max(0.);
            let x1 = (merged.right() + pad_x).min(1.);
            let (y0, y1) = if table {
                let min_top = (cap.bottom() + 0.002).min(merged.y);
                let max_bot = floor_y.map_or(1.0, |fy| (fy - 0.002).max(merged.bottom()));
                (
                    (merged.y - pad_y).max(min_top).max(0.),
                    (merged.bottom() + pad_y).min(max_bot).min(1.),
                )
            } else {
                let min_top = ceiling_y.map_or(0.0, |cy| (cy + 0.002).min(merged.y));
                let max_bottom = (cap.y - 0.002).max(merged.y + 0.005);
                (
                    (merged.y - pad_y).max(min_top).max(0.),
                    (merged.bottom() + pad_y).min(max_bottom).min(1.),
                )
            };
            merged = Rect {
                x: x0,
                y: y0,
                w: (x1 - x0).max(0.),
                h: (y1 - y0).max(0.),
            }
            .clip();
            bbox = Some(merged);
        }

        let Some(bbox) = bbox else {
            continue;
        };
        if bbox.h < 0.02 || bbox.w < 0.08 {
            continue;
        }
        claimed.push(bbox);
        slots[idx] = Some(Figure {
            id: String::new(),
            page: p.no,
            kind: if table { "table" } else { "figure" }.into(),
            caption,
            bbox,
            caption_zh: String::new(),
            img_path: String::new(),
            ai_analysis: String::new(),
            ai_chat: vec![],
            manual_bbox: false,
        });
    }
    slots.into_iter().flatten().collect()
}

fn paragraphs(lines: Vec<Block>, boundaries: &std::collections::HashSet<usize>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for (i, mut line) in lines.into_iter().enumerate() {
        if let Some(p) = out.last_mut() {
            let gap = line.bbox.y - p.bbox.bottom();
            let h = line.bbox.h;
            let same_col = (p.bbox.x - line.bbox.x).abs() < 0.038
                && (p.bbox.right().min(line.bbox.right()) - p.bbox.x.max(line.bbox.x)) > 0.02;
            if !boundaries.contains(&i)
                && !boundaries.contains(&i.saturating_sub(1))
                && !line.protected
                && !p.protected
                && p.bg == line.bg
                && (p.size - line.size).abs() < 0.7
                && gap > -h * 0.32
                && gap < h * 0.65
                && same_col
                && p.bbox.w > line.bbox.w * 0.7
                && !is_caption(&line.text)
            {
                if p.text.ends_with('-') {
                    p.text.pop();
                } else {
                    p.text.push(' ');
                }
                p.text.push_str(&line.text);
                p.bbox = p.bbox.union(line.bbox);
                continue;
            }
        }
        if line.text.chars().all(|c| !c.is_alphabetic()) {
            line.protected = true;
        }
        out.push(line);
    }
    out
}

pub fn parse(path: &Path, ocr: bool) -> Result<Paper, String> {
    // Bound temporary content streams across simultaneous imports and reads.
    static POOL: LazyLock<Result<rayon::ThreadPool, String>> = LazyLock::new(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(std::thread::available_parallelism().map_or(2, |n| n.get().min(4)))
            .thread_name(|n| format!("pdf-{n}"))
            .build()
            .map_err(err)
    });
    let pool = POOL.as_ref().map_err(Clone::clone)?;
    pool.install(|| parse_inner(path, ocr))
}

fn parse_inner(path: &Path, ocr: bool) -> Result<Paper, String> {
    let doc = load(path)?;
    let pages = doc.get_pages().into_iter().collect::<Vec<_>>();
    if pages.is_empty() {
        return Err("文档中没有可读页面".into());
    }
    let link_ctx = super::codec::LinkContext::new(&doc, &pages);
    let parsed = pages
        .par_iter()
        .map(|&(n, id)| parse_page(&doc, n, id, &link_ctx))
        .collect::<Result<Vec<_>, _>>()?;
    let info = doc
        .trailer
        .get_deref(b"Info", &doc)
        .and_then(Object::as_dict)
        .ok();
    let field = |k: &[u8]| {
        info.and_then(|d| d.get(k).ok())
            .and_then(super::codec::decode_text_string)
            .filter(|v| !v.trim().is_empty())
    };
    let mut paper = Paper {
        title: field(b"Title"),
        author: field(b"Author"),
        toc: super::codec::extract_toc(&doc, &pages),
        ..Default::default()
    };
    drop(doc);
    let mut renderer = None;
    let (mut figs, mut tabs) = (0, 0);
    for (mut p, scanned) in parsed {
        paper.scanned |= scanned;
        if scanned && ocr && renderer::ocr_available() {
            if renderer.is_none() {
                renderer = Some(renderer::Renderer::open(path)?);
            }
            if let Some(r) = &renderer {
                let mut words = vec![];
                let lines = r.ocr(p.no, p.height, &mut words)?;
                if !lines.is_empty() {
                    p.words = words;
                    if p.words.is_empty() {
                        for line in &lines {
                            p.index_run(&line.text, line.bbox, &[]);
                        }
                    }
                    p.sort_words();
                    p.runs = lines.clone();
                    p.obstacles.clear();
                    p.blocks = lines;
                    p.blocks = paragraphs(p.blocks, &Default::default());
                }
            }
        }
        for f in &mut p.figures {
            f.id = if f.kind == "table" {
                tabs += 1;
                format!("tab_{tabs}")
            } else {
                figs += 1;
                format!("fig_{figs}")
            };
            f.img_path = format!(
                "@crop/{}/{}/{}/{}/{}",
                p.no, f.bbox.x, f.bbox.y, f.bbox.w, f.bbox.h
            );
        }
        paper.pages.push(p);
    }
    let first = paper.pages[0].text();
    paper.doi = find_doi(&first);
    paper.arxiv = find_arxiv(&first);
    if paper.title.is_none() {
        paper.title = paper.pages[0]
            .blocks
            .iter()
            .filter(|b| {
                !b.protected
                    && b.bbox.y < 0.5
                    && b.text.chars().count() > 10
                    && !is_caption(&b.text)
                    && !b.text.to_ascii_lowercase().starts_with("arxiv:")
            })
            .max_by(|a, b| {
                a.size
                    .total_cmp(&b.size)
                    .then_with(|| b.bbox.y.total_cmp(&a.bbox.y))
            })
            .map(|b| b.text.clone());
    }
    Ok(paper)
}

#[cfg(test)]
mod caption_tests {
    use super::*;

    fn line(text: &str, x: f32, y: f32, w: f32) -> Block {
        Block {
            bbox: Rect { x, y, w, h: 0.01 },
            text: text.into(),
            size: 8.,
            protected: false,
            bg: None,
        }
    }

    #[test]
    fn caption_bounds_include_wrapped_lines_and_stop_at_body_text() {
        let lines = vec![
            line("Figure 1. Comparison of the methods", 0.2, 0.2, 0.4),
            line("continues across this line", 0.2, 0.211, 0.3),
            line("The next paragraph starts here", 0.2, 0.23, 0.5),
        ];
        let (caption, bbox) = caption_and_bbox(&lines, 0);
        assert!(caption.contains("continues across this line"));
        assert!(bbox.contains(0.25, 0.216));
        assert!(!bbox.contains(0.25, 0.235));
    }

    #[test]
    fn figure_detection_reassembles_split_caption_labels() {
        let blocks = vec![
            line("Figure", 0.10, 0.25, 0.04),
            line("1.", 0.145, 0.25, 0.012),
            line("Comparison of two methods", 0.162, 0.25, 0.22),
        ];
        let page = Page {
            no: 1,
            width: 600.,
            height: 800.,
            blocks,
            ..Default::default()
        };
        let figures = figures(
            &page,
            &[Rect {
                x: 0.10,
                y: 0.10,
                w: 0.45,
                h: 0.12,
            }],
            &[],
        );
        assert_eq!(figures.len(), 1);
        assert!(figures[0].caption.starts_with("Figure 1."));
    }
}
