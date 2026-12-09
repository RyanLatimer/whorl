//! A page as a PDF, made here. Rune's print support takes pictures and PDFs, not text, and it
//! can't print HTML on Linux. Geist is embedded, so the page reads the same everywhere, and each
//! line is wrapped to the font's own widths. There's no bold face to embed, so bold is the regular
//! one drawn filled and stroked.

use std::cell::OnceCell;

use ttf_parser::{Face, GlyphId};

use crate::export::{self, Kind, Para, Style};
use crate::tree::{Id, Tree};

/// A4, in points.
const W: f32 = 595.28;
const H: f32 = 841.89;
const LEFT: f32 = 72.0;
const RIGHT: f32 = W - 72.0;
const TOP: f32 = 72.0;
const BOTTOM: f32 = 72.0;
/// How far each thought steps in from the paragraph it came from.
const STEP: f32 = 22.0;
/// How thick a bold stroke is, as a share of the font size: enough to read as bold, not as a blob.
const BOLD: f32 = 0.019;
/// Greys, as the PDF writes them: fill and stroke together, so bold is the colour of its fill.
const INK: &str = "0 g 0 G";
const MUTED: &str = "0.45 g 0.45 G";
const QUOTE: &str = "0.3 g 0.3 G";
const RAIL: &str = "0.7 G";

const REGULAR: &[u8] = include_bytes!("../assets/fonts/Geist.ttf");
const ITALIC: &[u8] = include_bytes!("../assets/fonts/Geist-Italic.ttf");
const MONO: &[u8] = include_bytes!("../assets/fonts/GeistMono.ttf");

/// The page as a PDF document. `title` is its name and `kicker` the small line above it.
pub fn document(title: &str, kicker: &str, tree: &Tree) -> Vec<u8> {
    // A document of its own, so the glyphs it uses are the glyphs it maps.
    USED.with(|used| used.borrow_mut().iter_mut().for_each(|m| m.clear()));
    let mut doc = Doc { tree, pages: vec![String::new()], page: 0, y: TOP };
    doc.header(title, kicker);
    for &id in tree.paragraphs() {
        doc.branch(id, 0);
        doc.y += 10.0;
    }
    doc.finish(title)
}

/// A point on the page: which page, and how far down it.
#[derive(Clone, Copy)]
struct At {
    page: usize,
    y: f32,
}

struct Doc<'a> {
    tree: &'a Tree,
    /// What each page draws, in PDF operators.
    pages: Vec<String>,
    /// The page being drawn, and how far down it the next line goes.
    page: usize,
    y: f32,
}

