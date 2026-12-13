//! Reader positions are a page and a fraction of that page. This keeps the
//! same text in view when the divider, zoom or sidebars change the scale.
use super::*;

pub(super) const GAP: f32 = 8.;
pub(super) const TRACK: f32 = 10.;
#[derive(Default)]
pub(super) struct Pane {
    pub w: f32,
    pub h: f32,
    pub width: f32,
    pub spread: bool,
    pub offsets: Vec<f32>,
    pub raster: u32,
}
impl Pane {
    pub fn layout(&mut self, doc: &Paper, w: f32, h: f32, zoom: f32, spread: bool) {
        self.w = w;
        let width = ((w - 26.) * zoom).max(50.).round();
        self.h = h - if width > w - TRACK { TRACK } else { 0. };
        if self.width == width && self.spread == spread {
            return;
        }
        self.width = width;
        self.spread = spread;
        self.offsets.clear();
        let heights = doc
            .pages
            .iter()
            .map(|p| (width * p.height / p.width).round().max(1.));
        let mut y = 0.;
        self.offsets.push(y);
        let mut heights = heights.peekable();
        while let Some(h) = heights.next() {
            // A spread has one start per page except the last, not one per pair.
            let row = if spread {
                let Some(&next) = heights.peek() else { break };
                h.max(next)
            } else {
                h
            };
            y += row + 14.;
            self.offsets.push(y);
        }
    }
    pub fn row(&self, page: usize) -> f32 {
        self.offsets[page + 1] - self.offsets[page]
    }
    pub fn max_x(&self) -> f32 {
        (self.width + TRACK - self.w).max(0.)
    }
    pub fn max_y(&self) -> f32 {
        let last = self.offsets.len() - 2;
        (self.offsets[last + 1] - self.h + 2.).max(if self.spread {
            self.offsets[last]
        } else {
            0.
        })
    }
    pub fn top(&self, page: usize, fraction: f32) -> f32 {
        let row = self.row(page);
        let y = fraction * row;
        if self.spread {
            y.min((row - self.h + 2.).max(0.))
        } else {
            y
        }
    }
    fn position(&self, y: f32) -> (usize, f32) {
        let y = y.clamp(0., self.max_y());
        let page = self
            .offsets
            .partition_point(|&t| t <= y)
            .saturating_sub(1)
            .min(self.offsets.len() - 2);
        let local = self.top(page, (y - self.offsets[page]) / self.row(page));
        (page, local / self.row(page))
    }
    pub fn pan(&self, page: usize, fraction: f32, dy: f32) -> (usize, f32) {
        let local = self.top(page, fraction);
        if self.spread && dy != 0. {
            let max = (self.row(page) - self.h + 2.).max(0.);
            if dy < 0. && local >= max - 0.5 && page + 2 < self.offsets.len() {
                return (page + 1, 0.);
            }
            if dy > 0. && local < 0.5 && page > 0 {
                let prev = self.row(page - 1);
                return (page - 1, (prev - self.h + 2.).max(0.) / prev);
            }
            return (page, (local - dy).clamp(0., max) / self.row(page));
        }
        self.position(self.offsets[page] + local - dy)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Drag {
    Divider {
        vertical: bool,
        origin: f32,
        span: f32,
    },
    Thumb {
        pane: usize,
        horizontal: bool,
        origin: f32,
        range: f32,
    },
}

impl Reader {
    pub(super) fn position(&self, pane: usize) -> (usize, f32, f32) {
        if pane == 1
            && !self.panes[1].spread
            && let Some(pos) = self.independent
        {
            return pos;
        }
        (self.page, self.scroll, self.x)
    }
    fn place(&mut self, pane: usize, pos: (usize, f32, f32)) {
        if self.position(pane).0 != pos.0 {
            self.selection = None;
        }
        if pane == 1 && !self.panes[1].spread && self.independent.is_some() {
            self.independent = Some(pos);
        } else {
            (self.page, self.scroll, self.x) = pos;
        }
    }
    pub(super) fn pan(&mut self, pane: usize, dy: f32, dx: f32) {
        let (page, fraction, mut x) = self.position(pane);
        let geom = &self.panes[pane];
        let (page, fraction) = if dy != 0. {
            geom.pan(page, fraction, dy)
        } else {
            (page, fraction)
        };
        if geom.max_x() > 0. {
            x = (x - dx / geom.max_x()).clamp(0., 1.);
        }
        self.place(pane, (page, fraction, x));
    }
    fn seek(&mut self, pane: usize, horizontal: bool, ratio: f32) {
        let ratio = ratio.clamp(0., 1.);
        let (mut page, mut fraction, mut x) = self.position(pane);
        let geom = &self.panes[pane];
        if horizontal {
            x = ratio;
        } else {
            (page, fraction) = geom.position(geom.max_y() * ratio);
        }
        self.place(pane, (page, fraction, x));
    }
}

impl Desktop {
    pub(super) fn drag_reader(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let x = f32::from(at.x);
        let y = f32::from(at.y);
        match self.reader_drag {
            Some(Drag::Divider {
                vertical,
                origin,
                span,
            }) => {
                let ratio = ((if vertical { y } else { x }) - origin) / span;
                self.split[usize::from(vertical)] = ratio.clamp(0.15, 0.85);
            }
            Some(Drag::Thumb {
                pane,
                horizontal,
                origin,
                range,
            }) => {
                if let Some(r) = &mut self.reader {
                    r.seek(
                        pane,
                        horizontal,
                        ((if horizontal { x } else { y }) - origin) / range,
                    );
                }
            }
            None => return,
        }
        cx.notify();
    }
}

pub(super) fn divider(
    vertical: bool,
    span: f32,
    split: f32,
    dark: bool,
    cx: &mut Context<Desktop>,
) -> Stateful<Div> {
    let pal = Palette::of(dark);
    let grip = div().rounded_full().bg(rgb(pal.muted));
    let base = div()
        .id("reader-divider")
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(pal.border))
        .hover(move |s| s.bg(rgb(pal.accent_border)));
    let base = if vertical {
        base.h(px(GAP))
            .w_full()
            .cursor(CursorStyle::ResizeUpDown)
            .child(grip.h(px(2.)).w(px(38.)))
    } else {
        base.w(px(GAP))
            .h_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(grip.w(px(2.)).h(px(38.)))
    };
    theme::dmousedown(base, MouseButton::Left, cx, move |d, e, window, cx| {
        cx.stop_propagation();
        window.focus(&d.focus, cx);
        if e.click_count == 2 {
            d.split[usize::from(vertical)] = 0.5;
            d.reader_drag = None;
        } else {
            let origin = f32::from(if vertical { e.position.y } else { e.position.x }) - split;
            d.reader_drag = Some(Drag::Divider {
                vertical,
                origin,
                span,
            });
        }
        cx.notify();
    })
}

pub(super) fn scrollbar(
    reader: &Reader,
    pane: usize,
    horizontal: bool,
    dark: bool,
    cx: &mut Context<Desktop>,
) -> Option<Stateful<Div>> {
    let pal = Palette::of(dark);
    let geom = &reader.panes[pane];
    let (page, fraction, x) = reader.position(pane);
    let (length, max, pos) = if horizontal {
        (geom.w - TRACK, geom.max_x(), x * geom.max_x())
    } else {
        (
            geom.h,
            geom.max_y(),
            geom.offsets[page] + geom.top(page, fraction),
        )
    };
    if max < 0.5 || length <= 1. {
        return None;
    }
    let thumb = (length * length / (length + max)).clamp(26f32.min(length * 0.6), length - 1.);
    let range = length - thumb;
    let start = range * (pos / max).clamp(0., 1.);
    let rail = div().absolute().bg(rgb(pal.subtle)).cursor_pointer();
    let handle = div()
        .absolute()
        .rounded_full()
        .bg(rgb(if dark { 0x64748b } else { 0xb0bfd3 }))
        .hover(move |d| d.bg(rgb(pal.accent)));
    let rail = if horizontal {
        rail.left_0()
            .bottom_0()
            .w(px(length))
            .h(px(TRACK))
            .child(handle.left(px(start)).top(px(1.5)).w(px(thumb)).h(px(7.)))
    } else {
        rail.right_0()
            .top_0()
            .h(px(length))
            .w(px(TRACK))
            .child(handle.top(px(start)).left(px(1.5)).h(px(thumb)).w(px(7.)))
    };
    // Use the painted thumb's actual origin, including all sidebar and dock offsets.
    let bounds = std::rc::Rc::new(std::cell::Cell::new(0.));
    let painted = bounds.clone();
    let rail = rail.on_children_prepainted(move |b, _, _| {
        if let Some(b) = b.first() {
            painted.set(f32::from(if horizontal { b.left() } else { b.top() }));
        }
    });
    let rail = rail.id(("reader-track", usize::from(horizontal)));
    Some(theme::dmousedown(
        rail,
        MouseButton::Left,
        cx,
        move |d, e, window, cx| {
            cx.stop_propagation();
            window.focus(&d.focus, cx);
            let pos = f32::from(if horizontal {
                e.position.x
            } else {
                e.position.y
            });
            let hit = pos - bounds.get();
            let offset = if (0. ..=thumb).contains(&hit) {
                hit
            } else {
                thumb * 0.5
            };
            let origin = bounds.get() - start + offset;
            d.reader_drag = Some(Drag::Thumb {
                pane,
                horizontal,
                origin,
                range,
            });
            d.drag_reader(e.position, cx);
        },
    ))
}
