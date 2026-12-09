//! A page as a PDF, made here. Rune's print support takes pictures and PDFs, not text, and it
//! can't print HTML on Linux. The four fonts are the standard ones every reader has, so nothing is
//! embedded, and each line is wrapped to their widths.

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
/// The height of capitals in Helvetica, as a share of the font size.
const CAP: f32 = 0.718;
/// Greys, as the PDF writes them: the text, the quiet lines, and the rails between thoughts.
const INK: &str = "0 g";
const MUTED: &str = "0.45 g";
const RAIL: &str = "0.7 G";

/// The page as a PDF document. `title` is its name and `kicker` the small line above it.
pub fn document(title: &str, kicker: &str, tree: &Tree) -> Vec<u8> {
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
                show(out, &row, x, self.y, look.size, look.lh, if look.quote { "0.3 g" } else { INK });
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

        // The objects, from 1. Pages come after the fonts and the information, as pairs of page and content.
        let first_page = 9;
        let kids: Vec<String> = (0..total).map(|i| format!("{} 0 R", first_page + 2 * i)).collect();
        let mut objects: Vec<String> = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            format!("<< /Type /Pages /Kids [{}] /Count {total} >>", kids.join(" ")),
        ];
        for base in ["Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Courier", "Helvetica-BoldOblique"] {
            objects.push(format!("<< /Type /Font /Subtype /Type1 /BaseFont /{base} /Encoding /WinAnsiEncoding >>"));
        }
        let mut hex = String::from("FEFF");
        for unit in title.encode_utf16() {
            hex.push_str(&format!("{unit:04X}"));
        }
        objects.push(format!("<< /Title <{hex}> /Creator (Whorl) /Producer (Whorl) >>"));
        for (i, content) in pages.iter().enumerate() {
            let contents = first_page + 2 * i + 1;
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {W} {H}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R /F5 7 0 R >> >> /Contents {contents} 0 R >>"
            ));
            objects.push(format!("<< /Length {} >>\nstream\n{content}endstream", content.len()));
        }

        let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = vec![];
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R /Info 8 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
        out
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

/// How wide a character is, in points at `size`, in the font it's set in.
fn advance(c: char, style: Style, size: f32) -> f32 {
    let units = if style.code { 600.0 } else { helvetica(c) * if style.bold { 1.08 } else { 1.0 } };
    units * size / 1000.0
}

/// Helvetica's widths for the printable ASCII characters, from a space to a tilde.
const WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

fn helvetica(c: char) -> f32 {
    match c {
        ' '..='~' => f32::from(WIDTHS[c as usize - 32]),
        '‘' | '’' => 222.0,
        '“' | '”' | '„' => 333.0,
        '•' => 350.0,
        '—' | '…' | '™' => 1000.0,
        // Anything else, which is a letter with an accent or stands in for one.
        _ => 556.0,
    }
}

/// The byte a character is written as in WinAnsi, the encoding of these fonts. Anything it has no
/// place for is a question mark.
fn winansi(c: char) -> u8 {
    match c {
        '\t' => b' ',
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as u8,
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8a,
        '‹' => 0x8b,
        'Œ' => 0x8c,
        'Ž' => 0x8e,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9a,
        '›' => 0x9b,
        'œ' => 0x9c,
        'ž' => 0x9e,
        'Ÿ' => 0x9f,
        _ => b'?',
    }
}

fn font(style: Style) -> &'static str {
    match (style.code, style.bold, style.italic) {
        (true, ..) => "F4",
        (false, true, true) => "F5",
        (false, true, false) => "F2",
        (false, false, true) => "F3",
        (false, false, false) => "F1",
    }
}

fn chars(text: &str) -> Vec<(char, Style)> {
    text.chars().map(|c| (c, Style::default())).collect()
}

/// Writes a row of text with its left edge at `x` and its line's top at `top`, which is `lh` tall.
fn show(out: &mut String, row: &[(char, Style)], x: f32, top: f32, size: f32, lh: f32, colour: &str) {
    let baseline = top + (lh + CAP * size) / 2.0;
    let mut at = x;
    let mut i = 0;
    while i < row.len() {
        let style = row[i].1;
        let mut text = String::new();
        let mut w = 0.0;
        while i < row.len() && row[i].1 == style {
            let (c, s) = row[i];
            text.push_str(&literal(c));
            w += advance(c, s, size);
            i += 1;
        }
        out.push_str(&format!("BT /{} {size:.2} Tf {colour} {at:.2} {:.2} Td ({text}) Tj ET\n", font(style), H - baseline));
        if style.underline {
            stroke_pdf(out, at, H - baseline - size * 0.12, at + w, H - baseline - size * 0.12, size * 0.06);
        }
        if style.strike {
            stroke_pdf(out, at, H - baseline - size * 0.27, at + w, H - baseline - size * 0.27, size * 0.06);
        }
        at += w;
    }
}

/// A character as it's written inside a PDF string.
fn literal(c: char) -> String {
    match winansi(c) {
        b @ (b'(' | b')' | b'\\') => format!("\\{}", b as char),
        b @ 0x20..=0x7e => (b as char).to_string(),
        b => format!("\\{b:03o}"),
    }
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
