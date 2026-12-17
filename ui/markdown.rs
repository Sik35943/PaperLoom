//! Structured block-level Markdown & math renderer for GPUI with:
//! - AST block parsing (`Heading`, `Paragraph`, `CodeBlock`, `BlockMath`, `Table`,
//!   `Blockquote`, `List`, `HorizontalRule`) cached by xxhash64
//! - Pure-Rust math typesetting rasterization for block & table-cell formulas
//! - Enhanced Unicode inline math (`\(...\)`, `$...$`) for natural CJK wrapping
//! - Smooth unclosed-stream fallbacks (never exposing raw `\boxed`)
//! - Cross-block selection integration via `ui/selectable_text.rs`
use super::math_render::{self, MathRenderState};
use super::selectable_text::{SelectableFormulaBox, SelectableText, SelectionController};
use super::theme::Palette;
use gpui::{
    AnyElement, App, ElementId, FocusHandle, FontStyle, FontWeight, HighlightStyle, StyledText,
    UnderlineStyle, Window, div, img, prelude::*, px, rgb, rgba,
};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};
use xxhash_rust::xxh64::xxh64;

const MATH_COLOR_LIGHT: u32 = 0x3730a3;
const MATH_COLOR_DARK: u32 = 0xa5b4fc;
const MATH_BG_LIGHT: u32 = 0x6366f11c;
const MATH_BG_DARK: u32 = 0x6366f12e;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
    pub marker: String,
    pub indent: usize,
    pub blocks: Vec<MdBlock>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph { text: String },
    CodeBlock { lang: String, code: String },
    BlockMath { latex: String, closed: bool },
    Table {
        headers: Vec<String>,
        alignments: Vec<TableAlign>,
        rows: Vec<Vec<String>>,
    },
    Blockquote { blocks: Vec<MdBlock> },
    List { ordered: bool, items: Vec<ListItem> },
    HorizontalRule,
}

#[derive(Default)]
struct BlockCache {
    tick: u64,
    entries: HashMap<u64, (u64, Arc<Vec<MdBlock>>)>,
}

static BLOCK_CACHE: LazyLock<Mutex<BlockCache>> =
    LazyLock::new(|| Mutex::new(BlockCache::default()));

fn sup_char(c: char) -> Option<char> {
    match c {
        '0' => Some('⁰'),
        '1' => Some('¹'),
        '2' => Some('²'),
        '3' => Some('³'),
        '4' => Some('⁴'),
        '5' => Some('⁵'),
        '6' => Some('⁶'),
        '7' => Some('⁷'),
        '8' => Some('⁸'),
        '9' => Some('⁹'),
        '+' => Some('⁺'),
        '-' => Some('⁻'),
        '=' => Some('⁼'),
        '(' => Some('⁽'),
        ')' => Some('⁾'),
        'n' => Some('ⁿ'),
        'i' => Some('ⁱ'),
        'T' | '⊤' => Some('ᵀ'),
        'a' => Some('ᵃ'),
        'b' => Some('ᵇ'),
        'c' => Some('ᶜ'),
        'd' => Some('ᵈ'),
        'e' => Some('ᵉ'),
        'f' => Some('ᶠ'),
        'g' => Some('ᵍ'),
        'h' => Some('ʰ'),
        'j' => Some('ʲ'),
        'k' => Some('ᵏ'),
        'l' => Some('ˡ'),
        'm' => Some('ᵐ'),
        'o' => Some('ᵒ'),
        'p' => Some('ᵖ'),
        'r' => Some('ʳ'),
        's' => Some('ˢ'),
        't' => Some('ᵗ'),
        'u' => Some('ᵘ'),
        'v' => Some('ᵛ'),
        'w' => Some('ʷ'),
        'x' => Some('ˣ'),
        'y' => Some('ʸ'),
        'z' => Some('ᶻ'),
        '′' => Some('′'),
        '°' => Some('°'),
        _ => None,
    }
}

fn sub_char(c: char) -> Option<char> {
    match c {
        '0' => Some('₀'),
        '1' => Some('₁'),
        '2' => Some('₂'),
        '3' => Some('₃'),
        '4' => Some('₄'),
        '5' => Some('₅'),
        '6' => Some('₆'),
        '7' => Some('₇'),
        '8' => Some('₈'),
        '9' => Some('₉'),
        '+' => Some('₊'),
        '-' => Some('₋'),
        '=' => Some('₌'),
        '(' => Some('₍'),
        ')' => Some('₎'),
        'a' => Some('ₐ'),
        'e' => Some('ₑ'),
        'h' => Some('ₕ'),
        'i' => Some('ᵢ'),
        'j' => Some('ⱼ'),
        'k' => Some('ₖ'),
        'l' => Some('ₗ'),
        'm' => Some('ₘ'),
        'n' => Some('ₙ'),
        'o' => Some('ₒ'),
        'p' => Some('ₚ'),
        'r' => Some('ᵣ'),
        's' => Some('ₛ'),
        't' => Some('ₜ'),
        'u' => Some('ᵤ'),
        'v' => Some('ᵥ'),
        'x' => Some('ₓ'),
        _ => None,
    }
}

fn read_braced<'a>(s: &'a str) -> Option<(&'a str, &'a str)> {
    let rest = s.strip_prefix('{')?;
    let mut depth = 1usize;
    for (i, ch) in rest.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&rest[..i], &rest[i + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// Read either a braced `{...}` group or a single LaTeX token (`\cmd` or one char),
/// supporting standard unbraced forms such as `\mathbf r`, `\vec x`, or `\frac 1 2`.
fn read_arg<'a>(s: &'a str) -> Option<(&'a str, &'a str)> {
    let rest = s.trim_start();
    if rest.is_empty() {
        return None;
    }
    if rest.starts_with('{') {
        return read_braced(rest);
    }
    if let Some(after) = rest.strip_prefix('\\') {
        let cmd_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphabetic())
            .count();
        if cmd_len > 0 {
            let end = 1 + cmd_len;
            return Some((&rest[..end], &rest[end..]));
        }
        if let Some(ch) = after.chars().next() {
            let end = 1 + ch.len_utf8();
            return Some((&rest[..end], &rest[end..]));
        }
        return None;
    }
    let ch = rest.chars().next()?;
    Some((&rest[..ch.len_utf8()], &rest[ch.len_utf8()..]))
}

fn read_bracketed<'a>(s: &'a str) -> Option<(&'a str, &'a str)> {
    let rest = s.trim_start().strip_prefix('[')?;
    let (inner, tail) = rest.split_once(']')?;
    Some((inner, tail))
}

fn blackboard_char(c: char) -> Option<char> {
    match c {
        'C' => Some('ℂ'),
        'E' => Some('𝔼'),
        'H' => Some('ℍ'),
        'N' => Some('ℕ'),
        'P' => Some('ℙ'),
        'Q' => Some('ℚ'),
        'R' => Some('ℝ'),
        'Z' => Some('ℤ'),
        _ => None,
    }
}

