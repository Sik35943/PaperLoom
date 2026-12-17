//! Unified Slate + Indigo design tokens and non-generic GPUI widget builders
//! matching PaperLoom's original desktop visual language while keeping binary
//! size compact through `#[inline(never)]` monomorphization boundaries.
use super::*;

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    pub surface: u32,
    pub subtle: u32,
    pub hover: u32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub text_sec: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_soft: u32,
    pub accent_border: u32,
    pub accent_text: u32,
}

impl Palette {
    pub const fn of(dark: bool) -> Self {
        if dark {
            Self {
                bg: 0x0b1120,
                surface: 0x111827,
                subtle: 0x162032,
                hover: 0x1e293b,
                border: 0x1e293b,
                border_strong: 0x334155,
                text: 0xf1f5f9,
                text_sec: 0xcbd5e1,
                muted: 0x94a3b8,
                accent: 0x6366f1,
                accent_hover: 0x4f46e5,
                accent_soft: 0x1e1b4b,
                accent_border: 0x3730a3,
                accent_text: 0xa5b4fc,
            }
        } else {
            Self {
                bg: 0xf1f5f9,
                surface: 0xffffff,
                subtle: 0xf8fafc,
                hover: 0xf1f5f9,
                border: 0xe2e8f0,
                border_strong: 0xcbd5e1,
                text: 0x0f172a,
                text_sec: 0x475569,
                muted: 0x64748b,
                accent: 0x4f46e5,
                accent_hover: 0x4338ca,
                accent_soft: 0xeef2ff,
                accent_border: 0xc7d2fe,
                accent_text: 0x4338ca,
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Primary,
    Outline,
    Soft,
    Ghost,
    Danger,
    Amber,
}

#[inline(never)]
pub(super) fn hover_bg_fg(el: Stateful<Div>, bg: u32, fg: u32) -> Stateful<Div> {
    el.hover(move |s| s.bg(rgb(bg)).text_color(rgb(fg)))
}

#[inline(never)]
pub(super) fn hover_bg(el: Stateful<Div>, bg: u32) -> Stateful<Div> {
    el.hover(move |s| s.bg(rgb(bg)))
}

#[inline(never)]
pub(super) fn stop_down(el: Stateful<Div>) -> Stateful<Div> {
    el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Prevent a nested scrollable container from simultaneously scrolling its outer
/// scrollable ancestor while the inner list still has room to move in the scroll
/// direction, and clamp immediate scroll overshoot so reversing direction has no
/// deadzone.
#[inline(never)]
pub(super) fn trap_nested_scroll(el: Stateful<Div>, handle: ScrollHandle) -> Stateful<Div> {
    el.track_scroll(&handle)
        .on_scroll(move |event: &ScrollEvent, window, cx| {
            let max_y = f32::from(handle.max_offset().y);
            if max_y <= 0.5 {
                return;
            }
            let dy = f32::from(event.delta.pixel_delta(window.line_height()).y);
            if dy.abs() <= 0.01 {
                return;
            }
            let off = handle.offset();
            let new_y = f32::from(off.y);
            let old_y = new_y - dy;
            let clamped = new_y.clamp(-max_y, 0.);
            if (clamped - new_y).abs() > 0.01 {
                handle.set_offset(point(off.x, px(clamped)));
            }
            let had_room = (dy < 0. && old_y > -max_y + 0.5) || (dy > 0. && old_y < -0.5);
            if had_room {
                cx.stop_propagation();
            }
        })
}

#[inline(never)]
pub(super) fn dmousedown_box(
    el: Stateful<Div>,
    btn: MouseButton,
    cx: &mut Context<Desktop>,
    f: Box<dyn Fn(&mut Desktop, &MouseDownEvent, &mut Window, &mut Context<Desktop>) + 'static>,
) -> Stateful<Div> {
    el.on_mouse_down(
        btn,
        cx.listener(move |this, e: &MouseDownEvent, w, cx| f(this, e, w, cx)),
    )
}

#[inline(always)]
pub(super) fn dmousedown(
    el: Stateful<Div>,
    btn: MouseButton,
    cx: &mut Context<Desktop>,
    f: impl Fn(&mut Desktop, &MouseDownEvent, &mut Window, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    dmousedown_box(el, btn, cx, Box::new(f))
}

#[inline(never)]
pub(super) fn styled_btn_box(
    cx: &mut Context<Desktop>,
    dark: bool,
    id: ElementId,
    kind: Btn,
    label: SharedString,
    click: Box<dyn Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static>,
) -> Stateful<Div> {
    let p = Palette::of(dark);
    let (bg, fg, bd, hbg, hfg) = match kind {
        Btn::Primary => (p.accent, 0xffffff, p.accent, p.accent_hover, 0xffffff),
        Btn::Outline => (p.surface, p.text_sec, p.border_strong, p.hover, p.text),
        Btn::Soft => (
            p.accent_soft,
            p.accent_text,
            p.accent_border,
            p.accent_border,
            p.accent_text,
        ),
        Btn::Ghost => (p.surface, p.text_sec, p.surface, p.hover, p.text),
        Btn::Danger => (
            p.surface,
            if dark { 0xf87171 } else { 0xdc2626 },
            if dark { 0x7f1d1d } else { 0xfecaca },
            if dark { 0x450a0a } else { 0xfef2f2 },
            if dark { 0xfca5a5 } else { 0xb91c1c },
        ),
        Btn::Amber => (
            if dark { 0x451a03 } else { 0xfffbeb },
            if dark { 0xfcd34d } else { 0x92400e },
            if dark { 0xb45309 } else { 0xfcd34d },
            if dark { 0x78350f } else { 0xfef3c7 },
            if dark { 0xfde68a } else { 0x78350f },
        ),
    };
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .rounded_lg()
        .px_2p5()
        .py_1()
        .text_size(px(12.))
        .font_weight(if kind == Btn::Primary || kind == Btn::Soft {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .cursor_pointer()
        .text_color(rgb(fg));
    if kind != Btn::Ghost {
        el = el.bg(rgb(bg)).border_1().border_color(rgb(bd));
    }
    el = hover_bg_fg(el, hbg, hfg);
    dclick_box(el, cx, click).child(label)
}

#[inline(always)]
pub(super) fn ubtn(
    cx: &mut Context<Desktop>,
    dark: bool,
    kind: Btn,
    label: impl Into<SharedString>,
    click: impl Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    styled_btn_box(cx, dark, label.clone().into(), kind, label, Box::new(click))
}

#[inline(always)]
pub(super) fn ubtn_id(
    cx: &mut Context<Desktop>,
    dark: bool,
    id: impl Into<ElementId>,
    kind: Btn,
    label: impl Into<SharedString>,
    click: impl Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    styled_btn_box(cx, dark, id.into(), kind, label.into(), Box::new(click))
}

/// Compact floating pill badge anchored on PDF figure edges without obstructing content.
#[inline(never)]
pub(super) fn fig_badge_box(
    cx: &mut Context<Desktop>,
    dark: bool,
    ix: usize,
    running: bool,
    analyzed: bool,
    label: SharedString,
    click: Box<dyn Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static>,
) -> Stateful<Div> {
    let (bg, fg, bd, hbg, hfg) = if running {
        (
            0xf59e0be8u32,
            0xffffffu32,
            0xd97706u32,
            0xd97706u32,
            0xffffffu32,
        )
    } else if analyzed {
        (0x4f46e5e0, 0xffffff, 0x4338ca, 0x4338ca, 0xffffff)
    } else if dark {
        (0x0f172ad8, 0xa5b4fc, 0x4338ca, 0x4f46e5, 0xffffff)
    } else {
        (0xffffffd9, 0x4338ca, 0xa5b4fc, 0x4f46e5, 0xffffff)
    };
    let el = div()
        .id(("fig-badge", ix))
        .h(px(20.))
        .px_2()
        .rounded_full()
        .bg(rgba(bg))
        .border_1()
        .border_color(rgb(bd))
        .text_color(rgb(fg))
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .flex()
        .items_center()
        .justify_center()
        .shadow_xs()
        .cursor_pointer();
    dclick_box(stop_down(hover_bg_fg(el, hbg, hfg)), cx, click).child(label)
}

/// Compact floating pill badge anchored on PDF passages that have a BTW side conversation.
#[inline(never)]
pub(super) fn btw_badge_box(
    cx: &mut Context<Desktop>,
    dark: bool,
    id_key: usize,
    running: bool,
    has_turns: bool,
    label: SharedString,
    click: Box<dyn Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static>,
) -> Stateful<Div> {
    let (bg, fg, bd, hbg, hfg) = if running {
        (
            0xf59e0be8u32,
            0xffffffu32,
            0xd97706u32,
            0xd97706u32,
            0xffffffu32,
        )
    } else if has_turns {
        (0x0d9488e6, 0xffffff, 0x0f766e, 0x0f766e, 0xffffff)
    } else if dark {
        (0x0f172ad8, 0x5eead4, 0x0f766e, 0x0d9488, 0xffffff)
    } else {
        (0xffffffe0, 0x0f766e, 0x5eead4, 0x0d9488, 0xffffff)
    };
    let el = div()
        .id(("btw-badge", id_key))
        .h(px(20.))
        .px_2()
        .rounded_full()
        .bg(rgba(bg))
        .border_1()
        .border_color(rgb(bd))
        .text_color(rgb(fg))
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .flex()
        .items_center()
        .justify_center()
        .shadow_xs()
        .cursor_pointer();
    dclick_box(stop_down(hover_bg_fg(el, hbg, hfg)), cx, click).child(label)
}

/// Compact tab item inside a segmented pill bar (3-tab sidebar / 4-tab right panel / view modes).
#[inline(never)]
pub(super) fn seg_tab_box(
    cx: &mut Context<Desktop>,
    dark: bool,
    active: bool,
    label: SharedString,
    click: Box<dyn Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static>,
) -> Stateful<Div> {
    let p = Palette::of(dark);
    let mut el = div()
        .id(label.clone())
        .flex_1()
        .min_w_0()
        .h(px(28.))
        .px_2()
        .rounded_md()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(12.))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        });
    el = if active {
        el.bg(rgb(p.accent_soft))
            .text_color(rgb(p.accent_text))
            .border_1()
            .border_color(rgb(p.accent_border))
    } else {
        hover_bg_fg(el.text_color(rgb(p.muted)), p.hover, p.text)
    };
    dclick_box(el, cx, click).child(label)
}

#[inline(always)]
pub(super) fn seg_tab(
    cx: &mut Context<Desktop>,
    dark: bool,
    active: bool,
    label: impl Into<SharedString>,
    click: impl Fn(&mut Desktop, &ClickEvent, &mut Window, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    seg_tab_box(cx, dark, active, label.into(), Box::new(click))
}

#[inline(never)]
pub(super) fn input_box(dark: bool, entity: &Entity<TextInput>) -> Div {
    let p = Palette::of(dark);
    div()
        .rounded_lg()
        .border_1()
        .border_color(rgb(p.border_strong))
        .bg(rgb(if dark { 0x162032 } else { 0xffffff }))
        .overflow_hidden()
        .text_size(px(12.))
        .child(entity.clone())
}

#[inline(never)]
pub(super) fn section_card(dark: bool) -> Div {
    let p = Palette::of(dark);
    div()
        .rounded_xl()
        .border_1()
        .border_color(rgb(p.border))
        .bg(rgb(p.subtle))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
}

#[inline(never)]
fn chip_box(label: SharedString, bg: u32, fg: u32) -> Div {
    div()
        .px_1p5()
        .py(px(1.))
        .rounded_md()
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(11.))
        .child(label)
}

#[inline(always)]
pub(super) fn chip(label: impl Into<SharedString>, bg: u32, fg: u32) -> Div {
    chip_box(label.into(), bg, fg)
}

#[inline(never)]
pub(super) fn field_label(dark: bool, label: &'static str, input: &Entity<TextInput>) -> Div {
    let p = Palette::of(dark);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(px(11.))
                .text_color(rgb(p.muted))
                .child(label),
        )
        .child(input_box(dark, input))
}

/// Centered modal shell clamped safely to the current window viewport (supports 920×600+).
#[inline(always)]
pub(super) fn modal_shell(
    dark: bool,
    window: &Window,
    title: impl Into<SharedString>,
    width: f32,
    height: f32,
    header_extra: Option<AnyElement>,
    body: AnyElement,
    footer: Option<AnyElement>,
    cx: &mut Context<Desktop>,
) -> AnyElement {
    modal_shell_box(
        dark,
        window,
        title.into(),
        width,
        height,
        header_extra,
        body,
        footer,
        cx,
    )
}

#[inline(never)]
fn modal_shell_box(
    dark: bool,
    window: &Window,
    title: SharedString,
    width: f32,
    height: f32,
    header_extra: Option<AnyElement>,
    body: AnyElement,
    footer: Option<AnyElement>,
    cx: &mut Context<Desktop>,
) -> AnyElement {
    let p = Palette::of(dark);
    let vp = window.viewport_size();
    let card_w = (f32::from(vp.width) - 28.).max(320.).min(width);
    let card_h = (f32::from(vp.height) - 28.).max(300.).min(height);
    let mut header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_5()
        .py_3()
        .border_b_1()
        .border_color(rgb(p.border))
        .flex_none()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(p.text))
                .child(title),
        );
    let mut right = div().flex().items_center().gap_2().flex_none();
    if let Some(extra) = header_extra {
        right = right.child(extra);
    }
    right = right.child(ubtn_id(
        cx,
        dark,
        "modal-close",
        Btn::Ghost,
        "✕",
        |this, _, _, cx| {
            this.close_settings(cx);
        },
    ));
    header = header.child(right);

    let mut card = stop_down(
        div()
            .id("modal-card")
            .w(px(card_w))
            .max_w(px(card_w))
            .h(px(card_h))
            .max_h(px(card_h))
            .rounded_2xl()
            .bg(rgb(p.surface))
            .border_1()
            .border_color(rgb(p.border_strong))
            .shadow_xl()
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_color(rgb(p.text))
            .text_size(px(12.)),
    )
    .child(header)
    .child(
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(body),
    );
    if let Some(foot) = footer {
        card = card.child(
            div()
                .px_5()
                .py_3()
                .border_t_1()
                .border_color(rgb(p.border))
                .bg(rgb(p.subtle))
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(foot),
        );
    }
    dmousedown(
        div()
            .id("modal-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .bg(rgba(0x0f172a88))
            .flex()
            .items_center()
            .justify_center()
            .p_3(),
        MouseButton::Left,
        cx,
        |this, _, _, cx| {
            this.close_settings(cx);
        },
    )
    .child(card)
    .into_any_element()
}
