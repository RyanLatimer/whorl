//! Exporting a page, as HTML or as a PDF. Both show it as it reads on screen: each paragraph, and
//! under it the thoughts it set off, indented.

use rune::{Block, Mark, MarkRange, TextEdit};

use crate::tree::{Id, Tree};

/// Which file to make.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Html,
    Pdf,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Html => "html",
            Format::Pdf => "pdf",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Html => "HTML",
            Format::Pdf => "PDF",
        }
    }
}

/// The page as the bytes of a file. `title` is the page's name, and `kicker` the small line over it.
pub fn render(format: Format, title: &str, kicker: &str, tree: &Tree) -> Vec<u8> {
    match format {
        Format::Html => html(title, kicker, tree).into_bytes(),
        Format::Pdf => crate::pdf::document(title, kicker, tree),
    }
}

/// How a character is set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
}

/// What kind of paragraph a line of writing is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Text,
    Heading(u8),
    Quote,
    Code,
    /// A bullet at its nesting level.
    Bullet(u8),
    /// A numbered item, at its level and its number.
    Numbered(u8, u32),
    Rule,
}

/// A paragraph of a block: one line, or several where a line was broken with Shift Enter.
pub struct Para {
    pub kind: Kind,
    pub lines: Vec<Vec<(char, Style)>>,
}

/// The paragraphs of a block's writing, each character with how it's set.
pub fn paras(body: &TextEdit) -> Vec<Para> {
    let mut out: Vec<Para> = vec![];
    // How far each level of numbered list has got to.
    let mut count = [0u32; 4];
    for info in body.paragraphs() {
        let kind = match info.block {
            Block::Paragraph => Kind::Text,
            Block::Heading(n) => Kind::Heading(n),
            Block::Quote => Kind::Quote,
            Block::Code => Kind::Code,
            Block::Bullet(l) => Kind::Bullet(l),
            Block::Numbered(l) => {
                let level = usize::from(l).min(3);
                count[level] += 1;
                count[level + 1..].fill(0);
                Kind::Numbered(l, count[level])
            }
            Block::Rule => Kind::Rule,
        };
        // Anything but a numbered item starts the count again.
        if !matches!(info.block, Block::Numbered(_)) {
            count = [0; 4];
        }
        let code = info.block == Block::Code;
        let chars: Vec<(char, Style)> = if info.block == Block::Rule {
            vec![]
        } else {
            let start = info.range.start;
            body.text[info.range.clone()].char_indices().map(|(i, c)| (c, style_at(body.marks(), start + i, code))).collect()
        };
        match out.last_mut() {
            Some(prev) if info.soft_break && prev.kind == kind => prev.lines.push(chars),
            _ => out.push(Para { kind, lines: vec![chars] }),
        }
    }
    out
}

fn style_at(marks: &[MarkRange], at: usize, code: bool) -> Style {
    let mut s = Style { code, ..Style::default() };
    for m in marks.iter().filter(|m| m.start <= at && at < m.end) {
        match m.mark {
            Mark::Bold => s.bold = true,
            Mark::Italic => s.italic = true,
            Mark::Underline | Mark::Link(_) => s.underline = true,
            Mark::Strike => s.strike = true,
            Mark::Code => s.code = true,
            // Colours and pills are set as plain text.
            _ => {}
        }
    }
    s
}