const MATH_SYMS: &[(&str, &str)] = &[
    ("Alpha", "Α"),
    ("Beta", "Β"),
    ("Chi", "Χ"),
    ("Delta", "Δ"),
    ("Downarrow", "⇓"),
    ("Epsilon", "Ε"),
    ("Eta", "Η"),
    ("Gamma", "Γ"),
    ("Im", "ℑ"),
    ("Iota", "Ι"),
    ("Kappa", "Κ"),
    ("Lambda", "Λ"),
    ("Leftarrow", "⇐"),
    ("Leftrightarrow", "⇔"),
    ("Mu", "Μ"),
    ("Nu", "Ν"),
    ("Omega", "Ω"),
    ("Omicron", "Ο"),
    ("Phi", "Φ"),
    ("Pi", "Π"),
    ("Pr", "Pr"),
    ("Psi", "Ψ"),
    ("Re", "ℜ"),
    ("Rho", "Ρ"),
    ("Rightarrow", "⇒"),
    ("Sigma", "Σ"),
    ("Tau", "Τ"),
    ("Theta", "Θ"),
    ("Uparrow", "⇑"),
    ("Upsilon", "Υ"),
    ("Vert", "‖"),
    ("Xi", "Ξ"),
    ("Zeta", "Ζ"),
    ("aleph", "ℵ"),
    ("alpha", "α"),
    ("angle", "∠"),
    ("approx", "≈"),
    ("arccos", "arccos"),
    ("arcsin", "arcsin"),
    ("arctan", "arctan"),
    ("arg", "arg"),
    ("argmax", "argmax"),
    ("argmin", "argmin"),
    ("ast", "∗"),
    ("beta", "β"),
    ("bmod", "mod"),
    ("bot", "⊥"),
    ("bullet", "•"),
    ("cap", "∩"),
    ("cdot", "·"),
    ("cdots", "⋯"),
    ("chi", "χ"),
    ("circ", "∘"),
    ("cong", "≅"),
    ("cos", "cos"),
    ("cosh", "cosh"),
    ("cot", "cot"),
    ("csc", "csc"),
    ("cup", "∪"),
    ("dagger", "†"),
    ("ddagger", "‡"),
    ("ddots", "⋱"),
    ("deg", "deg"),
    ("delta", "δ"),
    ("det", "det"),
    ("diamond", "◇"),
    ("dim", "dim"),
    ("div", "÷"),
    ("dots", "…"),
    ("downarrow", "↓"),
    ("ell", "ℓ"),
    ("emptyset", "∅"),
    ("enspace", " "),
    ("epsilon", "ε"),
    ("equiv", "≡"),
    ("eta", "η"),
    ("exists", "∃"),
    ("exp", "exp"),
    ("forall", "∀"),
    ("gamma", "γ"),
    ("gcd", "gcd"),
    ("ge", "≥"),
    ("geq", "≥"),
    ("gets", "←"),
    ("gg", "≫"),
    ("hbar", "ℏ"),
    ("iff", "⇔"),
    ("implies", "⇒"),
    ("in", "∈"),
    ("inf", "inf"),
    ("infty", "∞"),
    ("int", "∫"),
    ("iota", "ι"),
    ("kappa", "κ"),
    ("ker", "ker"),
    ("lambda", "λ"),
    ("land", "∧"),
    ("langle", "⟨"),
    ("lceil", "⌈"),
    ("ldots", "…"),
    ("le", "≤"),
    ("leftarrow", "←"),
    ("leftrightarrow", "↔"),
    ("leq", "≤"),
    ("lfloor", "⌊"),
    ("lim", "lim"),
    ("liminf", "lim inf"),
    ("limsup", "lim sup"),
    ("ll", "≪"),
    ("ln", "ln"),
    ("lnot", "¬"),
    ("log", "log"),
    ("lor", "∨"),
    ("mapsto", "↦"),
    ("max", "max"),
    ("medspace", " "),
    ("mid", "∣"),
    ("min", "min"),
    ("mod", "mod"),
    ("mp", "∓"),
    ("mu", "μ"),
    ("nabla", "∇"),
    ("ne", "≠"),
    ("neg", "¬"),
    ("neq", "≠"),
    ("nexists", "∄"),
    ("ni", "∋"),
    ("notin", "∉"),
    ("nu", "ν"),
    ("odot", "⊙"),
    ("omega", "ω"),
    ("omicron", "ο"),
    ("oplus", "⊕"),
    ("otimes", "⊗"),
    ("parallel", "∥"),
    ("partial", "∂"),
    ("perp", "⊥"),
    ("phi", "φ"),
    ("pi", "π"),
    ("pm", "±"),
    ("prec", "≺"),
    ("preceq", "⪯"),
    ("prime", "′"),
    ("prod", "∏"),
    ("propto", "∝"),
    ("psi", "ψ"),
    ("qquad", "  "),
    ("quad", " "),
    ("rangle", "⟩"),
    ("rceil", "⌉"),
    ("rfloor", "⌋"),
    ("rho", "ρ"),
    ("rightarrow", "→"),
    ("sec", "sec"),
    ("setminus", "∖"),
    ("sigma", "σ"),
    ("sim", "∼"),
    ("simeq", "≃"),
    ("sin", "sin"),
    ("sinh", "sinh"),
    ("square", "□"),
    ("star", "⋆"),
    ("subset", "⊂"),
    ("subseteq", "⊆"),
    ("succ", "≻"),
    ("succeq", "⪰"),
    ("sum", "∑"),
    ("sup", "sup"),
    ("supset", "⊃"),
    ("supseteq", "⊇"),
    ("tan", "tan"),
    ("tanh", "tanh"),
    ("tau", "τ"),
    ("theta", "θ"),
    ("thickspace", " "),
    ("thinspace", " "),
    ("times", "×"),
    ("to", "→"),
    ("top", "⊤"),
    ("triangle", "△"),
    ("uparrow", "↑"),
    ("updownarrow", "↕"),
    ("upsilon", "υ"),
    ("varepsilon", "ε"),
    ("varnothing", "∅"),
    ("varphi", "φ"),
    ("varpi", "ϖ"),
    ("varrho", "ϱ"),
    ("varsigma", "ς"),
    ("vartheta", "ϑ"),
    ("vdots", "⋮"),
    ("vee", "∨"),
    ("vert", "|"),
    ("wedge", "∧"),
    ("xi", "ξ"),
    ("zeta", "ζ"),
];

