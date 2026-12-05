//! probe <lib> <op> <input> [output]
//!
//! One library, one operation, one file; one result line on stdout:
//!   OK <ms> <facts>   |   ERR <ms> <message>   |   PANIC <ms> <message>
//! A crash, an abort or a timeout prints nothing: the shell script that runs the probe records it.
//! Ops: read (parse and count), rt (read, then write the file again to <output>), sample (write a fixed sample to <output>).
//! The library call runs on a thread with a 2 MiB stack, the size of an azul worker thread.

use std::io::Cursor;

/// What a parsed document holds, counted without recursion: `text_words`, `text_chars` and how often each "type" appears.
fn json_stats(v: serde_json::Value) -> String {
    use std::collections::BTreeMap;
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut chars = 0usize;
    let mut words = 0usize;
    let mut stack: Vec<&serde_json::Value> = vec![&v];
    while let Some(x) = stack.pop() {
        match x {
            serde_json::Value::Object(m) => {
                if let Some(serde_json::Value::String(t)) = m.get("type") {
                    *kinds.entry(t.clone()).or_default() += 1;
                }
                if let Some(serde_json::Value::String(s)) = m.get("text") {
                    chars += s.chars().count();
                    words += s.split_whitespace().count();
                }
                stack.extend(m.values());
            }
            serde_json::Value::Array(a) => stack.extend(a.iter()),
            _ => {}
        }
    }
    let k: Vec<String> = kinds.iter().take(14).map(|(k, n)| format!("{k}={n}")).collect();
    let line = format!("text_words={words} text_chars={chars} types[{}]={}", kinds.len(), k.join(","));
    // dropping a very deep value would recurse: the process ends right after the line is printed
    std::mem::forget(v);
    line
}

fn clean(s: &str) -> String {
    s.replace(['\n', '\r', '\t'], " ").chars().take(220).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: probe <lib> <op> <input> [output]");
        std::process::exit(2);
    }
    let (lib, op, input) = (args[1].clone(), args[2].clone(), args[3].clone());
    let output = args.get(4).cloned();
    let bytes = std::fs::read(&input).unwrap_or_default();
    let started = std::time::Instant::now();
    let handle = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || run(&lib, &op, &input, &bytes, output.as_deref()))
        .expect("thread");
    let joined = handle.join();
    let ms = started.elapsed().as_millis();
    match joined {
        Ok(Ok(info)) => println!("OK\t{ms}\t{}", clean(&info)),
        Ok(Err(e)) => println!("ERR\t{ms}\t{}", clean(&e)),
        Err(p) => {
            let m = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_string()))
                .unwrap_or_default();
            println!("PANIC\t{ms}\t{}", clean(&m));
        }
    }
}

