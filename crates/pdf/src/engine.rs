//! A sealed Typst world: embedded templates, bundled fonts, in-memory images.
//!
//! The world answers only for the files the caller hands it. It never scans
//! system fonts, reads the file system, resolves packages or touches the
//! network, and its clock is the report's own timestamp, so the same input
//! renders the same bytes in every process.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Dict, Duration, Smart, Value};
use typst::layout::{Abs, Frame, FrameItem, Point, Size, Transform};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World, WorldExt};
use typst_layout::PagedDocument;

/// DM Sans and JetBrains Mono, with Liberation Sans and, for Japanese
/// books' kana and kanji, Noto Sans JP only as glyph fallbacks.
const FONTS: [&[u8]; 5] = [
    include_bytes!("../fonts/DMSans-Regular.ttf"),
    include_bytes!("../fonts/DMSans-Medium.ttf"),
    include_bytes!("../fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../fonts/LiberationSans-Regular.ttf"),
    include_bytes!("../fonts/NotoSansJP-Regular.otf"),
];
/// The shared report design every report template imports.
const DESIGN: &str = include_str!("../templates/report.typ");

/// A small, static print of the desktop's dawn motif. The 4×4 Bayer screen
/// and three orange inks use a fixed grid, independent of report data.
static DAWN: LazyLock<Bytes> = LazyLock::new(|| {
    use std::fmt::Write;
    let bayer = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let mut paths = [String::new(), String::new(), String::new()];
    for y in 0..24_i32 {
        for x in 0..112_i32 {
            // A curved horizon with a narrow rim and a wider halo. Work
            // in integer cells so every platform prints the same pixels.
            let dx = x - 56;
            let height = 14 + dx * dx / 300 - y;
            if height < 0 {
                continue;
            }
            let rim = (43 - height * 12).max(0);
            let bloom = (41 - (dx * dx + height * height * 5) / 24).max(0);
            let fade = x.min(111 - x).min(30);
            let light = (rim + bloom) * fade / 30;
            let level = (light + bayer[y as usize % 4][x as usize % 4]) / 16;
            if level > 0 {
                write!(paths[level.min(3) as usize - 1], "M{x} {y}h1v1h-1z").unwrap();
            }
        }
    }
    let mut svg = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 112 24" shape-rendering="crispEdges">"#,
    );
    for (fill, path) in ["#FDEAD3", "#FBC582", crate::palette::ORANGE]
        .into_iter()
        .zip(paths)
    {
        write!(svg, r#"<path fill="{fill}" d="{path}"/>"#).unwrap();
    }
    svg.push_str("</svg>");
    Bytes::new(svg.into_bytes())
});

/// The main file of a report: the design applied to the input document.
pub const REPORT: &str = "#import \"report.typ\": report\n#report(sys.inputs.data)\n";

static BOOK: LazyLock<(Vec<Font>, LazyHash<FontBook>)> = LazyLock::new(|| {
    let fonts: Vec<Font> = FONTS
        .iter()
        .map(|bytes| Font::new(Bytes::new(*bytes), 0).expect("bundled font"))
        .collect();
    let book = LazyHash::new(FontBook::from_fonts(&fonts));
    (fonts, book)
});

/// A UTC timestamp for the document metadata and the world's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl Stamp {
    /// The leading `YYYY-MM-DDTHH:MM:SS` of an ISO timestamp.
    pub fn parse(raw: &str) -> Option<Self> {
        let digits = |range: std::ops::Range<usize>| -> Option<u32> {
            let text = raw.get(range)?;
            text.bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| text.parse().ok())?
        };
        if raw.len() < 19 || &raw[4..5] != "-" || &raw[7..8] != "-" || &raw[13..14] != ":" {
            return None;
        }
        Some(Self {
            year: digits(0..4)? as i32,
            month: digits(5..7)? as u8,
            day: digits(8..10)? as u8,
            hour: digits(11..13)? as u8,
            minute: digits(14..16)? as u8,
            second: digits(17..19)? as u8,
        })
    }
    fn datetime(self) -> Option<Datetime> {
        Datetime::from_ymd_hms(
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
        )
    }
}

/// One report to render.
pub struct Document<'a> {
    /// The main template source.
    pub template: &'a str,
    /// The presentation model, exposed to the template as `sys.inputs.data`.
    /// It is handed over as Typst values, never as JSON: the product links
    /// serde_json with `arbitrary_precision`, under which Typst's own JSON
    /// decoder turns every number into a dictionary.
    pub data: kassiber_pyjson::Value,
    /// In-memory files the template may load by name, such as SVG images.
    pub files: Vec<(String, Vec<u8>)>,
    /// The document date and the world's clock.
    pub created: Stamp,
}

/// A rendered PDF with its page geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub bytes: Vec<u8>,
    /// Page sizes in points, in order.
    pub pages: Vec<(f64, f64)>,
    /// Text the layout placed past a page edge outside any clipping box,
    /// which no reader sees (a table wider than its page), as
    /// `page N: text`. Every report keeps this empty.
    pub off_page: Vec<String>,
}

