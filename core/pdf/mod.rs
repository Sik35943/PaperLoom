mod codec;
pub mod exporter;
mod formula;
mod layout_cache;
pub mod parser;
pub mod renderer;
mod selection;
use crate::db::{Database, IngestPaperDbInput, PaperPageInput};
pub(crate) use selection::order_columns;
pub use selection::Selection;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Default, Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub const FULL: Self = Self {
        x: 0.,
        y: 0.,
        w: 1.,
        h: 1.,
    };
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn union(self, b: Self) -> Self {
        let x = self.x.min(b.x);
        let y = self.y.min(b.y);
        Self {
            x,
            y,
            w: self.right().max(b.right()) - x,
            h: self.bottom().max(b.bottom()) - y,
        }
    }
    pub fn clip(self) -> Self {
        let x = self.x.clamp(0., 1.);
        let y = self.y.clamp(0., 1.);
        Self {
            x,
            y,
            w: (self.right().min(1.) - x).max(0.),
            h: (self.bottom().min(1.) - y).max(0.),
        }
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub bbox: Rect,
    pub text: String,
    pub size: f32,
    pub protected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<[u8; 3]>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Figure {
    pub id: String,
    pub page: u32,
    #[serde(rename = "type")]
    pub kind: String,
    pub bbox: Rect,
    pub caption: String,
    #[serde(default)]
    pub caption_zh: String,
    #[serde(default)]
    pub img_path: String,
    #[serde(default)]
    pub ai_analysis: String,
    #[serde(default, deserialize_with = "nullable_chat")]
    pub ai_chat: Vec<serde_json::Value>,
}

// Unused conversations can be absent or explicitly null in imported data.
fn nullable_chat<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<serde_json::Value>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

impl Figure {
    pub fn from_metadata(raw: &str) -> Vec<Self> {
        // A damaged legacy entry must not hide every other figure in this paper.
        serde_json::from_str::<Vec<serde_json::Value>>(raw)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|value| serde_json::from_value::<Self>(value).ok())
            .filter(|f| f.page > 0 && f.bbox.w > 0. && f.bbox.h > 0.)
            .collect()
    }
}