#[allow(unused_variables)]
fn run(lib: &str, op: &str, input: &str, bytes: &[u8], output: Option<&str>) -> Result<String, String> {
    let _ = Cursor::new(Vec::<u8>::new());
    match (lib, op) {
        #[cfg(feature = "silurus")]
        ("silurus_docx", "read") => silurus::docx(bytes),
        #[cfg(feature = "silurus")]
        ("silurus_xlsx", "read") => silurus::xlsx(bytes),
        #[cfg(feature = "silurus")]
        ("silurus_pptx", "read") => silurus::pptx(bytes),
        #[cfg(feature = "silurus")]
        ("silurus_docx" | "silurus_xlsx" | "silurus_pptx", "dump") => silurus::dump(lib, bytes, output),
        #[cfg(feature = "oxide")]
        ("oxide_docx", "read") => oxide::read(bytes, oxide::Kind::Docx, None),
        #[cfg(feature = "oxide")]
        ("oxide_xlsx", "read") => oxide::read(bytes, oxide::Kind::Xlsx, None),
        #[cfg(feature = "oxide")]
        ("oxide_pptx", "read") => oxide::read(bytes, oxide::Kind::Pptx, None),
        #[cfg(feature = "oxide")]
        ("oxide_docx", "rt") => oxide::read(bytes, oxide::Kind::Docx, output),
        #[cfg(feature = "oxide")]
        ("oxide_xlsx", "rt") => oxide::read(bytes, oxide::Kind::Xlsx, output),
        #[cfg(feature = "oxide")]
        ("oxide_pptx", "rt") => oxide::read(bytes, oxide::Kind::Pptx, output),
        #[cfg(feature = "oxide")]
        ("oxide_docx", "sample") => oxide::sample(oxide::Kind::Docx, output),
        #[cfg(feature = "oxide")]
        ("oxide_xlsx", "sample") => oxide::sample(oxide::Kind::Xlsx, output),
        #[cfg(feature = "oxide")]
        ("oxide_pptx", "sample") => oxide::sample(oxide::Kind::Pptx, output),
        #[cfg(feature = "oxide")]
        ("oxide_docx", "html") => oxide::html(bytes, output),
        #[cfg(feature = "oxide")]
        ("oxide_docx", "dump") => oxide::dump(bytes, oxide::Kind::Docx, output),
        #[cfg(feature = "oxide")]
        ("oxide_xlsx", "dump") => oxide::dump(bytes, oxide::Kind::Xlsx, output),
        #[cfg(feature = "oxide")]
        ("oxide_pptx", "dump") => oxide::dump(bytes, oxide::Kind::Pptx, output),
        #[cfg(feature = "calamine")]
        ("calamine_xlsx", "cmp") => calamine_probe::compare(input, output),
        #[cfg(feature = "docxrs")]
        ("docxrs_docx", "read") => docxrs::read(bytes, None),
        #[cfg(feature = "docxrs")]
        ("docxrs_docx", "rt") => docxrs::read(bytes, output),
        #[cfg(feature = "docxrs")]
        ("docxrs_docx", "sample") => docxrs::sample(output),
        #[cfg(feature = "docxrust")]
        ("docxrust_docx", "read") => docxrust::read(input, None),
        #[cfg(feature = "docxrust")]
        ("docxrust_docx", "rt") => docxrust::read(input, output),
        #[cfg(feature = "calamine")]
        ("calamine_xlsx", "read") => calamine_probe::read(bytes),
        #[cfg(feature = "xlsxwriter")]
        ("xlsxwriter_xlsx", "sample") => xlsxwriter::sample(output),
        #[cfg(feature = "umya")]
        ("umya_xlsx", "read") => umya::read(input, None),
        #[cfg(feature = "umya")]
        ("umya_xlsx", "rt") => umya::read(input, output),
        #[cfg(feature = "ironcalc")]
        ("ironcalc_xlsx", "read") => ironcalc_probe::read(bytes, None),
        #[cfg(feature = "ironcalc")]
        ("ironcalc_xlsx", "rt") => ironcalc_probe::read(bytes, output),
        #[cfg(feature = "ironcalc")]
        ("ironcalc_xlsx", "readfix") => {
            if let Err(refusal) = azoffice::xlsx::check_sheets(bytes) {
                return Err(format!("refused: {refusal}"));
            }
            match azoffice::xlsx::repair(bytes) {
                Some(fixed) => ironcalc_probe::read(&fixed, None).map(|s| format!("repaired {s}")),
                None => ironcalc_probe::read(bytes, None),
            }
        }
        #[cfg(feature = "ironcalc")]
        ("ironcalc_xlsx", "sample") => ironcalc_probe::sample(output),
        #[cfg(feature = "azoffice")]
        ("azoffice_docx", "read") => azoffice::docx_read::read(bytes, &azoffice::package::STANDARD)
            .map(|r| format!("blocks={} images={} lost={}", r.document.blocks.len(), r.document.images.len(), r.report.dropped.len()))
            .map_err(|refusal| format!("refused: {}", refusal.key())),
        #[cfg(feature = "azoffice")]
        ("azoffice_pptx", "read") => azoffice::pptx_read::read(bytes, &azoffice::package::STANDARD)
            .map(|r| format!("slides={} shapes={} images={} lost={}", r.deck.slides.len(), r.deck.slides.iter().map(|s| s.shapes.len()).sum::<usize>(), r.deck.images.len(), r.report.dropped.len()))
            .map_err(|refusal| format!("refused: {}", refusal.key())),
        #[cfg(feature = "ooxmlsdk")]
        ("ooxmlsdk_docx", "read" | "rt") => ooxmlsdk_probe::docx(input, output),
        #[cfg(feature = "ooxmlsdk")]
        ("ooxmlsdk_xlsx", "read" | "rt") => ooxmlsdk_probe::xlsx(input, output),
        #[cfg(feature = "ooxmlsdk")]
        ("ooxmlsdk_pptx", "read" | "rt") => ooxmlsdk_probe::pptx(input, output),
        #[cfg(feature = "betteroffice")]
        ("bo_docx", "read" | "rt") => bo::docx(bytes, output),
        #[cfg(feature = "betteroffice")]
        ("bo_xlsx", "read" | "rt") => bo::xlsx(bytes, output),
        #[cfg(feature = "betteroffice")]
        ("bo_pptx", "read" | "rt") => bo::pptx(bytes, output),
        #[cfg(feature = "bo_pptx_parse")]
        ("bo_pptx_parse", "read" | "rt") => bo_parse::pptx(bytes, output),
        #[cfg(feature = "pptxrs")]
        ("pptxrs_pptx", "sample") => pptxrs::sample(output),
        _ => Err(format!("unknown lib/op {lib}/{op}")),
    }
}

