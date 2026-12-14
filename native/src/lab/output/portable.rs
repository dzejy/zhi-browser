//! Offline paper and spreadsheet projections of the same approved blocks.
//! No external links, active content, cell formulas or configurable paths.
use super::render::Block;
use std::fmt::Write;
const MAX: usize = 8 * 1024 * 1024;
const LIMIT: &str = "报告超过 8 MiB，请分项导出";

fn clean(c: char) -> char {
    match c {
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffe}' | '\u{ffff}' => '�',
        '\t' => ' ',
        _ if c.is_control() => '�',
        _ => c,
    }
}
fn check(blocks: &[Block<'_>]) -> Result<(), String> {
    if blocks
        .iter()
        .map(|b| b.heading.len() + b.meta.len() + b.text.len())
        .sum::<usize>()
        > MAX
    {
        return Err(LIMIT.into());
    }
    Ok(())
}

// All PDF syntax is fixed. User text only appears as hex CID strings.
pub fn pdf(blocks: &[Block<'_>]) -> Result<Vec<u8>, String> {
    check(blocks)?;
    let mut pages = Vec::new();
    let mut total = 0;
    let mut page = String::new();
    let mut y = 0;
    for b in blocks {
        for (v, size, color) in [
            (b.heading, 14, "0.08 0.28 0.47"),
            (b.meta.as_str(), 9, "0.25 0.33 0.4"),
            (b.text, 10, "0.08 0.12 0.16"),
        ] {
            if v.is_empty() {
                continue;
            }
            for raw in v.lines() {
                let mut chars = raw.chars().peekable();
                loop {
                    if y < 66 {
                        if !page.is_empty() {
                            pages.push(std::mem::take(&mut page));
                        }
                        let _ = writeln!(
                            page,
                            "0.15 0.4 0.58 RG 44 793 m 551 793 l S BT /F 10 Tf 44 805 Td <667A6D4F89C85668> Tj ET BT /F 9 Tf 516 38 Td <{}> Tj ET",
                            (pages.len() + 1)
                                .to_string()
                                .chars()
                                .map(|c| format!("{:04X}", c as u32))
                                .collect::<String>()
                        );
                        y = 764;
                    }
                    let before = page.len();
                    let _ = write!(page, "BT /F {size} Tf {color} rg 46 {y} Td <");
                    for c in chars.by_ref().take(490 / size).map(clean) {
                        if c as u32 > 0xffff {
                            return Err(
                                "PDF 字体无法完整表示补充字符，请改用 Excel、HTML 或 Markdown"
                                    .into(),
                            );
                        }
                        let _ = write!(page, "{:04X}", c as u32);
                    }
                    page.push_str("> Tj ET\n");
                    total += page.len() - before;
                    if total > MAX {
                        return Err(LIMIT.into());
                    }
                    y -= size as i32 + 7;
                    if chars.peek().is_none() {
                        break;
                    }
                }
            }
            y -= 4;
        }
        y -= 9;
    }
    if !page.is_empty() {
        pages.push(page)
    }
    if pages.is_empty() {
        return Err("没有可导出的文字".into());
    }
    let mut objects=vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Count {} /Kids [{}] >>",pages.len(),(0..pages.len()).map(|n|format!("{} 0 R ",6+n*2)).collect::<String>()),
        "<< /Type /Font /Subtype /Type0 /BaseFont /STSong-Light /Encoding /UniGB-UCS2-H /DescendantFonts [4 0 R] >>".into(),
        "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /STSong-Light /CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 4 >> /FontDescriptor 5 0 R /DW 1000 >>".into(),
        "<< /Type /FontDescriptor /FontName /STSong-Light /Flags 6 /FontBBox [-25 -254 1000 880] /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 700 /StemV 80 >>".into(),
    ];
    for page in pages {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F 3 0 R >> >> /Contents {} 0 R >>",objects.len()+2));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{}endstream",
            page.len(),
            page
        ));
    }
    let mut out = String::from("%PDF-1.5\n");
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, obj) in objects.iter().enumerate() {
        let _ = writeln!(xref, "{:010} 00000 n ", out.len());
        let _ = writeln!(out, "{} 0 obj\n{obj}\nendobj", i + 1);
    }
    let pos = out.len();
    let _ = writeln!(
        out,
        "{xref}trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{pos}\n%%EOF",
        objects.len() + 1
    );
    if out.len() > MAX {
        return Err(LIMIT.into());
    }
    Ok(out.into_bytes())
}