impl Doc<'_> {
    fn header(&mut self, title: &str, kicker: &str) {
        if !kicker.is_empty() {
            show(&mut self.pages[0], &chars(&kicker.to_uppercase()), LEFT, self.y, 8.0, 10.0, MUTED);
            self.y += 18.0;
        }
        for row in wrap(&chars(title), 22.0, RIGHT - LEFT) {
            show(&mut self.pages[0], &row, LEFT, self.y, 22.0, 28.0, INK);
            self.y += 28.0;
        }
        self.y += 26.0;
    }

    /// Starts a new page if `h` more won't fit on this one.
    fn room(&mut self, h: f32) {
        if self.y + h > H - BOTTOM {
            self.pages.push(String::new());
            self.page = self.pages.len() - 1;
            self.y = TOP;
        }
    }

    /// The writing of `id` at `depth`, and under it the thoughts that came from it.
    fn branch(&mut self, id: Id, depth: usize) {
        let (_, bottom) = self.body(id, depth);
        self.thoughts(id, depth, bottom);
    }

    /// The thoughts under `id`, which begin at `rail`, just below its writing. Each one is joined to
    /// the rail by an elbow and has its own thoughts under it in turn.
    fn thoughts(&mut self, id: Id, depth: usize, mut rail: At) {
        let tree = self.tree;
        let rail_x = LEFT + STEP * depth as f32 + 6.0;
        let elbow = LEFT + STEP * (depth + 1) as f32 - 5.0;
        for &kid in &tree[id].kids {
            let (first, bottom) = self.body(kid, depth + 1);
            // The rail runs down past the writing of the thoughts before, and onto a new page if it has to.
            if rail.page == first.page {
                stroke(&mut self.pages[first.page], rail_x, rail.y, rail_x, first.y, 0.6);
            } else {
                stroke(&mut self.pages[first.page], rail_x, TOP, rail_x, first.y, 0.6);
            }
            stroke(&mut self.pages[first.page], rail_x, first.y, elbow, first.y, 0.6);
            self.thoughts(kid, depth + 1, bottom);
            rail = first;
        }
    }

    /// The writing of one block. Returns where its first line is, and where it ends.
    fn body(&mut self, id: Id, depth: usize) -> (At, At) {
        let tree = self.tree;
        let base = LEFT + STEP * depth as f32;
        let mut first = None;
        let mut bottom = At { page: self.page, y: self.y };
        for para in export::paras(&tree[id].body) {
            if para.lines.iter().all(|l| l.is_empty()) && para.kind != Kind::Rule {
                continue;
            }
            let look = look(&para, depth);
            self.y += look.before;
            if para.kind == Kind::Rule {
                self.room(look.lh);
                stroke(&mut self.pages[self.page], base, self.y + look.lh / 2.0, RIGHT, self.y + look.lh / 2.0, 0.5);
                self.y += look.lh;
                bottom = At { page: self.page, y: self.y };
                continue;
            }
            self.paragraph(&para, base, look, &mut first);
            bottom = At { page: self.page, y: self.y };
            self.y += look.after;
        }
        let first = first.unwrap_or(At { page: self.page, y: self.y });
        (first, bottom)
    }

    /// The lines of one paragraph, set in their place.
    fn paragraph(&mut self, para: &Para, base: f32, look: Look, first: &mut Option<At>) {
        let x = base + look.indent;
        let width = RIGHT - x;
        for (n, line) in para.lines.iter().enumerate() {
            // Only the first line of a paragraph has a bullet or a number.
            let mark = if n == 0 { para.kind } else { Kind::Text };
            for (r, mut row) in wrap(line, look.size, width).into_iter().enumerate() {
                self.room(look.lh);
                let page = self.page;
                if first.is_none() {
                    *first = Some(At { page, y: self.y + look.lh / 2.0 });
                }
                if look.bold {
                    row.iter_mut().for_each(|c| c.1.bold = true);
                }
                let out = &mut self.pages[page];
                if look.code {
                    // Code keeps its own background, a line at a time.
                    fill(out, base, self.y, RIGHT - base, look.lh, "0.95 g");
                }
                if look.quote {
                    stroke(out, base + 2.0, self.y, base + 2.0, self.y + look.lh, 1.6);
                }
                if let (Kind::Bullet(_), 0, 0) = (mark, n, r) {
                    show(out, &chars("•"), x - 11.0, self.y, look.size, look.lh, INK);
                }
                if let (Kind::Numbered(_, number), 0, 0) = (mark, n, r) {
                    let label = chars(&format!("{number}."));
                    let w: f32 = label.iter().map(|&(c, s)| advance(c, s, look.size)).sum();
                    show(out, &label, x - 6.0 - w, self.y, look.size, look.lh, INK);
                }
                show(out, &row, x, self.y, look.size, look.lh, if look.quote { QUOTE } else { INK });
                self.y += look.lh;
            }
        }
    }

    fn finish(self, title: &str) -> Vec<u8> {
        let mut pages = self.pages;
        let total = pages.len();
        for (i, page) in pages.iter_mut().enumerate() {
            let label = chars(&format!("{} of {total}", i + 1));
            let w: f32 = label.iter().map(|&(c, s)| advance(c, s, 8.0)).sum();
            show(page, &label, (W - w) / 2.0, H - 48.0, 8.0, 10.0, MUTED);
        }

        let mut doc = Objects::default();
        let catalog = doc.reserve();
        let tree = doc.reserve();
        // One font for each of the three faces: the two the app writes in, and the one for code.
        let font = [("Geist", REGULAR, false), ("Geist-Italic", ITALIC, true), ("GeistMono", MONO, false)]
            .map(|(name, data, italic)| doc.font(name, data, italic));
        let info = doc.reserve();
        let leaves: Vec<(usize, usize)> = (0..total).map(|_| (doc.reserve(), doc.reserve())).collect();
        doc.set(catalog, format!("<< /Type /Catalog /Pages {tree} 0 R >>").into_bytes());
        let kids = leaves.iter().map(|(page, _)| format!("{page} 0 R")).collect::<Vec<_>>().join(" ");
        doc.set(tree, format!("<< /Type /Pages /Kids [{kids}] /Count {total} >>").into_bytes());
        for ((page, content), body) in leaves.iter().zip(pages.iter()) {
            let fonts = format!("/F1 {} 0 R /F2 {} 0 R /F3 {} 0 R", font[0], font[1], font[2]);
            let page_body = format!(
                "<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 {W} {H}] /Resources << /Font << {fonts} >> >> /Contents {content} 0 R >>"
            );
            doc.set(*page, page_body.into_bytes());
            doc.set(*content, stream(body.as_bytes()));
        }
        let mut hex = String::from("FEFF");
        for unit in title.encode_utf16() {
            hex.push_str(&format!("{unit:04X}"));
        }
        doc.set(info, format!("<< /Title <{hex}> /Creator (Whorl) /Producer (Whorl) >>").into_bytes());
        doc.write(info)
    }
}

