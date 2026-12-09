//! How well some text matches what was typed.
//!
//! This is T3 Code's search (`packages/shared/src/paletteSearch.ts` in pingdotgg/t3code, MIT: see
//! `licences/t3code.txt`), on characters rather than UTF-16 units. Whole words beat the start of a
//! word, which beats the middle of one. Case, accents and curly quotes don't count. Quotes around
//! the whole query ask for exactly those words together. A typo is only forgiven when nothing
//! matches without one.

use std::ops::Range;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

const WHOLE_WORD: f32 = 1.0;
/// Text that is exactly the query.
pub const WHOLE_NAME: f32 = 1.5;
pub const PREFIX: f32 = 0.8;
const MID_WORD: f32 = 0.3;
const TYPO: f32 = 0.45;
/// Words typed without the space between them.
const JOINED: f32 = 0.6;
/// Words written together, as typed.
pub const PHRASE_BONUS: f32 = 0.25;
const NEAR_BONUS: f32 = 0.1;
/// About what a result shows.
const NEAR_SPAN: usize = 60;
const FILLER: [&str; 10] = ["a", "an", "and", "for", "in", "of", "on", "the", "to", "with"];

// ---- characters ----

/// An accent written as its own character. Vowel signs in other scripts aren't: they spell words.
fn is_accent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{fe20}'..='\u{fe2f}' | '\u{3099}' | '\u{309a}')
}