fn render_math(expr: &str, style: HighlightStyle, emit: &mut impl FnMut(&str, HighlightStyle)) {
    let mut rest = expr.trim();
    let mut buf = String::new();
    let flush =
        |buf: &mut String, st: HighlightStyle, emit: &mut dyn FnMut(&str, HighlightStyle)| {
            if !buf.is_empty() {
                emit(buf.as_str(), st);
                buf.clear();
            }
        };
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('\\') {
            let cmd_len = after
                .bytes()
                .take_while(|b| b.is_ascii_alphabetic())
                .count();
            if cmd_len == 0 {
                if let Some(ch) = after.chars().next() {
                    match ch {
                        '|' => buf.push('‖'),
                        '\\' => buf.push(' '),
                        ',' | ':' | ';' | ' ' => {
                            if !buf.ends_with(' ') {
                                buf.push(' ');
                            }
                        }
                        '!' => {}
                        _ => buf.push(ch),
                    }
                    rest = &after[ch.len_utf8()..];
                } else {
                    break;
                }
                continue;
            }
            let cmd = &after[..cmd_len];
            rest = &after[cmd_len..];
            if matches!(
                cmd,
                "left"
                    | "right"
                    | "middle"
                    | "big"
                    | "Big"
                    | "bigg"
                    | "Bigg"
                    | "bigl"
                    | "bigr"
                    | "Bigl"
                    | "Bigr"
                    | "biggl"
                    | "biggr"
                    | "Biggl"
                    | "Biggr"
            ) {
                if matches!(cmd, "left" | "right" | "middle") {
                    let trimmed = rest.trim_start();
                    if let Some(after_dot) = trimmed.strip_prefix('.') {
                        rest = after_dot;
                    }
                }
                continue;
            }
            if matches!(
                cmd,
                "displaystyle"
                    | "textstyle"
                    | "scriptstyle"
                    | "scriptscriptstyle"
                    | "limits"
                    | "nolimits"
                    | "nonumber"
                    | "notag"
                    | "strut"
                    | "allowbreak"
            ) {
                continue;
            }
            if cmd == "boxed" {
                if let Some((inner, tail)) = read_arg(rest) {
                    flush(&mut buf, style, emit);
                    render_math(inner, style, emit);
                    rest = tail;
                } else if let Some(unclosed) = rest.trim_start().strip_prefix('{') {
                    flush(&mut buf, style, emit);
                    render_math(unclosed, style, emit);
                    rest = "";
                }
                continue;
            }
            if cmd == "bra" {
                if let Some((inner, tail)) = read_arg(rest) {
                    buf.push('⟨');
                    flush(&mut buf, style, emit);
                    render_math(inner, style, emit);
                    buf.push('|');
                    rest = tail;
                    continue;
                }
            } else if cmd == "ket" {
                if let Some((inner, tail)) = read_arg(rest) {
                    buf.push('|');
                    flush(&mut buf, style, emit);
                    render_math(inner, style, emit);
                    buf.push('⟩');
                    rest = tail;
                    continue;
                }
            } else if cmd == "braket" {
                if let Some((inner, tail)) = read_arg(rest) {
                    buf.push('⟨');
                    flush(&mut buf, style, emit);
                    render_math(inner, style, emit);
                    buf.push('⟩');
                    rest = tail;
                    continue;
                }
            }
            if matches!(
                cmd,
                "hspace" | "vspace" | "phantom" | "hphantom" | "vphantom" | "color"
            ) {
                if let Some((_, tail)) = read_arg(rest) {
                    if cmd == "hspace" && !buf.ends_with(' ') {
                        buf.push(' ');
                    }
                    rest = tail;
                    continue;
                }
            }
            if cmd == "textcolor" {
                if let Some((_, after_color)) = read_arg(rest) {
                    if let Some((inner, tail)) = read_arg(after_color) {
                        flush(&mut buf, style, emit);
                        render_math(inner, style, emit);
                        rest = tail;
                        continue;
                    }
                }
            }
            if cmd == "begin" || cmd == "end" {
                if let Some((env, tail)) = read_arg(rest) {
                    let env = env.trim();
                    let delim = match (cmd == "begin", env) {
                        (true, "pmatrix") => "(",
                        (false, "pmatrix") => ")",
                        (true, "bmatrix") => "[",
                        (false, "bmatrix") => "]",
                        (true, "vmatrix") => "|",
                        (false, "vmatrix") => "|",
                        (true, "Vmatrix") => "‖",
                        (false, "Vmatrix") => "‖",
                        (true, "Bmatrix" | "cases") => "{",
                        (false, "Bmatrix") => "}",
                        _ => "",
                    };
                    buf.push_str(delim);
                    rest = tail;
                    continue;
                }
            }
            if matches!(cmd, "frac" | "dfrac" | "tfrac" | "cfrac") {
                if let Some((num, after_num)) = read_arg(rest) {
                    if let Some((den, after_den)) = read_arg(after_num) {
                        buf.push('(');
                        flush(&mut buf, style, emit);
                        render_math(num, style, emit);
                        buf.push_str(")/(");
                        flush(&mut buf, style, emit);
                        render_math(den, style, emit);
                        buf.push(')');
                        rest = after_den;
                        continue;
                    }
                }
            } else if matches!(cmd, "binom" | "dbinom" | "tbinom") {
                if let Some((top, after_top)) = read_arg(rest) {
                    if let Some((bot, after_bot)) = read_arg(after_top) {
                        buf.push_str("C(");
                        flush(&mut buf, style, emit);
                        render_math(top, style, emit);
                        buf.push_str(", ");
                        flush(&mut buf, style, emit);
                        render_math(bot, style, emit);
                        buf.push(')');
                        rest = after_bot;
                        continue;
                    }
                }
            } else if cmd == "sqrt" {
                let (root_opt, after_opt) = match read_bracketed(rest) {
                    Some((n, tail)) => (Some(n.trim()), tail),
                    None => (None, rest),
                };
                if let Some((inner, after_inner)) = read_arg(after_opt) {
                    match root_opt {
                        Some("3") => buf.push('∛'),
                        Some("4") => buf.push('∜'),
                        Some(n) => {
                            let pretty_n = prettify_latex(n);
                            if !pretty_n.is_empty()
                                && pretty_n.chars().all(|c| sup_char(c).is_some())
                            {
                                for c in pretty_n.chars() {
                                    buf.push(sup_char(c).unwrap());
                                }
                            } else {
                                buf.push_str(&pretty_n);
                            }
                            buf.push('√');
                        }
                        None => buf.push('√'),
                    }
                    buf.push('(');
                    flush(&mut buf, style, emit);
                    render_math(inner, style, emit);
                    buf.push(')');
                    rest = after_inner;
                    continue;
                }
            } else if matches!(cmd, "mathbf" | "boldsymbol" | "bm" | "bf" | "textbf") {
                if let Some((inner, after_inner)) = read_arg(rest) {
                    flush(&mut buf, style, emit);
                    let mut bold = style;
                    bold.font_weight = Some(FontWeight::BOLD);
                    render_math(inner, bold, emit);
                    rest = after_inner;
                    continue;
                }
            } else if matches!(cmd, "mathit" | "textit" | "it") {
                if let Some((inner, after_inner)) = read_arg(rest) {
                    flush(&mut buf, style, emit);
                    let mut italic = style;
                    italic.font_style = Some(FontStyle::Italic);
                    render_math(inner, italic, emit);
                    rest = after_inner;
                    continue;
                }
            } else if matches!(cmd, "mathbb" | "Bbb") {
                if let Some((inner, after_inner)) = read_arg(rest) {
                    let pretty = prettify_latex(inner);
                    for c in pretty.chars() {
                        buf.push(blackboard_char(c).unwrap_or(c));
                    }
                    rest = after_inner;
                    continue;
                }
            } else if matches!(
                cmd,
                "mathrm"
                    | "textrm"
                    | "text"
                    | "mathsf"
                    | "mathtt"
                    | "mathcal"
                    | "mathfrak"
                    | "mathscr"
                    | "operatorname"
                    | "rm"
                    | "sf"
                    | "tt"
                    | "cal"
            ) {
                let next_rest = if cmd == "operatorname" {
                    rest.strip_prefix('*').unwrap_or(rest)
                } else {
                    rest
                };
                if let Some((inner, after_inner)) = read_arg(next_rest) {
                    flush(&mut buf, style, emit);
                    render_math(inner, style, emit);
                    rest = after_inner;
                    continue;
                }
            } else if matches!(
                cmd,
                "hat"
                    | "widehat"
                    | "bar"
                    | "overline"
                    | "tilde"
                    | "widetilde"
                    | "vec"
                    | "overrightarrow"
                    | "dot"
                    | "ddot"
                    | "check"
                    | "underline"
            ) {
                if let Some((inner, after_inner)) = read_arg(rest) {
                    flush(&mut buf, style, emit);
                    if cmd == "underline" {
                        let mut ul = style;
                        ul.underline = Some(UnderlineStyle {
                            thickness: px(1.),
                            color: style.color,
                            wavy: false,
                        });
                        render_math(inner, ul, emit);
                    } else {
                        render_math(inner, style, emit);
                        let accent = match cmd {
                            "hat" | "widehat" => '\u{0302}',
                            "bar" | "overline" => '\u{0304}',
                            "tilde" | "widetilde" => '\u{0303}',
                            "vec" | "overrightarrow" => '\u{20d7}',
                            "dot" => '\u{0307}',
                            "ddot" => '\u{0308}',
                            _ => '\u{030c}',
                        };
                        buf.push(accent);
                    }
                    rest = after_inner;
                    continue;
                }
            } else if let Ok(idx) = MATH_SYMS.binary_search_by_key(&cmd, |&(k, _)| k) {
                buf.push_str(MATH_SYMS[idx].1);
                continue;
            }
            buf.push('\\');
            buf.push_str(cmd);
        } else if let Some(after) = rest.strip_prefix('^') {
            if let Some((inner, tail)) = read_arg(after) {
                let pretty = prettify_latex(inner);
                if !pretty.is_empty() && pretty.chars().all(|c| sup_char(c).is_some()) {
                    for c in pretty.chars() {
                        buf.push(sup_char(c).unwrap());
                    }
                } else if after.trim_start().starts_with('{') && pretty.chars().count() > 1 {
                    buf.push('^');
                    buf.push('(');
                    buf.push_str(&pretty);
                    buf.push(')');
                } else {
                    buf.push('^');
                    buf.push_str(&pretty);
                }
                rest = tail;
            } else {
                buf.push('^');
                rest = after;
            }
        } else if let Some(after) = rest.strip_prefix('_') {
            if let Some((inner, tail)) = read_arg(after) {
                let pretty = prettify_latex(inner);
                if !pretty.is_empty() && pretty.chars().all(|c| sub_char(c).is_some()) {
                    for c in pretty.chars() {
                        buf.push(sub_char(c).unwrap());
                    }
                } else {
                    buf.push('_');
                    buf.push_str(&pretty);
                }
                rest = tail;
            } else {
                buf.push('_');
                rest = after;
            }
        } else {
            let ch = rest.chars().next().unwrap();
            if ch != '{' && ch != '}' {
                buf.push(ch);
            }
            rest = &rest[ch.len_utf8()..];
        }
    }
    flush(&mut buf, style, emit);
}

/// Convert common LaTeX math expressions into clean, readable Unicode math typography.
pub fn prettify_latex(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    render_math(expr, HighlightStyle::default(), &mut |part, _| {
        out.push_str(part)
    });
    out
}

struct RichLine {
    text: String,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    dark: bool,
}
impl RichLine {
    fn new(dark: bool) -> Self {
        Self {
            text: String::new(),
            styles: Vec::new(),
            dark,
        }
    }
    fn math_style(&self, base: HighlightStyle) -> HighlightStyle {
        let mut ms = base;
        ms.color = Some(
            rgb(if self.dark {
                MATH_COLOR_DARK
            } else {
                MATH_COLOR_LIGHT
            })
            .into(),
        );
        ms.background_color = Some(
            rgba(if self.dark {
                MATH_BG_DARK
            } else {
                MATH_BG_LIGHT
            })
            .into(),
        );
        ms
    }
    fn push_math(&mut self, expr: &str, base: HighlightStyle) {
        let ms = self.math_style(base);
        render_math(expr, ms, &mut |part, st| self.push(part, st));
    }
    fn push(&mut self, s: &str, style: HighlightStyle) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        if style == HighlightStyle::default() {
            return;
        }
        if let Some((range, prev)) = self.styles.last_mut()
            && range.end == start
            && *prev == style
        {
            range.end = self.text.len();
        } else {
            self.styles.push((start..self.text.len(), style));
        }
    }
    fn parse(&mut self, mut rest: &str, style: HighlightStyle, depth: u8) {
        if depth >= 4 {
            self.push(rest, style);
            return;
        }
        while !rest.is_empty() {
            let Some(at) = rest.find(['`', '*', '\\', '$']) else {
                self.push(rest, style);
                break;
            };
            let (part, tail) = rest.split_at(at);
            self.push(part, style);
            let delim = if tail.starts_with("**") {
                "**"
            } else if tail.starts_with("$$") {
                "$$"
            } else {
                &tail[..1]
            };
            rest = &tail[delim.len()..];
            if delim == "\\" {
                if let Some(after) = rest.strip_prefix('(') {
                    if let Some((body, end)) = after.split_once("\\)") {
                        self.push_math(body, style);
                        rest = end;
                        continue;
                    }
                    if after.contains("\\boxed") || looks_like_math(after) {
                        self.push_math(after, style);
                        break;
                    }
                } else if let Some(after) = rest.strip_prefix('[') {
                    if let Some((body, end)) = after.split_once("\\]") {
                        self.push_math(body, style);
                        rest = end;
                        continue;
                    }
                    if after.contains("\\boxed") || looks_like_math(after) {
                        self.push_math(after, style);
                        break;
                    }
                } else if rest.starts_with("boxed") {
                    if let Some((inner, end)) = read_arg(rest.strip_prefix("boxed").unwrap()) {
                        self.push_math(inner, style);
                        rest = end;
                        continue;
                    }
                    if let Some(unclosed) = rest.strip_prefix("boxed").and_then(|s| s.trim_start().strip_prefix('{')) {
                        self.push_math(unclosed, style);
                        break;
                    }
                }
                if rest.starts_with(['*', '`', '\\', '$']) {
                    self.push(&rest[..1], style);
                    rest = &rest[1..];
                } else {
                    self.push(delim, style);
                }
                continue;
            }
            if rest.starts_with(char::is_whitespace) && delim.starts_with('*') {
                self.push(delim, style);
                continue;
            }
            let Some((body, end)) = rest.split_once(delim) else {
                if (delim == "$$" && !rest.trim().is_empty())
                    || (delim == "$" && rest.contains("\\boxed"))
                {
                    self.push_math(rest, style);
                    break;
                }
                self.push(delim, style);
                continue;
            };
            if body.is_empty() || (delim != "$$" && body.contains('\n')) {
                self.push(delim, style);
                continue;
            }
            rest = end;
            let mut next = style;
            match delim {
                "`" => {
                    next.background_color = Some(rgba(0x818cf82d).into());
                    self.push(body, next);
                }
                "$" | "$$" => {
                    if delim == "$$" || looks_like_math(body) {
                        self.push_math(body, style);
                    } else {
                        self.push(&tail[..body.len() + delim.len() * 2], style);
                    }
                }
                _ => {
                    if delim == "**" {
                        next.font_weight = Some(FontWeight::BOLD);
                    } else {
                        next.font_style = Some(FontStyle::Italic);
                    }
                    self.parse(body, next, depth + 1);
                }
            }
        }
    }
    fn into_element(self) -> StyledText {
        StyledText::new(self.text).with_highlights(self.styles)
    }
}