#[test]
fn legacy_figures_keep_saved_answers_and_allow_null_chat() {
    let raw = r#"[{"id":"fig_1","page":6,"type":"figure","caption":"A","bbox":{"x":0,"y":0,"w":1,"h":0.2},"ai_chat":null},
                  null,{"id":"fig_2","page":6,"type":"figure","caption":"B","bbox":{"x":0,"y":0.4,"w":1,"h":0.2},"ai_chat":[{"role":"assistant","content":"已解读"}]}]"#;
    let figures = Figure::from_metadata(raw);
    assert_eq!(figures.len(), 2);
    assert!(figures[0].ai_chat.is_empty());
    assert_eq!(figures[1].ai_chat[0]["content"], "已解读");
}
#[derive(Debug, Clone)]
pub struct Word {
    pub(crate) suffix: Option<char>,
    pub bbox: Rect,
    pub text: String,
}
#[derive(Default, Debug, Clone)]
pub struct Page {
    pub(crate) index: selection::TextIndex,
    // Keep baseline geometry for translation. Merged text alone loses both
    // the first-line indent and the positions of scripts around inline math.
    pub(crate) runs: Vec<Block>,
    pub(crate) obstacles: Vec<Rect>,
    pub words: Vec<Word>,
    pub no: u32,
    pub width: f32,
    pub height: f32,
    pub blocks: Vec<Block>,
    pub figures: Vec<Figure>,
}
impl Page {
    pub fn text_runs(&self) -> &[Block] {
        if self.runs.is_empty() {
            &self.blocks
        } else {
            &self.runs
        }
    }
    // The run advances already account for kerning inside TJ arrays. When a
    // ligature expands to multiple Unicode scalars, fall back to proportional
    // positions only for that one run.
    fn index_run(&mut self, text: &str, bbox: Rect, advances: &[f32]) {
        let len = text.chars().count();
        if len == 0 {
            return;
        }
        let exact = advances.len() == len + 1 && advances[len] > 0.;
        let pos = |i: usize| {
            if exact {
                advances[i] / advances[len]
            } else {
                i as f32 / len as f32
            }
        };
        let mut chars = text.char_indices().enumerate().peekable();
        while let Some((from, (start, ch))) = chars.next() {
            if !ch.is_alphanumeric() {
                continue;
            }
            let mut end = start + ch.len_utf8();
            let mut to = from + 1;
            let mut prev_ch = ch;
            if !selection::is_cjk(ch) {
                while let Some(&(offset, (byte, next))) = chars.peek() {
                    if next.is_whitespace() || selection::is_cjk(next) {
                        break;
                    }
                    if next.is_alphanumeric() {
                        end = byte + next.len_utf8();
                        to = offset + 1;
                        prev_ch = next;
                        chars.next();
                    } else {
                        // Only keep internal joiners (hyphen, apostrophe, underscore,
                        // or decimal dot between digits) inside the same word when
                        // followed immediately by another word character.
                        let after = text[byte + next.len_utf8()..].chars().next();
                        let join = match next {
                            '-' | '\'' | '\u{2019}' | '_' => {
                                after.is_some_and(|c| c.is_alphanumeric() && !selection::is_cjk(c))
                            }
                            '.' => {
                                prev_ch.is_ascii_digit()
                                    && after.is_some_and(|c| c.is_ascii_digit())
                            }
                            _ => false,
                        };
                        if !join {
                            break;
                        }
                        prev_ch = next;
                        chars.next();
                    }
                }
            }
            let rect = Rect {
                x: bbox.x + pos(from) * bbox.w,
                w: (pos(to) - pos(from)) * bbox.w,
                ..bbox
            }
            .clip();
            if rect.w > 0. {
                self.words.push(Word {
                    bbox: rect,
                    text: text[start..end].to_owned(),
                    suffix: text[end..]
                        .chars()
                        .next()
                        .filter(|c| !c.is_whitespace() && !c.is_alphanumeric()),
                });
            }
        }
    }
    pub fn text(&self) -> String {
        self.blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TocItem {
    pub level: usize,
    pub title: String,
    pub page: usize,
}
#[derive(Default)]
pub struct Paper {
    pub scanned: bool,
    pub pages: Vec<Page>,
    pub toc: Vec<TocItem>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub doi: Option<String>,
    pub arxiv: Option<String>,
}
impl Paper {
    pub fn ingest(&self, db: &Database, id: i64) -> Result<(), String> {
        let figs = self
            .pages
            .iter()
            .flat_map(|p| &p.figures)
            .collect::<Vec<_>>();
        db.update_paper_ingest_result(IngestPaperDbInput {
            id,
            title: self.title.clone(),
            authors: self
                .author
                .as_ref()
                .map(|a| serde_json::json!([a]).to_string()),
            journal: None,
            year: None,
            doi: self.doi.clone(),
            arxiv_id: self.arxiv.clone(),
            abstract_text: None,
            full_text: String::new(),
            page_count: self.pages.len() as i64,
            figures_json: serde_json::to_string(&figs).map_err(err)?,
            pages: self
                .pages
                .iter()
                .map(|p| PaperPageInput {
                    page_no: p.no.into(),
                    text: p.text(),
                })
                .collect(),
        })
    }
}
pub(crate) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub fn load(path: &Path) -> Result<lopdf::Document, String> {
    let f = std::fs::File::open(path).map_err(err)?;
    // The library publishes immutable originals via an atomic rename. The mapping
    // lives only through parsing and the returned objects own their byte streams.
    let map = unsafe { memmap2::Mmap::map(&f) }.map_err(err)?;
    lopdf::Document::load_mem(&map).map_err(err)
}
/// Encode only the selected region for multimodal requests.
#[cfg(windows)]
pub fn vision_image(dir: &Path, page: u32, bbox: Rect) -> Result<String, String> {
    let width = (1600. * bbox.w).clamp(400., 2000.) as u32;
    let jpg = renderer::Renderer::open(&dir.join("original.pdf"))?.jpeg(page, bbox, width)?;
    Ok(crate::util::base64_encode(&jpg))
}

#[cfg(not(windows))]
pub fn vision_image(dir: &Path, page: u32, bbox: Rect) -> Result<String, String> {
    let width = (1600. * bbox.w).clamp(400., 2000.) as u32;
    let mut bitmap =
        renderer::Renderer::open(&dir.join("original.pdf"))?.tile(page, bbox, width)?;
    for pixel in bitmap.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let bitmap = image::DynamicImage::ImageRgba8(bitmap).into_rgb8();
    let mut jpg = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 85)
        .encode_image(&bitmap)
        .map_err(err)?;
    Ok(crate::util::base64_encode(&jpg))
}