fn write_out(output: Option<&str>, bytes: &[u8]) -> Result<usize, String> {
    if let Some(path) = output {
        std::fs::write(path, bytes).map_err(|e| e.to_string())?;
    }
    Ok(bytes.len())
}

// ---- silurus: the viewer's parsers (read only) ----
#[cfg(feature = "silurus")]
mod silurus {
    pub fn docx(bytes: &[u8]) -> Result<String, String> {
        let model = docx_parser::parse_docx_model_native(bytes)?;
        let v = serde_json::to_value(&model).map_err(|e| e.to_string())?;
        let broken = v.get("parseError").and_then(|x| x.as_str()).map(str::to_string);
        if let Some(b) = broken {
            return Err(format!("parseError: {b}"));
        }
        Ok(super::json_stats(v))
    }

    pub fn xlsx(bytes: &[u8]) -> Result<String, String> {
        let wb = xlsx_parser::parse_workbook_model_native(bytes)?;
        let v = serde_json::to_value(&wb).map_err(|e| e.to_string())?;
        let names: Vec<String> = v
            .get("sheets")
            .and_then(|s| s.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.get("name").and_then(|n| n.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut rows = 0usize;
        let mut cells = 0usize;
        for (i, name) in names.iter().enumerate().take(30) {
            let sheet = xlsx_parser::parse_sheet_model_native(bytes, i as u32, name)?;
            let sv = serde_json::to_value(&sheet).map_err(|e| e.to_string())?;
            if let Some(r) = sv.get("rows").and_then(|r| r.as_array()) {
                rows += r.len();
                for row in r {
                    cells += row.get("cells").and_then(|c| c.as_array()).map_or(0, Vec::len);
                }
            }
        }
        Ok(format!("sheets={} rows={rows} cells={cells}", names.len()))
    }

    pub fn dump(lib: &str, bytes: &[u8], output: Option<&str>) -> Result<String, String> {
        let json = match lib {
            "silurus_docx" => serde_json::to_string_pretty(&docx_parser::parse_docx_model_native(bytes)?),
            "silurus_xlsx" => {
                let wb = xlsx_parser::parse_workbook_model_native(bytes)?;
                let first = xlsx_parser::parse_sheet_model_native(bytes, 0, "")?;
                serde_json::to_string_pretty(&(wb, first))
            }
            _ => serde_json::to_string_pretty(&pptx_parser::parse_pptx_model_native(bytes)?),
        }
        .map_err(|e| e.to_string())?;
        let n = super::write_out(output, json.as_bytes())?;
        Ok(format!("json_bytes={n}"))
    }

    pub fn pptx(bytes: &[u8]) -> Result<String, String> {
        let model = pptx_parser::parse_pptx_model_native(bytes)?;
        let v = serde_json::to_value(&model).map_err(|e| e.to_string())?;
        Ok(super::json_stats(v))
    }
}

// ---- office_oxide ----
#[cfg(feature = "oxide")]
mod oxide {
    use office_oxide::{create::create_from_ir_to_writer, format::DocumentFormat, ir::DocumentIR, Document};
    use std::io::Cursor;

    #[derive(Clone, Copy)]
    pub enum Kind {
        Docx,
        Xlsx,
        Pptx,
    }

    fn fmt(k: Kind) -> DocumentFormat {
        match k {
            Kind::Docx => DocumentFormat::Docx,
            Kind::Xlsx => DocumentFormat::Xlsx,
            Kind::Pptx => DocumentFormat::Pptx,
        }
    }

    pub fn read(bytes: &[u8], k: Kind, output: Option<&str>) -> Result<String, String> {
        let doc = Document::from_reader(Cursor::new(bytes.to_vec()), fmt(k)).map_err(|e| e.to_string())?;
        let words = doc.plain_text().split_whitespace().count();
        let damage = doc.damage().len();
        let ir = doc.to_ir();
        let mut wrote = String::new();
        if output.is_some() {
            let mut out = Cursor::new(Vec::new());
            create_from_ir_to_writer(&ir, fmt(k), &mut out).map_err(|e| format!("write: {e}"))?;
            let n = super::write_out(output, out.get_ref())?;
            wrote = format!(" wrote_bytes={n}");
        }
        let v = serde_json::to_value(&ir).map_err(|e| e.to_string())?;
        Ok(format!("plain_words={words} damage={damage} {}{wrote}", super::json_stats(v)))
    }

    pub fn html(bytes: &[u8], output: Option<&str>) -> Result<String, String> {
        let doc = Document::from_reader(Cursor::new(bytes.to_vec()), DocumentFormat::Docx).map_err(|e| e.to_string())?;
        let html = doc.to_html();
        let n = super::write_out(output, html.as_bytes())?;
        Ok(format!("html_bytes={n}"))
    }

    pub fn dump(bytes: &[u8], k: Kind, output: Option<&str>) -> Result<String, String> {
        let doc = Document::from_reader(Cursor::new(bytes.to_vec()), fmt(k)).map_err(|e| e.to_string())?;
        let json = serde_json::to_string_pretty(&doc.to_ir()).map_err(|e| e.to_string())?;
        let n = super::write_out(output, json.as_bytes())?;
        Ok(format!("json_bytes={n}"))
    }

    const MD: &str = "# Quarterly review\n\nA paragraph with **bold**, *italic*, ~~strike~~ and `code` text.\n\n## Lists\n\n- first item\n- second item\n\n1. one\n2. two\n\n| Region | Sales |\n| --- | --- |\n| North | 10 |\n| South | 20 |\n\nThe end.\n";

    pub fn sample(k: Kind, output: Option<&str>) -> Result<String, String> {
        let ir = DocumentIR::from_markdown(MD, fmt(k));
        let mut out = Cursor::new(Vec::new());
        create_from_ir_to_writer(&ir, fmt(k), &mut out).map_err(|e| e.to_string())?;
        let n = super::write_out(output, out.get_ref())?;
        Ok(format!("wrote_bytes={n}"))
    }
}

// ---- docx-rs ----
#[cfg(feature = "docxrs")]
mod docxrs {
    use docx_rs::*;
    use std::io::Cursor;

    pub fn read(bytes: &[u8], output: Option<&str>) -> Result<String, String> {
        let mut docx = read_docx(bytes).map_err(|e| format!("{e:?}"))?;
        let json = docx.json();
        let mut de = serde_json::Deserializer::from_str(&json);
        de.disable_recursion_limit();
        let v = <serde_json::Value as serde::Deserialize>::deserialize(&mut de).map_err(|e| e.to_string())?;
        let mut wrote = String::new();
        if output.is_some() {
            let mut out = Cursor::new(Vec::new());
            docx.build().pack(&mut out).map_err(|e| format!("write: {e:?}"))?;
            let n = super::write_out(output, out.get_ref())?;
            wrote = format!(" wrote_bytes={n}");
        }
        Ok(format!("{}{wrote}", super::json_stats(v)))
    }

    pub fn sample(output: Option<&str>) -> Result<String, String> {
        let mut docx = Docx::new()
            .add_style(Style::new("Heading1", StyleType::Paragraph).name("Heading 1").bold().size(36))
            .add_paragraph(Paragraph::new().style("Heading1").add_run(Run::new().add_text("Quarterly review")))
            .add_paragraph(
                Paragraph::new()
                    .add_run(Run::new().add_text("A paragraph with "))
                    .add_run(Run::new().add_text("bold").bold())
                    .add_run(Run::new().add_text(", "))
                    .add_run(Run::new().add_text("italic").italic())
                    .add_run(Run::new().add_text(" and "))
                    .add_run(Run::new().add_text("strike").strike())
                    .add_run(Run::new().add_text(" text.")),
            )
            .add_table(Table::new(vec![
                TableRow::new(vec![
                    TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text("Region"))),
                    TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text("Sales"))),
                ]),
                TableRow::new(vec![
                    TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text("North"))),
                    TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text("10"))),
                ]),
            ]))
            .add_paragraph(Paragraph::new().add_run(Run::new().add_text("The end.")));
        let mut out = Cursor::new(Vec::new());
        docx.build().pack(&mut out).map_err(|e| format!("{e:?}"))?;
        let n = super::write_out(output, out.get_ref())?;
        Ok(format!("wrote_bytes={n}"))
    }
}