/// How a paragraph is set: its size, its lines, its gaps, and how far in it starts.
#[derive(Clone, Copy)]
struct Look {
    size: f32,
    lh: f32,
    before: f32,
    after: f32,
    indent: f32,
    bold: bool,
    code: bool,
    quote: bool,
}

fn look(para: &Para, depth: usize) -> Look {
    let (size, lh) = if depth == 0 { (11.0, 16.5) } else { (10.0, 14.5) };
    let plain = Look { size, lh, before: 0.0, after: 8.0, indent: 0.0, bold: false, code: false, quote: false };
    match para.kind {
        Kind::Text => plain,
        Kind::Heading(n) => {
            let size = [18.0, 15.5, 13.5, 12.5, 12.0, 11.5][usize::from(n.clamp(1, 6)) - 1];
            Look { size, lh: size * 1.3, before: size * 0.7, after: 4.0, bold: true, ..plain }
        }
        Kind::Quote => Look { indent: 14.0, quote: true, ..plain },
        Kind::Code => Look { size: 9.0, lh: 12.5, before: 4.0, after: 8.0, indent: 6.0, code: true, ..plain },
        Kind::Bullet(l) => Look { indent: 16.0 + 14.0 * f32::from(l), after: 4.0, ..plain },
        Kind::Numbered(l, _) => Look { indent: 18.0 + 14.0 * f32::from(l), after: 4.0, ..plain },
        Kind::Rule => Look { lh: 14.0, ..plain },
    }
}

/// The rows `chars` breaks into, `size` high and `width` across. Breaks come at spaces, and inside a
/// word only when it's too long for a line.
fn wrap(chars: &[(char, Style)], size: f32, width: f32) -> Vec<Vec<(char, Style)>> {
    let mut rows: Vec<Vec<(char, Style)>> = vec![];
    let mut row: Vec<(char, Style)> = vec![];
    let (mut row_w, mut gap, mut gap_w) = (0.0, vec![], 0.0);
    let mut i = 0;
    while i < chars.len() {
        if chars[i].0 == ' ' {
            gap_w += advance(chars[i].0, chars[i].1, size);
            gap.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].0 != ' ' {
            i += 1;
        }
        let word = &chars[start..i];
        let word_w: f32 = word.iter().map(|&(c, s)| advance(c, s, size)).sum();
        if !row.is_empty() && row_w + gap_w + word_w > width {
            rows.push(std::mem::take(&mut row));
            row_w = 0.0;
            gap.clear();
            gap_w = 0.0;
        }
        // Spaces only come between words on a row, never at its start.
        if !row.is_empty() {
            row.append(&mut gap);
            row_w += gap_w;
        }
        gap.clear();
        gap_w = 0.0;
        for &(c, s) in word {
            let w = advance(c, s, size);
            if !row.is_empty() && row_w + w > width {
                rows.push(std::mem::take(&mut row));
                row_w = 0.0;
            }
            row.push((c, s));
            row_w += w;
        }
    }
    if !row.is_empty() || rows.is_empty() {
        rows.push(row);
    }
    rows
}

// ---- the fonts ----
//
// The three faces, parsed once for the thread that's making the document. Every width and glyph id
// in the file comes from them, so a page is set as the app sets it.

thread_local! {
    static FACES: OnceCell<Faces> = const { OnceCell::new() };
    /// Which glyphs each of the three faces drew, and the character each stands for. It's what the
    /// file's ToUnicode maps are made from, so the text can be selected and copied.
    static USED: std::cell::RefCell<[std::collections::BTreeMap<u16, char>; 3]> = Default::default();
}

/// The number the faces go by, for what they've drawn.
fn face_no(style: Style) -> usize {
    if style.code {
        2
    } else if style.italic {
        1
    } else {
        0
    }
}

struct Faces {
    regular: Face<'static>,
    italic: Face<'static>,
    mono: Face<'static>,
}

