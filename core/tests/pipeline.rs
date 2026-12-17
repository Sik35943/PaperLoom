use lopdf::{dictionary, Document, Object, Stream};
use paperloom_core::{
    db::Database,
    pdf::{self, exporter, parser, renderer},
    translate::{self, client::Config, delta, Control, Options},
};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
};

fn fixture(path: &Path) {
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let image=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Image","Width"=>2,"Height"=>2,"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8},vec![80,145,200, 230,235,240, 80,145,200, 230,235,240]));
    let form=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),250.into(),40.into()],"Resources"=>dictionary!{"Font"=>dictionary!{"Inner"=>font}}},b"BT /Inner 10 Tf 0 15 Td (Nested paragraph) Tj ET".to_vec()));
    let resources = doc.add_object(
        dictionary! {"Font"=>dictionary!{"F"=>font},"XObject"=>dictionary!{"Chart"=>image,"Form"=>form}},
    );
    let mut kids = vec![];
    for code in ["BT /F 15 Tf 50 740 Td (Scientific paper) Tj /F 10 Tf 0 -35 Td (arXiv:2501.01234v1) Tj 0 -50 Td [(Study ) 0 (self-attention models.)] TJ 0 -36 Td (We use E = mc^2 for energy.) Tj 0 -30 Td (When x = 4 and y = 7 the result follows.) Tj ET q 1 0 0 1 55 515 cm /Form Do Q q 230 0 0 140 300 490 cm /Chart Do Q BT /F 10 Tf 300 476 Td (Figure 1. Comparison) Tj 0 -13 Td (across two methods.) Tj ET",
        "q 510 0 0 710 30 40 cm /Chart Do Q", "BT /F 14 Tf 50 740 Td (References) Tj /F 10 Tf 0 -40 Td (Attention Is All You Need) Tj ET"]{
        let content=doc.add_object(Stream::new(dictionary!{},code.as_bytes().to_vec()));
        let id=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"Resources"=>resources,"Contents"=>content});kids.push(Object::Reference(id));
    }
    doc.objects.insert(pages,dictionary!{"Type"=>"Pages","Count"=>3,"Kids"=>kids,"MediaBox"=>vec![0.into(),0.into(),595.into(),800.into()]}.into());
    let root = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    doc.trailer.set("Root", root);
    doc.save(path).unwrap();
}