// ---- docx-rust ----
#[cfg(feature = "docxrust")]
mod docxrust {
    use docx_rust::DocxFile;

    pub fn read(input: &str, output: Option<&str>) -> Result<String, String> {
        let file = DocxFile::from_file(input).map_err(|e| format!("{e:?}"))?;
        let mut docx = file.parse().map_err(|e| format!("{e:?}"))?;
        let blocks = docx.document.body.content.len();
        let mut wrote = String::new();
        if let Some(path) = output {
            docx.write_file(path).map_err(|e| format!("write: {e:?}"))?;
            wrote = " wrote=yes".to_string();
        }
        Ok(format!("body_blocks={blocks}{wrote}"))
    }
}

// ---- calamine (read only) ----
#[cfg(feature = "calamine")]
mod calamine_probe {
    use calamine::{open_workbook_auto_from_rs, Data, Reader};
    use std::io::Cursor;

    pub fn read(bytes: &[u8]) -> Result<String, String> {
        let mut wb = open_workbook_auto_from_rs(Cursor::new(bytes.to_vec())).map_err(|e| e.to_string())?;
        let names = wb.sheet_names();
        let mut cells = 0usize;
        let mut formulas = 0usize;
        for n in &names {
            let r = wb.worksheet_range(n).map_err(|e| e.to_string())?;
            cells += r.rows().flatten().filter(|c| !matches!(c, Data::Empty)).count();
            if let Ok(f) = wb.worksheet_formula(n) {
                formulas += f.rows().flatten().filter(|c| !c.is_empty()).count();
            }
        }
        Ok(format!("sheets={} cells={cells} formulas={formulas}", names.len()))
    }