impl Faces {
    fn face(&self, style: Style) -> &Face<'static> {
        if style.code {
            &self.mono
        } else if style.italic {
            &self.italic
        } else {
            &self.regular
        }
    }

    /// The glyph a character is drawn as, or `.notdef` when the face has none.
    fn gid(&self, c: char, style: Style) -> u16 {
        let c = if c == '\t' { ' ' } else { c };
        self.face(style).glyph_index(c).map_or(0, |g| g.0)
    }

    /// How wide a character is, in the face's own units.
    fn units(&self, c: char, style: Style) -> f32 {
        let face = self.face(style);
        let c = if c == '\t' { ' ' } else { c };
        face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)).map_or(f32::from(face.units_per_em()) * 0.5, f32::from)
    }

    fn upem(&self, style: Style) -> f32 {
        f32::from(self.face(style).units_per_em())
    }

    /// The height of capitals, as a share of the font size.
    fn cap(&self) -> f32 {
        let face = &self.regular;
        f32::from(face.capital_height().unwrap_or(700)) / f32::from(face.units_per_em())
    }
}

fn faces<R>(f: impl FnOnce(&Faces) -> R) -> R {
    FACES.with(|cell| {
        let faces = cell.get_or_init(|| Faces {
            regular: Face::parse(REGULAR, 0).expect("Geist"),
            italic: Face::parse(ITALIC, 0).expect("Geist Italic"),
            mono: Face::parse(MONO, 0).expect("Geist Mono"),
        });
        f(faces)
    })
}

/// How wide a character is, in points at `size`, in the font it's set in.
fn advance(c: char, style: Style, size: f32) -> f32 {
    faces(|f| f.units(c, style) / f.upem(style)) * size
}

fn chars(text: &str) -> Vec<(char, Style)> {
    text.chars().map(|c| (c, Style::default())).collect()
}

/// Writes a row of text with its left edge at `x` and its line's top at `top`, which is `lh` tall.
fn show(out: &mut String, row: &[(char, Style)], x: f32, top: f32, size: f32, lh: f32, colour: &str) {
    let cap = faces(|f| f.cap());
    let baseline = top + (lh + cap * size) / 2.0;
    let mut at = x;
    let mut i = 0;
    while i < row.len() {
        let style = row[i].1;
        let mut hex = String::new();
        let mut w = 0.0;
        while i < row.len() && row[i].1 == style {
            let (c, s) = row[i];
            let gid = faces(|f| f.gid(c, s));
            hex.push_str(&format!("{gid:04X}"));
            if c != '\t' {
                USED.with(|used| used.borrow_mut()[face_no(s)].insert(gid, c));
            }
            w += advance(c, s, size);
            i += 1;
        }
        let face = if style.code { "F3" } else if style.italic { "F2" } else { "F1" };
        // Bold is the regular face, drawn filled and stroked. Anything else is simply filled.
        let mode = if style.bold { format!("2 Tr {:.2} w", size * BOLD) } else { "0 Tr".to_owned() };
        out.push_str(&format!("BT /{face} {size:.2} Tf {mode} {colour} {at:.2} {:.2} Td <{hex}> Tj ET\n", H - baseline));
        if style.underline {
            stroke_pdf(out, at, H - baseline - size * 0.12, at + w, H - baseline - size * 0.12, size * 0.06);
        }
        if style.strike {
            stroke_pdf(out, at, H - baseline - size * 0.27, at + w, H - baseline - size * 0.27, size * 0.06);
        }
        at += w;
    }
}

// ---- the file ----

/// The objects a PDF is made of, numbered from one, and written out with their offsets.
#[derive(Default)]
struct Objects {
    list: Vec<Vec<u8>>,
}

impl Objects {
    fn reserve(&mut self) -> usize {
        self.list.push(vec![]);
        self.list.len()
    }

    fn set(&mut self, n: usize, body: Vec<u8>) {
        self.list[n - 1] = body;
    }