#[tokio::test]
async fn native_ingest_translate_and_export() -> Result<(), String> {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("original.pdf");
    fixture(&file);
    let original = std::fs::read(&file).unwrap();
    let db = Database::open(&dir.join("library.db"))?;
    let (item, _) = db.create_or_get_paper_by_hash("hash", "paper", None)?;
    let doc = parser::parse(&file, false)?;
    assert_eq!(doc.pages.len(), 3);
    assert_eq!(doc.title.as_deref(), Some("Scientific paper"));
    assert!(doc.scanned);
    let nested = doc.pages[0]
        .blocks
        .iter()
        .find(|b| b.text.contains("Nested paragraph"))
        .unwrap();
    assert!((nested.bbox.x - 55. / 595.).abs() < 0.002);
    assert!(doc.pages[1].text().is_empty());
    let page = &doc.pages[0];
    let start = page.words.iter().position(|w| w.text == "Study").unwrap();
    let end = page.words.iter().position(|w| w.text == "models").unwrap();
    let word = &page.words[start];
    assert_eq!(
        page.word_index(
            word.bbox.x + word.bbox.w / 2.,
            word.bbox.y + word.bbox.h / 2.
        ),
        Some(start)
    );
    assert_eq!(
        page.word_range(end, start).unwrap().1,
        "Study self-attention models"
    );
    assert_eq!(doc.arxiv.as_deref(), Some("2501.01234v1"));
    assert_eq!(doc.pages[0].figures.len(), 1);
    assert_eq!(
        doc.pages[0].figures[0].caption,
        "Figure 1. Comparison across two methods."
    );
    doc.ingest(&db, item.id)?;
    assert!(db
        .get_paper(item.id)?
        .unwrap()
        .full_text
        .contains("self-attention"));
    assert!(!dir.join("figures").exists());
    let crop = renderer::Renderer::open(&file)?.png(1, doc.pages[0].figures[0].bbox, 320)?;
    assert_eq!(image::load_from_memory(&crop).unwrap().width(), 320);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    server.set_nonblocking(true).unwrap();
    let responder = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        for attempt in 0..3 {
            let mut client = loop {
                match server.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(e) => panic!("missing translation request {attempt}: {e}"),
                }
            };
            client.set_nonblocking(false).unwrap();
            let mut reader = BufReader::new(&client);
            let mut n = 0;
            for line in reader.by_ref().lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    n = v.trim().parse::<usize>().unwrap();
                }
            }
            let mut bytes = vec![0; n];
            reader.read_exact(&mut bytes).unwrap();
            let req: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(req.get("temperature").is_some(), attempt != 1);
            let msg = &req["messages"];
            if attempt < 2 {
                assert!(msg[0]["content"].as_str().unwrap().contains("自注意力"));
            }
            let user = msg[1]["content"].as_str().unwrap();
            assert!(!user.contains("References"));
            let batch: Value = serde_json::from_str(user).unwrap();
            let sources = batch
                .as_object()
                .unwrap()
                .values()
                .map(|value| value.as_str().unwrap())
                .collect::<Vec<_>>();
            if attempt < 2 {
                assert!(sources.contains(&"We use {v0} for energy."));
                assert!(sources.contains(&"When {v0} and {v1} the result follows."));
                assert!(!sources.iter().any(|text| text.contains("Figure 1")));
                assert!(!sources
                    .iter()
                    .any(|text| text.contains("across two methods")));
            }
            if attempt == 1 {
                assert_eq!(batch["2"], json!("We use {v0} for energy."));
                assert_eq!(batch["3"], json!("When {v0} and {v1} the result follows."));
            }
            if attempt == 2 {
                assert_eq!(batch, json!({"0":"We use {v0} for energy."}));
                assert!(msg[0]["content"].as_str().unwrap().contains("未通过检查"));
            }
            let translated: Value = batch
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, text)| {
                    let result = match text.as_str().unwrap() {
                        "We use {v0} for energy." if attempt == 1 => "采用 99 表示能量。",
                        "We use {v0} for energy." => "采用 {v0} 表示能量。",
                        "When {v0} and {v1} the result follows." => "当 {v1} 且 {v0} 时可得。",
                        "When" => "当",
                        "and" => "且",
                        "the result follows." => "时可得。",
                        _ => "学术中文译文",
                    };
                    (k.clone(), json!(result))
                })
                .collect();
            let (status, data) = if attempt == 0 {
                ("400 Bad Request", "temperature unsupported".to_owned())
            } else {
                (
                    "200 OK",
                    json!({"choices":[{"message":{"content":translated.to_string()}}]}).to_string(),
                )
            };
            write!(client,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
        }
    });
    db.upsert_glossary_entry("Self-Attention", "自注意力", "NLP")?;
    let config = Config {
        format: "openai".into(),
        api_key: String::new(),
        base_url: format!("http://{addr}/v1"),
        model: "fixture".into(),
        disable_temp: false,
    };
    let mut percent = 0;
    let cancelled = translate::run(
        &db,
        dir,
        &doc,
        Options {
            config,
            skip_references: true,
            ignore_cache: true,
            concurrency: 2,
            precise: true,
            pages: None,
        },
        Control::new(1),
        |p, _| percent = p,
    )
    .await?;
    responder.join().unwrap();
    assert!(!cancelled);
    assert_eq!(percent, 100);
    assert!(!dir.join("translated.pdf").exists());
    let blocks = delta::read(dir)?;
    assert!(blocks.iter().all(|b| b.page == 1 && !b.zh.contains("{v")));
    let formula = page.blocks.iter().find(|b| b.text == "E = mc^2").unwrap();
    assert!(formula.protected);
    let energy = blocks.iter().find(|b| b.en.starts_with("We use")).unwrap();
    assert!(energy.zh.starts_with("采用 ") && energy.zh.ends_with(" 表示能量。"));
    let math = energy.flow.as_ref().unwrap().math.as_slice();
    assert_eq!(math.len(), 1);
    assert_eq!(&energy.zh[math[0].range.clone()], "E = mc^2");
    let energy_layout = energy.typeset(page.width, page.height);
    assert!(!energy_layout.overflow);
    assert!(energy_layout.runs.iter().any(|run| run.source.is_some()));
    assert!(blocks
        .iter()
        .any(|b| b.zh.contains("当 ") && b.zh.contains("时可得。")));
    let reordered = blocks
        .iter()
        .find(|b| b.zh.contains("当 ") && b.zh.contains("时可得。"))
        .unwrap();
    let formulas = &reordered.flow.as_ref().unwrap().math;
    assert_eq!(formulas.len(), 2);
    assert!(reordered.zh[formulas[0].range.clone()].contains('7'));
    assert!(reordered.zh[formulas[1].range.clone()].contains('4'));
    assert!(
        reordered
            .typeset(page.width, page.height)
            .runs
            .iter()
            .filter(|run| run.source.is_some())
            .count()
            == 2
    );
    let dest = dir.join("export.pdf");
    exporter::synthesize_translated_pdf(&file, &blocks, &dest)?;
    let exported = pdf::load(&dest)?;
    assert_eq!(exported.get_pages().len(), 3);
    assert!(exported
        .extract_text(&[1])
        .unwrap()
        .contains("学术中文译文"));
    assert!(exported.extract_text(&[1]).unwrap().contains("E = mc^2"));
    assert_eq!(original, std::fs::read(file).unwrap());
    Ok(())
}