fn is_mark(c: char) -> bool {
    !c.is_ascii() && is_combining_mark(c) && !matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

fn is_letter(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    c.is_alphanumeric() && !is_mark(c)
}

/// Emoji can be searched for, so they start words too.
fn is_symbol(c: char) -> bool {
    matches!(c, '©' | '®' | '™' | '\u{2190}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}')
}

fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// Chinese and Japanese have no spaces, so every character starts a word.
fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

/// Thai, Lao, Burmese and Khmer don't either. A letter after a mark is the only start they show.
fn is_spaceless(c: char) -> bool {
    matches!(c, '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}')
}

/// `c` without its case or accent, or nothing for an accent on its own.
fn fold_char(c: char) -> Option<char> {
    if c.is_ascii() {
        return Some(c.to_ascii_lowercase());
    }
    if is_accent(c) {
        return None;
    }
    let mut parts = std::iter::once(c).nfkd().filter(|&p| !is_combining_mark(p));
    let plain = match (parts.next(), parts.next()) {
        (Some(one), None) => one,
        _ => c,
    };
    let mut low = plain.to_lowercase();
    let low = if low.len() == 1 { low.next().unwrap_or(plain) } else { plain };
    Some(match low {
        '‘' | '’' => '\'',
        '“' | '”' => '"',
        'ς' => 'σ',
        'ł' => 'l',
        'ø' => 'o',
        'đ' | 'ð' => 'd',
        'ħ' => 'h',
        'ı' => 'i',
        c => c,
    })
}

/// `text` as it's compared. Kept for everything written, so most of it never needs a closer look.
pub fn fold(text: &str) -> String {
    text.chars().filter_map(fold_char).collect()
}

fn starts_word(before: Option<char>, last: Option<char>, c: char, next: Option<char>) -> bool {
    if !is_letter(c) && !is_symbol(c) {
        return false;
    }
    let Some(last) = last else { return true };
    // The "s" of "Julius’s" isn't a word.
    if matches!(last, '\'' | '’') && before.is_some_and(is_letter) {
        return false;
    }
    let carries_on = is_letter(last) || is_joiner(last) || (is_mark(last) && is_letter(c) && !is_spaceless(c));
    !carries_on
        || (last.is_lowercase() && c.is_uppercase())
        || (last.is_uppercase() && c.is_uppercase() && next.is_some_and(char::is_lowercase))
        || last.is_numeric() != c.is_numeric()
        || is_cjk(c)
}

/// Some text, ready to be searched.
pub struct Field {
    text: Vec<char>,
    /// Where words start.
    starts: Vec<bool>,
    /// Where each character is in the source, and then where the source ends.
    at: Vec<usize>,
}

impl Field {
    pub fn new(source: &str) -> Field {
        // One pass: a character's word-start needs the next (source) character too, so each
        // character is held back by one until its successor (or the end) is known. Word starts
        // are worked out on the source characters — folding would lose the capital that marks
        // a camel-case word — while `text` holds the folded ones.
        let (mut text, mut at) = (Vec::with_capacity(source.len()), Vec::with_capacity(source.len() + 1));
        let mut starts = Vec::with_capacity(source.len());
        let (mut before, mut last, mut held): (Option<char>, Option<char>, Option<char>) = (None, None, None);
        for (i, c) in source.char_indices() {
            let Some(f) = fold_char(c) else { continue };
            if let Some(h) = held.take() {
                starts.push(starts_word(before, last, h, Some(c)));
                (before, last) = (last, Some(h));
            }
            held = Some(c);
            text.push(f);
            at.push(i);
        }
        if let Some(h) = held {
            starts.push(starts_word(before, last, h, None));
        }
        at.push(source.len());
        Field { text, starts, at }
    }

    /// The folded text and where each character came from, without working out word starts:
    /// for looking a needle up in it, where starts are never asked about.
    fn folded_only(source: &str) -> Field {
        let (mut text, mut at) = (Vec::with_capacity(source.len()), Vec::with_capacity(source.len() + 1));
        for (i, c) in source.char_indices() {
            if let Some(f) = fold_char(c) {
                text.push(f);
                at.push(i);
            }
        }
        at.push(source.len());
        Field { text, starts: vec![], at }
    }

    /// Ranges of the folded text, as ranges of the source.
    fn source(&self, mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
        ranges.sort_by_key(|r| r.start);
        let mut out: Vec<Range<usize>> = vec![];
        for r in ranges {
            match out.last_mut() {
                Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => out.push(r),
            }
        }
        out.into_iter().map(|r| self.at[r.start]..self.at[r.end]).collect()
    }

    fn finds<'a>(&'a self, token: &'a [char]) -> impl Iterator<Item = usize> + 'a {
        (0..(self.text.len() + 1).saturating_sub(token.len())).filter(move |&i| self.text[i..].starts_with(token))
    }

    /// Whether a match at `i` begins where a word does. Punctuation brings its own boundary.
    fn opens(&self, i: usize, token: &[char]) -> bool {
        self.starts[i] || !(is_letter(token[0]) || is_symbol(token[0]))
    }

    /// "किताब" doesn't end a word in "किताबें": a vowel sign carries it on.
    fn carries_on(&self, i: usize) -> bool {
        is_mark(self.text[i]) || (is_joiner(self.text[i]) && self.text.get(i + 1).is_some_and(|&c| is_letter(c)))
    }

    fn closes(&self, end: usize) -> bool {
        end >= self.text.len() || (!self.carries_on(end) && (self.starts[end] || !is_letter(self.text[end])))
    }

    fn word_end(&self, i: usize) -> usize {
        (i + 1..self.text.len()).find(|&n| self.starts[n] || !is_letter(self.text[n])).unwrap_or(self.text.len())
    }

    /// Where the letters run to, across the joins in "GitHub".
    fn run_end(&self, i: usize) -> usize {
        (i..self.text.len()).find(|&n| !is_letter(self.text[n]) && !self.carries_on(n)).unwrap_or(self.text.len())
    }

    /// `words` side by side, as whole words, whatever space is between them.
    fn phrase(&self, words: &[Vec<char>]) -> Option<Range<usize>> {
        let first = words.first()?;
        self.finds(first).filter(|&i| self.opens(i, first)).find_map(|start| {
            let mut end = start + first.len();
            for word in &words[1..] {
                let next = (end..self.text.len()).find(|&n| !self.text[n].is_whitespace()).filter(|&n| n > end)?;
                if !self.text[next..].starts_with(word) {
                    return None;
                }
                end = next + word.len();
            }
            self.closes(end).then_some(start..end)
        })
    }
}

// ---- one word ----

struct Hit {
    score: f32,
    /// More than one for words typed together.
    ranges: Vec<Range<usize>>,
}

/// One letter changed, added, missing or swapped with its neighbour. With `swap`, only swapped.
fn one_edit(a: &[char], b: &[char], swap: bool) -> bool {
    if a.len().abs_diff(b.len()) > usize::from(!swap) {
        return false;
    }
    let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[same..], &b[same..]);
    let swapped = a.len() > 1 && b.len() > 1 && a[0] == b[1] && a[1] == b[0] && a[2..] == b[2..];
    let rest = |s: &[char]| s.get(1..).unwrap_or_default().to_vec();
    swapped || (!swap && (a == b || rest(a) == rest(b) || rest(a) == b || a == rest(b)))
}

