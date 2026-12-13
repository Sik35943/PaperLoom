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