// Bounded, stored ZIP entries with fixed ASCII names and reproducible dates.
fn archive(parts: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    let mut index = Vec::new();
    for &(name, content) in parts {
        let start = data.len() as u32;
        let len = content.len() as u32;
        let crc = crc32fast::hash(content.as_bytes());
        data.extend(0x04034b50u32.to_le_bytes());
        index.extend(0x02014b50u32.to_le_bytes());
        index.extend(20u16.to_le_bytes());
        for dst in [&mut data, &mut index] {
            for n in [20u16, 0, 0, 0, 33] {
                dst.extend(n.to_le_bytes())
            }
            for n in [crc, len, len] {
                dst.extend(n.to_le_bytes())
            }
            dst.extend((name.len() as u16).to_le_bytes());
            dst.extend(0u16.to_le_bytes());
        }
        index.extend([0; 10]);
        index.extend(start.to_le_bytes());
        index.extend(name.as_bytes());
        data.extend(name.as_bytes());
        data.extend(content.as_bytes());
    }
    let offset = data.len() as u32;
    data.extend(&index);
    data.extend(0x06054b50u32.to_le_bytes());
    data.extend([0; 4]);
    for _ in 0..2 {
        data.extend((parts.len() as u16).to_le_bytes())
    }
    data.extend((index.len() as u32).to_le_bytes());
    data.extend(offset.to_le_bytes());
    data.extend([0; 2]);
    if data.len() > MAX {
        return Err(LIMIT.into());
    }
    Ok(data)
}
fn xml_cell(s: &mut String, key: char, n: usize, v: &str) {
    let _ = write!(
        s,
        "<c r=\"{key}{n}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">"
    );
    for c in v.chars().map(clean) {
        match c {
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '&' => s.push_str("&amp;"),
            _ => s.push(c),
        }
    }
    s.push_str("</t></is></c>");
}
pub fn xlsx(blocks: &[Block<'_>]) -> Result<Vec<u8>, String> {
    check(blocks)?;
    let mut sheet = String::from(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols><col min="1" max="2" width="20" customWidth="1"/><col min="3" max="3" width="106" customWidth="1"/></cols><sheetData><row r="1">"#,
    );
    for (k, title) in [('A', "序号"), ('B', "研究分项"), ('C', "核对信息与内容")] {
        xml_cell(&mut sheet, k, 1, title);
    }
    sheet.push_str("</row>");
    let mut n = 1;
    for (i, b) in blocks.iter().enumerate() {
        for (label, text) in [("说明", b.meta.as_str()), (b.heading, b.text)] {
            for line in text.lines() {
                let mut it = line.chars().peekable();
                loop {
                    n += 1;
                    let _ = write!(sheet, "<row r=\"{n}\">");
                    xml_cell(&mut sheet, 'A', n, &(i + 1).to_string());
                    xml_cell(&mut sheet, 'B', n, label);
                    xml_cell(
                        &mut sheet,
                        'C',
                        n,
                        &it.by_ref().take(48).collect::<String>(),
                    );
                    sheet.push_str("</row>");
                    if sheet.len() > MAX {
                        return Err(LIMIT.into());
                    }
                    if it.peek().is_none() {
                        break;
                    }
                }
            }
        }
    }
    let _ = write!(
        sheet,
        "</sheetData><autoFilter ref=\"A1:C{n}\"/></worksheet>"
    );
    archive(&[
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="研究报告" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
        ("xl/worksheets/sheet1.xml", &sheet),
    ])
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeatable_literal_exports() {
        let text = "=1+1 <tag> & 资料\n".repeat(95);
        let parts = [Block {
            heading: "本轮问题",
            meta: "来源".into(),
            text: &text,
        }];
        let a = pdf(&parts).unwrap();
        let b = xlsx(&parts).unwrap();
        assert_eq!(a, pdf(&parts).unwrap());
        assert_eq!(b, xlsx(&parts).unwrap());
        assert!(a.starts_with(b"%PDF"));
        assert!(b.starts_with(b"PK"));
        assert!(!b.windows(3).any(|k| k == b"<f>"));
        assert!(b.windows(4).any(|k| k == b"&lt;"));
    }
}