    /// Reads two workbooks and says how many cells of the first have the same value in the second.
    pub fn compare(a: &str, b: Option<&str>) -> Result<String, String> {
        let b = b.ok_or("no second file")?;
        let mut wa: calamine::Xlsx<_> = calamine::open_workbook(a).map_err(|e| format!("a: {e}"))?;
        let mut wb: calamine::Xlsx<_> = calamine::open_workbook(b).map_err(|e| format!("b: {e}"))?;
        let (mut total, mut same, mut formulas_a, mut formulas_b) = (0usize, 0usize, 0usize, 0usize);
        for name in wa.sheet_names() {
            let ra = wa.worksheet_range(&name).map_err(|e| e.to_string())?;
            let rb = wb.worksheet_range(&name).ok();
            for (row, col, cell) in ra.cells() {
                if matches!(cell, Data::Empty) {
                    continue;
                }
                total += 1;
                let other = rb.as_ref().and_then(|r| r.get_value((row as u32, col as u32)));
                let eq = match (cell, other) {
                    (Data::Float(x), Some(Data::Float(y))) => (x - y).abs() <= 1e-9 * x.abs().max(1.0),
                    (Data::Float(x), Some(Data::Int(y))) => (x - *y as f64).abs() < 1e-9,
                    (Data::Int(x), Some(Data::Float(y))) => (*x as f64 - y).abs() < 1e-9,
                    (x, Some(y)) => x == y,
                    (_, None) => false,
                };
                same += usize::from(eq);
            }
            formulas_a += wa.worksheet_formula(&name).map(|f| f.rows().flatten().filter(|c| !c.is_empty()).count()).unwrap_or(0);
            formulas_b += wb.worksheet_formula(&name).map(|f| f.rows().flatten().filter(|c| !c.is_empty()).count()).unwrap_or(0);
        }
        Ok(format!("cells={total} same={same} formulas_a={formulas_a} formulas_b={formulas_b}"))
    }
}