impl Field {
    /// The best place for `token`. Short ones have to start a word, so "del" doesn't find "model".
    fn token(&self, token: &[char], mid: bool, joined: bool, typos: bool, longest: usize) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        for i in self.finds(token) {
            let end = i + token.len();
            if self.opens(i, token) {
                if self.closes(end) {
                    return Some(Hit { score: WHOLE_WORD, ranges: vec![i..end] });
                }
                let score = 0.7 + 0.2 * token.len() as f32 / (self.run_end(end) - i) as f32;
                if best.as_ref().is_none_or(|b| score > b.score) {
                    best = Some(Hit { score, ranges: vec![i..end] });
                }
            } else if mid && token.len() >= 4 && best.is_none() {
                best = Some(Hit { score: MID_WORD, ranges: vec![i..end] });
            }
        }
        if best.as_ref().is_some_and(|b| b.score > MID_WORD) {
            return best;
        }
        joined.then(|| self.joined(token)).flatten().or_else(|| typos.then(|| self.typo(token, longest)).flatten()).or(best)
    }

    /// People rarely get the first letter wrong, so a typo keeps it unless it swaps the first two.
    /// Short words forgive a swap or a missing letter and nothing else. Numbers forgive nothing.
    /// Words longer than `token` by more than `longest` don't count.
    fn typo(&self, token: &[char], longest: usize) -> Option<Hit> {
        if token.len() < 3 || !token.iter().any(|c| c.is_alphabetic()) {
            return None;
        }
        let short = token.len() <= 4;
        let lengths = if short { vec![token.len(), token.len() + 1] } else { vec![token.len(), token.len() - 1, token.len() + 1] };
        (0..self.text.len()).filter(|&i| self.starts[i]).find_map(|i| {
            let first = self.text[i];
            if first != token[0] && !(token.len() > 3 && first == token[1] && self.text.get(i + 1) == Some(&token[0])) {
                return None;
            }
            let word = &self.text[i..self.run_end(i + 1)];
            if word.len() > token.len().saturating_add(longest) {
                return None;
            }
            let n = lengths.iter().copied().find(|&n| n <= word.len() && one_edit(token, &word[..n], short && n == token.len()))?;
            Some(Hit { score: TYPO, ranges: vec![i..i + n] })
        })
    }

    /// "icecream" for "ice cream". Two short words run together by chance, so unless it's at the
    /// very start the last has to be whole, or three letters of it, or the others that long.
    fn joined(&self, token: &[char]) -> Option<Hit> {
        (0..self.text.len()).filter(|&i| self.starts[i] && self.text[i] == token[0]).find_map(|start| {
            let (mut at, mut rest, mut runs) = (start, token, vec![]);
            while !rest.is_empty() && at < self.text.len() {
                let end = self.word_end(at);
                let word = &self.text[at..end];
                if word.starts_with(rest) {
                    runs.push(at..at + rest.len());
                    rest = &[];
                } else if let Some(more) = rest.strip_prefix(word) {
                    runs.push(at..end);
                    (rest, at) = (more, end);
                    // "dont" ends in the letters after the apostrophe of "don't".
                    if self.text.get(at) == Some(&'\'') && at + 1 < self.text.len() && self.text[at + 1..self.word_end(at + 1)].starts_with(rest) {
                        at += 1;
                    } else {
                        at = (at..self.text.len()).find(|&n| self.starts[n]).unwrap_or(self.text.len());
                    }
                } else {
                    return None;
                }
            }
            let last = runs.last().filter(|_| rest.is_empty() && runs.len() > 1)?;
            let sure = last.end == self.word_end(last.start) || last.len() >= 3 || !self.starts[..start].contains(&true) || runs[..runs.len() - 1].iter().all(|r| r.len() >= 3);
            sure.then_some(Hit { score: JOINED, ranges: runs })
        })
    }
}

