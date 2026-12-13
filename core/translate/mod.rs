mod academic;
pub mod align;
mod article;
pub mod client;
pub mod delta;
mod inline;
pub mod layout;
use crate::{
    db::Database,
    pdf::{err, Paper},
};
use client::{Config, Translator};
use delta::Delta;
use futures_util::{future::Either, pin_mut, stream::FuturesUnordered, StreamExt};
use inline::Unit;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc,
    },
};

#[derive(Clone)]
pub struct Control {
    page: Arc<AtomicU32>,
    cancelled: Arc<AtomicBool>,
    cancel_tx: async_channel::Sender<()>,
    cancel_rx: async_channel::Receiver<()>,
}
impl Control {
    pub fn new(page: u32) -> Self {
        let (cancel_tx, cancel_rx) = async_channel::bounded(1);
        Self {
            page: Arc::new(AtomicU32::new(page)),
            cancelled: Arc::new(AtomicBool::new(false)),
            cancel_tx,
            cancel_rx,
        }
    }
    pub fn focus(&self, page: u32) {
        self.page.store(page, Ordering::Relaxed);
    }
    pub fn stop(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.cancel_tx.close();
    }
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}
pub struct Options {
    pub config: Config,
    pub concurrency: usize,
    pub pages: Option<String>,
    pub skip_references: bool,
    pub ignore_cache: bool,
    pub precise: bool,
}
pub fn selected(spec: Option<&str>, paper: &Paper, skip: bool) -> Result<BTreeSet<u32>, String> {
    let max = paper.pages.len() as u32;
    let mut result = BTreeSet::new();
    if let Some(raw) = spec.map(str::trim).filter(|s| !s.is_empty()) {
        for part in raw.split([',', '，', '、', ';', '；']) {
            let parse = |s: &str| {
                s.trim()
                    .parse::<u32>()
                    .map_err(|_| "请输入页码或页码范围，如 1,3-5".to_owned())
            };
            let (a, b) = part
                .split_once(['-', '–', '—', '－', '~', '～'])
                .unwrap_or((part, part));
            let (a, b) = (parse(a)?, parse(b)?);
            if a > b {
                return Err(format!("起始页不能大于结束页，请改为 {b}-{a}"));
            }
            if a == 0 || b > max {
                return Err(format!("页码应在 1 到 {max} 之间"));
            }
            result.extend(a..=b);
        }
    } else {
        for p in &paper.pages {
            if skip
                && p.no > 1
                && p.no > max / 2
                && !result.is_empty()
                && p.blocks.iter().any(|b| {
                    matches!(
                        b.text.to_lowercase().replace(' ', "").as_str(),
                        "references" | "bibliography" | "参考文献"
                    )
                })
            {
                break;
            }
            result.insert(p.no);
        }
    }
    Ok(result)
}
enum Batch {
    Academic(Vec<article::Paragraph>),
    Free(Vec<Unit>),
}
impl Batch {
    fn page(&self) -> u32 {
        match self {
            Self::Academic(ps) => ps[0].delta.page,
            Self::Free(us) => us[0].spans[0].page,
        }
    }
}
fn work(paper: &Paper, selected: &BTreeSet<u32>, options: &Options) -> Vec<Batch> {
    if options.config.format != "fast_free" {
        return academic::work(paper, selected, options.precise);
    }
    let mut batches = vec![];
    for page in paper.pages.iter().filter(|p| selected.contains(&p.no)) {
        let mut batch = vec![];
        let mut count = 0;
        let mut i = 0;
        while i < page.blocks.len() {
            let Some(unit) = Unit::at(page, &mut i, options.precise) else {
                continue;
            };
            let n = unit.source().chars().count();
            if !batch.is_empty() && (count + n > 2200 || batch.len() >= 10) {
                batches.push(Batch::Free(std::mem::take(&mut batch)));
                count = 0;
            }
            batch.push(unit);
            count += n;
        }
        if !batch.is_empty() {
            batches.push(Batch::Free(batch));
        }
    }
    batches
}
async fn translate_batch(
    batch: Batch,
    engine: &Translator,
    db: &Database,
    ignore: bool,
    page: &crate::pdf::Page,
    precise: bool,
) -> Result<Vec<Delta>, String> {
    let mut batch = match batch {
        Batch::Free(items) => items,
        Batch::Academic(items) => {
            return academic::translate(items, engine, db, ignore, page, precise).await
        }
    };
    let mut sources = Vec::new();
    let mut pending = Vec::new();
    for (i, unit) in batch.iter_mut().enumerate() {
        if !ignore {
            if let Some(hit) = db.cached(&engine.bucket, unit.source())? {
                if unit.assign(&hit) {
                    continue;
                }
            }
        }
        sources.push(unit.source().to_owned());
        pending.push(i);
    }
    if !sources.is_empty() {
        let texts = engine.batch(&sources).await?;
        if texts.len() != sources.len() {
            return Err("译文数量与原文不符".into());
        }
        let mut pairs = Vec::new();
        for ((i, src), zh) in pending.into_iter().zip(sources).zip(texts) {
            let unit = &mut batch[i];
            if unit.assign(&zh) {
                pairs.push((src, zh));
                continue;
            }
            // If a translation service changes a placeholder, recover the
            // original prose slots independently. Never cache damaged markup.
            let pieces = unit.spans.iter().map(|s| s.en.clone()).collect::<Vec<_>>();
            let retry = engine.batch(&pieces).await?;
            if pieces.len() != retry.len()
                || retry
                    .iter()
                    .any(|s| s.trim().is_empty() || s.contains("{v"))
            {
                return Err("译文中的行内公式位置无法还原".into());
            }
            let mut joined = String::new();
            for (ix, (span, text)) in unit.spans.iter_mut().zip(retry).enumerate() {
                if ix > 0 {
                    joined.push_str(&format!("{{v{}}}", ix - 1));
                }
                joined.push_str(&text);
                span.zh = text;
            }
            pairs.push((src, joined));
        }
        db.cache_translations(&engine.bucket, &pairs)?;
    }
    Ok(batch.into_iter().flat_map(|unit| unit.spans).collect())
}
// Only the nearest predecessor/successor of the viewport can be next.
// Preserve document order within a page, even when the viewport changes.
#[derive(Default)]
struct PageQueue(BTreeMap<u32, VecDeque<Batch>>);
impl PageQueue {
    fn new(batches: Vec<Batch>) -> Self {
        let mut queue = Self::default();
        for batch in batches {
            queue.0.entry(batch.page()).or_default().push_back(batch);
        }
        queue
    }
    fn take(&mut self, current: u32) -> Option<Batch> {
        let page = self
            .0
            .range(..=current)
            .next_back()
            .into_iter()
            .chain(self.0.range(current..).next())
            .map(|(&no, _)| no)
            .min_by_key(|no| no.abs_diff(current))?;
        let pending = self.0.get_mut(&page)?;
        let batch = pending.pop_front();
        if pending.is_empty() {
            self.0.remove(&page);
        }
        batch
    }
}
/// Returns true on cancellation. Replacing the on-disk delta is the last step,
/// so interrupted retranslation never invalidates an earlier completed document.
pub async fn run(
    db: &Database,
    dir: &Path,
    paper: &Paper,
    options: Options,
    control: Control,
    mut progress: impl FnMut(u32, &[Delta]),
) -> Result<bool, String> {
    let selected = selected(options.pages.as_deref(), paper, options.skip_references)?;
    let batches = work(paper, &selected, &options);
    let total = batches.len();
    if total == 0 {
        return Err("所选页面未找到可翻译的段落".into());
    }
    let mut queue = PageQueue::new(batches);
    let engine = Translator::with_glossary(options.config, db.glossary()?);
    let mut output = Vec::new();
    if options
        .pages
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        output = delta::read(dir)?;
        if output.is_empty() && dir.join("translated.pdf").exists() {
            return Err("旧版译文没有段落坐标，请先执行整篇重译".into());
        }
        output.retain(|d| !queue.0.contains_key(&d.page));
    }
    let mut tasks = FuturesUnordered::new();
    let mut done = 0;
    while done < total {
        if control.is_cancelled() {
            return Ok(true);
        }
        let current = control.page.load(Ordering::Relaxed);
        while tasks.len() < options.concurrency.clamp(1, 16) {
            let Some(batch) = queue.take(current) else {
                break;
            };
            let page = paper
                .pages
                .get(batch.page().saturating_sub(1) as usize)
                .ok_or("缺少原文页面")?;
            tasks.push(translate_batch(
                batch,
                &engine,
                db,
                options.ignore_cache,
                page,
                options.precise,
            ));
        }
        let cancel_fut = control.cancel_rx.recv();
        let next_fut = tasks.next();
        pin_mut!(cancel_fut, next_fut);
        match futures_util::future::select(cancel_fut, next_fut).await {
            Either::Left(_) => return Ok(true),
            Either::Right((result, _)) => {
                let batch = result.ok_or("批次任务异常终止")??;
                done += 1;
                progress((done * 100 / total) as u32, &batch);
                output.extend(batch);
            }
        }
    }
    if control.is_cancelled() {
        return Ok(true);
    }
    output.sort_by(|a, b| {
        a.page.cmp(&b.page).then_with(|| {
            if a.flow.is_some() && b.flow.is_some() {
                a.id.cmp(&b.id)
            } else {
                std::cmp::Ordering::Equal
            }
        })
    });
    delta::save(dir, &output).map_err(err)?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::{Block, Page, Rect};
    #[test]
    fn page_ranges_are_checked_before_translation() {
        let paper = Paper {
            pages: (1..=8)
                .map(|no| Page {
                    no,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(
            selected(Some(" 1，3–5、4；7～8 "), &paper, false).unwrap(),
            BTreeSet::from([1, 3, 4, 5, 7, 8])
        );
        for raw in ["0", "9", "5-3", "1,,2", "2-3-4", "-5"] {
            assert!(selected(Some(raw), &paper, false).is_err(), "{raw}");
        }
        assert_eq!(selected(None, &paper, false).unwrap().len(), 8);
    }

    #[tokio::test]
    async fn viewport_cache_merge_and_cancel() -> Result<(), String> {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&tmp.path().join("library.db"))?;
        let mut paper = Paper::default();
        let engine = Translator::new(Config::free(), vec![])?;
        for no in 1..=3 {
            let text = format!("Paragraph {no}");
            db.cache_translations(&engine.bucket, &[(text.clone(), format!("段落{no}"))])?;
            paper.pages.push(Page {
                no,
                blocks: vec![Block {
                    bbox: Rect::FULL,
                    text,
                    size: 10.,
                    protected: false,
                    bg: None,
                }],
                ..Default::default()
            });
        }
        let opts = |pages| Options {
            config: Config::free(),
            pages,
            ignore_cache: false,
            concurrency: 1,
            precise: false,
            skip_references: true,
        };
        let mut order = vec![];
        run(
            &db,
            tmp.path(),
            &paper,
            opts(None),
            Control::new(3),
            |_, b| order.push(b[0].page),
        )
        .await?;
        assert_eq!(order, [3, 2, 1]);
        let focus = Control::new(1);
        let mut switched = vec![];
        run(
            &db,
            tmp.path(),
            &paper,
            opts(None),
            focus.clone(),
            |_, b| {
                switched.push(b[0].page);
                focus.focus(3);
            },
        )
        .await?;
        assert_eq!(switched, [1, 3, 2]);
        db.cache_translations(&engine.bucket, &[("Paragraph 2".into(), "新译文".into())])?;
        run(
            &db,
            tmp.path(),
            &paper,
            opts(Some("2".into())),
            Control::new(1),
            |_, _| {},
        )
        .await?;
        let stop = Control::new(1);
        stop.stop();
        assert!(run(&db, tmp.path(), &paper, opts(None), stop, |_, _| {}).await?);
        let blocks = delta::read(tmp.path())?;
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[1].zh, "新译文");
        Ok(())
    }
}