fn looks_like_math(body: &str) -> bool {
    let t = body.trim();
    !t.is_empty()
        && (t.contains('\\')
            || t.contains('^')
            || t.contains('_')
            || t.contains('=')
            || t.contains('<')
            || t.contains('>')
            || t.contains('+')
            || t.contains('/'))
}

pub fn inline(s: &str, dark: bool) -> StyledText {
    let mut line = RichLine::new(dark);
    line.parse(s, HighlightStyle::default(), 0);
    line.into_element()
}

pub fn inline_with_weight(s: &str, weight: FontWeight, dark: bool) -> StyledText {
    let mut line = RichLine::new(dark);
    line.parse(s, HighlightStyle { font_weight: Some(weight), ..Default::default() }, 0);
    line.into_element()
}

fn parse_fence(trimmed: &str) -> Option<(char, usize, &str)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let rest = trimmed[count * first.len_utf8()..].trim();
    if first == '`' && rest.contains('`') {
        return None;
    }
    Some((first, count, rest))
}

fn is_closing_fence(trimmed: &str, ch: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    count >= min_len && trimmed[count * ch.len_utf8()..].trim().is_empty()
}

fn is_hr(trimmed: &str) -> bool {
    let mut kind: Option<char> = None;
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if !matches!(ch, '-' | '*' | '_') {
            return false;
        }
        if let Some(k) = kind {
            if k != ch {
                return false;
            }
        } else {
            kind = Some(ch);
        }
        count += 1;
    }
    count >= 3
}

fn parse_heading(trimmed: &str) -> Option<(u8, String)> {
    let level = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = trimmed[level..].strip_prefix(' ')?;
    let text = rest.trim().trim_end_matches('#').trim_end();
    Some((level as u8, text.to_owned()))
}

fn parse_list_marker(line: &str) -> Option<(usize, bool, String, &str)> {
    let indent = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let trimmed = &line[indent..];
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(bullet) {
            return Some((indent, false, "•".into(), rest));
        }
    }
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 6 {
        let after = &trimmed[digits..];
        if let Some(rest) = after.strip_prefix(". ").or_else(|| after.strip_prefix(") ")) {
            let marker = format!("{}.", &trimmed[..digits]);
            return Some((indent, true, marker, rest));
        }
    }
    None
}

fn is_table_row(trimmed: &str) -> bool {
    trimmed.contains('|') && (trimmed.starts_with('|') || trimmed.matches('|').count() >= 1)
}