#[tokio::test]
async fn stix_text_font_is_translatable_and_math_fonts_stay_protected() -> Result<(), String> {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("stix.pdf");
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let f_text = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "ABCDEF+STIXTwoText",
        "Encoding" => "WinAnsiEncoding"
    });
    let f_math = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "ABCDEF+STIXTwoMath",
        "Encoding" => "WinAnsiEncoding"
    });
    let f_mtsy = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "ABCDEF+MTSY",
        "Encoding" => "WinAnsiEncoding"
    });
    let resources = doc.add_object(dictionary! {
        "Font" => dictionary! { "T" => f_text, "M" => f_math, "S" => f_mtsy }
    });
    let content = doc.add_object(Stream::new(
        dictionary! {},
        b"BT /T 11 Tf 50 700 Td (Magnetization vector inversion recovers subsurface structure.) Tj /M 11 Tf 0 -30 Td (alpha) Tj /S 11 Tf 0 -30 Td (beta) Tj ET".to_vec(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages,
        "Resources" => resources,
        "Contents" => content
    });
    doc.objects.insert(
        pages,
        dictionary! {
            "Type" => "Pages",
            "Count" => 1,
            "Kids" => vec![Object::Reference(page_id)],
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 800.into()]
        }
        .into(),
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", root);
    doc.save(&file).unwrap();

    let parsed = parser::parse(&file, false)?;
    let prose = parsed.pages[0]
        .blocks
        .iter()
        .find(|b| b.text.contains("Magnetization vector inversion"))
        .expect("STIXTwoText prose block missing");
    assert!(!prose.protected, "STIXTwoText prose must not be protected");
    let math_block = parsed.pages[0]
        .blocks
        .iter()
        .find(|b| b.text == "alpha")
        .expect("STIXTwoMath block missing");
    assert!(math_block.protected, "STIXTwoMath must stay protected");
    let mtsy_block = parsed.pages[0]
        .blocks
        .iter()
        .find(|b| b.text == "beta")
        .expect("MTSY block missing");
    assert!(mtsy_block.protected, "MTSY must stay protected");

    let db = Database::open(&dir.join("library.db"))?;
    let engine = translate::client::Translator::new(Config::free(), vec![])?;
    db.cache_translations(
        &engine.bucket,
        &[(prose.text.clone(), "磁化矢量反演恢复地下结构。".into())],
    )?;
    let mut percent = 0;
    let cancelled = translate::run(
        &db,
        dir,
        &parsed,
        Options {
            config: Config::free(),
            skip_references: true,
            ignore_cache: false,
            concurrency: 1,
            precise: true,
            pages: None,
        },
        Control::new(1),
        |p, _| percent = p,
    )
    .await?;
    assert!(!cancelled);
    assert_eq!(percent, 100);
    let out = delta::read(dir)?;
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].zh, "磁化矢量反演恢复地下结构。");

    // Verify folder_counts tracks total, uncategorized, and per-folder papers.
    let f1 = db.create_folder("MVI", None)?;
    let f2 = db.create_folder("Sub", Some(f1.id))?;
    db.create_or_get_paper_by_hash("h1", "Uncat Paper", None)?;
    db.create_or_get_paper_by_hash("h2", "Sub Paper", Some(f2.id))?;
    let (total, uncat, by_folder) = db.folder_counts()?;
    assert_eq!(total, 2);
    assert_eq!(uncat, 1);
    assert_eq!(by_folder.get(&f1.id).copied().unwrap_or(0), 0);
    assert_eq!(by_folder.get(&f2.id).copied().unwrap_or(0), 1);
    Ok(())
}

#[test]
fn vector_figure_clustering_clips_and_absorbs_small_paths_and_labels() -> Result<(), String> {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("vector_fig.pdf");
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding"
    });
    let resources = doc.add_object(dictionary! {
        "Font" => dictionary! { "F" => font }
    });
    // Page 595x800.
    // Right-column figure around x=310..540 (0.521..0.908), y_pdf=600..740 (y_norm=0.075..0.250).
    // Includes:
    // - A clipped huge path: clip box 310..540 x 600..740 (`W n`), then a huge rect 50..580 x 50..780 `S` (must be clipped!).
    // - Small vector glyph paths (< 0.06 x 0.025) at left (x=312, w=8, h=8) and right (x=532, w=8, h=8).
    // - Small in-figure text label "(a)" at x=308, y_pdf=730 (norm x~0.518, y~0.08).
    // - Left-column prose at x=50..270 (must NOT be absorbed!).
    // - Caption below at x=310, y_pdf=582 (norm y~0.265).
    // - Unclipped curve below caption at x=310..540, y_pdf=400..540 (must NOT bleed into figure!).
    let stream = concat!(
        "BT /F 10 Tf 50 680 Td (Left column unrelated text line here.) Tj ET ",
        "q 310 600 230 140 re W n 50 50 530 730 re S Q ",
        "312 650 8 8 re f ",
        "350 650 120 80 re S ",
        "532 650 8 8 re f ",
        "BT /F 8 Tf 308 730 Td ((a)) Tj ET ",
        "310 400 220 120 re S ",
        "BT /F 9 Tf 310 582 Td (Figure 1. Vector schematic with clipped border and small labels.) Tj ET"
    );
    let content = doc.add_object(Stream::new(dictionary! {}, stream.as_bytes().to_vec()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages,
        "Resources" => resources,
        "Contents" => content
    });
    doc.objects.insert(
        pages,
        dictionary! {
            "Type" => "Pages",
            "Count" => 1,
            "Kids" => vec![Object::Reference(page_id)],
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 800.into()]
        }
        .into(),
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", root);
    doc.save(&file).unwrap();

    let parsed = parser::parse(&file, false)?;
    assert_eq!(parsed.pages[0].figures.len(), 1);
    let fig = &parsed.pages[0].figures[0];
    // Includes left label & left/right small glyph paths without bleeding into left column or below caption.
    assert!(fig.bbox.x >= 0.49 && fig.bbox.x <= 0.525, "bbox={:?}", fig.bbox);
    assert!(fig.bbox.right() >= 0.905 && fig.bbox.right() <= 0.92, "bbox={:?}", fig.bbox);
    assert!(fig.bbox.y <= 0.08 && fig.bbox.y >= 0.065, "bbox={:?}", fig.bbox);
    assert!(fig.bbox.bottom() <= 0.265, "bbox={:?}", fig.bbox);
    Ok(())
}

