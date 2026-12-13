//! Page-local paragraph requests. Only selected pages contribute context,
//! including when the visible page is served before the surrounding pages.
use super::{
    article::{self, Paragraph},
    client::Translator,
    delta::Delta,
    Batch,
};
use crate::{
    db::Database,
    pdf::{Page, Paper},
};
use serde_json::json;
use std::collections::BTreeSet;

pub(super) fn work(paper: &Paper, selected: &BTreeSet<u32>, precise: bool) -> Vec<Batch> {
    let mut batches = vec![];
    let mut prev: Option<(u32, String, String)> = None;
    for page in paper.pages.iter().filter(|p| selected.contains(&p.no)) {
        let mut batch = vec![];
        let mut count = 0;
        let mut section = String::new();
        let mut tail = String::new();
        if let Some((no, heading, end)) = prev.take() {
            if no + 1 == page.no {
                section = heading;
                tail = end;
            }
        }
        for mut p in article::paragraphs(page) {
            if !p.context.is_empty() {
                section = p.context.clone();
            }
            let n = p.prompt.chars().count() + p.anchors.len() * 10;
            // Formula-heavy paragraphs get more room for the key and symbol
            // table in the specialized mode. Never split a paragraph at a tag.
            let budget = if precise { 1500 } else { 2400 };
            if !batch.is_empty() && (count + n > budget || batch.len() >= 9) {
                batches.push(Batch::Academic(std::mem::take(&mut batch)));
                count = 0;
            }
            let continuation = !tail.ends_with(['.', '?', '!', ':'])
                && !tail.is_empty()
                && !p.delta.flow.as_ref().is_some_and(|f| f.heading);
            p.context = if continuation {
                format!("{section}\n前文末尾 {tail}")
            } else {
                section.clone()
            };
            tail = p
                .delta
                .en
                .chars()
                .rev()
                .take(160)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            batch.push(p);
            count += n;
        }
        prev = Some((page.no, section, tail));
        if !batch.is_empty() {
            batches.push(Batch::Academic(batch));
        }
    }
    batches
}

fn cache_key(p: &Paragraph) -> String {
    json!([p.prompt, p.delta.en, p.context]).to_string()
}

fn guidance(ps: &[Paragraph], pending: &[usize], precise: bool, retry: Option<&str>) -> String {
    let mut context = String::new();
    if precise {
        context.push_str("\n逐句核对推导的前提、符号对应关系和上下标。保留每个物理量的定义，变量前后的修饰要与原文一致。");
    }
    if let Some(reason) = retry {
        context.push_str(&format!("\n上轮该段未通过检查（{reason}）。请从原文重新完整翻译。核对每个标记、阿拉伯数字、单位与否定词，保持紧凑。"));
    }
    let mut last = "";
    for (id, &i) in pending.iter().enumerate() {
        let p = &ps[i];
        if p.context != last && !p.context.is_empty() {
            context.push_str(&format!(
                "\n以下为第 {id} 项起的语境，仅供理解：{}",
                json!(p.context)
            ));
            last = &p.context;
        }
        if !p.anchors.is_empty() {
            let symbols = p
                .anchors
                .iter()
                .enumerate()
                .map(|(n, a)| {
                    let kind = if a.source.is_some() {
                        "公式"
                    } else {
                        "引用"
                    };
                    (
                        format!("{{v{n}}}"),
                        format!("{kind} {}", a.text.chars().take(60).collect::<String>()),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>();
            context.push_str(&format!(
                "\n第 {id} 项标记释义（仅供理解，以原标记输出）：{}",
                json!(symbols)
            ));
        }
    }
    context
}

fn numbers(s: &str) -> Vec<&str> {
    // Count digit groups, ignoring indices internal to {vN}. Unit conversion
    // and rounding are deliberately outside the translation task.
    let mut nums = vec![];
    let mut rest = s;
    while let Some(i) = rest.find(|c: char| c.is_ascii_digit()) {
        let prefix = &rest[..i];
        rest = &rest[i..];
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if !prefix.ends_with("{v") || !rest[end..].starts_with('}') {
            nums.push(&rest[..end]);
        }
        rest = &rest[end..];
    }
    nums.sort_unstable();
    nums
}

fn validate(p: &mut Paragraph, answer: &str) -> Result<(), &'static str> {
    let answer = answer.trim();
    if answer.is_empty()
        || answer.contains("'''")
        || answer.contains("~~~")
        || answer.contains('\u{fffd}')
    {
        return Err("返回了空白、乱码或正文以外的内容");
    }
    if !p.assign(answer) {
        return Err("公式或引用标记有缺失、重复或改写");
    }
    let chinese = answer
        .chars()
        .filter(|c| matches!(c,'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'))
        .count();
    let words = p
        .prompt
        .split_whitespace()
        .filter(|w| {
            w.chars()
                .filter(|c| c.is_ascii_alphabetic())
                .take(2)
                .count()
                >= 2
                && !w.contains("{v")
        })
        .count();
    if (chinese == 0 && (words >= 2 || p.prompt.chars().any(|c| c.is_ascii_lowercase())))
        || (words > 25
            && chinese * 5 < words
            && answer.chars().count() * 5 < p.prompt.chars().count())
    {
        return Err("译文缺少中文正文或疑似截断");
    }
    if numbers(&p.prompt) != numbers(answer) {
        return Err("数字与原文不一致，请原样保留阿拉伯数字");
    }
    Ok(())
}

pub(super) async fn translate(
    mut ps: Vec<Paragraph>,
    engine: &Translator,
    db: &Database,
    ignore: bool,
    page: &Page,
    precise: bool,
) -> Result<Vec<Delta>, String> {
    let bucket = format!("academic-v1:{}:{}", engine.bucket, precise);
    let mut pending = Vec::new();
    let mut keys = vec![];
    for (i, p) in ps.iter_mut().enumerate() {
        keys.push(cache_key(p));
        if !ignore {
            if let Some(hit) = db.cached(&bucket, &keys[i])? {
                if validate(p, &hit).is_ok() {
                    continue;
                }
            }
        }
        pending.push(i);
    }
    if !pending.is_empty() {
        let sources = pending
            .iter()
            .map(|&i| ps[i].prompt.clone())
            .collect::<Vec<_>>();
        let answers = engine
            .paragraphs(&sources, &guidance(&ps, &pending, precise, None))
            .await?;
        let mut valid = vec![];
        let mut retry = vec![];
        for (i, text) in pending.into_iter().zip(answers) {
            let p = &mut ps[i];
            let text = text.unwrap_or_default();
            match validate(p, &text) {
                Ok(()) => valid.push((keys[i].clone(), text)),
                Err(reason) => retry.push((i, reason)),
            }
        }
        if !valid.is_empty() {
            db.cache_translations(&bucket, &valid)?;
        }
        for (i, reason) in retry {
            let guidance = guidance(&ps, &[i], precise, Some(reason));
            let source = std::slice::from_ref(&ps[i].prompt);
            let result = engine
                .paragraphs(source, &guidance)
                .await?
                .pop()
                .flatten()
                .unwrap_or_default();
            if let Err(why) = validate(&mut ps[i], &result) {
                return Err(format!(
                    "第 {} 页译文复核失败，{why}。已缓存通过检查的段落，可直接重试。",
                    page.no
                ));
            }
            db.cache_translations(&bucket, &[(keys[i].clone(), result)])?;
        }
    }
    Ok(ps.into_iter().map(|p| p.delta).collect())
}