fn find_closing_inline_dollar(rest: &str) -> Option<usize> {
    let after_open = rest.strip_prefix('$')?;
    if after_open.is_empty() || after_open.starts_with(char::is_whitespace) || after_open.starts_with('$') {
        return None;
    }
    let bytes = after_open.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 1;
            if i < bytes.len() {
                i += after_open[i..].chars().next().map_or(1, char::len_utf8);
            }
            continue;
        }
        if bytes[i] == b'$' {
            if bytes.get(i + 1) == Some(&b'$') {
                return None;
            }
            let prev_ws = after_open[..i]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
            let next_digit = after_open[i + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit());
            if !prev_ws && !next_digit && i > 0 {
                return Some(1 + i + 1);
            }
            return None;
        }
        i += after_open[i..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

fn split_table_row(trimmed: &str) -> Vec<String> {
    let mut s = trimmed.trim();
    if let Some(rest) = s.strip_prefix('|') {
        s = rest;
    }
    if let Some(rest) = s.strip_suffix('|')
        && !rest.ends_with('\\')
    {
        s = rest;
    }
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut i = 0usize;
    while i < s.len() {
        let rest = &s[i..];
        if let Some(after) = rest.strip_prefix("\\|") {
            let _ = after;
            cur.push('|');
            i += 2;
            continue;
        }
        if let Some(after) = rest.strip_prefix("\\(")
            && let Some(end_rel) = after.find("\\)")
        {
            let span = 2 + end_rel + 2;
            cur.push_str(&rest[..span]);
            i += span;
            continue;
        }
        if let Some(after) = rest.strip_prefix("\\[")
            && let Some(end_rel) = after.find("\\]")
        {
            let span = 2 + end_rel + 2;
            cur.push_str(&rest[..span]);
            i += span;
            continue;
        }
        if let Some(after) = rest.strip_prefix("$$")
            && let Some(end_rel) = after.find("$$")
        {
            let span = 2 + end_rel + 2;
            cur.push_str(&rest[..span]);
            i += span;
            continue;
        }
        if rest.starts_with('`')
            && let Some(end_rel) = rest[1..].find('`')
        {
            let span = 1 + end_rel + 1;
            cur.push_str(&rest[..span]);
            i += span;
            continue;
        }
        if rest.starts_with('$')
            && let Some(span) = find_closing_inline_dollar(rest)
        {
            cur.push_str(&rest[..span]);
            i += span;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        if ch == '|' {
            cells.push(cur.trim().to_owned());
            cur.clear();
            i += 1;
            continue;
        }
        cur.push(ch);
        i += ch.len_utf8();
    }
    cells.push(cur.trim().to_owned());
    cells
}

fn parse_table_separator(trimmed: &str) -> Option<Vec<TableAlign>> {
    if !trimmed.contains('|') || !trimmed.contains('-') {
        return None;
    }
    let parts = split_table_row(trimmed);
    if parts.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(parts.len());
    for cell in parts {
        let c = cell.trim();
        if c.is_empty() {
            return None;
        }
        let left = c.starts_with(':');
        let right = c.ends_with(':');
        let core = c.trim_start_matches(':').trim_end_matches(':');
        if core.len() < 3 && !c.contains("---") {
            if core.is_empty() || !core.chars().all(|ch| ch == '-') {
                return None;
            }
        } else if !core.chars().all(|ch| ch == '-') {
            return None;
        }
        aligns.push(match (left, right) {
            (true, true) => TableAlign::Center,
            (false, true) => TableAlign::Right,
            _ => TableAlign::Left,
        });
    }
    Some(aligns)
}

fn starts_block_math(trimmed: &str) -> Option<(&'static str, &str)> {
    if let Some(after) = trimmed.strip_prefix("$$") {
        Some(("$$", after))
    } else if let Some(after) = trimmed.strip_prefix("\\[") {
        Some(("\\]", after))
    } else {
        None
    }
}

fn parse_blocks_uncached(raw: &str) -> Vec<MdBlock> {
    let lines: Vec<&str> = raw.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 1. Fenced code block
        if let Some((fch, flen, lang)) = parse_fence(trimmed) {
            let mut code_lines = Vec::new();
            i += 1;
            while i < lines.len() {
                if is_closing_fence(lines[i].trim(), fch, flen) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang: lang.to_owned(),
                code: code_lines.join("\n"),
            });
            continue;
        }

        // 2. Block math ($$...$$ or \[...\], closed or unclosed during streaming)
        if let Some((close, first_rest)) = starts_block_math(trimmed) {
            if let Some((inner, after)) = first_rest.split_once(close) {
                blocks.push(MdBlock::BlockMath {
                    latex: inner.trim().to_owned(),
                    closed: true,
                });
                if !after.trim().is_empty() {
                    blocks.push(MdBlock::Paragraph {
                        text: after.trim().to_owned(),
                    });
                }
                i += 1;
                continue;
            }
            let mut math_lines = Vec::new();
            if !first_rest.trim().is_empty() {
                math_lines.push(first_rest.trim_start());
            }
            i += 1;
            let mut closed = false;
            while i < lines.len() {
                let t = lines[i].trim();
                if t == close {
                    closed = true;
                    i += 1;
                    break;
                }
                if let Some(before) = t.strip_suffix(close) {
                    if !before.trim().is_empty() {
                        math_lines.push(before.trim_end());
                    }
                    closed = true;
                    i += 1;
                    break;
                }
                math_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::BlockMath {
                latex: math_lines.join("\n").trim().to_owned(),
                closed,
            });
            continue;
        }

        // 3. Heading
        if let Some((level, text)) = parse_heading(trimmed) {
            blocks.push(MdBlock::Heading { level, text });
            i += 1;
            continue;
        }

        // 4. Horizontal rule
        if is_hr(trimmed) {
            blocks.push(MdBlock::HorizontalRule);
            i += 1;
            continue;
        }

        // 5. Blockquote
        if trimmed.starts_with('>') {
            let mut q_lines = Vec::new();
            while i < lines.len() {
                let qt = lines[i].trim_start();
                if let Some(after_gt) = qt.strip_prefix('>') {
                    let stripped = after_gt.strip_prefix(' ').unwrap_or(after_gt);
                    q_lines.push(stripped);
                    i += 1;
                } else {
                    break;
                }
            }
            let inner = q_lines.join("\n");
            let inner_blocks = parse_blocks_uncached(&inner);
            blocks.push(MdBlock::Blockquote {
                blocks: inner_blocks,
            });
            continue;
        }

        // 6. GFM Table
        if i + 1 < lines.len()
            && is_table_row(trimmed)
            && let Some(alignments) = parse_table_separator(lines[i + 1].trim())
        {
            let mut headers = split_table_row(trimmed);
            let cols = alignments.len().max(headers.len());
            headers.resize(cols, String::new());
            let mut aligns = alignments;
            aligns.resize(cols, TableAlign::Left);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let rt = lines[i].trim();
                if rt.is_empty() || !is_table_row(rt) {
                    break;
                }
                let mut row = split_table_row(rt);
                row.resize(cols, String::new());
                rows.push(row);
                i += 1;
            }
            blocks.push(MdBlock::Table {
                headers,
                alignments: aligns,
                rows,
            });
            continue;
        }

        // 7. Lists (bullet and ordered, supporting nested sub-blocks)
        if let Some((base_indent, ordered, _, _)) = parse_list_marker(line) {
            let mut items = Vec::new();
            while i < lines.len() {
                let cur = lines[i];
                if cur.trim().is_empty() {
                    break;
                }
                let Some((ind, is_ord, marker, rest)) = parse_list_marker(cur) else {
                    break;
                };
                if ind != base_indent || is_ord != ordered {
                    if ind > base_indent {
                        // Unexpected deeper marker without parent handled below
                    }
                    break;
                }
                let mut item_lines = vec![rest.to_owned()];
                i += 1;
                while i < lines.len() {
                    let next = lines[i];
                    let nt = next.trim();
                    if nt.is_empty() {
                        // Include blank line only if next non-empty line is indented under this item
                        let mut k = i + 1;
                        while k < lines.len() && lines[k].trim().is_empty() {
                            k += 1;
                        }
                        if k < lines.len() {
                            let next_ind = lines[k]
                                .bytes()
                                .take_while(|&b| b == b' ' || b == b'\t')
                                .count();
                            if next_ind > base_indent {
                                item_lines.push(String::new());
                                i += 1;
                                continue;
                            }
                        }
                        break;
                    }
                    let next_ind = next
                        .bytes()
                        .take_while(|&b| b == b' ' || b == b'\t')
                        .count();
                    if let Some((m_ind, m_ord, _, _)) = parse_list_marker(next)
                        && m_ind == base_indent
                        && m_ord == ordered
                    {
                        break;
                    }
                    if next_ind <= base_indent
                        && (parse_fence(nt).is_some()
                            || starts_block_math(nt).is_some()
                            || parse_heading(nt).is_some()
                            || is_hr(nt)
                            || nt.starts_with('>')
                            || parse_list_marker(next).is_some())
                    {
                        break;
                    }
                    let strip_n = (base_indent + 2).min(next_ind);
                    item_lines.push(next[strip_n..].to_owned());
                    i += 1;
                }
                let item_raw = item_lines.join("\n");
                let mut item_blocks = parse_blocks_uncached(&item_raw);
                if item_blocks.is_empty() {
                    item_blocks.push(MdBlock::Paragraph {
                        text: rest.trim().to_owned(),
                    });
                }
                items.push(ListItem {
                    marker,
                    indent: base_indent / 2,
                    blocks: item_blocks,
                });
            }
            if !items.is_empty() {
                blocks.push(MdBlock::List { ordered, items });
                continue;
            }
        }

        // 8. Paragraph
        let mut p_lines = vec![line];
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            let nt = next.trim();
            if nt.is_empty()
                || parse_fence(nt).is_some()
                || starts_block_math(nt).is_some()
                || parse_heading(nt).is_some()
                || is_hr(nt)
                || nt.starts_with('>')
                || parse_list_marker(next).is_some()
                || (i + 1 < lines.len()
                    && is_table_row(nt)
                    && parse_table_separator(lines[i + 1].trim()).is_some())
            {
                break;
            }
            p_lines.push(next);
            i += 1;
        }
        blocks.push(MdBlock::Paragraph {
            text: p_lines.join("\n"),
        });
    }

    blocks
}

pub fn parse_blocks(raw: &str) -> Arc<Vec<MdBlock>> {
    let hash = xxh64(raw.as_bytes(), 0);
    if let Ok(mut cache) = BLOCK_CACHE.lock() {
        cache.tick = cache.tick.wrapping_add(1);
        let tick = cache.tick;
        if let Some((t, blocks)) = cache.entries.get_mut(&hash) {
            *t = tick;
            return blocks.clone();
        }
    }
    let parsed = Arc::new(parse_blocks_uncached(raw));
    if let Ok(mut cache) = BLOCK_CACHE.lock() {
        if cache.entries.len() >= 256 {
            if let Some(evict_key) = cache
                .entries
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| *k)
            {
                cache.entries.remove(&evict_key);
            }
        }
        let tick = cache.tick;
        cache.entries.insert(hash, (tick, parsed.clone()));
    }
    parsed
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CellPart {
    Text(String),
    Math(String),
}

