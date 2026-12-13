use crate::pdf::{err, Rect};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::{io::Write, path::Path, sync::LazyLock};

/// Source coordinates stay normalized to the original page. Ranges are byte
/// offsets into the *readable* translated paragraph, never provider markup.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InlineMath {
    pub range: Range<usize>,
    pub source: Rect,
    pub baseline: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Flow {
    pub math: Vec<InlineMath>,
    pub indent: f32,
    pub centered: bool,
    pub heading: bool,
    /// Allowed typesetting area, including verified unused column space.
    pub area: Rect,
}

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

pub(super) static METRICS: LazyLock<FontMetrics> = LazyLock::new(|| {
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
pub(super) fn char_advance(c: char, m: &FontMetrics) -> f32 {
    if c.is_ascii() {
        m.ascii[c as usize]
    } else {
        m.cjk_em
    }
}

pub(super) const NO_LINE_START: &str = "，。；：、！？）】》」』”’.,;:!?)]}%·—…";
pub(super) const NO_LINE_END: [char; 10] = ['（', '【', '《', '「', '『', '“', '‘', '(', '[', '{'];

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Flow>,
}
impl Delta {
    /// Text-only view of the same line breaks, for legacy integrations.
    pub fn layout(&self, width: f32, height: f32) -> (f32, Vec<String>) {
        let layout = self.typeset(width, height);
        let mut lines = Vec::new();
        for run in layout.runs {
            if lines.len() <= run.row {
                lines.resize(run.row + 1, String::new());
            }
            lines[run.row].push_str(&self.zh[run.range]);
        }
        (layout.size, lines)
    }

    pub fn span_rects(
        &self,
        w: f32,
        h: f32,
        _size: f32,
        _lines: &str,
        range: Range<usize>,
    ) -> Vec<Rect> {
        self.typeset(w, h).span_rects(&self.zh, range)
    }

    pub fn locate_zh_range(
        &self,
        w: f32,
        h: f32,
        _size: f32,
        _lines: &str,
        selected: &[Rect],
        text: &str,
    ) -> Option<Range<usize>> {
        self.typeset(w, h).locate(&self.zh, selected, text)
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