// ---- what was typed ----

pub struct Query {
    folded: String,
    words: Vec<Vec<char>>,
    /// Each of `words`, to look for in folded text.
    plain: Vec<String>,
    /// Each word in three parts, for the typo screen in `might_match`.
    thirds: Vec<Vec<String>>,
    /// In double quotes: only these words, together.
    exact: bool,
}

impl Query {
    /// Nothing when there's nothing to look for.
    pub fn new(typed: &str) -> Option<Query> {
        let typed = typed.trim();
        let quote = |c: Option<char>| c.is_some_and(|c| "\"“”".contains(c));
        let exact = typed.chars().count() > 2 && quote(typed.chars().next()) && quote(typed.chars().next_back());
        let bare = typed.trim_matches(|c: char| c.is_whitespace() || "\"'`“”‘’".contains(c));
        let plain: Vec<String> = fold(&bare.nfc().collect::<String>()).split_whitespace().map(str::to_owned).collect();
        let words: Vec<Vec<char>> = plain.iter().map(|w| w.chars().collect()).collect();
        let thirds = words
            .iter()
            .map(|w| {
                let at = |n: usize| (n * w.len()) / 3;
                [0, 1, 2, 3].windows(2).map(|p| w[at(p[0])..at(p[1])].iter().collect()).collect()
            })
            .collect();
        (!plain.is_empty()).then(|| Query { folded: plain.join(" "), words, plain, thirds, exact })
    }

    /// What was typed, in the form it's remembered in.
    pub fn folded(&self) -> &str {
        &self.folded
    }

    pub fn is_exact(&self) -> bool {
        self.exact
    }

    /// "walk to the bakery" doesn't need a "the", unless that's all there is.
    fn is_filler(&self, n: usize) -> bool {
        let filler = |w: &String| FILLER.contains(&w.as_str());
        filler(&self.plain[n]) && !self.plain.iter().all(filler)
    }

    /// The words that have to be there.
    pub fn needed(&self) -> impl Iterator<Item = usize> {
        (0..self.words.len()).filter(|&n| !self.is_filler(n))
    }

    /// Whether word `n` is anywhere in some folded text.
    pub fn is_in(&self, n: usize, folded: &str) -> bool {
        folded.contains(&self.plain[n])
    }

    /// Whether every needed word could match in `folded` once typos are forgiven: each one is
    /// either there, run together with the next word (so it's in the letters with the spaces
    /// taken out), or within one edit of a word there — and one edit touches at most two of a
    /// word's three parts, so a word that close still contains one part whole. A screen, not a
    /// match: it only ever says no when no match is possible.
    pub fn might_match(&self, folded: &str) -> bool {
        let letters: Vec<char> = folded.chars().filter(|&c| c.is_alphanumeric() || is_mark(c) || is_joiner(c) || is_symbol(c)).collect();
        self.needed().all(|n| {
            let w = &self.words[n];
            folded.contains(&self.plain[n])
                || letters.windows(w.len()).any(|x| x == w.as_slice())
                || (w.len() >= 3 && self.thirds[n].iter().any(|s| !s.is_empty() && folded.contains(s.as_str())))
        })
    }

    /// Too short to say much on its own.
    fn is_slight(&self, n: usize) -> bool {
        let w = &self.words[n];
        w.len() < 3 && !(w.len() == 2 && w.iter().any(|&c| is_cjk(c) || matches!(c, '\u{ac00}'..='\u{d7af}')))
    }

    pub fn has_letters(&self) -> bool {
        self.words.iter().any(|w| w.len() >= 3 && w[0].is_alphabetic())
    }
}

// ---- names ----

pub struct Match {
    pub quality: f32,
    /// Every word is there, whole.
    pub whole: bool,
    /// Every word is there at the start of one, with no typo.
    pub strong: bool,
    /// What matched, in the source.
    pub marks: Vec<Range<usize>>,
}

