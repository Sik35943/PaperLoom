//! Reusable theme-aware draggable vertical scrollbar matching `ui/viewport.rs`
//! for both `ScrollHandle` and `UniformListScrollHandle` containers.
use super::{theme, theme::Palette};
use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Div, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ScrollEvent, ScrollHandle, Stateful, Style, UniformList,
    UniformListScrollHandle, Window, div, fill, point, prelude::*, px, relative, rgb, size,
};
use std::{cell::RefCell, rc::Rc};

pub const TRACK: f32 = 10.;

#[derive(Clone)]
pub enum ScrollTarget {
    Scroll(ScrollHandle),
    Uniform(UniformListScrollHandle),
}

impl ScrollTarget {
    pub fn base_handle(&self) -> ScrollHandle {
        match self {
            Self::Scroll(h) => h.clone(),
            Self::Uniform(h) => h.0.borrow().base_handle.clone(),
        }
    }
}

#[derive(Default)]
struct DragInner {
    dragging: bool,
    grab_offset: f32,
    rail_bounds: Bounds<Pixels>,
    thumb_bounds: Bounds<Pixels>,
}

pub struct ScrollbarPrepaint {
    hitbox: Hitbox,
    rail_bounds: Bounds<Pixels>,
    thumb_bounds: Bounds<Pixels>,
    max: f32,
    thumb: f32,
    range: f32,
}

pub struct ScrollbarElement {
    id: ElementId,
    target: ScrollTarget,
    dark: bool,
}

impl ScrollbarElement {
    pub fn new(id: impl Into<ElementId>, target: ScrollTarget, dark: bool) -> Self {
        Self {
            id: id.into(),
            target,
            dark,
        }
    }
}

impl Element for ScrollbarElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<ScrollbarPrepaint>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size = size(px(TRACK).into(), relative(1.).into());
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let length = f32::from(bounds.size.height);
        let base = self.target.base_handle();
        let max = f32::from(base.max_offset().y);
        if max < 0.5 || length < 4.0 {
            return None;
        }
        let max_thumb = (length - 1.0).max(1.0);
        let min_thumb = (26f32.min(length * 0.6)).min(max_thumb);
        let thumb = (length * length / (length + max)).clamp(min_thumb, max_thumb);
        let range = (length - thumb).max(0.);
        let offset = base.offset();
        let start = range * (-f32::from(offset.y) / max).clamp(0., 1.);
        let thumb_bounds = Bounds {
            origin: point(bounds.origin.x + px(1.5), bounds.origin.y + px(start)),
            size: size(px(7.), px(thumb)),
        };
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        Some(ScrollbarPrepaint {
            hitbox,
            rail_bounds: bounds,
            thumb_bounds,
            max,
            thumb,
            range,
        })
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let dark = self.dark;
        let pal = Palette::of(dark);
        let base = self.target.base_handle();
        window.with_element_state::<Rc<RefCell<DragInner>>, _>(
            global_id.unwrap(),
            |state, window| {
                let drag_state = state.unwrap_or_default();
                let Some(p) = prepaint.as_ref() else {
                    drag_state.borrow_mut().dragging = false;
                    return ((), drag_state);
                };
                {
                    let mut ds = drag_state.borrow_mut();
                    ds.rail_bounds = p.rail_bounds;
                    ds.thumb_bounds = p.thumb_bounds;
                }
                let is_dragging = drag_state.borrow().dragging;
                let is_hovered = p.hitbox.is_hovered(window);
                window.set_cursor_style(CursorStyle::PointingHand, &p.hitbox);

                window.paint_quad(fill(p.rail_bounds, rgb(pal.subtle)));
                let thumb_color = if is_dragging || is_hovered {
                    rgb(pal.accent)
                } else {
                    rgb(if dark { 0x64748b } else { 0xb0bfd3 })
                };
                window.paint_quad(fill(p.thumb_bounds, thumb_color).corner_radii(px(3.5)));

                let ds_down = drag_state.clone();
                let hitbox_down = p.hitbox.clone();
                let handle_down = base.clone();
                let max = p.max;
                let thumb = p.thumb;
                let range = p.range;
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                        return;
                    }
                    if !hitbox_down.is_hovered(window) {
                        return;
                    }
                    let mut ds = ds_down.borrow_mut();
                    let y = f32::from(event.position.y);
                    let rail_top = f32::from(ds.rail_bounds.origin.y);
                    let thumb_top = f32::from(ds.thumb_bounds.origin.y);
                    let thumb_bottom = thumb_top + thumb;
                    if y >= thumb_top && y <= thumb_bottom {
                        ds.dragging = true;
                        ds.grab_offset = y - thumb_top;
                    } else {
                        let grab = thumb * 0.5;
                        ds.dragging = true;
                        ds.grab_offset = grab;
                        if range > 0.0 {
                            let ratio = ((y - rail_top - grab) / range).clamp(0.0, 1.0);
                            let off = handle_down.offset();
                            handle_down.set_offset(point(off.x, px(-(max * ratio))));
                        }
                    }
                    cx.stop_propagation();
                    window.refresh();
                });

                if is_dragging {
                    let ds_move = drag_state.clone();
                    let handle_move = base;
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let mut ds = ds_move.borrow_mut();
                        if !ds.dragging {
                            return;
                        }
                        if event.pressed_button != Some(MouseButton::Left) {
                            ds.dragging = false;
                            window.refresh();
                            return;
                        }
                        let y = f32::from(event.position.y);
                        let rail_top = f32::from(ds.rail_bounds.origin.y);
                        if range > 0.0 {
                            let ratio = ((y - rail_top - ds.grab_offset) / range).clamp(0.0, 1.0);
                            let off = handle_move.offset();
                            handle_move.set_offset(point(off.x, px(-(max * ratio))));
                        }
                        window.refresh();
                    });

                    let ds_up = drag_state.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                            return;
                        }
                        let mut ds = ds_up.borrow_mut();
                        if ds.dragging {
                            ds.dragging = false;
                            cx.stop_propagation();
                            window.refresh();
                        }
                    });
                }

                ((), drag_state)
            },
        );
    }
}