// ---- rust_xlsxwriter (write only) ----
#[cfg(feature = "xlsxwriter")]
mod xlsxwriter {
    use rust_xlsxwriter::{Format, Workbook};

    pub fn sample(output: Option<&str>) -> Result<String, String> {
        let mut wb = Workbook::new();
        let bold = Format::new().set_bold();
        let money = Format::new().set_num_format("#,##0.00");
        let ws = wb.add_worksheet();
        ws.set_name("Budget").map_err(|e| e.to_string())?;
        ws.write_string_with_format(0, 0, "Region", &bold).map_err(|e| e.to_string())?;
        ws.write_string_with_format(0, 1, "Sales", &bold).map_err(|e| e.to_string())?;
        ws.write_string(1, 0, "North").map_err(|e| e.to_string())?;
        ws.write_number_with_format(1, 1, 1234.5, &money).map_err(|e| e.to_string())?;
        ws.write_string(2, 0, "South").map_err(|e| e.to_string())?;
        ws.write_number_with_format(2, 1, 20.0, &money).map_err(|e| e.to_string())?;
        ws.write_string(3, 0, "Total").map_err(|e| e.to_string())?;
        ws.write_formula(3, 1, "=SUM(B2:B3)").map_err(|e| e.to_string())?;
        ws.set_column_width(0, 20).map_err(|e| e.to_string())?;
        let bytes = wb.save_to_buffer().map_err(|e| e.to_string())?;
        let n = super::write_out(output, &bytes)?;
        Ok(format!("wrote_bytes={n}"))
    }
}

