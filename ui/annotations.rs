use super::*;
use paperloom_core::db::Annotation;

pub(super) struct Mark {
    pub data: Annotation,
    pub rects: Vec<Rect>,
    pub color: u32,
}
fn color_value(color: &str) -> u32 {
    u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0xffcd00)
}

#[derive(Default)]
pub(super) struct Annotations(Vec<Mark>);
impl Annotations {
    pub fn load(db: &Database, id: i64) -> Result<Self, String> {
        let mut items = Self::default();
        for a in db.list_annotations(id)? {
            items.insert(a);
        }
        Ok(items)
    }
    pub fn insert(&mut self, data: Annotation) {
        let rects = serde_json::from_str(&data.rects).unwrap_or_default();
        let color = color_value(&data.color);
        let ix = self
            .0
            .binary_search_by_key(&(data.page, data.id), |m| (m.data.page, m.data.id));
        let mark = Mark { data, rects, color };
        match ix {
            Ok(ix) => self.0[ix] = mark,
            Err(ix) => self.0.insert(ix, mark),
        }
    }
    pub fn page(&self, no: u32, translated: bool) -> impl Iterator<Item = &Mark> {
        let start = self.0.partition_point(|m| m.data.page < i64::from(no));
        self.0[start..]
            .iter()
            .take_while(move |m| m.data.page == i64::from(no))
            .filter(move |m| (m.data.side == "translated") == translated)
    }
    pub fn iter(&self) -> impl Iterator<Item = &Annotation> {
        self.0.iter().map(|m| &m.data)
    }
    pub fn remove(&mut self, id: i64) {
        self.0.retain(|m| m.data.id != id);
    }
    pub fn edit(&mut self, id: i64, color: Option<String>, comment: Option<String>) {
        let Some(mark) = self.0.iter_mut().find(|m| m.data.id == id) else {
            return;
        };
        if let Some(color) = color {
            mark.color = color_value(&color);
            mark.data.color = color;
        }
        if let Some(comment) = comment {
            mark.data.comment = comment;
        }
    }
}

impl Desktop {
    pub(super) fn locate_annotation(
        &mut self,
        id: i64,
        fallback_page: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = &mut self.reader else { return };
        let Some(mark) = r.annotations.0.iter().find(|m| m.data.id == id) else {
            if let Some(page) = fallback_page {
                r.jump(page);
                cx.notify();
            }
            return;
        };
        let translated = mark.data.side == "translated";
        if self.mode != 1 {
            self.mode = if translated { 2 } else { 0 };
        }
        let target = mark.rects.first().copied();
        r.jump(mark.data.page as usize);
        r.target = target;
        self.gesture.pulse = Some(id);
        cx.notify();
        self.gesture.pulse_timer = Some(cx.spawn(async move |view, cx| {
            for next in [None, Some(id), None] {
                cx.background_executor()
                    .timer(Duration::from_millis(235))
                    .await;
                if view
                    .update(cx, |this, cx| {
                        this.gesture.pulse = next;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(super) fn locate_figure(
        &mut self,
        fig_id: &str,
        fallback_page: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = &mut self.reader else { return };
        if let Some((ix, fig)) = r.figures.iter().enumerate().find(|(_, f)| f.id == fig_id) {
            let page = fig.page as usize;
            let bbox = fig.bbox;
            r.jump(page);
            r.target = Some(bbox);
            self.panel = Panel::Figures;
            self.assistant.active = Some(ix);
            self.right = true;
            cx.notify();
        } else if let Some(page) = fallback_page {
            r.jump(page);
            cx.notify();
        }
    }
}