fn split_table_cell_parts(cell: &str) -> Vec<CellPart> {
    let mut parts = Vec::new();
    let mut rest = cell;
    let mut text_buf = String::new();
    let flush_text = |buf: &mut String, out: &mut Vec<CellPart>| {
        if !buf.is_empty() {
            out.push(CellPart::Text(std::mem::take(buf)));
        }
    };

    while !rest.is_empty() {
        let Some(at) = rest.find(['\\', '$', '`']) else {
            text_buf.push_str(rest);
            break;
        };
        text_buf.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with('`') {
            if let Some((code, tail)) = rest[1..].split_once('`') {
                text_buf.push('`');
                text_buf.push_str(code);
                text_buf.push('`');
                rest = tail;
                continue;
            }
            text_buf.push('`');
            rest = &rest[1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("\\(") {
            if let Some((body, tail)) = after.split_once("\\)") {
                flush_text(&mut text_buf, &mut parts);
                parts.push(CellPart::Math(body.trim().to_owned()));
                rest = tail;
                continue;
            }
        } else if let Some(after) = rest.strip_prefix("\\[") {
            if let Some((body, tail)) = after.split_once("\\]") {
                flush_text(&mut text_buf, &mut parts);
                parts.push(CellPart::Math(body.trim().to_owned()));
                rest = tail;
                continue;
            }
        } else if let Some(after) = rest.strip_prefix("$$") {
            if let Some((body, tail)) = after.split_once("$$") {
                flush_text(&mut text_buf, &mut parts);
                parts.push(CellPart::Math(body.trim().to_owned()));
                rest = tail;
                continue;
            }
        } else if let Some(after) = rest.strip_prefix('$') {
            if let Some((body, tail)) = after.split_once('$')
                && !body.is_empty()
                && looks_like_math(body)
            {
                flush_text(&mut text_buf, &mut parts);
                parts.push(CellPart::Math(body.trim().to_owned()));
                rest = tail;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap();
        text_buf.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    flush_text(&mut text_buf, &mut parts);
    if parts.is_empty() {
        parts.push(CellPart::Text(String::new()));
    }
    parts
}

struct SelectCtx {
    group_id: u64,
    next_seg: usize,
    ctrl: SelectionController,
}

impl SelectCtx {
    fn next_ix(&mut self) -> usize {
        let ix = self.next_seg;
        self.next_seg += 1;
        ix
    }
}

fn emit_text_el(
    styled: StyledText,
    join_before: &'static str,
    sel: &mut Option<SelectCtx>,
    dark: bool,
) -> AnyElement {
    if let Some(sc) = sel.as_mut() {
        let ix = sc.next_ix();
        SelectableText::new(sc.group_id, ix, styled, join_before, sc.ctrl.clone(), dark)
            .into_any_element()
    } else {
        styled.into_any_element()
    }
}

fn emit_formula_el(
    latex: &str,
    join_before: &'static str,
    child: AnyElement,
    sel: &mut Option<SelectCtx>,
    dark: bool,
) -> AnyElement {
    if let Some(sc) = sel.as_mut() {
        let ix = sc.next_ix();
        SelectableFormulaBox::new(
            sc.group_id,
            ix,
            latex,
            join_before,
            sc.ctrl.clone(),
            dark,
            child,
        )
        .into_any_element()
    } else {
        child
    }
}

fn render_math_box(
    id: ElementId,
    latex: &str,
    closed: bool,
    compact: bool,
    dark: bool,
    scale_factor: f32,
    font_size: f32,
    cx: Option<&mut App>,
) -> AnyElement {
    let pal = Palette::of(dark);
    let ratio = (font_size / 12.0).clamp(0.75, 2.2);
    let math_fg = if dark {
        MATH_COLOR_DARK
    } else {
        MATH_COLOR_LIGHT
    };
    if !closed {
        let pretty = prettify_latex(latex);
        let preview = if pretty.trim().is_empty() {
            "公式生成中…".to_owned()
        } else {
            pretty
        };
        return div()
            .w_full()
            .px_2p5()
            .py_2()
            .rounded_lg()
            .border_1()
            .border_color(rgb(pal.accent_border))
            .bg(rgb(pal.subtle))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(font_size + 0.5))
                    .text_color(rgb(math_fg))
                    .child(preview),
            )
            .child(
                div()
                    .text_size(px((font_size * 0.85).clamp(10., 15.)))
                    .text_color(rgb(pal.muted))
                    .child("公式生成中…"),
            )
            .into_any_element();
    }

    let raster_scale = scale_factor * ratio;
    let state = match cx {
        Some(app) => math_render::request_math_image(latex, dark, raster_scale, app),
        None => math_render::peek_math_image(latex, dark, raster_scale)
            .unwrap_or(MathRenderState::Pending),
    };

    match state {
        MathRenderState::Ready {
            image,
            width_px,
            height_px,
        } => {
            let max_scale = if compact { 0.88 } else { 1.0 } * ratio;
            let w = (width_px * max_scale).max(8.0);
            let h = (height_px * max_scale).max(8.0);
            if compact {
                div()
                    .px_1()
                    .py_0p5()
                    .rounded_md()
                    .bg(rgb(pal.subtle))
                    .child(img(image).w(px(w)).h(px(h)).flex_none())
                    .into_any_element()
            } else {
                div()
                    .id(id)
                    .w_full()
                    .overflow_x_scroll()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(pal.border))
                    .bg(rgb(pal.subtle))
                    .flex()
                    .justify_center()
                    .child(img(image).w(px(w)).h(px(h)).flex_none())
                    .into_any_element()
            }
        }
        MathRenderState::Pending | MathRenderState::Failed(_) => {
            let pretty = prettify_latex(latex);
            let shown = if pretty.trim().is_empty() {
                "⋯".to_owned()
            } else {
                pretty
            };
            if compact {
                div()
                    .px_1()
                    .py_0p5()
                    .rounded_md()
                    .bg(rgb(pal.subtle))
                    .text_size(px(font_size))
                    .text_color(rgb(math_fg))
                    .child(shown)
                    .into_any_element()
            } else {
                div()
                    .id(id)
                    .w_full()
                    .overflow_x_scroll()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(pal.border))
                    .bg(rgb(pal.subtle))
                    .text_size(px(font_size + 0.5))
                    .text_color(rgb(math_fg))
                    .child(shown)
                    .into_any_element()
            }
        }
    }
}

fn estimate_cell_width(cell: &str, ratio: f32) -> f32 {
    let mut w = 24.0f32;
    for ch in cell.chars() {
        w += if ch.is_ascii() { 7.5 } else { 13.0 } * ratio;
    }
    w.clamp(68.0 * ratio, 280.0 * ratio.min(1.5))
}

fn render_blocks_inner(
    blocks: &[MdBlock],
    dark: bool,
    scale_factor: f32,
    font_size: f32,
    id_salt: u64,
    sel: &mut Option<SelectCtx>,
    cx: &mut Option<&mut App>,
) -> AnyElement {
    let pal = Palette::of(dark);
    let ratio = (font_size / 12.0).clamp(0.75, 2.2);
    let body_lh = font_size * 1.55;
    let mut col = div().flex().flex_col().gap_2().w_full().min_w_0();

    for (bix, block) in blocks.iter().enumerate() {
        let block_id_seed = id_salt.wrapping_mul(131).wrapping_add(bix as u64);
        match block {
            MdBlock::Heading { level, text } => {
                let sz = match level {
                    1 => font_size * 1.42,
                    2 => font_size * 1.28,
                    3 => font_size * 1.15,
                    _ => font_size * 1.08,
                };
                let styled = inline_with_weight(text, FontWeight::BOLD, dark);
                let el = emit_text_el(styled, "\n", sel, dark);
                col = col.child(
                    div()
                        .w_full()
                        .pt_1()
                        .text_size(px(sz))
                        .line_height(px(sz * 1.4))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(pal.text))
                        .child(el),
                );
            }
            MdBlock::Paragraph { text } => {
                let styled = inline(text, dark);
                let el = emit_text_el(styled, "\n", sel, dark);
                col = col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(font_size))
                        .line_height(px(body_lh))
                        .child(el),
                );
            }
            MdBlock::CodeBlock { lang, code } => {
                let mut card = div()
                    .w_full()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(pal.border))
                    .bg(rgb(pal.subtle))
                    .overflow_hidden()
                    .flex()
                    .flex_col();
                if !lang.is_empty() {
                    card = card.child(
                        div()
                            .px_2p5()
                            .py_1()
                            .border_b_1()
                            .border_color(rgb(pal.border))
                            .text_size(px((font_size * 0.88).clamp(9.5, 16.)))
                            .text_color(rgb(pal.muted))
                            .child(lang.clone()),
                    );
                }
                let code_styled = StyledText::new(code.clone());
                let code_el = emit_text_el(code_styled, "\n", sel, dark);
                let font_name = if cfg!(windows) { "Consolas" } else { "Menlo" };
                let code_sz = (font_size - 0.5).max(9.5);
                card = card.child(
                    div()
                        .id(("md-code", block_id_seed as usize))
                        .w_full()
                        .overflow_x_scroll()
                        .px_2p5()
                        .py_2()
                        .font_family(font_name)
                        .text_size(px(code_sz))
                        .line_height(px(code_sz * 1.5))
                        .whitespace_nowrap()
                        .text_color(rgb(pal.text))
                        .child(code_el),
                );
                col = col.child(card);
            }
            MdBlock::BlockMath { latex, closed } => {
                let card = render_math_box(
                    ("md-math", block_id_seed as usize).into(),
                    latex,
                    *closed,
                    false,
                    dark,
                    scale_factor,
                    font_size,
                    cx.as_deref_mut(),
                );
                let el = emit_formula_el(latex, "\n", card, sel, dark);
                col = col.child(el);
            }
            MdBlock::HorizontalRule => {
                col = col.child(div().w_full().h(px(1.)).my_1().bg(rgb(pal.border_strong)));
            }
            MdBlock::Blockquote { blocks: inner } => {
                let child = render_blocks_inner(
                    inner,
                    dark,
                    scale_factor,
                    font_size,
                    block_id_seed.wrapping_add(17),
                    sel,
                    cx,
                );
                col = col.child(
                    div()
                        .w_full()
                        .border_l_2()
                        .border_color(rgb(pal.accent))
                        .bg(rgb(pal.subtle))
                        .rounded_r_md()
                        .pl_3()
                        .pr_2()
                        .py_1p5()
                        .child(child),
                );
            }
            MdBlock::List { items, .. } => {
                let mut list_col = div().w_full().flex().flex_col().gap_1();
                for (iix, item) in items.iter().enumerate() {
                    let item_el = render_blocks_inner(
                        &item.blocks,
                        dark,
                        scale_factor,
                        font_size,
                        block_id_seed
                            .wrapping_mul(31)
                            .wrapping_add(iix as u64 + 1),
                        sel,
                        cx,
                    );
                    list_col = list_col.child(
                        div()
                            .w_full()
                            .flex()
                            .items_start()
                            .gap_1p5()
                            .pl(px((item.indent.min(4) * 12) as f32))
                            .child(
                                div()
                                    .flex_none()
                                    .min_w(px(16. * ratio))
                                    .text_size(px(font_size))
                                    .line_height(px(body_lh))
                                    .text_color(rgb(pal.muted))
                                    .child(item.marker.clone()),
                            )
                            .child(div().flex_1().min_w_0().child(item_el)),
                    );
                }
                col = col.child(list_col);
            }
            MdBlock::Table {
                headers,
                alignments,
                rows,
            } => {
                let cols = headers.len().max(1);
                let mut col_widths = vec![80.0 * ratio; cols];
                for (c, h) in headers.iter().enumerate() {
                    col_widths[c] = col_widths[c].max(estimate_cell_width(h, ratio));
                }
                for row in rows {
                    for (c, cell) in row.iter().enumerate() {
                        if c < cols {
                            col_widths[c] = col_widths[c].max(estimate_cell_width(cell, ratio));
                        }
                    }
                }

                let mut table_inner = div().flex().flex_col().min_w_full();
                let mut render_row = |row_cells: &[String], is_header: bool, r_ix: usize| {
                    let mut row_div = div()
                        .flex()
                        .items_stretch()
                        .bg(rgb(if is_header { pal.subtle } else { pal.surface }));
                    if !is_header || !rows.is_empty() {
                        row_div = row_div.border_b_1().border_color(rgb(pal.border));
                    }
                    for c in 0..cols {
                        let cell_raw = row_cells.get(c).map(String::as_str).unwrap_or("");
                        let align = alignments.get(c).copied().unwrap_or(TableAlign::Left);
                        let cell_join = if c == 0 { "\n" } else { "\t" };
                        let parts = split_table_cell_parts(cell_raw);
                        let has_math = parts.iter().any(|p| matches!(p, CellPart::Math(_)));

                        let mut cell_box = div()
                            .w(px(col_widths[c]))
                            .min_w(px(col_widths[c]))
                            .flex_shrink_0()
                            .px_2()
                            .py_1p5()
                            .text_size(px(font_size))
                            .line_height(px(body_lh))
                            .text_color(rgb(pal.text));
                        if c + 1 < cols {
                            cell_box = cell_box.border_r_1().border_color(rgb(pal.border));
                        }
                        if is_header {
                            cell_box = cell_box.font_weight(FontWeight::SEMIBOLD);
                        }
                        cell_box = match align {
                            TableAlign::Left => cell_box.text_left(),
                            TableAlign::Center => cell_box.text_center(),
                            TableAlign::Right => cell_box.text_right(),
                        };

                        if !has_math {
                            let styled = if is_header {
                                inline_with_weight(cell_raw, FontWeight::SEMIBOLD, dark)
                            } else {
                                inline(cell_raw, dark)
                            };
                            let el = emit_text_el(styled, cell_join, sel, dark);
                            cell_box = cell_box.child(el);
                        } else {
                            let mut flex_cell = div().flex().flex_wrap().items_center().gap_1();
                            flex_cell = match align {
                                TableAlign::Left => flex_cell.justify_start(),
                                TableAlign::Center => flex_cell.justify_center(),
                                TableAlign::Right => flex_cell.justify_end(),
                            };
                            for (pix, part) in parts.into_iter().enumerate() {
                                let part_join = if pix == 0 { cell_join } else { " " };
                                match part {
                                    CellPart::Text(t) => {
                                        let styled = if is_header {
                                            inline_with_weight(&t, FontWeight::SEMIBOLD, dark)
                                        } else {
                                            inline(&t, dark)
                                        };
                                        flex_cell = flex_cell.child(emit_text_el(
                                            styled, part_join, sel, dark,
                                        ));
                                    }
                                    CellPart::Math(latex) => {
                                        let math_id = ElementId::Name(
                                            format!(
                                                "md-tmath-{}-{}-{}-{}",
                                                block_id_seed, r_ix, c, pix
                                            )
                                            .into(),
                                        );
                                        let mbox = render_math_box(
                                            math_id,
                                            &latex,
                                            true,
                                            true,
                                            dark,
                                            scale_factor,
                                            font_size,
                                            cx.as_deref_mut(),
                                        );
                                        flex_cell = flex_cell.child(emit_formula_el(
                                            &latex, part_join, mbox, sel, dark,
                                        ));
                                    }
                                }
                            }
                            cell_box = cell_box.child(flex_cell);
                        }
                        row_div = row_div.child(cell_box);
                    }
                    row_div
                };

                table_inner = table_inner.child(render_row(headers, true, 0));
                for (rix, row) in rows.iter().enumerate() {
                    let mut r_el = render_row(row, false, rix + 1);
                    if rix + 1 == rows.len() {
                        r_el = r_el.border_b_0();
                    }
                    table_inner = table_inner.child(r_el);
                }

                col = col.child(
                    div()
                        .id(("md-table", block_id_seed as usize))
                        .w_full()
                        .overflow_x_scroll()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(pal.border))
                        .bg(rgb(pal.surface))
                        .child(table_inner),
                );
            }
        }
    }

    col.into_any_element()
}