/// Collect the text runs of `frame` that start or end past `page`'s edges.
/// A group that clips its content (a fixed-size box) is the template's own
/// choice and is not followed.
fn off_page(frame: &Frame, ts: Transform, page: Size, number: usize, out: &mut Vec<String>) {
    let slack = Abs::pt(0.5);
    let outside =
        |p: Point| p.x < -slack || p.y < -slack || p.x > page.x + slack || p.y > page.y + slack;
    for (pos, item) in frame.items() {
        match item {
            FrameItem::Group(group) if group.clip.is_none() => {
                let inner =
                    ts.pre_concat(Transform::translate(pos.x, pos.y).pre_concat(group.transform));
                off_page(&group.frame, inner, page, number, out);
            }
            FrameItem::Text(text) => {
                let end = Point::new(pos.x + text.width(), pos.y);
                if outside(pos.transform(ts)) || outside(end.transform(ts)) {
                    out.push(format!("page {number}: {}", text.text));
                }
            }
            _ => {}
        }
    }
}

struct SealedWorld {
    library: LazyHash<Library>,
    main: Source,
    design: Source,
    files: HashMap<FileId, Bytes>,
    today: Option<Datetime>,
}

fn typst_value(v: &kassiber_pyjson::Value) -> Value {
    use kassiber_pyjson::{Key, Value as Py};
    match v {
        Py::Null => Value::None,
        Py::Bool(b) => Value::Bool(*b),
        Py::Int(n) => i64::try_from(n.clone())
            .map(Value::Int)
            .unwrap_or_else(|_| Value::Float(n.to_string().parse().unwrap_or(f64::NAN))),
        Py::Float(f) => Value::Float(*f),
        Py::Decimal(d) => Value::Str(d.to_canonical().into()),
        Py::Str(text) => Value::Str(
            text.code_points()
                .map(|c| {
                    char::from_u32(c)
                        .filter(|c| covered(*c))
                        .unwrap_or('\u{fffd}')
                })
                .collect::<String>()
                .into(),
        ),
        Py::Bytes(_) => Value::None,
        Py::List(items) => Value::Array(items.iter().map(typst_value).collect()),
        Py::Dict(pairs) => {
            let mut dict = Dict::new();
            for (key, value) in pairs {
                let key = match key {
                    Key::Str(k) => k
                        .code_points()
                        .filter_map(char::from_u32)
                        .collect::<String>(),
                    other => format!("{other:?}"),
                };
                dict.insert(key.into(), typst_value(value));
            }
            Value::Dict(dict)
        }
    }
}

/// Whether a bundled font draws `c`. Anything else becomes U+FFFD (which
/// JetBrains Mono draws), so a label in an unbundled script never renders as
/// a missing glyph. Line breaks and tabs are layout, not glyphs.
pub fn covered(c: char) -> bool {
    matches!(c, '\n' | '\t' | '\r')
        || BOOK
            .0
            .iter()
            .any(|font| font.info().coverage.contains(c as u32))
}

fn file_id(name: &str) -> FileId {
    FileId::new(RootedPath::new(
        VirtualRoot::Project,
        VirtualPath::new(name).expect("embedded file name"),
    ))
}

fn missing(id: FileId) -> FileError {
    FileError::NotFound(PathBuf::from(id.vpath().get_with_slash()))
}

impl World for SealedWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &BOOK.1
    }
    fn main(&self) -> FileId {
        self.main.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            Ok(self.main.clone())
        } else if id == self.design.id() {
            Ok(self.design.clone())
        } else {
            Err(missing(id))
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.files.get(&id).cloned().ok_or_else(|| missing(id))
    }
    fn font(&self, index: usize) -> Option<Font> {
        BOOK.0.get(index).cloned()
    }
    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        self.today
    }
}

