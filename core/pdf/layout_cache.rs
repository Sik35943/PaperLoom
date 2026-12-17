//! Compact u16-quantized binary serializer for `paper_pages.page_layout_zstd`.
//! Reopening a paper reads directly from SQLite in ~2 ms without invoking `lopdf`.
use super::{Block, LinkTarget, Page, Paper, PdfLink, Rect, TocItem, Word};
use crate::db::Database;
use crate::util::{zstd_compress, zstd_decompress};

// Older snapshots omit page hyperlinks or use older figure crops. Reparse the
// immutable original once so opening from cache produces the latest layout, figures, and links.
const MAGIC: [u8; 4] = *b"PLL7";

#[inline]
fn q16(v: f32) -> u16 {
    (v.clamp(0., 1.) * 65535.).round() as u16
}
#[inline]
fn dq16(v: u16) -> f32 {
    v as f32 / 65535.
}
fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_rect(out: &mut Vec<u8>, r: Rect) {
    put_u16(out, q16(r.x));
    put_u16(out, q16(r.y));
    put_u16(out, q16(r.w));
    put_u16(out, q16(r.h));
}
fn put_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(u16::MAX as usize);
    put_u16(out, len as u16);
    out.extend_from_slice(&bytes[..len]);
}

struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn rect(&mut self) -> Option<Rect> {
        Some(Rect {
            x: dq16(self.u16()?),
            y: dq16(self.u16()?),
            w: dq16(self.u16()?),
            h: dq16(self.u16()?),
        })
    }
    fn str(&mut self) -> Option<String> {
        let len = self.u16()? as usize;
        let bytes = self.take(len)?;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }
}

fn encode_page(page: &Page, toc: Option<&[TocItem]>) -> Result<Vec<u8>, String> {
    let mut buf = Vec::with_capacity(4096);
    buf.extend_from_slice(&MAGIC);
    put_u32(&mut buf, page.no);
    put_f32(&mut buf, page.width);
    put_f32(&mut buf, page.height);

    // Optional TOC stored in page 1 header
    let toc_slice = toc.unwrap_or(&[]);
    put_u16(&mut buf, toc_slice.len().min(u16::MAX as usize) as u16);
    for item in toc_slice.iter().take(u16::MAX as usize) {
        buf.push(item.level.min(255) as u8);
        put_u32(&mut buf, item.page as u32);
        put_str(&mut buf, &item.title);
    }

    for blocks in [&page.blocks, &page.runs] {
        put_u32(&mut buf, blocks.len() as u32);
        for b in blocks {
            put_rect(&mut buf, b.bbox);
            put_f32(&mut buf, b.size);
            let flags = (b.protected as u8) | ((b.bg.is_some() as u8) << 1);
            buf.push(flags);
            if let Some(rgb) = b.bg {
                buf.extend_from_slice(&rgb);
            }
            put_str(&mut buf, &b.text);
        }
    }
    put_u32(&mut buf, page.obstacles.len() as u32);
    for &rect in &page.obstacles {
        put_rect(&mut buf, rect);
    }

    // Words
    put_u32(&mut buf, page.words.len() as u32);
    for w in &page.words {
        put_rect(&mut buf, w.bbox);
        if let Some(ch) = w.suffix {
            let mut tmp = [0u8; 4];
            let s = ch.encode_utf8(&mut tmp);
            buf.push(s.len() as u8);
            buf.extend_from_slice(s.as_bytes());
        } else {
            buf.push(0);
        }
        put_str(&mut buf, &w.text);
    }

    // Hyperlinks
    put_u32(&mut buf, page.links.len() as u32);
    for link in &page.links {
        put_rect(&mut buf, link.bbox);
        match &link.target {
            LinkTarget::Uri(url) => {
                buf.push(0);
                put_str(&mut buf, url);
            }
            LinkTarget::Page { page, y: None } => {
                buf.push(1);
                put_u32(&mut buf, *page);
            }
            LinkTarget::Page { page, y: Some(ny) } => {
                buf.push(2);
                put_u32(&mut buf, *page);
                put_u16(&mut buf, q16(*ny));
            }
        }
    }

    zstd_compress(&buf)
}