pub fn render_blocks(
    blocks: &[MdBlock],
    dark: bool,
    scale_factor: f32,
    cx: &mut App,
) -> AnyElement {
    let mut sel = None;
    let mut cx_opt = Some(cx);
    render_blocks_inner(blocks, dark, scale_factor, 12.0, 1, &mut sel, &mut cx_opt)
}

pub fn message(raw: &str, dark: bool) -> AnyElement {
    let blocks = parse_blocks(raw);
    let mut sel = None;
    let mut cx_opt = None;
    render_blocks_inner(&blocks, dark, 1.0, 12.0, 1, &mut sel, &mut cx_opt)
}

#[allow(clippy::too_many_arguments)]
pub fn selectable_message(
    id: impl Into<ElementId>,
    group_id: u64,
    raw: &str,
    dark: bool,
    scale_factor: f32,
    ctrl: SelectionController,
    host_focus: FocusHandle,
    on_select_start: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &mut App,
) -> AnyElement {
    selectable_message_sized(
        id,
        group_id,
        raw,
        dark,
        scale_factor,
        12.0,
        ctrl,
        host_focus,
        on_select_start,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn selectable_message_sized(
    id: impl Into<ElementId>,
    group_id: u64,
    raw: &str,
    dark: bool,
    scale_factor: f32,
    font_size: f32,
    ctrl: SelectionController,
    host_focus: FocusHandle,
    on_select_start: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &mut App,
) -> AnyElement {
    let blocks = parse_blocks(raw);
    let mut sel = Some(SelectCtx {
        group_id,
        next_seg: 0,
        ctrl: ctrl.clone(),
    });
    let mut cx_opt = Some(cx);
    let body = render_blocks_inner(
        &blocks,
        dark,
        scale_factor,
        font_size,
        group_id,
        &mut sel,
        &mut cx_opt,
    );
    super::selectable_text::selectable_group(id, group_id, ctrl, host_focus, on_select_start, body)
}

fn collect_delimited(
    text: &str,
    open: &str,
    close: &str,
    allow_newline: bool,
    math_check: bool,
) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset < text.len() {
        let Some(rel) = text[offset..].find(open) else {
            break;
        };
        let start = offset + rel;
        let body_start = start + open.len();
        let Some(end_rel) = text[body_start..].find(close) else {
            break;
        };
        let body = &text[body_start..body_start + end_rel];
        let trimmed = body.trim();
        if !trimmed.is_empty()
            && (allow_newline || !body.contains('\n'))
            && (!math_check || looks_like_math(trimmed))
        {
            out.push((start, trimmed.to_owned()));
        }
        offset = body_start + end_rel + close.len();
    }
    out
}

pub fn has_latex(text: &str) -> bool {
    !collect_delimited(text, "$$", "$$", true, false).is_empty()
        || !collect_delimited(text, "\\[", "\\]", true, false).is_empty()
        || !collect_delimited(text, "\\(", "\\)", false, false).is_empty()
        || !collect_delimited(text, "$", "$", false, true).is_empty()
}

pub fn extract_latex(text: &str) -> String {
    let mut display = collect_delimited(text, "$$", "$$", true, false);
    display.extend(collect_delimited(text, "\\[", "\\]", true, false));
    if !display.is_empty() {
        display.sort_by_key(|(pos, _)| *pos);
        return display
            .into_iter()
            .map(|(_, body)| body)
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    let mut inline_blocks = collect_delimited(text, "\\(", "\\)", false, false);
    inline_blocks.extend(collect_delimited(text, "$", "$", false, true));
    if !inline_blocks.is_empty() {
        inline_blocks.sort_by_key(|(pos, _)| *pos);
        return inline_blocks
            .into_iter()
            .map(|(_, body)| body)
            .collect::<Vec<_>>()
            .join("\n");
    }
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        FontWeight, MATH_SYMS, MdBlock, RichLine, TableAlign, extract_latex, has_latex,
        parse_blocks, prettify_latex, split_table_cell_parts, CellPart,
    };

    #[test]
    fn mixed_cjk_and_equations_keep_valid_text_runs() {
        assert!(
            MATH_SYMS.windows(2).all(|w| w[0].0 < w[1].0),
            "MATH_SYMS must stay strictly sorted for binary search"
        );
        let mut line = RichLine::new(false);
        line.parse(
            r"**反演** $x*y$ `*code*` *value* \* **未完",
            Default::default(),
            0,
        );
        assert_eq!(line.text, "反演 $x*y$ *code* value * **未完");
        assert_eq!(
            line.styles
                .iter()
                .map(|(range, _)| &line.text[range.clone()])
                .collect::<Vec<_>>(),
            ["反演", "*code*", "value"]
        );
        assert!(line.styles[0].1.font_weight.is_some());
        assert!(line.styles[2].1.font_style.is_some());
        assert_eq!(
            prettify_latex(r"\frac{\alpha_i}{x^2} \le \infty"),
            "(αᵢ)/(x²) ≤ ∞"
        );
        assert_eq!(
            prettify_latex(
                r"\varphi(\mathbf r)=\exp\left(-\frac{\|\mathbf r-\mathbf r_c\|^2}{\sigma^2}\right)"
            ),
            "φ(r)=exp(-(‖r-r_c‖²)/(σ²))"
        );
        assert_eq!(prettify_latex(r"\mathbf r_c \in \mathbb R^3"), "r_c ∈ ℝ³");
        assert_eq!(
            prettify_latex(r"\sqrt[3]{x} + \binom{n}{k} + A^\top"),
            "∛(x) + C(n, k) + Aᵀ"
        );
        let mut rich = RichLine::new(false);
        rich.parse(r"其中 $\mathbf r_c$ 是中心", Default::default(), 0);
        assert_eq!(rich.text, "其中 r_c 是中心");
        assert!(
            rich.styles
                .iter()
                .any(|(r, st)| &rich.text[r.clone()] == "r"
                    && st.font_weight == Some(FontWeight::BOLD)),
            "expected bold run for \\mathbf r in {:?}",
            rich.styles
        );
        assert!(!has_latex("price is $100 and $200"));
        assert!(has_latex(r"公式 $\alpha_i^2$ 成立"));
        assert_eq!(
            extract_latex("说明：\n$$\n\\frac{\\alpha_i}{x^2}\n$$\n结论：\\[E = mc^2\\]"),
            "\\frac{\\alpha_i}{x^2}\n\nE = mc^2"
        );
        assert_eq!(
            extract_latex(r"行内 \(\nabla \cdot B = 0\) 与 $x_1^2$"),
            "\\nabla \\cdot B = 0\nx_1^2"
        );
    }

    #[test]
    fn block_parser_handles_gfm_blocks_and_unclosed_streaming_boxed() {
        let md = "\
# 主标题
### 三级标题

> 引用第一行
> - 嵌套列表项

---

```rust
fn ramsey() { let x = 1; }
```

| 参数 | 表达式 | 对齐 |
| :--- | :---: | ---: |
| 能量 | $E_n = \\hbar \\omega$ | 10 |

- 第一项
  - 子项
1. 有序一

$$
\\boxed{磁场B \\rightarrow 能级差}
$$

\\[
\\boxed{未闭合流式";

        let blocks = parse_blocks(md);
        assert!(matches!(
            &blocks[0],
            MdBlock::Heading { level: 1, text } if text == "主标题"
        ));
        assert!(matches!(
            &blocks[1],
            MdBlock::Heading { level: 3, text } if text == "三级标题"
        ));
        assert!(matches!(&blocks[2], MdBlock::Blockquote { .. }));
        assert!(matches!(&blocks[3], MdBlock::HorizontalRule));
        assert!(matches!(
            &blocks[4],
            MdBlock::CodeBlock { lang, code } if lang == "rust" && code.contains("fn ramsey()")
        ));
        match &blocks[5] {
            MdBlock::Table {
                headers,
                alignments,
                rows,
            } => {
                assert_eq!(headers, &["参数", "表达式", "对齐"]);
                assert_eq!(
                    alignments,
                    &[TableAlign::Left, TableAlign::Center, TableAlign::Right]
                );
                assert_eq!(rows.len(), 1);
                let cell_parts = split_table_cell_parts(&rows[0][1]);
                assert_eq!(
                    cell_parts,
                    vec![CellPart::Math(r"E_n = \hbar \omega".to_owned())]
                );
            }
            other => panic!("expected table, got {other:?}"),
        }
        assert!(matches!(&blocks[6], MdBlock::List { ordered: false, .. }));
        assert!(matches!(&blocks[7], MdBlock::List { ordered: true, .. }));
        assert!(matches!(
            &blocks[8],
            MdBlock::BlockMath { closed: true, .. }
        ));
        match &blocks[9] {
            MdBlock::BlockMath { latex, closed: false } => {
                let fallback = prettify_latex(latex);
                assert!(!fallback.contains("\\boxed"), "fallback leaked \\boxed: {fallback}");
                assert!(fallback.contains("未闭合流式"));
            }
            other => panic!("expected unclosed BlockMath, got {other:?}"),
        }

        // Inline streaming with unclosed \boxed{ never exposes raw \boxed
        let mut streaming = RichLine::new(false);
        streaming.parse(r"其中 \(\boxed{磁场B", Default::default(), 0);
        assert!(!streaming.text.contains("\\boxed"));
        assert!(streaming.text.contains("磁场B"));
    }

    #[test]
    fn headings_ascii_diagrams_nested_lists_inline_unicode_and_streaming_dd_work() {
        let md = "\
# H1
## H2
### H3
#### H4
##### H5
###### H6

```text
|--- t_1 ---|=====>|--- t_2 ---|
   pi/2               pi/2
```

- 父项一
  - 子项 A
  - 子项 B
- 父项二

| 列一 | 列二 | 列三 |
| :--- | :---: | ---: |
| 纯文本 | \\(m_s=0\\) 与 \\[a^2+b^2\\] | $$\\frac{1}{2}$$ |
| 转义\\|竖线 | $x^2 + y^2$ | 完成 |

$$
\\boxed{未闭合双美元";

        let blocks = parse_blocks(md);
        for lvl in 1u8..=6 {
            assert!(matches!(
                &blocks[(lvl - 1) as usize],
                MdBlock::Heading { level, text } if *level == lvl && text == &format!("H{lvl}")
            ));
        }
        // Wide ASCII diagram preserves exact indentation & spacing verbatim
        match &blocks[6] {
            MdBlock::CodeBlock { lang, code } => {
                assert_eq!(lang, "text");
                assert_eq!(
                    code,
                    "|--- t_1 ---|=====>|--- t_2 ---|\n   pi/2               pi/2"
                );
            }
            other => panic!("expected CodeBlock, got {other:?}"),
        }
        // Nested list contains child MdBlock::List inside first ListItem
        match &blocks[7] {
            MdBlock::List { ordered: false, items } => {
                assert_eq!(items.len(), 2);
                assert!(items[0]
                    .blocks
                    .iter()
                    .any(|b| matches!(b, MdBlock::List { ordered: false, items } if items.len() == 2)));
            }
            other => panic!("expected nested List, got {other:?}"),
        }
        // Table cell formulas route \(...\), \[...\], $$...$$, $...$ and preserve escaped \|
        match &blocks[8] {
            MdBlock::Table { rows, .. } => {
                assert_eq!(rows.len(), 2);
                assert_eq!(
                    split_table_cell_parts(&rows[0][1]),
                    vec![
                        CellPart::Math("m_s=0".into()),
                        CellPart::Text(" 与 ".into()),
                        CellPart::Math("a^2+b^2".into()),
                    ]
                );
                assert_eq!(
                    split_table_cell_parts(&rows[0][2]),
                    vec![CellPart::Math(r"\frac{1}{2}".into())]
                );
                assert_eq!(rows[1][0], "转义|竖线");
                assert_eq!(
                    split_table_cell_parts(&rows[1][1]),
                    vec![CellPart::Math("x^2 + y^2".into())]
                );
            }
            other => panic!("expected Table, got {other:?}"),
        }
        // Streaming unclosed $$ \boxed{... never exposes raw \boxed
        match &blocks[9] {
            MdBlock::BlockMath { latex, closed: false } => {
                let pretty = prettify_latex(latex);
                assert!(!pretty.contains("\\boxed"));
                assert!(pretty.contains("未闭合双美元"));
            }
            other => panic!("expected unclosed BlockMath, got {other:?}"),
        }

        // Inline Unicode formulas
        let mut inline_line = RichLine::new(false);
        inline_line.parse(r"态 \(m_s=0\) 与相位 \(\pi/2\)", Default::default(), 0);
        assert_eq!(inline_line.text, "态 mₛ=0 与相位 π/2");

        // GPUI element builders (render_blocks, message, selectable_message) paint cleanly
        use crate::markdown::{message, render_blocks, selectable_message};
        use crate::selectable_text::SelectionController;
        use gpui::{AppContext, IntoElement, ParentElement, Styled, Window, div, px};
        let mut cx = gpui::TestAppContext::single();
        struct MdRenderTestView {
            raw: String,
            ctrl: SelectionController,
        }
        impl gpui::Render for MdRenderTestView {
            fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
                let blocks = parse_blocks(&self.raw);
                let focus = cx.focus_handle();
                div()
                    .w(px(500.))
                    .h(px(600.))
                    .child(render_blocks(&blocks, false, window.scale_factor(), cx))
                    .child(message(&self.raw, true))
                    .child(selectable_message(
                        "md-sel-smoke",
                        99,
                        &self.raw,
                        false,
                        window.scale_factor(),
                        self.ctrl.clone(),
                        focus,
                        None,
                        cx,
                    ))
            }
        }
        let ctrl = SelectionController::new();
        let win = cx.add_window(|_, _| MdRenderTestView {
            raw: md.to_owned(),
            ctrl: ctrl.clone(),
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
    }

    #[test]
    fn table_cells_preserve_double_dollar_abs_pipes_and_currency_dollars() {
        let md = "\
| 表达式 | 含义 |
| :--- | :--- |
| $$|x|$$ | 绝对值 |
| $100 | $200 |";
        let blocks = parse_blocks(md);
        match &blocks[0] {
            MdBlock::Table { rows, .. } => {
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0], vec!["$$|x|$$", "绝对值"]);
                assert_eq!(rows[1], vec!["$100", "$200"]);
            }
            other => panic!("expected Table, got {other:?}"),
        }
    }
}