const CSS: &str = "
:root { color-scheme: light dark; --page: #fff; --ink: #0a0a0a; --soft: #3a3a3a; --muted: #737373; --wire: #b0b0b0; --line: #e5e5e5; }
@media (prefers-color-scheme: dark) { :root { --page: #000; --ink: #ededed; --soft: #c4c4c4; --muted: #8f8f8f; --wire: #525252; --line: #262626; } }
* { box-sizing: border-box; }
body { margin: 0; background: var(--page); color: var(--ink); font: 400 17px/1.65 Geist, system-ui, sans-serif; -webkit-font-smoothing: antialiased; }
main { max-width: 40rem; margin: 0 auto; padding: 4.5rem 1.25rem 6rem; }
.kicker { margin: 0 0 .7rem; font-size: .72rem; letter-spacing: .12em; text-transform: uppercase; color: var(--muted); }
h1 { margin: 0 0 2.75rem; font-size: 2.1rem; line-height: 1.2; font-weight: 400; letter-spacing: -.01em; }
.block { margin: 0 0 1.75rem; }
.writing > :first-child, .said > :first-child { margin-top: 0; }
.writing p, .writing ul, .writing ol, .writing blockquote, .writing pre { margin: 0 0 .9em; }
.writing ul, .writing ol { padding-left: 1.4em; }
.writing h1, .writing h2, .writing h3, .writing h4, .writing h5, .writing h6 { margin: 1.4em 0 .5em; font-weight: 400; line-height: 1.25; }
.writing h1 { font-size: 1.6rem; } .writing h2 { font-size: 1.3rem; } .writing h3 { font-size: 1.15rem; }
.writing blockquote { margin-left: 0; padding-left: 1em; border-left: 2px solid var(--wire); color: var(--soft); }
.writing hr { border: 0; border-top: 1px solid var(--line); margin: 1.6em 0; }
.writing a { color: inherit; text-decoration-color: var(--wire); }
code, pre { font-family: ui-monospace, Menlo, Consolas, monospace; font-size: .86em; }
code { background: rgba(127, 127, 127, .14); padding: .08em .3em; border-radius: 3px; }
pre { background: rgba(127, 127, 127, .10); padding: .8em 1em; border-radius: 4px; overflow-x: auto; white-space: pre-wrap; }
pre code { background: none; padding: 0; }
.thoughts { list-style: none; margin: .4rem 0 0 .45rem; padding: 0 0 0 1.5rem; border-left: 1px solid var(--wire); }
.thought { position: relative; margin: 0 0 .55rem; font-size: .88em; line-height: 1.55; }
.thought::before { content: ''; position: absolute; left: -1.5rem; top: .8em; width: 1.25rem; border-top: 1px solid var(--wire); }
.said p, .said ul, .said ol, .said blockquote, .said pre { margin: 0 0 .4em; }
.said ul, .said ol { padding-left: 1.2em; }
.said blockquote { margin-left: 0; padding-left: .8em; border-left: 2px solid var(--wire); color: var(--soft); }
@media print { body { font-size: 11pt; } main { max-width: none; padding: 0; } .block, .thought { break-inside: avoid; } }
";

fn html(title: &str, kicker: &str, tree: &Tree) -> String {
    let font = base64(include_bytes!("../assets/fonts/Geist.ttf"));
    let mut out = String::from("<!doctype html>\n<html lang=\"en-GB\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str(&format!("<title>{}</title>\n<style>\n", esc(title)));
    out.push_str(&format!("@font-face {{ font-family: \"Geist\"; src: url(data:font/ttf;base64,{font}) format(\"truetype\"); font-weight: 100 900; }}\n"));
    out.push_str(CSS);
    out.push_str("</style>\n</head>\n<body>\n<main>\n");
    if !kicker.is_empty() {
        out.push_str(&format!("<p class=\"kicker\">{}</p>\n", esc(kicker)));
    }
    out.push_str(&format!("<h1>{}</h1>\n<div class=\"entry\">\n", esc(title)));
    for &id in tree.paragraphs() {
        out.push_str("<section class=\"block\">\n<div class=\"writing\">");
        out.push_str(&tree[id].body.to_html());
        out.push_str("</div>\n");
        thoughts(tree, id, &mut out);
        out.push_str("</section>\n");
    }
    out.push_str("</div>\n</main>\n</body>\n</html>\n");
    out
}

/// The thoughts that came from `id`, each with the ones that came from it, nested under it.
fn thoughts(tree: &Tree, id: Id, out: &mut String) {
    let kids = &tree[id].kids;
    if kids.is_empty() {
        return;
    }
    out.push_str("<ul class=\"thoughts\">\n");
    for &kid in kids {
        out.push_str("<li class=\"thought\"><div class=\"said\">");
        out.push_str(&tree[kid].body.to_html());
        out.push_str("</div>\n");
        thoughts(tree, kid, out);
        out.push_str("</li>\n");
    }
    out.push_str("</ul>\n");
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Standard base64, for putting the font in the page itself.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for chunk in bytes.chunks(3) {
        let n = u32::from(chunk[0]) << 16 | u32::from(*chunk.get(1).unwrap_or(&0)) << 8 | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
    }
}
