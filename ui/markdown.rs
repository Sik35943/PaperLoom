//! Bounded, non-overlapping GPUI text runs with native LaTeX math prettification
//! and an xxhash64 LRU cache so historical chat messages never recompute on stream ticks.
use super::*;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{LazyLock, Mutex};

const MATH_COLOR_LIGHT: u32 = 0x3730a3;
const MATH_COLOR_DARK: u32 = 0xa5b4fc;
const MATH_BG_LIGHT: u32 = 0x6366f11c;
const MATH_BG_DARK: u32 = 0x6366f12e;

#[derive(Clone, Default)]
struct CachedRuns {
    text: String,
    styles: Vec<(Range<usize>, HighlightStyle)>,
}

static MSG_CACHE: LazyLock<Mutex<HashMap<(u64, bool), CachedRuns>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn fnv1a64(s: &str) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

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
            ) {
                continue;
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
                } else if let Some(after) = rest.strip_prefix('[') {
                    if let Some((body, end)) = after.split_once("\\]") {
                        self.push_math(body, style);
                        rest = end;
                        continue;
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
    fn into_cached(self) -> CachedRuns {
        CachedRuns {
            text: self.text,
            styles: self.styles,
        }
    }
    fn into_element(self) -> StyledText {
        StyledText::new(self.text).with_highlights(self.styles)
    }
}

fn looks_like_math(body: &str) -> bool {
    let t = body.trim();
    !t.is_empty() && (t.contains('\\') || t.contains('^') || t.contains('_'))
}

pub fn inline(s: &str, dark: bool) -> StyledText {
    let mut line = RichLine::new(dark);
    line.parse(s, HighlightStyle::default(), 0);
    line.into_element()
}

pub fn message(raw: &str, dark: bool) -> StyledText {
    let hash = fnv1a64(raw);
    if let Ok(cache) = MSG_CACHE.lock() {
        if let Some(hit) = cache.get(&(hash, dark)) {
            return StyledText::new(hit.text.clone()).with_highlights(hit.styles.clone());
        }
    }
    let mut result = RichLine::new(dark);
    let mut code = false;
    let mut math_block: Option<&'static str> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if math_block.is_none() && trimmed.starts_with("```") {
            code = !code;
            continue;
        }
        if !code {
            if let Some(close) = math_block {
                if trimmed == close {
                    math_block = None;
                    continue;
                }
                if !result.text.is_empty() {
                    result.text.push('\n');
                }
                if let Some(before) = trimmed.strip_suffix(close) {
                    result.push_math(before, Default::default());
                    math_block = None;
                } else {
                    result.push_math(line, Default::default());
                }
                continue;
            }
            if let Some((rest_after, close)) = trimmed
                .strip_prefix("$$")
                .filter(|r| !r.contains("$$"))
                .map(|r| (r.trim(), "$$"))
                .or_else(|| {
                    trimmed
                        .strip_prefix("\\[")
                        .filter(|r| !r.contains("\\]"))
                        .map(|r| (r.trim(), "\\]"))
                })
            {
                math_block = Some(close);
                if !rest_after.is_empty() {
                    if !result.text.is_empty() {
                        result.text.push('\n');
                    }
                    result.push_math(rest_after, Default::default());
                }
                continue;
            }
        }
        if !result.text.is_empty() {
            result.text.push('\n');
        }
        if code {
            let style = HighlightStyle {
                background_color: Some(rgba(0x818cf82d).into()),
                ..Default::default()
            };
            result.push(line, style);
        } else if let Some(s) = line
            .trim_start_matches('#')
            .strip_prefix(' ')
            .filter(|_| line.starts_with('#'))
        {
            result.parse(s, FontWeight::BOLD.into(), 0);
        } else if let Some(s) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            result.text.push_str("• ");
            result.parse(s, Default::default(), 0);
        } else {
            result.parse(line, Default::default(), 0);
        }
    }
    let cached = result.into_cached();
    let el = StyledText::new(cached.text.clone()).with_highlights(cached.styles.clone());
    if let Ok(mut cache) = MSG_CACHE.lock() {
        if cache.len() >= 128 {
            cache.clear();
        }
        cache.insert((hash, dark), cached);
    }
    el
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
    use super::{FontWeight, MATH_SYMS, RichLine, extract_latex, has_latex, prettify_latex};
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
}