fn describe(world: &SealedWorld, errors: &[SourceDiagnostic]) -> String {
    errors
        .iter()
        .map(|e| {
            let at = e
                .span
                .id()
                .and_then(|id| world.source(id).ok())
                .and_then(|source| {
                    let range = world.range(e.span)?;
                    let line = source.text().get(..range.start)?.matches('\n').count() + 1;
                    Some(format!(
                        " ({}:{line})",
                        source.id().vpath().get_with_slash()
                    ))
                })
                .unwrap_or_default();
            format!("{}{at}", e.message)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Both outputs use the same sealed world. Treat every layout warning as an error.
fn layout(document: Document<'_>) -> Result<(SealedWorld, PagedDocument, Datetime), String> {
    use crate::palette::*;
    let created = document
        .created
        .datetime()
        .ok_or_else(|| "invalid report timestamp".to_owned())?;
    let mut inputs = Dict::new();
    inputs.insert("data".into(), typst_value(&document.data));
    let mut palette = Dict::new();
    for (name, hex) in [
        ("navy", NAVY),
        ("blue", BLUE),
        ("violet", VIOLET),
        ("teal", TEAL),
        ("amber", AMBER),
        ("alert", ALERT),
        ("orange", ORANGE),
        ("ink", PRINT_INK),
        ("muted", PRINT_MUTED),
        ("header", PRINT_HEADER),
        ("total", PRINT_TOTAL),
        ("warning", WARNING),
    ] {
        palette.insert(name.into(), Value::Str(hex.into()));
    }
    inputs.insert("palette".into(), Value::Dict(palette));
    let mut world = SealedWorld {
        library: LazyHash::new(Library::builder().with_inputs(inputs).build()),
        main: Source::new(file_id("main.typ"), document.template.to_owned()),
        design: Source::new(file_id("report.typ"), DESIGN.to_owned()),
        files: document
            .files
            .into_iter()
            .map(|(name, bytes)| (file_id(&name), Bytes::new(bytes)))
            .collect(),
        today: Some(created),
    };
    if document.template == REPORT {
        world.files.insert(file_id("dawn.svg"), DAWN.clone());
        world.files.insert(
            file_id("horizon.svg"),
            Bytes::new(
                include_bytes!("../../../docs/assets/kassiber-proof-horizon.svg").as_slice(),
            ),
        );
        // Earlier proofs reproduce the original bitmap byte for byte.
        world.files.insert(
            file_id("horizon.png"),
            Bytes::new(
                include_bytes!("../../../docs/assets/kassiber-proof-horizon.png").as_slice(),
            ),
        );
        world.files.insert(
            file_id("proof.svg"),
            Bytes::new(include_bytes!("../../../docs/assets/kassiber-proof-suffix.svg").as_slice()),
        );
        world.files.insert(
            file_id("kassiber.svg"),
            Bytes::new(
                include_bytes!("../../../docs/assets/kassiber-wordmark-on-light.svg").as_slice(),
            ),
        );
    }
    let compiled = typst::compile::<PagedDocument>(&world);
    let paged = compiled
        .output
        .map_err(|errors| describe(&world, &errors))?;
    if !compiled.warnings.is_empty() {
        return Err(describe(&world, &compiled.warnings));
    }
    Ok((world, paged, created))
}

/// Produce ink from our own layout only. No PDF parser, file or URL input.
/// For short reports, keep consecutive pages from one layout together.
pub fn preview(
    document: Document<'_>,
    page: usize,
) -> Result<(usize, Vec<(usize, String)>), String> {
    const LIMIT: usize = 4 * 1024 * 1024;
    if document.template != REPORT || page == 0 {
        return Err("Expected a report and a one-based page number".into());
    }
    let (_, paged, _) = layout(document)?;
    let count = paged.pages().len();
    let number = page.min(count);
    if number == 0 {
        return Err("Empty report".into());
    }
    let sheet = |n: usize| typst_svg::svg(&paged.pages()[n - 1], &Default::default());
    let svg = sheet(number);
    let mut budget = LIMIT
        .checked_sub(svg.len())
        .ok_or("Report page exceeds preview limit")?;
    let mut sheets = vec![(number, svg)];
    if count <= 5 {
        for other in (1..=count).filter(|n| *n != number) {
            let svg = sheet(other);
            let Some(left) = budget.checked_sub(svg.len()) else {
                sheets.truncate(1);
                break;
            };
            budget = left;
            sheets.push((other, svg));
        }
    }
    Ok((count, sheets))
}

/// Compile `document` and write its PDF.
pub fn render(document: Document<'_>) -> Result<Rendered, String> {
    let (world, paged, created) = layout(document)?;
    encode(&world, &paged, created)
}

/// A single sheet and its in-memory preview must come from the very same layout.
pub fn render_sheet(document: Document<'_>) -> Result<(Vec<u8>, String), String> {
    if document.template != REPORT {
        return Err("Expected a report".into());
    }
    let (world, paged, created) = layout(document)?;
    if paged.pages().len() != 1 {
        return Err("Expected one page".into());
    }
    let rendered = encode(&world, &paged, created)?;
    let (width, height) = rendered.pages[0];
    if !rendered.off_page.is_empty()
        || (width - 595.28).abs() > 0.1
        || (height - 841.89).abs() > 0.1
    {
        return Err("Expected a complete portrait A4 page".into());
    }
    Ok((
        rendered.bytes,
        typst_svg::svg(&paged.pages()[0], &Default::default()),
    ))
}

fn encode(
    world: &SealedWorld,
    paged: &PagedDocument,
    created: Datetime,
) -> Result<Rendered, String> {
    let options = typst_pdf::PdfOptions {
        ident: Smart::Auto,
        creator: Smart::Custom(Some("Kassiber".into())),
        timestamp: Some(typst_pdf::Timestamp::new_utc(created)),
        ..Default::default()
    };
    let bytes = typst_pdf::pdf(paged, &options).map_err(|errors| describe(world, &errors))?;
    let pages = paged
        .pages()
        .iter()
        .map(|page| {
            let size = page.frame.size();
            (size.x.to_pt(), size.y.to_pt())
        })
        .collect();
    let mut outside = Vec::new();
    for (index, page) in paged.pages().iter().enumerate() {
        let size = page.frame.size();
        off_page(
            &page.frame,
            Transform::identity(),
            size,
            index + 1,
            &mut outside,
        );
    }
    Ok(Rendered {
        bytes,
        pages,
        off_page: outside,
    })
}