pub fn vscroll_box(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    dark: bool,
    nested: bool,
    inner: Stateful<Div>,
) -> Stateful<Div> {
    let inner = if nested {
        theme::trap_nested_scroll(inner, handle.clone())
    } else {
        inner.track_scroll(handle)
    };
    let inner = inner.flex_grow(1.).flex_shrink(1.).min_h_0().w_full();
    div()
        .id(id.into())
        .relative()
        .flex()
        .flex_col()
        .min_h_0()
        .min_w_0()
        .child(inner)
        .child(
            div()
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .w(px(TRACK))
                .child(ScrollbarElement::new(
                    ElementId::Name("vscrollbar".into()),
                    ScrollTarget::Scroll(handle.clone()),
                    dark,
                )),
        )
}

pub fn uniform_scroll_box(
    id: impl Into<ElementId>,
    handle: &UniformListScrollHandle,
    dark: bool,
    nested: bool,
    inner: UniformList,
) -> Stateful<Div> {
    let base = handle.0.borrow().base_handle.clone();
    let mut inner = inner.track_scroll(handle).flex_1().min_h_0().w_full();
    if nested {
        let trap_handle = base.clone();
        inner = inner.on_scroll(move |event: &ScrollEvent, window, cx| {
            let max_y = f32::from(trap_handle.max_offset().y);
            if max_y <= 0.5 {
                return;
            }
            let dy = f32::from(event.delta.pixel_delta(window.line_height()).y);
            if dy.abs() <= 0.01 {
                return;
            }
            let off = trap_handle.offset();
            let new_y = f32::from(off.y);
            let old_y = new_y - dy;
            let clamped = new_y.clamp(-max_y, 0.);
            if (clamped - new_y).abs() > 0.01 {
                trap_handle.set_offset(point(off.x, px(clamped)));
            }
            let had_room = (dy < 0. && old_y > -max_y + 0.5) || (dy > 0. && old_y < -0.5);
            if had_room {
                cx.stop_propagation();
            }
        });
    }
    div()
        .id(id.into())
        .relative()
        .flex()
        .flex_col()
        .min_h_0()
        .min_w_0()
        .child(inner)
        .child(
            div()
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .w(px(TRACK))
                .child(ScrollbarElement::new(
                    ElementId::Name("vscrollbar".into()),
                    ScrollTarget::Uniform(handle.clone()),
                    dark,
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        AppContext, Context, InputEvent, Point, Render, ScrollDelta, ScrollEvent, TestAppContext,
        uniform_list,
    };

    struct ScrollTestView {
        outer: ScrollHandle,
        inner: ScrollHandle,
        uniform: UniformListScrollHandle,
        outer_content_h: f32,
        inner_content_h: f32,
        uniform_count: usize,
        nested: bool,
    }

    impl Render for ScrollTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let inner_content = div()
                .w_full()
                .h(px(self.inner_content_h))
                .bg(rgb(0xf8fafc));

            let inner_scroll = vscroll_box(
                "test-inner-vscroll",
                &self.inner,
                false,
                self.nested,
                div().id("test-inner-body").overflow_y_scroll().child(inner_content),
            )
            .h(px(200.))
            .w(px(200.));

            let outer_scroll = vscroll_box(
                "test-outer-vscroll",
                &self.outer,
                false,
                false,
                div()
                    .id("test-outer-body")
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .h(px(self.outer_content_h))
                            .flex()
                            .flex_col()
                            .child(inner_scroll),
                    ),
            )
            .h(px(200.))
            .w(px(200.));

            let u_count = self.uniform_count;
            let uniform_scroll = uniform_scroll_box(
                "test-uniform-vscroll",
                &self.uniform,
                false,
                false,
                uniform_list("test-ulist", u_count, |range, _, _| {
                    range
                        .map(|ix| div().h(px(25.)).w_full().child(format!("row-{ix}")))
                        .collect()
                }),
            )
            .h(px(200.))
            .w(px(200.));

            div()
                .size_full()
                .flex()
                .flex_row()
                .child(outer_scroll)
                .child(uniform_scroll)
        }
    }

    fn dispatch_click(cx: &mut TestAppContext, win: gpui::AnyWindowHandle, pos: Point<Pixels>) {
        cx.update_window(win, |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: pos,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: pos,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
    }

    #[test]
    fn non_overflow_hides_scrollbar_and_ignores_rail_clicks() {
        let mut cx = TestAppContext::single();
        let outer = ScrollHandle::new();
        let inner = ScrollHandle::new();
        let uniform = UniformListScrollHandle::new();
        let win = cx.add_window(|_, _| ScrollTestView {
            outer: outer.clone(),
            inner: inner.clone(),
            uniform: uniform.clone(),
            outer_content_h: 120.,
            inner_content_h: 120.,
            uniform_count: 4,
            nested: false,
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();

        assert!(f32::from(inner.max_offset().y) < 0.5);
        assert!(f32::from(outer.max_offset().y) < 0.5);
        assert!(f32::from(uniform.0.borrow().base_handle.max_offset().y) < 0.5);

        // Clicking and dragging on the right 10px rail should do nothing when max_offset.y < 0.5
        dispatch_click(&mut cx, win.into(), point(px(195.), px(100.)));
        dispatch_click(&mut cx, win.into(), point(px(395.), px(100.)));
        assert_eq!(f32::from(inner.offset().y), 0.0);
        assert_eq!(f32::from(outer.offset().y), 0.0);
        assert_eq!(f32::from(uniform.0.borrow().base_handle.offset().y), 0.0);
    }

    #[test]
    fn overflow_thumb_drag_and_track_click_to_jump_work_for_both_handles() {
        let mut cx = TestAppContext::single();
        let outer = ScrollHandle::new();
        let inner = ScrollHandle::new();
        let uniform = UniformListScrollHandle::new();
        let win = cx.add_window(|_, _| ScrollTestView {
            outer: outer.clone(),
            inner: inner.clone(),
            uniform: uniform.clone(),
            outer_content_h: 200.,
            inner_content_h: 1000.,
            uniform_count: 40, // 40 * 25 = 1000px
            nested: false,
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();

        let max_inner = f32::from(inner.max_offset().y);
        assert!((max_inner - 800.).abs() < 1.0, "max_inner={max_inner}");
        let max_uniform = f32::from(uniform.0.borrow().base_handle.max_offset().y);
        assert!((max_uniform - 800.).abs() < 1.0, "max_uniform={max_uniform}");

        // Viewport length = 200, max = 800 => thumb = 40px, range = 160px.
        // 1. Track click-to-jump on inner scrollbar (x=195, y=120 -> ratio = (120 - 20)/160 = 0.625 => -500)
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(195.), px(120.)),
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        let jumped = f32::from(inner.offset().y);
        assert!((jumped + 500.).abs() < 2.0, "expected ~ -500, got {jumped}");

        // Continue dragging to bottom (y=180 -> ratio = 1.0 => -800), then release outside rail (x=10)
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseMoveEvent {
                    pressed_button: Some(MouseButton::Left),
                    position: point(px(10.), px(180.)),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: point(px(10.), px(180.)),
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        let dragged_end = f32::from(inner.offset().y);
        assert!((dragged_end + 800.).abs() < 2.0, "expected ~ -800, got {dragged_end}");

        // Post-release MouseMove must NOT move scroll offset
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseMoveEvent {
                    pressed_button: Some(MouseButton::Left),
                    position: point(px(195.), px(20.)),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        assert!((f32::from(inner.offset().y) + 800.).abs() < 2.0);

        // 2. Thumb drag from top on inner scrollbar: reset to 0, grab inside thumb (y=10), move +80px (y=90 -> -400)
        inner.set_offset(point(px(0.), px(0.)));
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(195.), px(10.)),
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
            w.dispatch_event(
                MouseMoveEvent {
                    pressed_button: Some(MouseButton::Left),
                    position: point(px(195.), px(90.)),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.dispatch_event(
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: point(px(195.), px(90.)),
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();
        let thumb_dragged = f32::from(inner.offset().y);
        assert!((thumb_dragged + 400.).abs() < 2.0, "expected ~ -400, got {thumb_dragged}");

        // 3. UniformListScrollHandle track click-to-jump (x=395, y=100 -> ratio = (100 - 20)/160 = 0.5 => -400)
        dispatch_click(&mut cx, win.into(), point(px(395.), px(100.)));
        let u_off = f32::from(uniform.0.borrow().base_handle.offset().y);
        assert!((u_off + 400.).abs() < 2.0, "expected uniform ~ -400, got {u_off}");
    }

    #[test]
    fn nested_scroll_box_isolates_wheel_events_from_outer_container() {
        let mut cx = TestAppContext::single();
        let outer = ScrollHandle::new();
        let inner = ScrollHandle::new();
        let uniform = UniformListScrollHandle::new();
        let win = cx.add_window(|_, _| ScrollTestView {
            outer: outer.clone(),
            inner: inner.clone(),
            uniform: uniform.clone(),
            outer_content_h: 900.,
            inner_content_h: 900.,
            uniform_count: 4,
            nested: true,
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();

        cx.update_window(win.into(), |_, w, cx| {
            w.dispatch_event(
                ScrollEvent {
                    position: point(px(80.), px(80.)),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-60.))),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            w.draw(cx).clear(cx);
        })
        .unwrap();

        assert!(f32::from(inner.offset().y) < -10.0, "inner should scroll down");
        assert_eq!(f32::from(outer.offset().y), 0.0, "outer must stay isolated");
    }

    #[test]
    fn extreme_tiny_viewport_does_not_panic_scrollbar() {
        let mut cx = TestAppContext::single();
        struct TinyScrollView {
            handle: ScrollHandle,
        }
        impl Render for TinyScrollView {
            fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                vscroll_box(
                    "tiny-scroll-box",
                    &self.handle,
                    false,
                    false,
                    div()
                        .id("tiny-scroll-body")
                        .overflow_y_scroll()
                        .child(div().w_full().h(px(200.))),
                )
                .h(px(2.0))
                .w(px(100.0))
            }
        }
        let handle = ScrollHandle::new();
        let win = cx.add_window(|_, _| TinyScrollView {
            handle: handle.clone(),
        });
        cx.update_window(win.into(), |_, w, cx| w.draw(cx).clear(cx))
            .unwrap();
    }
}