/// A name: a note's title, a day or a command, and other words it goes by. Inside a word only
/// counts with `mid`: in a command it reads as junk ("arch" in "Search").
pub fn name(q: &Query, name: &Field, also: &[&str], mid: bool, typos: bool) -> Option<Match> {
    if q.exact {
        let r = name.phrase(&q.words)?;
        let bonus = if r == (0..name.text.len()) { WHOLE_NAME - WHOLE_WORD } else if q.words.len() > 1 { PHRASE_BONUS } else { 0.0 };
        return Some(Match { quality: WHOLE_WORD + bonus, whole: true, strong: true, marks: name.source(vec![r]) });
    }
    let also: Vec<Field> = also.iter().map(|a| Field::new(a)).collect();
    // Short words only match another name that's exactly them, or "co" would list everything.
    let short = q.needed().map(|n| q.words[n].len()).sum::<usize>() < 4;
    let (mut total, mut counted, mut whole, mut strong, mut ranges) = (0.0, 0, true, true, vec![]);
    for (n, word) in q.words.iter().enumerate() {
        let hit = name.token(word, mid, true, typos, usize::MAX);
        let other = also.iter().filter_map(|f| f.token(word, false, false, false, 0)).map(|h| h.score).fold(0.0, f32::max);
        let other = if other >= if short { WHOLE_WORD } else { 0.7 } { other } else { 0.0 };
        let here = hit.as_ref().map_or(0.0, |h| h.score);
        let best = here.max(other * if short { 0.8 } else { 0.6 });
        if best == 0.0 {
            if q.is_filler(n) {
                continue;
            }
            return None;
        }
        strong &= here.max(other) >= 0.7;
        whole &= q.is_filler(n) || (word.len() >= 3 && best >= WHOLE_WORD);
        total += best;
        counted += 1;
        ranges.extend(hit.into_iter().flat_map(|h| h.ranges));
    }
    let mut quality = total / counted as f32;
    let text: String = name.text.iter().collect();
    if text == q.folded {
        quality += WHOLE_NAME - WHOLE_WORD;
    } else if q.words.len() > 1 && text.contains(&q.folded) {
        quality += PHRASE_BONUS;
    }
    Some(Match { quality, whole, strong, marks: name.source(ranges) })
}

// ---- writing ----

pub struct Passage {
    /// 1 when every word is there whole, less when one only starts a word or is inside one, and
    /// more when they're written together or close by.
    pub quality: f32,
    /// The shortest stretch of the source with every word in it.
    pub span: Range<usize>,
}

impl Field {
    /// Every place `word` sits as well as it does anywhere, and how well that is.
    fn places(&self, q: &Query, n: usize, typos: bool) -> Option<(f32, Vec<Range<usize>>)> {
        let word = &q.words[n];
        let (mut best, mut at) = (0.0, vec![]);
        for i in self.finds(word) {
            let end = i + word.len();
            let score = if !self.opens(i, word) { MID_WORD } else if self.closes(end) { WHOLE_WORD } else { PREFIX };
            if score > best {
                (best, at) = (score, vec![]);
            }
            if score == best {
                at.push(i..end);
            }
        }
        // "fts" isn't in "drafts".
        if best == MID_WORD && word.len() < 4 {
            best = 0.0;
        }
        if best <= MID_WORD && typos {
            // Any long text has a word that starts something like this, so it has to be most of one.
            if let Some(hit) = self.joined(word).or_else(|| self.typo(word, 3)) {
                return Some((hit.score, vec![hit.ranges[0].start..hit.ranges[hit.ranges.len() - 1].end]));
            }
        }
        (best > 0.0).then_some((best, at))
    }
}

