//! make_samples <dir>: three fictional, tasteful sample files for the apps' scenes (AzWriter, AzSheets, AzShow): a review of a made-up coffee roaster.
//! The Word and PowerPoint files are written by azul-office-core's own writers, the workbook by rust_xlsxwriter (AzSheets reads it with IronCalc).

use azoffice::{
    docx::{self, Align, Block, Document, Image, ImageFormat, Kind, Run, Table},
    pptx::{self, Deck, Paragraph, Preset, Role, Shape, ShapeKind, Slide, TextBody, VAlign},
};
use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook};

/// A PNG of `w` x `h` pixels, painted by `paint(x, y) -> [r, g, b]`, in stored deflate blocks (no compressor needed).
fn png(w: u32, h: u32, paint: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    fn crc(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            raw.extend_from_slice(&paint(x, y));
        }
    }
    let mut z = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    while let Some(b) = blocks.next() {
        z.push(u8::from(blocks.peek().is_none()));
        z.extend_from_slice(&(b.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(b.len() as u16)).to_le_bytes());
        z.extend_from_slice(b);
    }
    let (mut a, mut s) = (1u32, 0u32);
    for &b in &raw {
        a = (a + u32::from(b)) % 65_521;
        s = (s + a) % 65_521;
    }
    z.extend_from_slice(&((s << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A warm banner: roasted brown to cream, with a few bean-like dots.
fn banner() -> Vec<u8> {
    png(640, 120, |x, y| {
        let t = f64::from(x) / 640.0;
        let mut c = [
            (74.0 + 160.0 * t) as u8,
            (46.0 + 150.0 * t) as u8,
            (28.0 + 120.0 * t) as u8,
        ];
        let (cx, cy) = (((x / 80) * 80 + 40) as i32, 60i32);
        let (dx, dy) = (x as i32 - cx, y as i32 - cy);
        if dx * dx + dy * dy < 14 * 14 && (x / 80) % 2 == 0 {
            c = [250, 240, 224];
        }
        c
    })
}

fn run(text: &str) -> Run {
    Run::plain(text)
}

fn bold(text: &str) -> Run {
    Run { bold: true, ..run(text) }
}

fn docx_sample() -> Vec<u8> {
    let table = Table {
        header: true,
        rows: vec![
            vec!["Region".into(), "Q2".into(), "Q3".into(), "Change".into()],
            vec!["Quay Street".into(), "41 200".into(), "46 800".into(), "+13.6 %".into()],
            vec!["Old Mill".into(), "28 900".into(), "31 450".into(), "+8.8 %".into()],
            vec!["Pier Market".into(), "17 300".into(), "16 900".into(), "-2.3 %".into()],
            vec!["Online".into(), "22 750".into(), "29 600".into(), "+30.1 %".into()],
        ],
    };
    let doc = Document {
        title: "Marlow Coffee Roasters: Q3 review".into(),
        images: vec![Image { bytes: banner(), format: ImageFormat::Png }],
        modified_unix: 1_790_000_000,
        blocks: vec![
            Block::new(Kind::Image { index: 0, alt: "A band of roasted coffee beans".into(), width_px: 640, height_px: 120 }, vec![]),
            Block::new(Kind::Heading(1), vec![run("Marlow Coffee Roasters: Q3 review")]),
            Block::new(Kind::Paragraph, vec![Run { italic: true, ..run("A fictional company and its numbers, written to show what AzWriter can do.") }]),
            Block::new(Kind::Heading(2), vec![run("The quarter in short")]),
            Block::new(
                Kind::Paragraph,
                vec![
                    run("Sales grew to "),
                    bold("EUR 124 750"),
                    run(", up "),
                    Run { color: Some([39, 120, 62]), ..bold("12.4 %") },
                    run(" on the quarter before. The online shop grew fastest; the pier market had a wet August and sold a little less. "),
                    run("The full tables are in the "),
                    Run { link: Some("https://example.org/marlow/q3".into()), ..run("shared workbook") },
                    run("."),
                ],
            ),
            Block::new(Kind::Heading(2), vec![run("What went well")]),
            Block::new(Kind::Bullet(0), vec![run("The new house blend sold out twice")]),
            Block::new(Kind::Bullet(0), vec![run("Two more cafes ordered beans by the sack")]),
            Block::new(Kind::Bullet(1), vec![run("The quay kiosk, every Friday")]),
            Block::new(Kind::Bullet(1), vec![run("The bakery on Mill Lane")]),
            Block::new(Kind::Heading(2), vec![run("Sales by region")]),
            Block::new(Kind::Table(table), vec![]),
            Block { quote_depth: 1, ..Block::new(Kind::Paragraph, vec![run("A good roast is patient: the beans tell you when they are ready.")]) },
            Block::new(Kind::Heading(2), vec![run("Next quarter")]),
            Block::new(Kind::Numbered(0), vec![run("Hire a second roaster for the weekends")]),
            Block::new(Kind::Numbered(0), vec![run("Move the online shop to weekly dispatches")]),
            Block::new(Kind::Numbered(0), vec![run("Taste the autumn harvest from the two new farms")]),
            Block::new(Kind::Check { indent: 0, checked: true }, vec![run("Order the new grinder")]),
            Block::new(Kind::Check { indent: 0, checked: false }, vec![run("Print the autumn menu")]),
            Block::new(Kind::Rule, vec![]),
            Block { align: Align::Center, ..Block::new(Kind::Paragraph, vec![Run { italic: true, ..run("Thank you for reading. Questions to the roastery, any morning after six.") }]) },
        ],
    };
    docx::write(&doc).expect("the document")
}

fn text(x: i64, y: i64, w: i64, h: i64, lines: Vec<Paragraph>, role: Option<Role>, valign: VAlign) -> Shape {
    let mut s = Shape::new(x, y, w, h, ShapeKind::Text(TextBody { paragraphs: lines, valign }));
    s.role = role;
    s
}

fn big(text: &str, size: u32, color: [u8; 3], bold: bool) -> Paragraph {
    Paragraph { runs: vec![pptx::Run { text: text.into(), bold, size, color: Some(color), font: Some("Georgia".into()), ..pptx::Run::default() }], ..Paragraph::default() }
}

fn point(text: &str, level: u8) -> Paragraph {
    Paragraph { runs: vec![pptx::Run { text: text.into(), size: 2600, color: Some([60, 40, 30]), ..pptx::Run::default() }], bullet: true, level, ..Paragraph::default() }
}

fn pptx_sample() -> Vec<u8> {
    let brown = [74, 46, 28];
    let cream = [250, 245, 235];
    let deck = Deck {
        title: "Marlow Coffee Roasters: Q3 review".into(),
        modified_unix: 1_790_000_000,
        images: vec![Image { bytes: banner(), format: ImageFormat::Png }],
        slides: vec![
            Slide {
                background: Some(cream),
                notes: "Welcome everyone.\nThree numbers tonight: sales, the new blend, the plan for autumn.".into(),
                shapes: vec![
                    Shape::new(0, 0, 12_192_000, 2_286_000, ShapeKind::Picture { image: 0, alt: "Roasted coffee beans".into() }),
                    text(914_400, 2_700_000, 10_363_200, 1_300_000, vec![big("Marlow Coffee Roasters", 5400, brown, true)], Some(Role::Title), VAlign::Bottom),
                    text(914_400, 4_100_000, 10_363_200, 800_000, vec![big("Third quarter review", 2800, [120, 84, 60], false)], Some(Role::Subtitle), VAlign::Top),
                ],
                ..Slide::default()
            },
            Slide {
                background: Some(cream),
                notes: "The house blend sold out twice in September.".into(),
                shapes: vec![
                    text(914_400, 500_000, 10_363_200, 1_100_000, vec![big("What went well", 4000, brown, true)], Some(Role::Title), VAlign::Middle),
                    text(
                        914_400,
                        1_800_000,
                        10_363_200,
                        3_800_000,
                        vec![point("Sales up 12.4 % to EUR 124 750", 0), point("The new house blend sold out twice", 0), point("Two more cafes order by the sack", 0), point("The quay kiosk, every Friday", 1), point("The bakery on Mill Lane", 1)],
                        Some(Role::Body),
                        VAlign::Top,
                    ),
                ],
                ..Slide::default()
            },
            Slide {
                background: Some(cream),
                shapes: vec![
                    text(914_400, 500_000, 10_363_200, 1_100_000, vec![big("Sales by region", 4000, brown, true)], Some(Role::Title), VAlign::Middle),
                    Shape::new(
                        914_400,
                        1_900_000,
                        6_400_000,
                        3_000_000,
                        ShapeKind::Table {
                            header: true,
                            rows: vec![
                                vec!["Region".into(), "Q3".into(), "Change".into()],
                                vec!["Quay Street".into(), "46 800".into(), "+13.6 %".into()],
                                vec!["Old Mill".into(), "31 450".into(), "+8.8 %".into()],
                                vec!["Pier Market".into(), "16 900".into(), "-2.3 %".into()],
                                vec!["Online".into(), "29 600".into(), "+30.1 %".into()],
                            ],
                        },
                    ),
                    Shape::new(
                        7_800_000,
                        2_100_000,
                        3_400_000,
                        2_200_000,
                        ShapeKind::Geometry { preset: Preset::RoundRect, fill: Some([39, 120, 62]), stroke: None, stroke_emu: 0, text: TextBody { paragraphs: vec![big("+12.4 %", 4800, [255, 255, 255], true), big("on the quarter before", 1800, [255, 255, 255], false)], valign: VAlign::Middle } },
                    ),
                ],
                ..Slide::default()
            },
            Slide {
                background: Some(brown),
                notes: "Thank the team. Questions.".into(),
                shapes: vec![
                    text(914_400, 2_200_000, 10_363_200, 1_400_000, vec![big("Thank you", 6000, cream, true)], Some(Role::Title), VAlign::Bottom),
                    text(914_400, 3_800_000, 10_363_200, 800_000, vec![big("Questions to the roastery, any morning after six.", 2400, [220, 200, 175], false)], Some(Role::Subtitle), VAlign::Top),
                ],
                ..Slide::default()
            },
        ],
        ..Deck::default()
    };
    pptx::write(&deck).expect("the deck")
}

fn xlsx_sample() -> Vec<u8> {
    let mut wb = Workbook::new();
    let head = Format::new().set_bold().set_font_color(0xFFFFFF).set_background_color(0x4A2E1C).set_align(FormatAlign::Center).set_border(FormatBorder::Thin);
    let money = Format::new().set_num_format("#,##0.00").set_border(FormatBorder::Thin);
    let pct = Format::new().set_num_format("0.0%").set_border(FormatBorder::Thin);
    let label = Format::new().set_border(FormatBorder::Thin);
    let total_label = Format::new().set_bold().set_border(FormatBorder::Thin).set_background_color(0xF3E9DA);
    let total = Format::new().set_bold().set_num_format("#,##0.00").set_border(FormatBorder::Thin).set_background_color(0xF3E9DA);
    let title = Format::new().set_bold().set_font_size(16);
    {
        let ws = wb.add_worksheet();
        ws.set_name("Q3 sales").expect("name");
        ws.write_string_with_format(0, 0, "Marlow Coffee Roasters: sales by region, Q3", &title).expect("cell");
        for (c, h) in ["Region", "July", "August", "September", "Q3 total", "Share"].iter().enumerate() {
            ws.write_string_with_format(2, c as u16, *h, &head).expect("cell");
        }
        let data: [(&str, [f64; 3]); 4] = [("Quay Street", [15_200.0, 15_400.0, 16_200.0]), ("Old Mill", [10_100.0, 10_450.0, 10_900.0]), ("Pier Market", [6_300.0, 4_700.0, 5_900.0]), ("Online", [8_900.0, 9_800.0, 10_900.0])];
        for (r, (name, months)) in data.iter().enumerate() {
            let row = 3 + r as u32;
            ws.write_string_with_format(row, 0, *name, &label).expect("cell");
            for (c, v) in months.iter().enumerate() {
                ws.write_number_with_format(row, 1 + c as u16, *v, &money).expect("cell");
            }
            ws.write_formula_with_format(row, 4, format!("=SUM(B{0}:D{0})", row + 1).as_str(), &money).expect("cell");
            ws.write_formula_with_format(row, 5, format!("=E{0}/E$8", row + 1).as_str(), &pct).expect("cell");
        }
        ws.write_string_with_format(7, 0, "Total", &total_label).expect("cell");
        for c in 1..=4u16 {
            let col = (b'A' + c as u8) as char;
            ws.write_formula_with_format(7, c, format!("=SUM({col}4:{col}7)").as_str(), &total).expect("cell");
        }
        ws.write_formula_with_format(7, 5, "=SUM(F4:F7)", &Format::new().set_bold().set_num_format("0.0%").set_border(FormatBorder::Thin).set_background_color(0xF3E9DA)).expect("cell");
        ws.set_column_width(0, 20).expect("width");
        for c in 1..=5u16 {
            ws.set_column_width(c, 13).expect("width");
        }
        ws.set_freeze_panes(3, 1).expect("freeze");
    }
    {
        let ws = wb.add_worksheet();
        ws.set_name("Prices").expect("name");
        for (c, h) in ["Blend", "Bag (kg)", "Price per bag", "Cost per bag", "Margin"].iter().enumerate() {
            ws.write_string_with_format(0, c as u16, *h, &head).expect("cell");
        }
        let rows = [("House blend", 1.0, 14.5, 8.2), ("Marlow dark", 1.0, 15.9, 9.1), ("Morning light", 0.5, 8.9, 4.8), ("Single origin: Huila", 0.25, 6.8, 3.9)];
        for (i, (blend, kg, price, cost)) in rows.iter().enumerate() {
            let row = 1 + i as u32;
            ws.write_string_with_format(row, 0, *blend, &label).expect("cell");
            ws.write_number_with_format(row, 1, *kg, &label).expect("cell");
            ws.write_number_with_format(row, 2, *price, &money).expect("cell");
            ws.write_number_with_format(row, 3, *cost, &money).expect("cell");
            ws.write_formula_with_format(row, 4, format!("=(C{0}-D{0})/C{0}", row + 1).as_str(), &pct).expect("cell");
        }
        ws.set_column_width(0, 24).expect("width");
        for c in 1..=4u16 {
            ws.set_column_width(c, 15).expect("width");
        }
    }
    wb.save_to_buffer().expect("the workbook")
}

fn main() {
    let dir = std::env::args().nth(1).expect("make_samples <dir>");
    std::fs::create_dir_all(&dir).expect("the folder");
    for (name, bytes) in [("marlow_review.docx", docx_sample()), ("marlow_budget.xlsx", xlsx_sample()), ("marlow_pitch.pptx", pptx_sample())] {
        std::fs::write(format!("{dir}/{name}"), &bytes).expect("a sample");
        println!("{name}: {} bytes", bytes.len());
    }
}