fn decode_page(blob: &[u8]) -> Option<(Page, Vec<TocItem>)> {
    let raw = zstd_decompress(blob).ok()?;
    let mut cur = Cursor(&raw);
    if cur.take(4)? != MAGIC {
        return None;
    }
    let no = cur.u32()?;
    let width = cur.f32()?;
    let height = cur.f32()?;

    let toc_len = cur.u16()? as usize;
    let mut toc = Vec::with_capacity(toc_len);
    for _ in 0..toc_len {
        let level = cur.u8()? as usize;
        let page = cur.u32()? as usize;
        let title = cur.str()?;
        toc.push(TocItem { level, title, page });
    }

    let mut read_blocks = || -> Option<Vec<Block>> {
        let blk_len = cur.u32()? as usize;
        let mut blocks = Vec::with_capacity(blk_len.min(cur.0.len() / 15));
        for _ in 0..blk_len {
            let bbox = cur.rect()?;
            let size = cur.f32()?;
            let flags = cur.u8()?;
            let protected = (flags & 1) != 0;
            let bg = if (flags & 2) != 0 {
                let b = cur.take(3)?;
                Some([b[0], b[1], b[2]])
            } else {
                None
            };
            let text = cur.str()?;
            blocks.push(Block {
                bbox,
                text,
                size,
                protected,
                bg,
            });
        }
        Some(blocks)
    };
    let blocks = read_blocks()?;
    let runs = read_blocks()?;
    let obstacles = (0..cur.u32()?)
        .map(|_| cur.rect())
        .collect::<Option<Vec<_>>>()?;

    let word_len = cur.u32()? as usize;
    let mut words = Vec::with_capacity(word_len.min(cur.0.len() / 11));
    for _ in 0..word_len {
        let bbox = cur.rect()?;
        let slen = cur.u8()? as usize;
        let suffix = if slen > 0 {
            let sb = cur.take(slen)?;
            std::str::from_utf8(sb).ok().and_then(|s| s.chars().next())
        } else {
            None
        };
        let text = cur.str()?;
        words.push(Word { suffix, bbox, text });
    }

    let link_len = cur.u32()? as usize;
    let mut links = Vec::with_capacity(link_len.min(cur.0.len() / 10));
    for _ in 0..link_len {
        let bbox = cur.rect()?;
        let kind = cur.u8()?;
        let target = match kind {
            0 => LinkTarget::Uri(cur.str()?),
            1 => LinkTarget::Page {
                page: cur.u32()?,
                y: None,
            },
            2 => LinkTarget::Page {
                page: cur.u32()?,
                y: Some(dq16(cur.u16()?)),
            },
            _ => return None,
        };
        links.push(PdfLink { bbox, target });
    }

    let mut page = Page {
        no,
        width,
        height,
        blocks,
        runs,
        obstacles,
        words,
        links,
        ..Default::default()
    };
    page.sort_words();
    Some((page, toc))
}

impl Paper {
    pub fn save_layout(&self, db: &Database, paper_id: i64) -> Result<(), String> {
        let mut layouts = Vec::with_capacity(self.pages.len());
        for (i, page) in self.pages.iter().enumerate() {
            let toc = (i == 0).then_some(self.toc.as_slice());
            layouts.push((page.no as i64, encode_page(page, toc)?));
        }
        db.save_page_layouts(paper_id, &layouts)
    }

    pub fn load_cached(db: &Database, paper_id: i64) -> Result<Option<Self>, String> {
        let blobs = db.load_page_layouts(paper_id)?;
        if blobs.is_empty() {
            return Ok(None);
        }
        let mut pages = Vec::with_capacity(blobs.len());
        let mut toc = Vec::new();
        for (i, (_no, blob)) in blobs.iter().enumerate() {
            let Some((page, page_toc)) = decode_page(blob) else {
                return Ok(None);
            };
            if i == 0 {
                toc = page_toc;
            }
            pages.push(page);
        }
        if pages.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            pages,
            toc,
            ..Default::default()
        }))
    }
}