#[test]
fn pll5_cache_misses_and_refresh_preserves_figure_state_and_manual_bbox() -> Result<(), String> {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("original.pdf");
    fixture(&file);
    let db = Database::open(&dir.join("library.db"))?;
    let (item, _) = db.create_or_get_paper_by_hash("pll5_test", "paper", None)?;
    let parsed = parser::parse(&file, false)?;
    parsed.ingest(&db, item.id)?;
    parsed.save_layout(&db, item.id)?;

    // Current PLL7 layout loads cleanly.
    assert!(pdf::Paper::load_cached(&db, item.id)?.is_some());

    // Downgrade saved layout blobs from PLL7 -> PLL6 to simulate pre-upgrade cache.
    let mut layouts = db.load_page_layouts(item.id)?;
    for (_, blob) in &mut layouts {
        let mut raw = paperloom_core::util::zstd_decompress(blob).map_err(|e| e.to_string())?;
        assert_eq!(&raw[..4], b"PLL7");
        raw[..4].copy_from_slice(b"PLL6");
        *blob = paperloom_core::util::zstd_compress(&raw).map_err(|e| e.to_string())?;
    }
    db.save_page_layouts(item.id, &layouts)?;
    assert!(
        pdf::Paper::load_cached(&db, item.id)?.is_none(),
        "PLL6 cache must miss so paper re-parses under PLL7"
    );

    // Seed figure_state chat & caption_zh on fig_1, plus manual_bbox on a second figure fig_2.
    db.update_figure(
        item.id,
        "fig_1",
        Some(r#"[{"role":"user","content":"What is this?"},{"role":"assistant","content":"A chart."}]"#),
        Some("图 1. 中文图注"),
    )?;
    let existing = vec![
        pdf::Figure {
            id: "fig_1".into(),
            page: 1,
            kind: "figure".into(),
            bbox: pdf::Rect { x: 0.2, y: 0.2, w: 0.3, h: 0.1 },
            caption: "old".into(),
            caption_zh: "图 1. 中文图注".into(),
            img_path: "@crop/1/0.2/0.2/0.3/0.1".into(),
            ai_analysis: "A chart.".into(),
            ai_chat: vec![json!({"role": "user", "content": "What is this?"}), json!({"role": "assistant", "content": "A chart."})],
            manual_bbox: false,
        },
        pdf::Figure {
            id: "fig_2".into(),
            page: 2,
            kind: "figure".into(),
            bbox: pdf::Rect { x: 0.1, y: 0.1, w: 0.5, h: 0.4 },
            caption: "manual".into(),
            caption_zh: "手动图注".into(),
            img_path: "@crop/2/0.1/0.1/0.5/0.4".into(),
            ai_analysis: "".into(),
            ai_chat: vec![],
            manual_bbox: true,
        },
    ];

    // Empty parse guard must never wipe existing figures.
    let empty_guard = pdf::Figure::merge_refresh(vec![], &existing);
    assert_eq!(empty_guard.figures.len(), 2);
    assert!(empty_guard.id_remaps.is_empty());

    // Simulate shifted IDs on refresh: fig_1 -> fig_1 (new bbox), old fig_2 -> fig_3 (manual_bbox preserved!).
    let reparsed = vec![
        pdf::Figure {
            id: "fig_1".into(),
            page: 1,
            kind: "figure".into(),
            bbox: pdf::Rect { x: 0.5, y: 0.2, w: 0.4, h: 0.18 },
            caption: "Figure 1. Comparison".into(),
            caption_zh: String::new(),
            img_path: "@crop/1/0.5/0.2/0.4/0.18".into(),
            ai_analysis: String::new(),
            ai_chat: vec![],
            manual_bbox: false,
        },
        pdf::Figure {
            id: "fig_3".into(),
            page: 2,
            kind: "figure".into(),
            bbox: pdf::Rect { x: 0.3, y: 0.3, w: 0.2, h: 0.2 },
            caption: "New parse".into(),
            caption_zh: String::new(),
            img_path: "@crop/2/0.3/0.3/0.2/0.2".into(),
            ai_analysis: String::new(),
            ai_chat: vec![],
            manual_bbox: false,
        },
    ];
    let outcome = pdf::Figure::merge_refresh(reparsed, &existing);
    assert_eq!(outcome.id_remaps, vec![("fig_2".to_string(), "fig_3".to_string())]);
    assert_eq!(outcome.figures[0].bbox.x, 0.5);
    assert_eq!(outcome.figures[0].caption_zh, "图 1. 中文图注");
    assert_eq!(outcome.figures[0].ai_chat.len(), 2);
    assert!(outcome.figures[1].manual_bbox);
    assert_eq!(outcome.figures[1].bbox.x, 0.1);
    assert_eq!(outcome.figures[1].img_path, "@crop/2/0.1/0.1/0.5/0.4");

    // Also verify chained id_remaps in refresh_paper_figures update figure_state atomically.
    db.update_figure(item.id, "fig_2", Some(r#"[{"role":"user","content":"Q2"}]"#), Some("图2"))?;
    let figures_json = serde_json::to_string(&outcome.figures).unwrap();
    db.refresh_paper_figures(item.id, &figures_json, &outcome.id_remaps)?;
    let detail = db.metadata(item.id)?.unwrap();
    let loaded = pdf::Figure::from_metadata(&detail.figures_json);
    assert_eq!(loaded[0].caption_zh, "图 1. 中文图注");
    assert_eq!(loaded[0].ai_chat.len(), 2);
    assert_eq!(loaded[1].id, "fig_3");
    assert_eq!(loaded[1].caption_zh, "图2");
    assert_eq!(loaded[1].ai_chat[0]["content"], "Q2");
    Ok(())
}

#[test]
fn paper2_figures_extract_cleanly_and_db_refresh_keeps_fig3_chat() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let pdf_path = root.join("PaperLoomData/papers/9db515ee6c9988d56cddf681453cf34843a12a343215f637a3f9ff5e0ffe2db7/original.pdf");
    let db_src = root.join("PaperLoomData/library.db");
    if !pdf_path.exists() || !db_src.exists() {
        return Ok(());
    }

    let parsed = parser::parse(&pdf_path, false)?;
    let parsed_figs: Vec<pdf::Figure> = parsed
        .pages
        .iter()
        .flat_map(|p| p.figures.iter().cloned())
        .collect();
    assert_eq!(parsed_figs.len(), 7, "expected all 7 figures in Paper 2");

    let fig2 = parsed_figs
        .iter()
        .find(|f| f.id == "fig_2" && f.page == 6)
        .expect("Paper 2 p.6 fig_2 missing");
    assert!(fig2.bbox.x <= 0.520 && fig2.bbox.x >= 0.50, "fig_2 bbox={:?}", fig2.bbox);
    assert!(fig2.bbox.right() >= 0.916, "fig_2 bbox={:?}", fig2.bbox);
    assert!(fig2.bbox.y >= 0.055 && fig2.bbox.bottom() <= 0.245, "fig_2 bbox={:?}", fig2.bbox);

    let fig3 = parsed_figs
        .iter()
        .find(|f| f.id == "fig_3" && f.page == 7)
        .expect("Paper 2 p.7 fig_3 missing");
    assert!(fig3.bbox.x <= 0.521 && fig3.bbox.x >= 0.50, "fig_3 bbox={:?}", fig3.bbox);
    assert!(fig3.bbox.right() >= 0.916, "fig_3 bbox={:?}", fig3.bbox);
    assert!(fig3.bbox.y <= 0.068 && fig3.bbox.y >= 0.055, "fig_3 bbox={:?}", fig3.bbox);
    assert!(fig3.bbox.bottom() >= 0.260 && fig3.bbox.bottom() <= 0.275, "fig_3 bbox={:?}", fig3.bbox);

    // Zero regression on remaining Paper 2 figures (no page-number or below-caption bleed).
    for fig in &parsed_figs {
        assert!(fig.bbox.y >= 0.055, "{} bled into header: {:?}", fig.id, fig.bbox);
    }
    let fig5 = parsed_figs
        .iter()
        .find(|f| f.id == "fig_5" && f.page == 9)
        .expect("Paper 2 p.9 fig_5 missing");
    assert!(fig5.bbox.bottom() <= 0.260, "fig_5 bled below caption: {:?}", fig5.bbox);

    // Verify lossless PLL5 -> PLL6 refresh on a temporary copy of library.db (never mutating PaperLoomData).
    let tmp = tempfile::tempdir().unwrap();
    let db_copy = tmp.path().join("library.db");
    std::fs::copy(&db_src, &db_copy).unwrap();
    for suffix in ["-wal", "-shm"] {
        let src_aux = root.join(format!("PaperLoomData/library.db{suffix}"));
        if src_aux.exists() {
            let _ = std::fs::copy(src_aux, tmp.path().join(format!("library.db{suffix}")));
        }
    }

    let db = Database::open(&db_copy)?;
    let mut layouts = db.load_page_layouts(2)?;
    if !layouts.is_empty() {
        for (_, blob) in &mut layouts {
            if let Ok(mut raw) = paperloom_core::util::zstd_decompress(blob) {
                if raw.starts_with(b"PLL6") {
                    raw[..4].copy_from_slice(b"PLL5");
                    *blob = paperloom_core::util::zstd_compress(&raw).map_err(|e| e.to_string())?;
                }
            }
        }
        db.save_page_layouts(2, &layouts)?;
    }
    assert!(pdf::Paper::load_cached(&db, 2)?.is_none());
    parsed.save_layout(&db, 2)?;
    assert!(pdf::Paper::load_cached(&db, 2)?.is_some());

    let detail_before = db.metadata(2)?.expect("paper 2 missing");
    let existing = pdf::Figure::from_metadata(&detail_before.figures_json);
    let fig3_before = existing.iter().find(|f| f.id == "fig_3").unwrap();
    let old_chat_len = fig3_before.ai_chat.len();
    let old_chat = fig3_before.ai_chat.clone();
    let old_caption_zh = fig3_before.caption_zh.clone();
    assert!(old_chat_len > 0, "expected existing fig_3 chat in library.db");

    let outcome = pdf::Figure::merge_refresh(parsed_figs, &existing);
    let figs_json = serde_json::to_string(&outcome.figures).unwrap();
    db.refresh_paper_figures(2, &figs_json, &outcome.id_remaps)?;

    let detail_after = db.metadata(2)?.unwrap();
    let refreshed = pdf::Figure::from_metadata(&detail_after.figures_json);
    let fig3_after = refreshed.iter().find(|f| f.id == "fig_3").unwrap();
    assert_eq!(fig3_after.ai_chat.len(), old_chat_len);
    assert_eq!(fig3_after.ai_chat, old_chat);
    assert_eq!(fig3_after.caption_zh, old_caption_zh);
    assert!(fig3_after.bbox.x <= 0.521 && fig3_after.bbox.right() >= 0.916);
    assert!(fig3_after.bbox.y <= 0.068 && fig3_after.bbox.bottom() >= 0.260);
    Ok(())
}

#[test]
fn figure_below_table_does_not_swallow_preceding_table() -> Result<(), String> {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("table_above_fig.pdf");
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding"
    });
    let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F" => font } });
    // Page 595x800:
    // Table 1 at top: caption y_pdf=745 (norm y~0.06), top rule y_pdf=735 (norm y=0.081), bottom rule y_pdf=695 (norm y=0.131).
    // Figure 1 below it: top rect y_pdf=520..670 (norm y=0.1625..0.350), caption y_pdf=500 (norm y~0.367).
    // Gap between table bottom (0.131) and figure top (0.1625) is 0.031 < 0.045!
    let stream = concat!(
        "BT /F 9 Tf 60 745 Td (Table 1. Performance comparison.) Tj ET ",
        "55 735 480 1 re f ",
        "BT /F 8 Tf 60 718 Td (Method) Tj 260 718 Td (Time) Tj ET ",
        "55 695 480 1 re f ",
        "55 520 480 150 re S ",
        "BT /F 9 Tf 60 500 Td (Figure 1. Result curves below table.) Tj ET"
    );
    let content = doc.add_object(Stream::new(dictionary! {}, stream.as_bytes().to_vec()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages,
        "Resources" => resources,
        "Contents" => content
    });
    doc.objects.insert(
        pages,
        dictionary! {
            "Type" => "Pages",
            "Count" => 1,
            "Kids" => vec![Object::Reference(page_id)],
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 800.into()]
        }
        .into(),
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", root);
    doc.save(&file).unwrap();

    let parsed = parser::parse(&file, false)?;
    let figs = &parsed.pages[0].figures;
    assert_eq!(figs.len(), 2, "expected 1 table + 1 figure, got {figs:?}");
    let tab = figs.iter().find(|f| f.kind == "table").unwrap();
    let fig = figs.iter().find(|f| f.kind == "figure").unwrap();
    assert!(
        fig.bbox.y >= tab.bbox.bottom() + 0.01,
        "figure bled upward into preceding table: tab={:?}, fig={:?}",
        tab.bbox,
        fig.bbox
    );

    // Also verify Paper 1 pages 9, 12, 15 if local PaperLoomData exists.
    let root_dir = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let p1 = root_dir.join("PaperLoomData/papers/3e1ac8f574c7ae89f7d535da0f13c2dadabc9f6d6175ff703ce744414d162dd0/original.pdf");
    if p1.exists() {
        let paper1 = parser::parse(&p1, false)?;
        for pno in [9usize, 12, 15] {
            let page = &paper1.pages[pno - 1];
            let t = page.figures.iter().find(|f| f.kind == "table").unwrap();
            let f = page.figures.iter().find(|f| f.kind == "figure").unwrap();
            assert!(
                f.bbox.y >= t.bbox.bottom() + 0.01,
                "Paper 1 P.{pno} {} swallowed {}: tab={:?}, fig={:?}",
                f.id,
                t.id,
                t.bbox,
                f.bbox
            );
        }
    }
    Ok(())
}

