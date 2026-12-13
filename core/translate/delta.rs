use crate::pdf::{err, Rect};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::Path, sync::LazyLock};

/// Preloaded normalized glyph advance table from the OS system CJK font
/// (`hmtx` table via `ttf-parser`), giving O(1) exact ASCII/punctuation widths
/// with zero C-FFI overhead.
pub(crate) struct FontMetrics {
    pub ascii: [f32; 128],
    pub cjk_em: f32,
}

pub(crate) fn system_font_data() -> Option<Vec<u8>> {
    let root = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:/Windows".into());
    [
        root.join("Fonts/simsun.ttc"),
        root.join("Fonts/msyh.ttc"),
        "/System/Library/Fonts/Supplemental/Songti.ttc".into(),
        "/System/Library/Fonts/PingFang.ttc".into(),
    ]
    .into_iter()
    .find_map(|p| std::fs::read(p).ok())
}

static METRICS: LazyLock<FontMetrics> = LazyLock::new(|| {
    let mut ascii = [0.5f32; 128];
    let mut cjk_em = 1.0f32;
    let root = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:/Windows".into());
    for p in [
        root.join("Fonts/simsun.ttc"),
        root.join("Fonts/msyh.ttc"),
        "/System/Library/Fonts/Supplemental/Songti.ttc".into(),
        "/System/Library/Fonts/PingFang.ttc".into(),
    ] {
        let Ok(file) = std::fs::File::open(p) else {
            continue;
        };
        let Ok(map) = (unsafe { memmap2::Mmap::map(&file) }) else {
            continue;
        };
        if let Ok(face) = ttf_parser::Face::parse(&map, 0) {
            let upem = face.units_per_em().max(1) as f32;
            for b in 32u8..127 {
                if let Some(gid) = face.glyph_index(b as char) {
                    if let Some(adv) = face.glyph_hor_advance(gid) {
                        ascii[b as usize] = (adv as f32 / upem).clamp(0.18, 1.2);
                    }
                }
            }
            if let Some(gid) = face.glyph_index('中') {
                if let Some(adv) = face.glyph_hor_advance(gid) {
                    cjk_em = (adv as f32 / upem).clamp(0.85, 1.15);
                }
            }
            break;
        }
    }
    FontMetrics { ascii, cjk_em }
});

#[inline]
fn char_advance(c: char, m: &FontMetrics) -> f32 {
    if c.is_ascii() {
        m.ascii[c as usize]
    } else {
        m.cjk_em
    }
}