/// Whether one piece of writing has everything in it, and where.
pub fn passage(q: &Query, text: &Field, typos: bool) -> Option<Passage> {
    let phrase = if q.words.len() > 1 || q.exact { text.phrase(&q.words) } else { None };
    if q.exact && phrase.is_none() {
        return None;
    }
    // Slight words only narrow it down, so results don't jump about as the next word is typed.
    let all_slight = q.needed().all(|n| q.is_slight(n));
    let (mut quality, mut counted, mut places) = (WHOLE_WORD, 0, vec![]);
    for n in q.needed() {
        let (score, at) = text.places(q, n, typos && !q.exact)?;
        if all_slight && score < WHOLE_WORD {
            return None;
        }
        if all_slight || !q.is_slight(n) {
            quality = quality.min(score);
            counted += 1;
        }
        places.push(at);
    }
    let source = |r: Range<usize>| text.at[r.start]..text.at[r.end];
    if let Some(r) = phrase {
        let bonus = if q.words.len() > 1 { PHRASE_BONUS } else { 0.0 };
        return Some(Passage { quality: quality + bonus, span: source(r) });
    }
    let span = shortest(&places);
    let near = counted > 1 && span.len() <= NEAR_SPAN;
    Some(Passage { quality: quality + if near { NEAR_BONUS } else { 0.0 }, span: source(span) })
}

/// Whether word `n` starts a word somewhere in `text`.
pub fn has_word(q: &Query, n: usize, text: &Field) -> bool {
    text.places(q, n, false).is_some_and(|p| p.0 >= PREFIX)
}

/// What to light up in a piece of writing, whether or not all of it's there.
pub fn marks(q: &Query, text: &Field, typos: bool) -> Vec<Range<usize>> {
    if q.exact {
        return text.source(text.phrase(&q.words).into_iter().collect());
    }
    let all_slight = q.needed().all(|n| q.is_slight(n));
    let places = q.needed().filter(|&n| all_slight || !q.is_slight(n)).filter_map(|n| text.places(q, n, typos));
    text.source(places.flat_map(|p| p.1).collect())
}

/// Every place `typed` is in `text`, one after another, as bytes of `text`. Case, accents and
/// curly quotes don't count, as in search.
pub fn occurrences(typed: &str, text: &str) -> Vec<Range<usize>> {
    let needle: Vec<char> = fold(&typed.nfc().collect::<String>()).chars().collect();
    occurrences_of(&needle, text)
}