// ---- umya-spreadsheet ----
#[cfg(feature = "umya")]
mod umya {
    pub fn read(input: &str, output: Option<&str>) -> Result<String, String> {
        let book = umya_spreadsheet::reader::xlsx::read(std::path::Path::new(input)).map_err(|e| format!("{e:?}"))?;
        let sheets = book.get_sheet_count();
        let mut cells = 0usize;
        for i in 0..sheets {
            if let Ok(ws) = book.get_sheet(&i) {
                let (c, r) = ws.get_highest_column_and_row();
                cells += (c as usize) * (r as usize);
            }
        }
        let mut wrote = String::new();
        if let Some(path) = output {
            umya_spreadsheet::writer::xlsx::write(&book, std::path::Path::new(path)).map_err(|e| format!("write: {e:?}"))?;
            wrote = " wrote=yes".to_string();
        }
        Ok(format!("sheets={sheets} used_area={cells}{wrote}"))
    }
}

// ---- IronCalc (what AzSheets uses today) ----
#[cfg(feature = "ironcalc")]
mod ironcalc_probe {
    use ironcalc::base::Model;
    use std::io::Cursor;

    pub fn read(bytes: &[u8], output: Option<&str>) -> Result<String, String> {
        let wb = ironcalc::import::load_from_xlsx_bytes(bytes, "probe", "en", "UTC").map_err(|e| e.to_string())?;
        let mut model = Model::from_workbook(wb, "en").map_err(|e| e.to_string())?;
        model.evaluate();
        let sheets = model.workbook.worksheets.len();
        let cells = 0usize;
        let mut wrote = String::new();
        if output.is_some() {
            let out = ironcalc::export::save_xlsx_to_writer(&model, Cursor::new(Vec::new())).map_err(|e| format!("write: {e}"))?;
            let n = super::write_out(output, out.get_ref())?;
            wrote = format!(" wrote_bytes={n}");
        }
        Ok(format!("sheets={sheets} cells={cells}{wrote}"))
    }

    pub fn sample(output: Option<&str>) -> Result<String, String> {
        let mut model = Model::new_empty("Budget", "en", "UTC", "en").map_err(|e| e.to_string())?;
        model.set_user_input(0, 1, 1, "Region".to_string()).map_err(|e| e.to_string())?;
        model.set_user_input(0, 1, 2, "Sales".to_string()).map_err(|e| e.to_string())?;
        model.set_user_input(0, 2, 1, "North".to_string()).map_err(|e| e.to_string())?;
        model.set_user_input(0, 2, 2, "1234.5".to_string()).map_err(|e| e.to_string())?;
        model.set_user_input(0, 3, 1, "South".to_string()).map_err(|e| e.to_string())?;
        model.set_user_input(0, 3, 2, "20".to_string()).map_err(|e| e.to_string())?;
        model.set_user_input(0, 4, 1, "Total".to_string()).map_err(|e| e.to_string())?;
        model.set_user_input(0, 4, 2, "=SUM(B2:B3)".to_string()).map_err(|e| e.to_string())?;
        model.evaluate();
        let out = ironcalc::export::save_xlsx_to_writer(&model, Cursor::new(Vec::new())).map_err(|e| e.to_string())?;
        let n = super::write_out(output, out.get_ref())?;
        Ok(format!("wrote_bytes={n}"))
    }
}

// ---- ooxmlsdk: typed parts, open and save again ----
#[cfg(feature = "ooxmlsdk")]
mod ooxmlsdk_probe {
    use ooxmlsdk::parts::{
        presentation_document::PresentationDocument, spreadsheet_document::SpreadsheetDocument,
        wordprocessing_document::WordprocessingDocument,
    };

    pub fn docx(input: &str, output: Option<&str>) -> Result<String, String> {
        let d = WordprocessingDocument::new_from_file(input).map_err(|e| format!("{e:?}"))?;
        if let Some(p) = output {
            d.save_as_file(p).map_err(|e| format!("write: {e:?}"))?;
        }
        Ok("opened".to_string())
    }

