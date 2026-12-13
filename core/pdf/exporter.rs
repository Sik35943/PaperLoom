use super::*;
use crate::translate::delta::Delta;
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use std::collections::BTreeMap;
use std::fmt::Write;

// Use a single immutable Form XObject per page. Its resources must be a
// snapshot from before adding the form itself, avoiding a reference cycle.
fn source_form(
    doc: &mut Document,
    id: ObjectId,
    resources: &mut Dictionary,
    bounds: [f32; 4],
) -> Result<String, String> {
    let stream = doc.get_page_content_with_limit(id, 64 << 20).map_err(err)?;
    let bbox = bounds.into_iter().map(Object::from).collect::<Vec<_>>();
    let form = doc.add_object(Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Form","FormType"=>1,"BBox"=>bbox,
            "Resources"=>resources.clone()
        },
        stream,
    ));
    let mut objects = resources
        .get_deref(b"XObject", doc)
        .and_then(Object::as_dict)
        .cloned()
        .unwrap_or_default();
    let mut name = String::from("PLSource");
    while objects.has(name.as_bytes()) {
        name.push('X');
    }
    objects.set(name.as_bytes(), form);
    resources.set("XObject", objects);
    Ok(name)
}

fn overflow_note(
    doc: &mut Document,
    id: ObjectId,
    block: &Delta,
    x: f32,
    y: f32,
) -> Result<(), String> {
    let mut annots = doc
        .get_dictionary(id)
        .map_err(err)?
        .get_deref(b"Annots", doc)
        .and_then(Object::as_array)
        .cloned()
        .unwrap_or_default();
    let note = doc.add_object(dictionary! {
        "Type"=>"Annot","Subtype"=>"Text","Name"=>"Comment","Open"=>false,
        "Rect"=>vec![x.into(),(y-12.).into(),(x+12.).into(),y.into()],
        "T"=>lopdf::text_string("PaperLoom 译文"), "Contents"=>lopdf::text_string(&block.zh)
    });
    annots.push(Object::Reference(note));
    doc.get_dictionary_mut(id)
        .map_err(err)?
        .set("Annots", annots);
    Ok(())
}

fn font(doc: &mut Document, blocks: &[Delta]) -> Result<(ObjectId, BTreeMap<char, u16>), String> {
    let data = crate::translate::delta::system_font_data()
        .ok_or_else(|| "找不到可嵌入的中文系统字体".to_owned())?;
    let face = ttf_parser::Face::parse(&data, 0).map_err(err)?;
    let upem = face.units_per_em().max(1) as f32;
    let mut glyphs = subsetter::GlyphRemapper::new();
    let mut map = BTreeMap::new();
    let mut orig_gids = BTreeMap::new();
    for ch in blocks
        .iter()
        .flat_map(|b| b.zh.chars())
        .filter(|c| !c.is_control())
    {
        let gid = face
            .glyph_index(ch)
            .or_else(|| face.glyph_index('□'))
            .ok_or_else(|| format!("缺少字形 {ch}"))?;
        let new_id = glyphs.remap(gid.0);
        map.insert(ch, new_id);
        orig_gids.insert(new_id, gid);
    }
    let subset =
        subsetter::subset(&data, 0, &glyphs).map_err(|e| format!("字体子集化失败 {e:?}"))?;
    let mut cmap=String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /PLUnicode def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
    let mut widths = vec![];
    let entries = map.iter().collect::<Vec<_>>();
    for chunk in entries.chunks(100) {
        writeln!(cmap, "{} beginbfchar", chunk.len()).unwrap();
        for &(c, id) in chunk {
            let encoded = c
                .encode_utf16(&mut [0u16; 2])
                .iter()
                .map(|x| format!("{x:04X}"))
                .collect::<String>();
            writeln!(cmap, "<{id:04X}> <{encoded}>").unwrap();
            if let Some(&orig) = orig_gids.get(id) {
                if let Some(adv) = face.glyph_hor_advance(orig) {
                    let w1000 = ((adv as f32 / upem) * 1000.).round() as i64;
                    if w1000 != 1000 {
                        widths.push(Object::Integer(*id as i64));
                        widths.push(Object::Array(vec![w1000.into()]));
                    }
                }
            }
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend end\n");
    let unicode = doc.add_object(Stream::new(dictionary! {}, cmap.into_bytes()));
    let stream = doc.add_object(Stream::new(
        dictionary! {"Length1"=>subset.len() as i64},
        subset,
    ));
    let name = "PLOOMA+PaperLoom";
    let desc=doc.add_object(dictionary!{"Type"=>"FontDescriptor","FontName"=>name,"Flags"=>4,"FontBBox"=>vec![(-200).into(),(-300).into(),1200.into(),1100.into()],"Ascent"=>900,"Descent"=>-200,"ItalicAngle"=>0,"CapHeight"=>700,"StemV"=>80,"FontFile2"=>stream});
    let cid=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"CIDFontType2","BaseFont"=>name,"FontDescriptor"=>desc,"DW"=>1000,"W"=>widths,"CIDToGIDMap"=>"Identity","CIDSystemInfo"=>dictionary!{"Registry"=>Object::string_literal("Adobe"),"Ordering"=>Object::string_literal("Identity"),"Supplement"=>0}});
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type0","BaseFont"=>name,"Encoding"=>"Identity-H","DescendantFonts"=>vec![Object::Reference(cid)],"ToUnicode"=>unicode});
    Ok((font, map))
}