/// Every place a folded `needle` is in `text`. Split out so a caller looking the same needle up
/// in many blocks folds it once, not once per block.
pub fn occurrences_of(needle: &[char], text: &str) -> Vec<Range<usize>> {
    let mut out = vec![];
    if needle.is_empty() {
        return out;
    }
    let field = Field::folded_only(text);
    let mut i = 0;
    while i + needle.len() <= field.text.len() {
        if field.text[i..i + needle.len()] == needle[..] {
            out.push(field.at[i]..field.at[i + needle.len()]);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

/// `typed` folded the way `occurrences` folds it, for `occurrences_of`.
pub fn folded_needle(typed: &str) -> Vec<char> {
    fold(&typed.nfc().collect::<String>()).chars().collect()
}

/// The shortest stretch with one place of each word in it.
fn shortest(places: &[Vec<Range<usize>>]) -> Range<usize> {
    let mut hits: Vec<(usize, &Range<usize>)> = places.iter().enumerate().flat_map(|(n, at)| at.iter().map(move |r| (n, r))).collect();
    hits.sort_by_key(|h| h.1.start);
    let mut counts = vec![0; places.len()];
    let (mut left, mut best) = (0, None::<Range<usize>>);
    for &(n, r) in &hits {
        counts[n] += 1;
        while counts.iter().all(|&c| c > 0) {
            let (first, from) = hits[left];
            if best.as_ref().is_none_or(|b| r.end.max(from.end) - from.start < b.len()) {
                best = Some(from.start..r.end.max(from.end));
            }
            counts[first] -= 1;
            left += 1;
        }
    }
    best.unwrap_or(0..0)
}

/// `text` on one line from a little before `span`, and what to light up in it.
pub fn snippet(q: &Query, text: &str, span: &Range<usize>, typos: bool) -> (String, Vec<Range<usize>>) {
    let before = &text[..span.start];
    let mut from = 0;
    if before.chars().count() > 28 {
        let back = before.char_indices().rev().nth(19).map_or(0, |c| c.0);
        from = before[back..].find(char::is_whitespace).map_or(span.start, |n| back + n);
    }
    // A line is never this long.
    let line = text[from..].chars().take(400).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let line = if from > 0 { format!("…{line}") } else { line };
    let lit = marks(q, &Field::new(&line), typos);
    (line, lit)
}

// ---- order ----

/// Whole names, then words, then typos, then the middles of words.
pub fn class(quality: f32) -> u8 {
    if quality >= WHOLE_NAME { 3 } else if quality >= 0.7 { 2 } else if quality >= 0.4 { 1 } else { 0 }
}

/// How much being recent lifts a match: 2 for now, halving towards 1 every two weeks.
pub fn recency(days: f32) -> f32 {
    1.0 + 2f32.powf(-days.max(0.0) / 14.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The titles that match, best first, as T3 Code's tests list them.
    fn rank<'a>(query: &str, titles: &[&'a str]) -> Vec<&'a str> {
        let Some(q) = Query::new(query) else { return vec![] };
        let all = |typos| titles.iter().filter_map(|t| Some((*t, name(&q, &Field::new(t), &[], true, typos)?))).collect::<Vec<_>>();
        let mut found = all(false);
        if !found.iter().any(|f| f.1.strong) {
            found = all(true);
        }
        found.sort_by(|a, b| b.1.quality.total_cmp(&a.1.quality));
        found.into_iter().map(|f| f.0).collect()
    }

    fn at(text: &str, query: &str) -> Option<(f32, usize)> {
        passage(&Query::new(query)?, &Field::new(text), false).map(|p| (p.quality, p.span.start))
    }

    #[test]
    fn whole_words_then_starts_then_middles() {
        assert_eq!(rank("auth", &["Fix oauth redirect", "Authentication cleanup", "Share auth across worktrees"]), ["Share auth across worktrees", "Authentication cleanup", "Fix oauth redirect"]);
        assert_eq!(rank("किताब", &["मेरी किताबें", "मेरी किताब"]), ["मेरी किताब", "मेरी किताबें"]);
        assert_eq!(rank("del", &["model"]), [""; 0]);
    }

    #[test]
    fn one_typo_when_nothing_else_matches() {
        for (query, title) in [
            ("railwya", "Hosting alternatives to Railway"), ("trim mpc", "Trim MCP model lists"), ("drga", "Restore drag handles"), ("t3coed", "t3code perf audit"), ("oath2", "Fix oauth2 redirect"),
            ("srv", "Server restart"), ("sidb", "Fix sidebar lag"), ("fix the sidebar", "Fix Sidebar Lag"), ("don't", "Don’t merge yet"), ("dont", "Don’t merge yet"),
            ("vscodesettings", "VS Code's settings"), ("githbu", "GitHub API usage"), ("macso", "Fix macOS window"), ("fixsid", "Feature: Fix sidebar lag"), ("cafe", "Le Café"), ("resume", "My re\u{301}sume\u{301}"),
            ("搜索", "实现全文搜索"),
        ] {
            assert_eq!(rank(query, &[title, "Other"]), [title], "{query}");
        }
        for (query, title) in [("ing", "Nightly build fix"), ("cron", "Config cleanup"), ("the", "Fix sidebar lag"), ("fsl", "Fix sidebar lag"), ("22889", "#22189"), ("inth", "Work in threads")] {
            assert_eq!(rank(query, &[title]), [""; 0], "{query}");
        }
        assert_eq!(rank("ilde", &["Typesafe App Builder", "De-risk idle tunnel cleanup"])[0], "De-risk idle tunnel cleanup");
        assert_eq!(rank("cmd enter", &["Fix Cmd+Enter", "Open links external"]), ["Fix Cmd+Enter"]);
        assert_eq!(rank(&format!("{}b", "a".repeat(4500)), &[&format!("{}end", "a'a ".repeat(3000))]), [""; 0]);
    }

    #[test]
    fn quotes_ask_for_exactly_that() {
        let titles = ["Fix sidebar lag", "Sidebar scroll lag", "Fix sidebar lagging", "Lag in the sidebar"];
        assert_eq!(rank("\"sidebar lag", &titles).len(), 4);
        assert_eq!(rank("“Sidebar  Lag”", &titles), ["Fix sidebar lag"]);
        assert_eq!(rank("\"sidebra lag\"", &titles), [""; 0]);
        assert!(Query::new("\"\"").is_none() && Query::new(" ' ").is_none());
    }

    #[test]
    fn writing_is_graded_by_how_its_words_sit() {
        for (text, query, want) in [
            ("model mode mode", "mode", Some((1.0, 6))), ("xmode model models", "mode", Some((0.8, 6))), ("xmode ymode", "mode", Some((0.3, 1))), ("the theme", "he", None), ("he theme", "he", Some((1.0, 0))),
            ("saved two drafts", "fts", None), ("same same same", "same same", Some((1.25, 0))), ("gannet’s", "gannet's", Some((1.0, 0))), ("the missing osprey files", "\"missing osprey files\"", Some((1.25, 4))),
            ("Missing osprey\n  files", "“missing osprey files”", Some((1.25, 0))), ("missing the osprey files", "\"missing osprey files\"", None), ("changed files", "\"file\"", None),
            ("quickFix JSONSchema", "\"fix JSON\"", Some((1.25, 5))), ("Open शक्\u{200d}ति", "\"open शक्\"", None), ("Le Café open late", "cafe open", Some((1.25, 3))),
            ("dev notes: vp is slow, run it", "vp run dev", Some((1.1, 0))), ("Switch off the connection", "switch on", Some((1.0, 0))), ("Fix circle rendering", "fix ci", Some((1.0, 0))),
        ] {
            assert_eq!(at(text, query), want, "{query} in {text}");
        }
        let far = format!("The lakebed app. {}Lakebed page perf is slow", "Notes. ".repeat(30));
        assert!(far[at(&far, "lakebed perf").unwrap().1..].starts_with("Lakebed page"));
    }

    /// The screens `journal::search` rules blocks out with must never rule out a block the
    /// search itself would have matched, typos forgiven or not.
    #[test]
    fn the_screens_never_rule_out_a_match() {
        let texts = [
            "model mode mode", "quickFix JSONSchema", "an ice cream van", "icecream van", "the dont panic guide",
            "gannet’s wings", "Le Café open late", "saved two drafts quickly", "a zzz top and a zebra",
            "observatory", "diﬀerent spellings", "the lakebed page perf is slow", "Fix Cmd+Enter now",
        ];
        let queries = ["mode", "modle", "icecream", "ice crem", "fix", "json", "gannets", "gannet's", "cafe", "observ", "xyz", "zzzz", "daft", "fts", "lakebed perf", "\"cmd enter\"", "diﬀerent", "different", "dont", "zebra"];
        for text in texts {
            for query in queries {
                let Some(q) = Query::new(query) else { continue };
                let field = Field::new(text);
                let folded = fold(text);
                if passage(&q, &field, true).is_some() {
                    assert!(q.might_match(&folded), "typo screen ruled out {query:?} in {text:?}");
                }
                if passage(&q, &field, false).is_some() {
                    assert!(q.needed().all(|n| q.is_in(n, &folded)), "exact screen ruled out {query:?} in {text:?}");
                }
            }
        }
    }

    #[test]
    fn occurrences_at_their_edges() {
        assert!(occurrences("longer than the text", "short").is_empty());
        assert!(occurrences("x", "").is_empty());
        assert_eq!(occurrences("aa", "aaa").len(), 1);
        // A needle that folds away to nothing is not a match anywhere.
        assert!(occurrences("\u{301}", "cafe\u{301}").is_empty());
        // At the very start there is nothing before to cut off, and no ellipsis.
        let q = Query::new("cafe").unwrap();
        let (line, _) = snippet(&q, "Cafe was shut", &(0..4), false);
        assert_eq!(line, "Cafe was shut");
    }

    #[test]
    fn a_snippet_shows_the_match() {
        let text = format!("{}and the\nCafe\u{301} was shut", "é word ".repeat(40));
        let q = Query::new("cafe shut").unwrap();
        let p = passage(&q, &Field::new(&text), false).unwrap();
        let (line, lit) = snippet(&q, &text, &p.span, false);
        assert!(line.starts_with('…') && line.ends_with("and the Cafe\u{301} was shut"), "{line}");
        assert_eq!(lit.iter().map(|r| &line[r.clone()]).collect::<Vec<_>>(), ["Cafe\u{301}", "shut"]);
    }
}
