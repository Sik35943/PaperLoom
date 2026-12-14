//! Pure-Rust LaTeX -> MiTeX -> Typst -> tiny-skia BGRA8 math rasterizer
//! with system font discovery (`fontdb` including multi-face `.ttc`),
//! `\boxed{...}` balanced-brace normalization, CJK quoting, and bounded LRU cache.
use gpui::{App, RenderImage, px};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use typst::foundations::{Bytes, Datetime};
use typst::text::{Font, FontBook};
use typst::utils::{LazyHash, Scalar};
use typst::{Library, LibraryExt, World};
use typst::diag::{FileError, FileResult};
use typst::syntax::{FileId, Source};
use xxhash_rust::xxh64::xxh64;

const MAX_CACHE_ENTRIES: usize = 512;

#[derive(Clone)]
pub enum MathRenderState {
    Pending,
    Ready {
        image: Arc<RenderImage>,
        width_px: f32,
        height_px: f32,
    },
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CacheKey {
    hash: u64,
    dark: bool,
    scale_bucket: u32,
}

impl CacheKey {
    fn new(latex: &str, dark: bool, scale_factor: f32) -> Self {
        let clamped = scale_factor.clamp(0.5, 4.0);
        Self {
            hash: xxh64(latex.as_bytes(), 0),
            dark,
            scale_bucket: (clamped * 100.0).round() as u32,
        }
    }
}

struct CacheEntry {
    last_used: u64,
    state: MathRenderState,
}

#[derive(Default)]
struct MathCache {
    tick: u64,
    entries: HashMap<CacheKey, CacheEntry>,
}

static MATH_CACHE: LazyLock<Mutex<MathCache>> =
    LazyLock::new(|| Mutex::new(MathCache::default()));

struct SharedTypstEnv {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

static TYPST_ENV: LazyLock<SharedTypstEnv> = LazyLock::new(|| {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();

    let mut fonts = Vec::new();
    let mut infos = Vec::new();
    let mut byte_cache: HashMap<(usize, usize), Bytes> = HashMap::new();

    for face in db.faces() {
        db.with_face_data(face.id, |data, index| {
            let key = (data.as_ptr() as usize, data.len());
            let bytes = byte_cache
                .entry(key)
                .or_insert_with(|| Bytes::new(data.to_vec()))
                .clone();
            if let Some(font) = Font::new(bytes, index) {
                infos.push(font.info().clone());
                fonts.push(font);
            }
        });
    }

    SharedTypstEnv {
        library: LazyHash::new(Library::default()),
        book: LazyHash::new(FontBook::from_infos(infos)),
        fonts,
    }
});

struct MathWorld {
    main_source: Source,
}

impl MathWorld {
    fn new(typst_source: String) -> Self {
        Self {
            main_source: Source::detached(typst_source),
        }
    }
}

impl World for MathWorld {
    fn library(&self) -> &LazyHash<Library> {
        &TYPST_ENV.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &TYPST_ENV.book
    }