#[test]
fn manual_bbox_does_not_steal_shifted_id_across_pages() {
    let make_fig = |id: &str, page: u32, x: f32, manual: bool| pdf::Figure {
        id: id.into(),
        page,
        kind: "figure".into(),
        bbox: pdf::Rect { x, y: 0.1, w: 0.3, h: 0.2 },
        caption: format!("Cap {id}"),
        caption_zh: format!("中文_{id}_p{page}"),
        img_path: format!("@crop/{page}/{x}/0.1/0.3/0.2"),
        ai_analysis: String::new(),
        ai_chat: vec![json!({"role": "assistant", "content": format!("chat_{id}_p{page}")})],
        manual_bbox: manual,
    };
    let existing = vec![
        make_fig("fig_1", 2, 0.1, false),
        make_fig("fig_2", 3, 0.2, true),
    ];
    let parsed = vec![
        pdf::Figure {
            id: "fig_1".into(),
            page: 1,
            kind: "figure".into(),
            bbox: pdf::Rect { x: 0.5, y: 0.1, w: 0.3, h: 0.2 },
            caption: "New p1".into(),
            caption_zh: String::new(),
            img_path: String::new(),
            ai_analysis: String::new(),
            ai_chat: vec![],
            manual_bbox: false,
        },
        pdf::Figure {
            id: "fig_2".into(),
            page: 2,
            kind: "figure".into(),
            bbox: pdf::Rect { x: 0.5, y: 0.1, w: 0.3, h: 0.2 },
            caption: "Cap fig_1".into(),
            caption_zh: String::new(),
            img_path: String::new(),
            ai_analysis: String::new(),
            ai_chat: vec![],
            manual_bbox: false,
        },
        pdf::Figure {
            id: "fig_3".into(),
            page: 3,
            kind: "figure".into(),
            bbox: pdf::Rect { x: 0.5, y: 0.1, w: 0.3, h: 0.2 },
            caption: "Cap fig_2".into(),
            caption_zh: String::new(),
            img_path: String::new(),
            ai_analysis: String::new(),
            ai_chat: vec![],
            manual_bbox: false,
        },
    ];
    let out = pdf::Figure::merge_refresh(parsed, &existing);
    assert_eq!(out.figures[1].page, 2, "shifted page-2 figure must stay on page 2");
    assert!(!out.figures[1].manual_bbox);
    assert_eq!(out.figures[1].caption_zh, "中文_fig_1_p2");
    assert_eq!(out.figures[2].page, 3);
    assert!(out.figures[2].manual_bbox, "page-3 manual_bbox must follow shifted fig_2 -> fig_3");
    assert_eq!(out.figures[2].bbox.x, 0.2);
    assert_eq!(out.figures[2].caption_zh, "中文_fig_2_p3");
    assert_eq!(
        out.id_remaps,
        vec![
            ("fig_1".to_string(), "fig_2".to_string()),
            ("fig_2".to_string(), "fig_3".to_string()),
        ]
    );
}

