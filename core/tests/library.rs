use paperloom_core::db::{Database, IngestPaperDbInput, PaperFilter, PaperPageInput};
use rusqlite::{params, Connection};

#[test]
fn paging_keeps_tags_and_does_not_repeat_hits() -> Result<(), String> {
    let temp = tempfile::tempdir().unwrap();
    let db = Database::open(&temp.path().join("library.db"))?;
    let root = db.create_folder("Geoscience", None)?;
    let sub = db.create_folder("Methods", Some(root.id))?;
    let tags = [db.create_tag("A")?.id, db.create_tag("B")?.id];
    let mut all = vec![];
    for i in 0..85 {
        let (p, _) =
            db.create_or_get_paper_by_hash(&format!("pdf{i}"), "Geophysics", Some(sub.id))?;
        db.set_paper_tags(p.id, tags.to_vec())?;
        db.update_paper_ingest_result(IngestPaperDbInput {
            id: p.id,
            title: None,
            authors: None,
            journal: None,
            year: None,
            doi: None,
            arxiv_id: None,
            abstract_text: None,
            full_text: String::new(),
            page_count: 2,
            figures_json: "[]".into(),
            pages: vec![
                PaperPageInput {
                    page_no: 1,
                    text: "反演理论".into(),
                },
                PaperPageInput {
                    page_no: 2,
                    text: "反演应用".into(),
                },
            ],
        })?;
        db.save_note(p.id, "反演笔记")?;
        db.update_paper_reading_state(p.id, None, Some("reading".into()), Some(i == 0), None)?;
        all.push(p.id);
    }
    let f = PaperFilter {
        folder_id: Some(root.id),
        tag_id: Some(tags[1]),
        read_status: Some("reading".into()),
        query: Some("geophy 反演".into()),
        limit: Some(64),
        ..Default::default()
    };
    assert_eq!(db.count_papers(&f)?, 85);
    let mut rows = db.list_papers(f.clone())?;
    assert_eq!(rows.len(), 64);
    rows.extend(db.list_papers(PaperFilter {
        offset: Some(64),
        ..f
    })?);
    all[1..].reverse();
    assert_eq!(rows.iter().map(|p| p.id).collect::<Vec<_>>(), all);
    assert!(rows.iter().all(|p| p.tag_ids == tags));
    Ok(())
}

#[test]
fn failed_migration_does_not_remove_v1_text_or_search() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("library.db");
    let old = Connection::open(&file).unwrap();
    old.execute_batch(include_str!("../migrations/001_init.sql"))
        .unwrap();
    old.execute(
        "INSERT INTO papers(id,file_hash,title,full_text) VALUES(1,'test','title',?)",
        ["正文"],
    )
    .unwrap();
    // A non-UTF8 blob should stop conversion, rolling back the DDL and copied pages.
    old.execute(
        "INSERT INTO paper_pages VALUES(1,1,?)",
        params![vec![0xffu8]],
    )
    .unwrap();
    drop(old);
    assert!(Database::open(&file).is_err());
    let old = Connection::open(&file).unwrap();
    assert_eq!(
        old.query_row("SELECT full_text FROM papers", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "正文"
    );
    assert_eq!(
        old.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(old.prepare("SELECT text FROM paper_pages").is_ok());
    assert!(old.prepare("SELECT * FROM papers_fts").is_ok());
}

#[test]
fn concurrent_appends_preserve_each_section_and_search() -> Result<(), String> {
    let temp = tempfile::tempdir().unwrap();
    let db = Database::open(&temp.path().join("library.db"))?;
    let (p, _) = db.create_or_get_paper_by_hash("test", "Title", None)?;
    db.save_note(p.id, "原始笔记")?;
    std::thread::scope(|scope| {
        for part in ["研究结果", "批注摘录", "导图概括"] {
            let db = &db;
            scope.spawn(move || db.append_note(p.id, part).unwrap());
        }
    });
    let note = db.get_note(p.id)?;
    assert!(note.content.starts_with("原始笔记"));
    assert_eq!(note.content.split("\n\n").count(), 4);
    assert_eq!(
        db.count_papers(&PaperFilter {
            query: Some("结果 批注 导图".into()),
            ..Default::default()
        })?,
        1
    );
    Ok(())
}

#[test]
fn migrated_corpus_prefix_search_paging_and_export() -> Result<(), String> {
    use paperloom_core::db::AddCorpusInput;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("library.db");
    let old = Connection::open(&file).unwrap();
    old.execute_batch(include_str!("../migrations/001_init.sql"))
        .unwrap();
    old.execute_batch("INSERT INTO papers(id,file_hash,title) VALUES(1,'old','Rock magnetization');
        INSERT INTO corpus(type, source_text, translation, paper_id, page) VALUES('word','inversion','反演',1,5);").unwrap();
    drop(old);
    let db = Database::open(&file)?;
    assert_eq!(db.count_corpus(None, "MAGNET 反演")?, 1);
    let input = AddCorpusInput {
        kind: "sentence".into(),
        source_text: "A field inversion".into(),
        phonetic: String::new(),
        translation: "场反演".into(),
        context_sentence: "地球物理".into(),
        paper_id: None,
        page: None,
    };
    for _ in 0..38 {
        db.add_corpus_entry(input.clone())?;
    }
    assert_eq!(db.count_corpus(Some("sentence"), "地球物理 inve")?, 38);
    let rows = db.corpus_page(None, "反", 35, 10)?;
    assert_eq!(rows.len(), 4);
    assert!(rows.windows(2).all(|w| w[0].id > w[1].id));
    let export = dir.path().join("corpus.md");
    db.export_corpus(Some("sentence"), "场", &export)?;
    let content = std::fs::read_to_string(export).unwrap();
    assert_eq!(content.matches("A field inversion").count(), 38);
    assert!(!content.contains("Rock"));
    db.delete_corpus_entry(rows[0].id)?;
    db.delete_paper(1)?;
    drop(db);
    let db = Database::open(&file)?;
    assert_eq!(db.count_corpus(None, "magnet")?, 0);
    assert_eq!(db.count_corpus(None, "反演")?, 38);
    assert_eq!(db.list_corpus(Some("word".into()), None)?[0].paper_id, None);
    Ok(())
}

#[test]
fn glossary_snapshots_keep_running_translation_consistent() -> Result<(), String> {
    use paperloom_core::translate::client::{Config, Translator};
    use std::sync::Arc;
    let temp = tempfile::tempdir().unwrap();
    let db = Database::open(&temp.path().join("library.db"))?;
    let id = db.upsert_glossary_entry("inversion", "反演", "geology")?.id;
    let first = db.glossary()?;
    let bucket = |g| Translator::with_glossary(Config::free(), g).bucket;
    assert!(Arc::ptr_eq(&first, &db.glossary()?));
    assert_eq!(first.hits("Inversion and inversion").len(), 1);
    db.upsert_glossary_entry("inversion", "反转", "general")?;
    let second = db.glossary()?;
    assert_eq!(first.hits("inversion")[0].translation, "反演");
    assert_eq!(second.hits("inversion")[0].translation, "反转");
    assert_ne!(bucket(first), bucket(second));
    db.import_glossary_batch(vec![(
        "field inversion".into(),
        "场反演".into(),
        "geology".into(),
    )])?;
    assert_eq!(db.glossary()?.hits("FIELD INVERSION").len(), 2);
    db.delete_glossary_entry(id)?;
    assert!(db.glossary()?.hits("inversion").is_empty());
    Ok(())
}