pub fn synthesize_translated_pdf(
    original: &Path,
    blocks: &[Delta],
    dest: &Path,
) -> Result<(), String> {
    if blocks.is_empty() {
        return Err("尚无可导出的译文".into());
    }
    if dest.exists() && dest.canonicalize().map_err(err)? == original.canonicalize().map_err(err)? {
        return Err("请另存译文，保留原始文献".into());
    }
    let mut doc = load(original)?;
    let original_max = doc.max_id;
    let (font, glyphs) = font(&mut doc, blocks)?;
    for (no, id) in doc.get_pages() {
        let mut items = blocks
            .iter()
            .filter(|b| b.page == no && !b.zh.is_empty())
            .peekable();
        if items.peek().is_none() {
            continue;
        }
        let [left, bottom, right, top] = parser::bounds(&doc, id);
        let w = right - left;
        let h = top - bottom;
        let mut resources = parser::inherited(&doc, id, b"Resources")
            .and_then(|o| o.as_dict().ok())
            .cloned()
            .unwrap_or_default();
        let need_form = items
            .clone()
            .any(|b| b.flow.as_ref().is_some_and(|f| !f.math.is_empty()));
        let form = if need_form {
            source_form(&mut doc, id, &mut resources, [left, bottom, right, top])?
        } else {
            String::new()
        };
        let mut fonts = resources
            .get_deref(b"Font", &doc)
            .and_then(Object::as_dict)
            .cloned()
            .unwrap_or_else(|_| Dictionary::new());
        let mut font_name = String::from("PLSubset");
        while fonts.has(font_name.as_bytes()) {
            font_name.push('X');
        }
        fonts.set(font_name.as_bytes(), font);
        resources.set("Font", fonts);
        doc.get_dictionary_mut(id)
            .map_err(err)?
            .set("Resources", resources);
        // Source graphics state (CTM, clipping, text rendering mode) must
        // never leak into the overlay, even in PDFs without a trailing Q.
        let guard = doc.add_object(Stream::new(dictionary! {}, b"q\n".to_vec()));
        let mut contents = vec![Object::Reference(guard)];
        contents.extend(doc.get_page_contents(id).into_iter().map(Object::Reference));
        doc.get_dictionary_mut(id)
            .map_err(err)?
            .set("Contents", contents);
        let mut masks = String::from("\nQ\nq\n");
        let mut last_bg: Option<[u8; 3]> = None;
        let mut text = String::from("0 g\n");
        for block in items {
            let r = block.rect.clip();
            if r.w <= 0. || r.h <= 0. {
                continue;
            }
            let layout = block.typeset(w, h);
            if layout.overflow {
                overflow_note(
                    &mut doc,
                    id,
                    block,
                    (left + r.x * w - 14.).max(left),
                    top - r.y * h,
                )?;
                continue;
            }
            let bg = block.bg.unwrap_or([255, 255, 255]);
            if last_bg != Some(bg) {
                if bg == [255, 255, 255] {
                    masks.push_str("1 g\n");
                } else {
                    writeln!(
                        masks,
                        "{:.3} {:.3} {:.3} rg",
                        bg[0] as f32 / 255.,
                        bg[1] as f32 / 255.,
                        bg[2] as f32 / 255.
                    )
                    .unwrap();
                }
                last_bg = Some(bg);
            }
            let x = left + w * r.x;
            let y = top - h * r.y;
            writeln!(
                masks,
                "{x:.3} {:.3} {:.3} {:.3} re f",
                y - h * r.h,
                w * r.w,
                h * r.h
            )
            .unwrap();
            let size = layout.size;
            let heading = block.flow.as_ref().is_some_and(|f| f.heading);
            for run in layout.runs {
                let target = run.rect;
                let x = left + target.x * w;
                if let Some(src) = run.source {
                    if src.w <= 0. || src.h <= 0. {
                        continue;
                    }
                    let y = top - target.bottom() * h;
                    let scale = target.w / src.w;
                    let dx = x - scale * (left + src.x * w);
                    let dy = y - scale * (top - src.bottom() * h);
                    writeln!(text,"q {x:.4} {y:.4} {:.4} {:.4} re W n {scale:.6} 0 0 {scale:.6} {dx:.5} {dy:.5} cm /{form} Do Q",target.w*w,target.h*h).unwrap();
                    continue;
                }
                let line = &block.zh[run.range];
                let ty = top - run.baseline * h;
                if heading {
                    write!(text, "q 0 G {:.3} w 1 J 1 j ", size * 0.027).unwrap();
                }
                write!(
                    text,
                    "BT /{font_name} {size:.3} Tf {} Tr 1 0 0 1 {x:.3} {ty:.3} Tm <",
                    if heading { 2 } else { 0 }
                )
                .unwrap();
                for ch in line.chars() {
                    if let Some(code) = glyphs.get(&ch) {
                        write!(text, "{code:04X}").unwrap();
                    }
                }
                text.push_str(if heading { "> Tj ET Q\n" } else { "> Tj ET\n" });
            }
        }
        masks.push_str(&text);
        masks.push_str("Q\n");
        doc.add_page_contents(id, masks.into_bytes()).map_err(err)?;
    }
    // Existing image streams are usually already compressed. Avoid traversing
    // or recompressing them when only small overlay streams were added.
    for (_, obj) in doc.objects.range_mut((original_max + 1, 0)..) {
        if let Ok(stream) = obj.as_stream_mut() {
            stream.compress().map_err(err)?;
        }
    }
    let dir = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    {
        use std::io::{BufWriter, Write};
        let mut writer = BufWriter::with_capacity(256 * 1024, &mut temp);
        doc.save_to(&mut writer).map_err(err)?;
        writer.flush().map_err(err)?;
    }
    temp.persist(dest).map_err(err)?;
    Ok(())
}