    pub fn xlsx(input: &str, output: Option<&str>) -> Result<String, String> {
        let d = SpreadsheetDocument::new_from_file(input).map_err(|e| format!("{e:?}"))?;
        if let Some(p) = output {
            d.save_as_file(p).map_err(|e| format!("write: {e:?}"))?;
        }
        Ok("opened".to_string())
    }

    pub fn pptx(input: &str, output: Option<&str>) -> Result<String, String> {
        let d = PresentationDocument::new_from_file(input).map_err(|e| format!("{e:?}"))?;
        if let Some(p) = output {
            d.save_as_file(p).map_err(|e| format!("write: {e:?}"))?;
        }
        Ok("opened".to_string())
    }
}

// ---- betteroffice facades ----
#[cfg(feature = "betteroffice")]
mod bo {
    pub fn docx(bytes: &[u8], output: Option<&str>) -> Result<String, String> {
        let document = betteroffice_docx::Document::open(bytes).map_err(|e| format!("{e:?}"))?;
        let paragraphs = document.paragraphs().len();
        let mut wrote = String::new();
        if output.is_some() {
            let saved = document.save().map_err(|e| format!("write: {e:?}"))?;
            let n = super::write_out(output, &saved)?;
            wrote = format!(" wrote_bytes={n}");
        }
        Ok(format!("paragraphs={paragraphs}{wrote}"))
    }

    pub fn xlsx(bytes: &[u8], output: Option<&str>) -> Result<String, String> {
        let workbook = betteroffice_xlsx::Workbook::open_recalculated(bytes, betteroffice_xlsx::CalculationOptions::default())
            .map_err(|e| format!("{e:?}"))?;
        let mut wrote = String::new();
        if output.is_some() {
            let saved = workbook.save().map_err(|e| format!("write: {e:?}"))?;
            let n = super::write_out(output, &saved)?;
            wrote = format!(" wrote_bytes={n}");
        }
        Ok(format!("opened{wrote}"))
    }

    pub fn pptx(bytes: &[u8], output: Option<&str>) -> Result<String, String> {
        let presentation = betteroffice_pptx::Presentation::open(bytes).map_err(|e| format!("{e:?}"))?;
        let slides = presentation.snapshot().map_err(|e| format!("{e:?}"))?.slides.len();
        let mut wrote = String::new();
        if output.is_some() {
            let saved = presentation.save().map_err(|e| format!("write: {e:?}"))?;
            let n = super::write_out(output, &saved)?;
            wrote = format!(" wrote_bytes={n}");
        }
        Ok(format!("slides={slides}{wrote}"))
    }
}

#[cfg(feature = "bo_pptx_parse")]
mod bo_parse {
    pub fn pptx(bytes: &[u8], output: Option<&str>) -> Result<String, String> {
        let model = betteroffice_pptx_parse::parse_pptx(bytes).map_err(|e| format!("{e:?}"))?;
        let mut wrote = String::new();
        if output.is_some() {
            let out = betteroffice_pptx_parse::write_pptx(&model).map_err(|e| format!("write: {e:?}"))?;
            let n = super::write_out(output, &out)?;
            wrote = format!(" wrote_bytes={n}");
        }
        Ok(format!("parsed{wrote}"))
    }
}

// ---- ppt-rs (write) ----
#[cfg(feature = "pptxrs")]
mod pptxrs {
    use ppt_rs::{api::Presentation, generator::SlideContent};

    pub fn sample(output: Option<&str>) -> Result<String, String> {
        let pres = Presentation::with_title("Quarterly review")
            .add_slide(SlideContent::new("Quarterly review").add_bullet("Sales grew").add_bullet("Costs fell"))
            .add_slide(SlideContent::new("Next steps").add_bullet("Hire").add_bullet("Ship"));
        if let Some(p) = output {
            pres.save(p).map_err(|e| format!("{e:?}"))?;
        }
        Ok("wrote".to_string())
    }
}