const NO_LINE_START: &str = "，。；：、！？）】》」』”’.,;:!?)]}%·—…";
const NO_LINE_END: [char; 10] = ['（', '【', '《', '「', '『', '“', '‘', '(', '[', '{'];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Delta {
    pub id: String,
    pub page: u32,
    pub rect: Rect,
    pub en: String,
    pub zh: String,
    #[serde(default)]
    pub size: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<[u8; 3]>,
}
impl Delta {
    pub fn layout(&self, width: f32, height: f32) -> (f32, Vec<String>) {
        let metrics = &*METRICS;
        let h = self.rect.h * height;
        let mut lo = 0.1;
        let mut hi = if self.size > 0. { self.size } else { 12. }.min(h / 1.05);
        // Zero-allocation line counter for binary search iterations
        let count_lines = |size: f32| -> usize {
            let mut count = 0usize;
            let mut has_chars = false;
            let mut last_open = false;
            let mut last_adv = 0f32;
            let mut advance = 0f32;
            let max = width * self.rect.w * 0.98 / size;
            for c in self.zh.chars() {
                let step = char_advance(c, metrics);
                if c == '\n'
                    || (has_chars
                        && advance + step > max
                        && !(NO_LINE_START.contains(c) && advance + step < max + 0.15))
                {
                    count += 1;
                    if last_open {
                        advance = last_adv;
                        has_chars = true;
                        last_open = false;
                    } else {
                        advance = 0.;
                        has_chars = false;
                    }
                }
                if c != '\n' {
                    advance += step;
                    has_chars = true;
                    last_open = NO_LINE_END.contains(&c);
                    last_adv = step;
                }
            }
            if has_chars {
                count += 1;
            }
            count
        };
        for _ in 0..5 {
            let size = (lo + hi) / 2.;
            if count_lines(size) as f32 * size * 1.22 <= h {
                lo = size;
            } else {
                hi = size;
            }
        }
        // Build wrapped strings only ONCE at the chosen font size
        let mut lines = Vec::new();
        let mut line = String::new();
        let mut advance = 0.;
        let max = width * self.rect.w * 0.98 / lo;
        for c in self.zh.chars() {
            let step = char_advance(c, metrics);
            if c == '\n'
                || (!line.is_empty()
                    && advance + step > max
                    && !(NO_LINE_START.contains(c) && advance + step < max + 0.15))
            {
                let mut next = String::new();
                let mut next_adv = 0.;
                if line.ends_with(NO_LINE_END) {
                    if let Some(v) = line.pop() {
                        next.push(v);
                        next_adv = char_advance(v, metrics);
                    }
                }
                lines.push(line);
                line = next;
                advance = next_adv;
            }
            if c != '\n' {
                line.push(c);
                advance += step;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        (lo, lines)
    }

    /// Map a UTF-8 byte range inside `self.zh` to tight per-line normalized page rects
    /// matching the exact metrics and line wrapping produced by `layout()`.
    pub fn span_rects(
        &self,
        page_width: f32,
        page_height: f32,
        size: f32,
        lines: &str,
        range: std::ops::Range<usize>,
    ) -> Vec<Rect> {
        if range.start >= range.end || page_width <= 0. || page_height <= 0. || size <= 0. {
            return Vec::new();
        }
        let metrics = &*METRICS;
        let line_h = (size * 1.22) / page_height;
        let mut out = Vec::new();
        let zh = self.zh.as_str();
        let mut zh_pos = 0usize;
        for (row_idx, line_str) in lines.split('\n').enumerate() {
            while zh.as_bytes().get(zh_pos) == Some(&b'\n') {
                zh_pos += 1;
            }
            let mut x_em = 0f32;
            let mut row_min: Option<f32> = None;
            let mut row_max = 0f32;
            for ch in line_str.chars() {
                while zh.as_bytes().get(zh_pos) == Some(&b'\n') {
                    zh_pos += 1;
                }
                let step = char_advance(ch, metrics);
                let c_start = zh_pos;
                let c_len = zh
                    .get(zh_pos..)
                    .and_then(|s| s.chars().next())
                    .map_or(ch.len_utf8(), char::len_utf8);
                let c_end = (zh_pos + c_len).min(zh.len());
                zh_pos = c_end;
                if c_end > range.start && c_start < range.end {
                    row_min.get_or_insert(x_em);
                    row_max = x_em + step;
                }
                x_em += step;
            }
            if let Some(min_em) = row_min {
                let y = self.rect.y + row_idx as f32 * line_h;
                let x = self.rect.x + min_em * size / page_width;
                let raw_w = (row_max - min_em) * size / page_width;
                let max_w = (self.rect.right() - x).max(0.);
                let w = raw_w.min(max_w);
                if w > 0.0003 {
                    let h = line_h.min((self.rect.bottom() - y).max(line_h * 0.5));
                    out.push(Rect { x, y, w, h }.clip());
                }
            }
        }
        out
    }

    /// Locate the byte range inside `self.zh` corresponding to a selection on the translated pane.
    pub fn locate_zh_range(
        &self,
        page_width: f32,
        page_height: f32,
        size: f32,
        lines: &str,
        selected_rects: &[Rect],
        selected_text: &str,
    ) -> Option<std::ops::Range<usize>> {
        let needle = selected_text.trim();
        let zh = self.zh.as_str();
        let sel_union = selected_rects.iter().copied().reduce(Rect::union);

        // 1) Try exact substring match(es) first (handling wrapped multi-line selections cleanly).
        if !needle.is_empty() && !needle.contains('\n') {
            let mut candidates = Vec::new();
            let mut off = 0usize;
            while let Some(rel) = zh.get(off..)?.find(needle) {
                let start = off + rel;
                let end = start + needle.len();
                candidates.push(start..end);
                off = start + needle.chars().next().map_or(1, char::len_utf8);
            }
            if candidates.len() == 1 {
                return Some(candidates.remove(0));
            }
            if candidates.len() > 1 {
                if let Some(target) = sel_union {
                    let tx = target.x + target.w * 0.5;
                    let ty = target.y + target.h * 0.5;
                    return candidates.into_iter().min_by(|a, b| {
                        let score = |r: &std::ops::Range<usize>| {
                            let rects =
                                self.span_rects(page_width, page_height, size, lines, r.clone());
                            let u = rects.into_iter().reduce(Rect::union).unwrap_or(self.rect);
                            let dx = (u.x + u.w * 0.5) - tx;
                            let dy = (u.y + u.h * 0.5) - ty;
                            dx * dx + dy * dy * 4.
                        };
                        score(a).total_cmp(&score(b))
                    });
                }
                return Some(candidates.remove(0));
            }
        }

        // 2) Geometric fallback: collect chars in `lines` whose centers fall inside `selected_rects`.
        if selected_rects.is_empty() || page_width <= 0. || page_height <= 0. || size <= 0. {
            return None;
        }
        let metrics = &*METRICS;
        let line_h = (size * 1.22) / page_height;
        let mut zh_pos = 0usize;
        let mut first: Option<usize> = None;
        let mut last = 0usize;
        for (row_idx, line_str) in lines.split('\n').enumerate() {
            while zh.as_bytes().get(zh_pos) == Some(&b'\n') {
                zh_pos += 1;
            }
            let cy = self.rect.y + (row_idx as f32 + 0.5) * line_h;
            let mut x_em = 0f32;
            for ch in line_str.chars() {
                while zh.as_bytes().get(zh_pos) == Some(&b'\n') {
                    zh_pos += 1;
                }
                let step = char_advance(ch, metrics);
                let cx = self.rect.x + (x_em + step * 0.5) * size / page_width;
                let c_start = zh_pos;
                let c_len = zh
                    .get(zh_pos..)
                    .and_then(|s| s.chars().next())
                    .map_or(ch.len_utf8(), char::len_utf8);
                let c_end = (zh_pos + c_len).min(zh.len());
                zh_pos = c_end;
                if selected_rects.iter().any(|r| {
                    cx >= r.x - 0.002
                        && cx <= r.right() + 0.002
                        && cy >= r.y - 0.002
                        && cy <= r.bottom() + 0.002
                }) {
                    first.get_or_insert(c_start);
                    last = c_end;
                }
                x_em += step;
            }
        }
        first.filter(|&a| last > a).map(|a| a..last)
    }
}
pub fn read(dir: &Path) -> Result<Vec<Delta>, String> {
    let path = dir.join("trans_delta.zst");
    let old = dir.join("blocks_map.json");
    if path.is_file() {
        let raw = std::fs::read(path).map_err(err)?;
        let json = crate::util::zstd_decompress(&raw).map_err(err)?;
        serde_json::from_slice(&json).map_err(err)
    } else if old.is_file() {
        serde_json::from_slice(&std::fs::read(old).map_err(err)?).map_err(err)
    } else {
        Ok(vec![])
    }
}
pub fn save(dir: &Path, deltas: &[Delta]) -> Result<(), String> {
    write_delta(dir, deltas, true)
}
pub(crate) fn save_new(dir: &Path, deltas: &[Delta]) -> Result<(), String> {
    write_delta(dir, deltas, false)
}
fn write_delta(dir: &Path, deltas: &[Delta], replace: bool) -> Result<(), String> {
    let json = serde_json::to_vec(deltas).map_err(err)?;
    let compressed = crate::util::zstd_compress(&json)?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    file.write_all(&compressed).map_err(err)?;
    file.flush().map_err(err)?;
    file.as_file().sync_all().map_err(err)?;
    let target = dir.join("trans_delta.zst");
    if replace {
        file.persist(target).map_err(err)?;
    } else {
        file.persist_noclobber(target).map_err(err)?;
    }
    Ok(())
}