#[test]
fn pdf_hyperlinks_extract_resolve_filter_and_cache_round_trip() -> Result<(), String> {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("links.pdf");

    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding"
    });
    let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F" => font } });

    // Pre-allocate page 2 so page 1 link annotations can reference it.
    let page2 = doc.new_object_id();

    let uri_direct = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => vec![50.into(), 700.into(), 200.into(), 720.into()],
        "A" => dictionary! {
            "S" => "URI",
            "URI" => Object::string_literal("https://example.org/paper")
        }
    });
    let uri_relative = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => vec![50.into(), 660.into(), 200.into(), 680.into()],
        "A" => dictionary! {
            "S" => "URI",
            "URI" => Object::string_literal("sub/doc.html")
        }
    });
    let uri_unsafe = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => vec![50.into(), 620.into(), 200.into(), 640.into()],
        "A" => dictionary! {
            "S" => "URI",
            "URI" => Object::string_literal("javascript:alert(1)")
        }
    });
    let goto_explicit = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => vec![250.into(), 700.into(), 360.into(), 720.into()],
        "A" => dictionary! {
            "S" => "GoTo",
            "D" => vec![
                Object::Reference(page2),
                Object::Name(b"XYZ".to_vec()),
                0.into(),
                400.into(),
                0.into(),
            ]
        }
    });
    let goto_named = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => vec![250.into(), 660.into(), 360.into(), 680.into()],
        "Dest" => Object::string_literal("sec.results")
    });

    let c1 = doc.add_object(Stream::new(
        dictionary! {},
        b"BT /F 11 Tf 50 560 Td (See https://arxiv.org/abs/2401.00001 for details.) Tj ET".to_vec(),
    ));
    let page1 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages,
        "Resources" => resources,
        "Contents" => c1,
        "Annots" => vec![
            Object::Reference(uri_direct),
            Object::Reference(uri_relative),
            Object::Reference(uri_unsafe),
            Object::Reference(goto_explicit),
            Object::Reference(goto_named),
        ]
    });

    let c2 = doc.add_object(Stream::new(
        dictionary! {},
        b"BT /F 12 Tf 50 400 Td (2. Results) Tj ET".to_vec(),
    ));
    doc.objects.insert(
        page2,
        dictionary! {
            "Type" => "Page",
            "Parent" => pages,
            "Resources" => resources,
            "Contents" => c2
        }
        .into(),
    );

    doc.objects.insert(
        pages,
        dictionary! {
            "Type" => "Pages",
            "Count" => 2,
            "Kids" => vec![Object::Reference(page1), Object::Reference(page2)],
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()]
        }
        .into(),
    );
    let dests_tree = doc.add_object(dictionary! {
        "Names" => vec![
            Object::string_literal("sec.results"),
            Object::Array(vec![
                Object::Reference(page2),
                Object::Name(b"FitH".to_vec()),
                600.into(),
            ]),
        ]
    });
    let names = doc.add_object(dictionary! { "Dests" => dests_tree });
    let root = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages,
        "Names" => names,
        "URI" => dictionary! { "Base" => Object::string_literal("https://base.example.org/root/") }
    });
    doc.trailer.set("Root", root);
    doc.save(&file).unwrap();

    let parsed = parser::parse(&file, false)?;
    assert_eq!(parsed.pages.len(), 2);
    let links = &parsed.pages[0].links;

    // Unsafe javascript: URI must be rejected.
    assert!(
        !links.iter().any(|l| matches!(&l.target, pdf::LinkTarget::Uri(u) if u.contains("javascript"))),
        "unsafe URI scheme must be filtered out: {links:?}"
    );
    // Direct external URI
    assert!(
        links.iter().any(|l| matches!(&l.target, pdf::LinkTarget::Uri(u) if u == "https://example.org/paper")),
        "direct URI missing: {links:?}"
    );
    // Relative external URI resolved against /Catalog /URI /Base
    assert!(
        links.iter().any(|l| matches!(&l.target, pdf::LinkTarget::Uri(u) if u == "https://base.example.org/root/sub/doc.html")),
        "relative URI missing: {links:?}"
    );
    // Explicit /GoTo XYZ -> page 2, y ≈ 0.5
    let explicit = links.iter().find(|l| {
        matches!(&l.target, pdf::LinkTarget::Page { page: 2, y: Some(ny) } if (*ny - 0.5).abs() < 0.05)
    });
    assert!(explicit.is_some(), "explicit GoTo link missing: {links:?}");
    // Named /Dest -> page 2, y ≈ 0.25 (top=600 on 800pt page -> 1 - 600/800 = 0.25)
    let named = links.iter().find(|l| {
        matches!(&l.target, pdf::LinkTarget::Page { page: 2, y: Some(ny) } if (*ny - 0.25).abs() < 0.05)
    });
    assert!(named.is_some(), "named Dest link missing: {links:?}");
    // Plain-text fallback URL from content stream
    assert!(
        links.iter().any(|l| matches!(&l.target, pdf::LinkTarget::Uri(u) if u == "https://arxiv.org/abs/2401.00001")),
        "plain-text fallback URL missing: {links:?}"
    );
    // Hit test at center of direct URI (x=50..200/600 -> 0.208, y=(800-720)..(800-700)/800 -> 0.1125)
    let hit = parsed.pages[0].hit_link(125. / 600., 90. / 800.);
    assert_eq!(
        hit.map(|l| &l.target),
        Some(&pdf::LinkTarget::Uri("https://example.org/paper".into()))
    );

    // Save to PLL7 layout cache and verify lossless round-trip.
    let db = Database::open(&dir.join("library.db"))?;
    let (item, _) = db.create_or_get_paper_by_hash("links_test", "Links Paper", None)?;
    parsed.ingest(&db, item.id)?;
    parsed.save_layout(&db, item.id)?;
    let cached = pdf::Paper::load_cached(&db, item.id)?
        .expect("PLL7 layout cache should load cleanly");
    assert_eq!(cached.pages[0].links.len(), parsed.pages[0].links.len());
    for (orig, loaded) in parsed.pages[0].links.iter().zip(cached.pages[0].links.iter()) {
        match (&orig.target, &loaded.target) {
            (pdf::LinkTarget::Uri(a), pdf::LinkTarget::Uri(b)) => assert_eq!(a, b),
            (
                pdf::LinkTarget::Page { page: p1, y: y1 },
                pdf::LinkTarget::Page { page: p2, y: y2 },
            ) => {
                assert_eq!(p1, p2);
                match (y1, y2) {
                    (Some(a), Some(b)) => assert!((a - b).abs() < 1e-4, "{a} vs {b}"),
                    (None, None) => {}
                    _ => panic!("mismatched y: {y1:?} vs {y2:?}"),
                }
            }
            _ => panic!("mismatched target: {:?} vs {:?}", orig.target, loaded.target),
        }
        assert!((orig.bbox.x - loaded.bbox.x).abs() < 1e-4);
        assert!((orig.bbox.y - loaded.bbox.y).abs() < 1e-4);
        assert!((orig.bbox.w - loaded.bbox.w).abs() < 1e-4);
        assert!((orig.bbox.h - loaded.bbox.h).abs() < 1e-4);
    }
    Ok(())
}