    fn main(&self) -> FileId {
        self.main_source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main_source.id() {
            Ok(self.main_source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main_source.id() {
            Ok(Bytes::from_string(self.main_source.text().to_owned()))
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        TYPST_ENV.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<typst::foundations::Duration>) -> Option<Datetime> {
        None
    }
}

fn is_cjk(c: char) -> bool {
    matches!(
        c,
        '\u{4E00}'..='\u{9FFF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{3000}'..='\u{303F}'
            | '\u{FF00}'..='\u{FFEF}'
    )
}

fn read_braced_span(s: &str, open_pos: usize) -> Option<(usize, usize)> {
    let rest = s.get(open_pos..)?;
    if !rest.starts_with('{') {
        return None;
    }
    let mut depth = 0usize;
    let mut escaped = false;
    for (rel, ch) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((open_pos + 1, open_pos + rel));
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_unsupported_macros(latex: &str) -> String {
    let mut out = String::with_capacity(latex.len());
    let mut i = 0usize;
    let bytes = latex.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let after = &latex[i + 1..];
            let cmd_len = after
                .bytes()
                .take_while(|b| b.is_ascii_alphabetic())
                .count();
            if cmd_len > 0 {
                let cmd = &after[..cmd_len];
                if matches!(
                    cmd,
                    "displaystyle"
                        | "textstyle"
                        | "scriptstyle"
                        | "scriptscriptstyle"
                        | "allowbreak"
                        | "nonumber"
                        | "notag"
                        | "limits"
                        | "nolimits"
                ) {
                    i += 1 + cmd_len;
                    if i < bytes.len() && bytes[i] == b' ' {
                        i += 1;
                    }
                    continue;
                }
            }
        }
        let ch = latex[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn extract_boxed_placeholders(latex: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(latex.len());
    let mut inners = Vec::new();
    let mut i = 0usize;
    while i < latex.len() {
        if latex[i..].starts_with("\\boxed") {
            let after_cmd = i + "\\boxed".len();
            let after_ws = after_cmd
                + latex[after_cmd..]
                    .bytes()
                    .take_while(|b| b.is_ascii_whitespace())
                    .count();
            let next_char = latex[after_cmd..].chars().next();
            if next_char.is_none_or(|c| !c.is_ascii_alphabetic())
                && let Some((inner_start, inner_end)) = read_braced_span(latex, after_ws)
            {
                let id = inners.len();
                inners.push(latex[inner_start..inner_end].to_owned());
                out.push_str(&format!(" MITEXBOXED{id} "));
                i = inner_end + 1;
                continue;
            }
        }
        let ch = latex[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, inners)
}

fn quote_cjk_in_typst_math(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut i = 0usize;
    let mut markup_stack: Vec<bool> = Vec::new(); // true = inside math `$...$` within markup
    while i < s.len() {
        let ch = s[i..].chars().next().unwrap();
        // Enter Typst markup content block on `#ident[...]` (e.g. `#textmath[...]`, `#textbf[...]`)
        if ch == '#' && (markup_stack.is_empty() || *markup_stack.last().unwrap()) {
            let after_hash = &s[i + 1..];
            let id_len = after_hash
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'.')
                .count();
            if id_len > 0 && after_hash.as_bytes().get(id_len) == Some(&b'[') {
                out.push('#');
                out.push_str(&after_hash[..id_len]);
                out.push('[');
                i += 1 + id_len + 1;
                markup_stack.push(false);
                continue;
            }
        }
        if !markup_stack.is_empty() {
            if ch == '\\' {
                out.push('\\');
                i += 1;
                if i < s.len() {
                    let c2 = s[i..].chars().next().unwrap();
                    out.push(c2);
                    i += c2.len_utf8();
                }
                continue;
            }
            if ch == '[' && !*markup_stack.last().unwrap() {
                out.push('[');
                i += 1;
                markup_stack.push(false);
                continue;
            }
            if ch == ']' && !*markup_stack.last().unwrap() {
                out.push(']');
                i += 1;
                markup_stack.pop();
                continue;
            }
            if ch == '$' {
                if let Some(in_math) = markup_stack.last_mut() {
                    *in_math = !*in_math;
                }
                out.push('$');
                i += 1;
                continue;
            }
            if !*markup_stack.last().unwrap() {
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }
        }
        if ch == '"' {
            out.push('"');
            i += 1;
            let mut esc = false;
            while i < s.len() {
                let c2 = s[i..].chars().next().unwrap();
                out.push(c2);
                i += c2.len_utf8();
                if esc {
                    esc = false;
                } else if c2 == '\\' {
                    esc = true;
                } else if c2 == '"' {
                    break;
                }
            }
            continue;
        }
        if is_cjk(ch) {
            let mut run = String::new();
            run.push(ch);
            i += ch.len_utf8();
            loop {
                let ws_len = s[i..]
                    .bytes()
                    .take_while(|&b| b == b' ')
                    .count();
                if let Some(next_ch) = s[i + ws_len..].chars().next()
                    && is_cjk(next_ch)
                {
                    run.push(next_ch);
                    i += ws_len + next_ch.len_utf8();
                    continue;
                }
                break;
            }
            out.push('"');
            out.push_str(&run);
            out.push('"');
            if s[i..].chars().next().is_some_and(|c| c != ' ' && c != '\n') {
                out.push(' ');
            }
            continue;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn substitute_boxed_tokens(typst_math: &str, converted_inners: &[String]) -> String {
    if converted_inners.is_empty() {
        return typst_math.to_owned();
    }
    const PREFIX: &[u8] = b"MITEXBOXED";
    let bytes = typst_math.as_bytes();
    let mut out = String::with_capacity(typst_math.len() + converted_inners.len() * 16);
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'M' {
            let mut j = i;
            let mut matched = true;
            for &target in PREFIX {
                while j < bytes.len() && bytes[j] == b' ' {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == target {
                    j += 1;
                } else {
                    matched = false;
                    break;
                }
            }
            if matched {
                while j < bytes.len() && bytes[j] == b' ' {
                    j += 1;
                }
                let digit_start = j;
                let mut digits = String::new();
                while j < bytes.len() {
                    if bytes[j].is_ascii_digit() {
                        digits.push(bytes[j] as char);
                        j += 1;
                    } else if bytes[j] == b' ' {
                        // Look ahead for more digits separated by spaces (from mitex)
                        let mut k = j;
                        while k < bytes.len() && bytes[k] == b' ' {
                            k += 1;
                        }
                        if k < bytes.len() && bytes[k].is_ascii_digit() {
                            j = k;
                            continue;
                        }
                        break;
                    } else {
                        break;
                    }
                }
                if !digits.is_empty()
                    && digit_start < bytes.len()
                    && let Ok(idx) = digits.parse::<usize>()
                    && let Some(inner) = converted_inners.get(idx)
                {
                    out.push_str("#boxed[$ ");
                    out.push_str(inner.trim());
                    out.push_str(" $]");
                    i = j;
                    continue;
                }
            }
        }
        let ch = typst_math[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn latex_to_typst_math(latex: &str, depth: u8) -> Result<String, String> {
    if depth > 8 {
        return Err("nested \\boxed depth limit exceeded".into());
    }
    let cleaned = strip_unsupported_macros(latex.trim());
    let (with_tokens, boxed_inners) = extract_boxed_placeholders(&cleaned);
    let mut converted_inners = Vec::with_capacity(boxed_inners.len());
    for inner in &boxed_inners {
        converted_inners.push(latex_to_typst_math(inner, depth + 1)?);
    }
    let typst_raw = mitex::convert_math(&with_tokens, None)?;
    let quoted = quote_cjk_in_typst_math(&typst_raw);
    Ok(substitute_boxed_tokens(&quoted, &converted_inners))
}

fn build_typst_document(typst_math: &str, dark: bool) -> String {
    let hex = if dark { "#e2e8f0" } else { "#0f172a" };
    format!(
        "#set page(width: auto, height: auto, margin: 4pt, fill: none)\n\
         #set text(font: (\"Cambria Math\", \"New Computer Modern Math\", \"STIX Two Math\", \"Microsoft YaHei\", \"SimSun\", \"PingFang SC\", \"Noto Sans CJK SC\", \"Segoe UI Symbol\"), size: 11.5pt, fill: rgb(\"{hex}\"))\n\
         #show math.equation: set text(font: (\"Cambria Math\", \"New Computer Modern Math\", \"STIX Two Math\", \"Microsoft YaHei\", \"SimSun\", \"PingFang SC\", \"Noto Sans CJK SC\", \"Segoe UI Symbol\"))\n\
         #let boxed(body) = box(stroke: 0.7pt + rgb(\"{hex}\"), inset: (x: 5pt, y: 4pt), radius: 2pt, body)\n\
         #let textmath(body) = text(style: \"normal\", weight: \"regular\", body)\n\
         #let textrm(body) = text(style: \"normal\", weight: \"regular\", body)\n\
         #let textbf(body) = text(weight: \"bold\", body)\n\
         #let textit(body) = text(style: \"italic\", body)\n\
         #let textsf(body) = text(font: (\"Segoe UI\", \"Microsoft YaHei\", \"PingFang SC\", \"Noto Sans CJK SC\"), body)\n\
         #let texttt(body) = text(font: (\"Consolas\", \"Menlo\", \"DejaVu Sans Mono\"), body)\n\
         #let mitexmathbf(body) = math.bold(body)\n\
         #let boldsymbol(body) = math.bold(body)\n\
         #let bm(body) = math.bold(body)\n\
         #let mathcal(body) = math.cal(body)\n\
         #let mathbb(body) = math.bb(body)\n\
         #let mathfrak(body) = math.frak(body)\n\
         #let mathscr(body) = math.scr(body)\n\
         #let mathsf(body) = math.sans(body)\n\
         #let mathtt(body) = math.mono(body)\n\
         #let mathrm(body) = math.upright(body)\n\
         #let mathit(body) = math.italic(body)\n\
         #let operatorname(body) = math.op(body)\n\
         #let operatornamewithlimits(body) = math.op(body, limits: true)\n\
         #let limits(body) = math.limits(body)\n\
         #let nolimits(body) = math.scripts(body)\n\
         #let negthinspace = h(-0.16667em)\n\
         #let mitexdisplay(body) = math.display(body)\n\
         #let mitexoverbrace(body) = math.overbrace(body)\n\
         #let mitexunderbrace(body) = math.underbrace(body)\n\
         #let mitexsqrt(..args) = {{\n\
           let a = args.pos()\n\
           if a.len() <= 1 {{\n\
             math.sqrt(a.at(0, default: []))\n\
           }} else {{\n\
             let idx = a.at(0)\n\
             let ch = idx.fields().at(\"children\", default: none)\n\
             let clean = if ch != none and ch.len() >= 2 and ch.first() == [\\[] and ch.last() == [\\]] {{\n\
               ch.slice(1, -1).join()\n\
             }} else {{ idx }}\n\
             math.root(clean, a.at(1))\n\
           }}\n\
         }}\n\
         #let overset(t, b) = math.attach(b, t: t)\n\
         #let underset(u, b) = math.attach(b, b: u)\n\
         #let xrightarrow(..args) = {{\n\
           let a = args.pos()\n\
           if a.len() >= 2 {{\n\
             math.attach(math.arrow.r.long, b: a.at(0), t: a.at(1))\n\
           }} else {{\n\
             math.attach(math.arrow.r.long, t: a.at(0, default: []))\n\
           }}\n\
         }}\n\
         #let xleftarrow(..args) = {{\n\
           let a = args.pos()\n\
           if a.len() >= 2 {{\n\
             math.attach(math.arrow.l.long, b: a.at(0), t: a.at(1))\n\
           }} else {{\n\
             math.attach(math.arrow.l.long, t: a.at(0, default: []))\n\
           }}\n\
         }}\n\
         #let substack(body) = body\n\
         #let mitexcolor(c, body) = body\n\
         #let colortext(c, body) = body\n\
         #let colorbox(c, body) = box(body)\n\
         #let mitexref(lbl) = lbl\n\
         #let matrix = math.mat.with(delim: none)\n\
         #let pmatrix = math.mat.with(delim: \"(\")\n\
         #let bmatrix = math.mat.with(delim: \"[\")\n\
         #let Bmatrix = math.mat.with(delim: \"{{\")\n\
         #let vmatrix = math.mat.with(delim: \"|\")\n\
         #let Vmatrix = math.mat.with(delim: \"‖\")\n\
         #let smallmatrix = math.mat.with(delim: none)\n\
         #let mitexarray(..args) = math.mat(delim: none, ..args.pos())\n\
         #let aligned(body) = body\n\
         #let align(body) = body\n\
         #let gathered(body) = body\n\
         #let gather(body) = body\n\
         #let split(body) = body\n\
         #let eqnarray(body) = body\n\
         $ {typst_math} $\n"
    )
}

pub fn render_latex_to_rgba(
    latex: &str,
    dark: bool,
    scale_factor: f32,
) -> Result<(image::RgbaImage, f32, f32), String> {
    if latex.trim().is_empty() {
        return Err("empty latex expression".into());
    }
    let typst_math = latex_to_typst_math(latex, 0)?;
    let doc_src = build_typst_document(&typst_math, dark);
    let world = MathWorld::new(doc_src);
    let warned = typst::compile::<typst_layout::PagedDocument>(&world);
    let doc = warned.output.map_err(|errs| {
        errs.iter()
            .map(|d| d.message.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    let page = doc
        .pages()
        .first()
        .ok_or_else(|| "typst compiled zero pages".to_owned())?;
    let eff_scale = scale_factor.clamp(0.5, 4.0);
    let px_per_pt = (eff_scale * (96.0 / 72.0)).clamp(1.0, 4.0) as f64;
    let opts = typst_render::RenderOptions {
        pixel_per_pt: Scalar::new(px_per_pt),
        ..Default::default()
    };
    let pixmap = typst_render::render(page, &opts);
    let w = pixmap.width();
    let h = pixmap.height();
    let mut raw = pixmap.take();
    // Convert tiny_skia premultiplied RGBA8 -> GPUI native premultiplied BGRA8
    for px_bytes in raw.chunks_exact_mut(4) {
        px_bytes.swap(0, 2);
    }
    let rgba_img = image::RgbaImage::from_raw(w, h, raw)
        .ok_or_else(|| "invalid pixmap dimensions".to_owned())?;
    let width_px = (w as f32 / eff_scale).max(1.0);
    let height_px = (h as f32 / eff_scale).max(1.0);
    Ok((rgba_img, width_px, height_px))
}

pub fn peek_math_image(latex: &str, dark: bool, scale_factor: f32) -> Option<MathRenderState> {
    let key = CacheKey::new(latex, dark, scale_factor);
    let mut cache = MATH_CACHE.lock().ok()?;
    cache.tick = cache.tick.wrapping_add(1);
    let tick = cache.tick;
    let entry = cache.entries.get_mut(&key)?;
    entry.last_used = tick;
    Some(entry.state.clone())
}

pub fn request_math_image(
    latex: &str,
    dark: bool,
    scale_factor: f32,
    cx: &mut App,
) -> MathRenderState {
    let key = CacheKey::new(latex, dark, scale_factor);
    let mut evicted_images = Vec::new();
    {
        let Ok(mut cache) = MATH_CACHE.lock() else {
            return MathRenderState::Failed("math cache poisoned".into());
        };
        cache.tick = cache.tick.wrapping_add(1);
        let tick = cache.tick;
        if let Some(entry) = cache.entries.get_mut(&key) {
            entry.last_used = tick;
            return entry.state.clone();
        }
        while cache.entries.len() >= MAX_CACHE_ENTRIES {
            let victim = cache
                .entries
                .iter()
                .filter(|(_, e)| !matches!(e.state, MathRenderState::Pending))
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| *k)
                .or_else(|| {
                    cache
                        .entries
                        .iter()
                        .min_by_key(|(_, e)| e.last_used)
                        .map(|(k, _)| *k)
                });
            let Some(vk) = victim else { break };
            if let Some(removed) = cache.entries.remove(&vk)
                && let MathRenderState::Ready { image, .. } = removed.state
            {
                evicted_images.push(image);
            }
        }
        cache.entries.insert(
            key,
            CacheEntry {
                last_used: tick,
                state: MathRenderState::Pending,
            },
        );
    }
    for img in evicted_images {
        cx.drop_image(img, None);
    }

    let latex_owned = latex.to_owned();
    let eff_scale = (key.scale_bucket as f32) / 100.0;
    let bg_task = cx
        .background_executor()
        .spawn(async move { render_latex_to_rgba(&latex_owned, dark, eff_scale) });

    cx.spawn(async move |cx| {
        let rendered = bg_task.await;
        let _ = cx.update(|cx| {
            let new_state = match rendered {
                Ok((rgba_img, width_px, height_px)) => MathRenderState::Ready {
                    image: Arc::new(RenderImage::new(vec![image::Frame::new(rgba_img)])),
                    width_px,
                    height_px,
                },
                Err(err) => MathRenderState::Failed(err),
            };
            if let Ok(mut cache) = MATH_CACHE.lock() {
                cache.tick = cache.tick.wrapping_add(1);
                let tick = cache.tick;
                if let Some(existing) = cache.entries.get_mut(&key) {
                    existing.last_used = tick;
                    existing.state = new_state;
                }
            }
            cx.refresh_windows();
        });
    })
    .detach();

    // Keep compiler happy if px isn't used elsewhere
    let _ = px(1.);
    MathRenderState::Pending
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxed_cjk_and_complex_equations_rasterize_in_light_and_dark() {
        let expr = r"\boxed{磁场B \rightarrow 能级差}";
        let (light_img, lw, lh) =
            render_latex_to_rgba(expr, false, 2.0).expect("light render failed");
        let (dark_img, dw, dh) =
            render_latex_to_rgba(expr, true, 2.0).expect("dark render failed");

        assert!(lw > 10.0 && lh > 8.0);
        assert!(dw > 10.0 && dh > 8.0);
        assert!(light_img.width() > 20 && light_img.height() > 16);
        assert!(dark_img.width() > 20 && dark_img.height() > 16);

        let light_non_empty = light_img.pixels().any(|p| p.0[3] > 0);
        let dark_non_empty = dark_img.pixels().any(|p| p.0[3] > 0);
        assert!(light_non_empty, "light math image should have visible pixels");
        assert!(dark_non_empty, "dark math image should have visible pixels");
        assert_ne!(
            light_img.as_raw(),
            dark_img.as_raw(),
            "light and dark themes must render distinct foreground colors"
        );

        // Verify fractions, matrices, cases, and multi-line aligned equations in BOTH light & dark themes
        for sample in [
            r"\frac{\alpha_i + \beta}{x^2 + 1}",
            r"\begin{pmatrix} 1 & 0 \\ 0 & 1 \end{pmatrix}",
            r"f(x) = \begin{cases} x^2, & x \ge 0 \\ -x, & x < 0 \end{cases}",
            r"\begin{aligned} a &= b + c \\ d &= e \end{aligned}",
        ] {
            let (l_img, lw_s, lh_s) = render_latex_to_rgba(sample, false, 1.5)
                .unwrap_or_else(|e| panic!("failed light render `{sample}`: {e}"));
            let (d_img, dw_s, dh_s) = render_latex_to_rgba(sample, true, 1.5)
                .unwrap_or_else(|e| panic!("failed dark render `{sample}`: {e}"));
            assert!(lw_s > 5.0 && lh_s > 5.0 && l_img.pixels().any(|p| p.0[3] > 0));
            assert!(dw_s > 5.0 && dh_s > 5.0 && d_img.pixels().any(|p| p.0[3] > 0));
            assert_ne!(
                l_img.as_raw(),
                d_img.as_raw(),
                "light and dark themes must differ for `{sample}`"
            );
        }

        assert!(render_latex_to_rgba("   ", false, 1.0).is_err());
    }

    #[test]
    fn mitex_text_mathbf_operatorname_and_nth_root_rasterize_cleanly() {
        for expr in [
            r"\boxed{\text{磁场} B \to \Delta E}",
            r"\mathbf{B}_0 = \operatorname{argmax}_{x} f(x) + \sqrt[3]{x}",
            r"\textrm{Hz} + \textbf{bold} + \textit{it}",
        ] {
            let (img, w, h) = render_latex_to_rgba(expr, false, 2.0)
                .unwrap_or_else(|e| panic!("failed to rasterize `{expr}`: {e}"));
            assert!(w > 8.0 && h > 8.0 && img.pixels().any(|p| p.0[3] > 0));
        }
    }
}
