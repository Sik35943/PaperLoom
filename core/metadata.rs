use crate::db::{Database, PaperDetail};
use crate::http;
use crate::util::url_encode;
use serde_json::Value;
use std::time::Duration;

#[derive(Default)]
pub(crate) struct Metadata {
    pub title: String,
    pub authors: Vec<String>,
    pub journal: String,
    pub year: Option<i64>,
    pub summary: String,
}
fn clean(text: &str) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => {
                in_tag = true;
                stripped.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if !in_tag => stripped.push(ch),
            _ => {}
        }
    }
    stripped
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}
async fn crossref(doi: &str) -> Option<Metadata> {
    if doi.is_empty() {
        return None;
    }
    let response = http::get(
        format!("https://api.crossref.org/works/{doi}"),
        vec![],
        Duration::from_secs(5),
    )
    .await
    .ok()?;
    if !(200..300).contains(&response.status) {
        return None;
    }
    let data: Value = serde_json::from_slice(&response.body).ok()?;
    let m = &data["message"];
    let title = clean(m["title"][0].as_str()?);
    if title.is_empty() {
        return None;
    }
    let authors = m["author"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| {
            format!(
                "{} {}",
                v["given"].as_str().unwrap_or_default(),
                v["family"].as_str().unwrap_or_default()
            )
            .trim()
            .to_owned()
        })
        .filter(|v| !v.is_empty())
        .collect();
    let year = ["published-print", "published-online", "issued", "created"]
        .iter()
        .find_map(|&k| m[k]["date-parts"][0][0].as_i64());
    Some(Metadata {
        title,
        authors,
        year,
        journal: clean(m["container-title"][0].as_str().unwrap_or_default()),
        summary: clean(m["abstract"].as_str().unwrap_or_default()),
    })
}
async fn arxiv(id: &str) -> Option<Metadata> {
    if id.is_empty() {
        return None;
    }
    let response = http::get(
        format!(
            "https://export.arxiv.org/api/query?id_list={}",
            url_encode(id)
        ),
        vec![],
        Duration::from_secs(5),
    )
    .await
    .ok()?;
    if !(200..300).contains(&response.status) {
        return None;
    }
    let xml = response.text();
    let entry = xml.split_once("<entry>")?.1.split_once("</entry>")?.0;
    let field = |key: &str| {
        entry
            .split_once(&format!("<{key}>"))?
            .1
            .split_once(&format!("</{key}>"))
            .map(|(s, _)| clean(s))
    };
    let title = field("title")?;
    if title.eq_ignore_ascii_case("error") {
        return None;
    }
    let authors = entry
        .split("<name>")
        .skip(1)
        .filter_map(|v| v.split_once("</name>").map(|(s, _)| clean(s)))
        .collect();
    Some(Metadata {
        title,
        authors,
        journal: "arXiv".into(),
        year: field("published").and_then(|s| s.get(..4)?.parse().ok()),
        summary: field("summary").unwrap_or_default(),
    })
}
pub async fn enrich(db: &Database, original: &PaperDetail) -> Result<bool, String> {
    let (a, b) =
        futures_util::future::join(crossref(&original.doi), arxiv(&original.arxiv_id)).await;
    let Some(meta) = a.or(b) else {
        return Ok(false);
    };
    db.merge_metadata(original, meta)
}