    /// One of the three embedded faces: its file, its descriptor, its CID font, and the Type0 font
    /// that the page's text is set in. Returns the object number of the last.
    fn font(&mut self, name: &str, data: &'static [u8], italic: bool) -> usize {
        let face = Face::parse(data, 0).expect("an embedded font");
        let upem = f32::from(face.units_per_em());
        let scaled = |v: i16| (f32::from(v) * 1000.0 / upem).round() as i32;
        let bbox = face.global_bounding_box();
        let [x0, y0, x1, y1] = [bbox.x_min, bbox.y_min, bbox.x_max, bbox.y_max].map(scaled);
        let (ascender, descender) = (scaled(face.ascender()), scaled(face.descender()));
        let cap = scaled(face.capital_height().unwrap_or(700));
        let angle = face.italic_angle();
        let flags = if italic { 32 + 64 } else { 32 };

        let descriptor = self.reserve();
        let file = self.add_stream(data);
        let widths = widths(&face);
        let cid = self.reserve();
        let unicode = self.reserve();
        let type0 = self.reserve();
        let no = ["Geist", "Geist-Italic", "GeistMono"].iter().position(|n| *n == name).unwrap_or(0);
        let map = USED.with(|used| used.borrow()[no].clone());
        let body = stream(to_unicode(&map).as_bytes());
        self.set(unicode, body);

        self.set(descriptor, format!(
            "<< /Type /FontDescriptor /FontName /{name} /Flags {flags} /FontBBox [{x0} {y0} {x1} {y1}] /ItalicAngle {angle:.1} /Ascent {ascender} /Descent {descender} /CapHeight {cap} /StemV 80 /FontFile2 {file} 0 R >>"
        ).into_bytes());
        self.set(cid, format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {descriptor} 0 R /CIDToGIDMap /Identity /DW 500 /W {widths} >>"
        ).into_bytes());
        self.set(type0, format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {unicode} 0 R >>"
        ).into_bytes());
        type0
    }

    fn add_stream(&mut self, data: &[u8]) -> usize {
        self.list.push(stream(data));
        self.list.len()
    }

    fn write(self, info: usize) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::with_capacity(self.list.len());
        for (i, body) in self.list.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", self.list.len() + 1).bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        let trailer = format!("trailer\n<< /Size {} /Root 1 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n", self.list.len() + 1);
        out.extend(trailer.bytes());
        out
    }
}

/// A stream object, its length before its bytes.
fn stream(data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// A ToUnicode map for the glyphs a face drew: two-byte glyphs to the characters they stand for,
/// so a reader can select, copy and read out the text.
fn to_unicode(map: &std::collections::BTreeMap<u16, char>) -> String {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let pairs: Vec<(&u16, &char)> = map.iter().collect();
    for block in pairs.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", block.len()));
        for (gid, c) in block {
            let mut utf16 = [0u16; 2];
            let units = c.encode_utf16(&mut utf16);
            let hex: String = units.iter().map(|u| format!("{u:04X}")).collect();
            out.push_str(&format!("<{gid:04X}> <{hex}>\n"));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

/// The widths of every glyph, in thousandths of the font size, for the CID font's `/W` array.
fn widths(face: &Face<'_>) -> String {
    let upem = f32::from(face.units_per_em());
    let mut out = String::from("[0 [");
    for g in 0..face.number_of_glyphs() {
        let w = face.glyph_hor_advance(GlyphId(g)).map_or(0, |a| (f32::from(a) * 1000.0 / upem).round() as u16);
        out.push_str(&format!("{w} "));
    }
    out.push_str("]]");
    out
}

/// A line between two points, from the top of the page down.
fn stroke(out: &mut String, x1: f32, y1: f32, x2: f32, y2: f32, width: f32) {
    stroke_pdf(out, x1, H - y1, x2, H - y2, width);
}

fn stroke_pdf(out: &mut String, x1: f32, y1: f32, x2: f32, y2: f32, width: f32) {
    out.push_str(&format!("q {RAIL} {width:.2} w {x1:.2} {y1:.2} m {x2:.2} {y2:.2} l S Q\n"));
}

/// A box, from the top of the page down.
fn fill(out: &mut String, x: f32, top: f32, w: f32, h: f32, colour: &str) {
    out.push_str(&format!("q {colour} {x:.2} {:.2} {w:.2} {h:.2} re f Q\n", H - top - h));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Tree;

    #[test]
    fn the_fonts_are_embedded_and_the_text_is_glyphs() {
        let bytes = document("Bread and butter", "Journal", &Tree::parse("Bread and butter.\n"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/FontFile2"), "the faces are embedded");
        assert!(text.contains("/Identity-H"), "the text is set in glyphs");
        assert!(text.contains("/Widths") || text.contains("/W ["), "their widths are declared");
        assert!(!text.contains("Helvetica"), "no face is left to the reader");
        // The same page with bold is a different file: bold is drawn, not substituted.
        let mut tree = Tree::parse("Bread and **butter**.\n");
        assert!(tree.paragraphs().len() == 1);
        let bold = document("Bread and butter", "Journal", &tree);
        assert_ne!(bytes, bold);
        let _ = &mut tree;
    }

    #[test]
    fn a_page_survives_ghostscript() {
        let bytes = document("Bread", "Journal", &Tree::parse("Flour, water, salt.\n"));
        let dir = std::env::temp_dir().join(format!("whorl-pdf-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("page.pdf");
        std::fs::write(&path, &bytes).unwrap();
        let out = std::process::Command::new("gs")
            .args(["-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=nullpage"])
            .arg(&path)
            .output();
        if let Ok(out) = out {
            assert!(out.status.success(), "ghostscript read it: {}", String::from_utf8_lossy(&out.stderr));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
