//! Sentences: the boundaries inside a paragraph, from its tokens, its lines and the lists of a language

use std::cell::OnceCell;
use std::ops::Range;

use crate::Span;
use crate::document::{Line, LineBreak};
use crate::lang::{DigitGroups, Tables};
use crate::layout::is_separator;
use crate::tokens::{Exceptions, glyphs, is_alpha, is_emoji, is_mark, is_word};

/// Marks that start a list item at the beginning of a line
const BULLETS: &str = "-‐‒–—―−•·*▪◦‣●■►▸→✓✔";

/// A list item number has at most this many digits; a longer one is a year or an amount
const MAX_ITEM_DIGITS: usize = 3;

/// How far the first item of a series is read for its final mark, which a text may lack
const MAX_ITEM_TOKENS: usize = 256;

/// The tokens after the end of a sentence that the rules of its end read, with room to spare: the farthest they read is
/// MAX_ITEM_TOKENS, so a sentence that ends this far before the end of a text ends there as in a longer one
pub(crate) const LOOKAHEAD: usize = 2 * MAX_ITEM_TOKENS;

/// A block is verse with at least this many rhyming lines, or one pair in a stanza of as many lines
const MIN_RHYMES: usize = 4;

/// How far apart two rhyming lines may stand: AABB, ABAB and ABBA all fit
const RHYME_WINDOW: usize = 3;
/// The lines on each side of a line break whose text tells verse and text wrapped at the width of the page: a paragraph
/// of up to twice as many lines is read whole, and a longer one around each break
pub(crate) const LINE_WINDOW: usize = 128;

/// A token of final marks: «.», «?!», «...», «…»
fn is_final(piece: &str) -> bool {
    piece
        .chars()
        .all(|character| matches!(character, '.' | '!' | '?' | '…'))
}

/// A quote written as an HTML entity: «&quot;», «&#39;&#39;»
fn is_entity(piece: &str) -> bool {
    piece.len() > 2 && piece.starts_with('&') && piece.ends_with(';')
}

/// A closing quote or bracket, which stays with the final mark before it
fn is_closing(piece: &str) -> bool {
    matches!(
        piece,
        "»" | "”" | "“" | "\"" | "'" | "''" | ")" | "]" | "}" | "’" | "›"
    ) || is_entity(piece)
}

pub(crate) fn is_opening(piece: &str) -> bool {
    matches!(
        piece,
        "«" | "„" | "“" | "\"" | "'" | "``" | "(" | "[" | "{" | "‘" | "‹"
    ) || is_entity(piece)
}

fn is_dash(piece: &str) -> bool {
    piece
        .chars()
        .all(|character| matches!(character, '-' | '‐' | '‒' | '–' | '—' | '―' | '−'))
}

/// An emoji or an emoticon: «😀», «:)», «)))»; decided by the first byte, as it runs for every token
fn is_emoticon(piece: &str, tables: &Tables) -> bool {
    let bytes = piece.as_bytes();
    let face = match bytes.first() {
        Some(b':' | b';' | b'=') => bytes.len() > 1,
        Some(&bracket @ (b')' | b'(')) => bytes.len() > 1 && bytes.iter().all(|&b| b == bracket),
        Some(0xE2 | 0xF0) => piece.chars().next().is_some_and(is_emoji),
        _ => false,
    };
    face || tables.is_listed_emoticon(piece)
}

fn is_stars(piece: &str) -> bool {
    piece.len() >= 3 && piece.bytes().all(|byte| byte == b'*')
}

/// A run of the marks of emphasis in Markdown: «*», «**», «__», «~~»
fn is_emphasis(piece: &str) -> bool {
    let mut bytes = piece.bytes();
    bytes
        .next()
        .is_some_and(|first| matches!(first, b'*' | b'_' | b'~') && bytes.all(|byte| byte == first))
}

/// A mention, which starts a sentence after final marks or an emoticon: «Спасибо! @anna да»
fn is_mention(piece: &str) -> bool {
    piece.len() > 1 && piece.starts_with('@')
}

/// A number with a sign in its token, where the language keeps it there: «-5»
fn is_signed(piece: &str) -> bool {
    let mut chars = piece.chars();
    matches!(chars.next(), Some('-' | '\u{2212}'))
        && chars.next().is_some_and(|c| c.is_ascii_digit())
}

/// A run of periods or a mark of ellipsis, maybe with other final marks: «...», «…»
fn is_ellipsis(piece: &str) -> bool {
    piece.starts_with(['…', '.']) && piece != "." && is_final(piece)
}

fn has_word(piece: &str) -> bool {
    let mut chars = piece.chars();
    chars.next().is_some_and(is_word) || chars.any(is_word)
}

fn starts_upper(piece: &str) -> bool {
    piece.chars().next().is_some_and(char::is_uppercase)
}

fn is_number(piece: &str) -> bool {
    piece.starts_with(|c: char| c.is_ascii_digit()) || piece.chars().all(|c| "IVXLCDM".contains(c))
}

/// An integer or a decimal number, which a unit may follow, but not a year, a date or a time: «5», «1,5», «15 000»,
/// and with marks between groups of three digits where the language groups digits so: «1.012,72»
fn is_quantity(piece: &str, groups: DigitGroups) -> bool {
    let year = piece.len() == 4
        && piece.starts_with(['1', '2'])
        && piece.bytes().all(|byte| byte.is_ascii_digit());
    let group_mark = match groups {
        DigitGroups::Space => None,
        DigitGroups::Point => Some('.'),
        DigitGroups::Comma => Some(','),
    };
    let marks = piece
        .char_indices()
        .filter(|&(at, c)| {
            matches!(c, ',' | '.')
                && !(Some(c) == group_mark
                    && piece[at + 1..]
                        .bytes()
                        .take_while(u8::is_ascii_digit)
                        .count()
                        == 3)
        })
        .count();
    // Where a point groups digits, a point before other digits is a time: «12.30»
    let time = groups == DigitGroups::Point
        && piece.match_indices('.').any(|(at, _)| {
            piece[at + 1..]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count()
                != 3
        });
    piece.starts_with(|c: char| c.is_ascii_digit())
        && piece.chars().all(|c| {
            c.is_ascii_digit() || matches!(c, ',' | '.' | ' ' | '\u{a0}' | '\u{202f}' | '\u{2009}')
        })
        && marks <= 1
        && !year
        && !time
}

/// The value of a small Roman number: «I» to «XX»
fn roman_value(piece: &str) -> Option<usize> {
    const NUMBERS: [&str; 20] = [
        "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII", "XIII", "XIV",
        "XV", "XVI", "XVII", "XVIII", "XIX", "XX",
    ];
    NUMBERS
        .iter()
        .position(|number| *number == piece)
        .map(|at| at + 1)
}

/// A word with the period of an abbreviation in the token: «г.», «т.», «А.»
fn is_abbreviation(piece: &str) -> bool {
    piece.len() > 1
        && piece.ends_with('.')
        && piece[..piece.len() - 1]
            .chars()
            .next_back()
            .is_some_and(is_letter_part)
}

/// The first letter or digit of a line, past the quotes, dashes and bullets before it, is a capital letter; the
/// time of a chat log counts as nothing: «[12:01] Вася», «12:01 Вася»
fn begins_upper(line: &str, sections: bool) -> bool {
    let Some(first) = line.find(is_word) else {
        return false;
    };
    let rest = &line[first..];
    if rest.starts_with(|c: char| c.is_ascii_digit()) {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        // The number of a section without a period after it counts as nothing too: «1.2 Métodos»
        let section = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_digit() || *byte == b'.')
            .count();
        if !(line[..first].ends_with('[')
            || rest[digits..].starts_with(':')
            || (sections
                && section > digits
                && !rest[..section].ends_with('.')
                && rest[section..].starts_with(' ')))
        {
            return false;
        }
    }
    rest.chars()
        .find(|&c| is_alpha(c))
        .is_some_and(char::is_uppercase)
}

/// A letter, or a combining mark of the letter before it
fn is_letter_part(character: char) -> bool {
    is_alpha(character) || is_mark(character)
}

/// The starts of the letters of a word from its end, a letter with its combining marks being one: «й» of two
/// characters as of one
fn letter_starts(word: &str) -> impl Iterator<Item = usize> {
    word.char_indices()
        .rev()
        .filter(|&(_, character)| !is_mark(character))
        .map(|(start, _)| start)
}

/// The last word of a line and its last two letters, or three after an ending of a grammatical form, unless it starts
/// with a capital letter, as a name does; the marks that the language drops at its end do not count: «тишина́»
fn ending<'a>(line: &'a str, weak: &[String], marks: &[char]) -> Option<(&'a str, &'a str)> {
    let line = line.trim_end_matches(|c| !is_letter_part(c) || marks.contains(&c));
    let word = line.rsplit(|c| !is_letter_part(c)).next()?;
    let mut starts = letter_starts(word);
    let two = starts.nth(1)?;
    let start = match starts.next() {
        Some(three) if weak.iter().any(|ending| ending == &word[two..]) => three,
        _ => two,
    };
    word.starts_with(char::is_lowercase)
        .then_some((word, &word[start..]))
}

/// The last two letters of a rhyme, which a grammatical form may share whatever comes before them
fn last_two(end: &str) -> &str {
    &end[letter_starts(end).nth(1).unwrap_or(0)..]
}

/// The last word of a line in lowercase, if the line ends with a word
fn last_lowercase_word(line: &str) -> Option<&str> {
    let word = line.rsplit(|c: char| !is_letter_part(c)).next()?;
    word.starts_with(char::is_lowercase).then_some(word)
}

/// A Roman number in its standard form, «IV», «XXIV», «MCMXLV»; a letter of `lookalikes` reads as the Roman one it
/// looks like: «Х»
fn is_roman(piece: &str, lookalikes: &[(char, char)]) -> bool {
    let mut letters = [0; 15];
    let mut length = 0;
    for character in piece.chars() {
        let letter = lookalikes
            .iter()
            .find(|(lookalike, _)| *lookalike == character)
            .map_or(character, |&(_, roman)| roman);
        if length == letters.len() || !matches!(letter, 'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M') {
            return false;
        }
        letters[length] = letter as u8;
        length += 1;
    }
    let thousands = letters[..length]
        .iter()
        .take_while(|&&letter| letter == b'M')
        .count()
        .min(3);
    let mut rest = &letters[thousands..length];
    for (one, five, ten) in [(b'C', b'D', b'M'), (b'X', b'L', b'C'), (b'I', b'V', b'X')] {
        let forms: [&[u8]; 9] = [
            &[one, ten],
            &[one, five],
            &[five, one, one, one],
            &[five, one, one],
            &[five, one],
            &[five],
            &[one, one, one],
            &[one, one],
            &[one],
        ];
        if let Some(form) = forms.iter().find(|form| rest.starts_with(form)) {
            rest = &rest[form.len()..];
        }
    }
    length > 0 && rest.is_empty()
}

/// A number alone on a line, Arabic or Roman, maybe with a period: it heads a stanza or a chapter
fn is_number_line(line: &str, lookalikes: &[(char, char)]) -> bool {
    let number = line.strip_suffix('.').unwrap_or(line);
    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
        || is_roman(number, lookalikes)
}

/// The window of `size` of `count` lines, from `around` minus LINE_WINDOW but inside the lines; all of them if they are
/// fewer, as a stream may know of a long paragraph
fn window(count: usize, around: usize, size: usize) -> Range<usize> {
    if count <= size {
        return 0..count;
    }
    let start = around.saturating_sub(LINE_WINDOW).min(count - size);
    start..start + size
}

/// The bytes at each end of a line before a piece that a stream keeps: the windows read the start and the end of a
/// line, and of the rest only its length and its letters
#[cfg(not(test))]
const LINE_EDGE: usize = 256;
#[cfg(test)]
const LINE_EDGE: usize = 16;

/// A line of a paragraph before a piece of it, as a stream keeps it
#[derive(Clone, Debug, Default)]
pub(crate) struct KnownLine {
    /// The line, or its first and last LINE_EDGE bytes with a space between them
    text: String,
    /// Its length in characters without combining marks, and whether it has lowercase and capital letters
    chars: usize,
    lowercase: bool,
    capitals: bool,
}

impl KnownLine {
    pub(crate) fn new(line: &str) -> Self {
        let text = if line.len() <= 2 * LINE_EDGE + 1 {
            line.to_owned()
        } else {
            let mut head = LINE_EDGE;
            while !line.is_char_boundary(head) {
                head -= 1;
            }
            let mut tail = line.len() - LINE_EDGE;
            while !line.is_char_boundary(tail) {
                tail += 1;
            }
            format!("{} {}", &line[..head], &line[tail..])
        };
        KnownLine {
            text,
            chars: glyphs(line),
            lowercase: line.contains(char::is_lowercase),
            capitals: line.contains(char::is_uppercase),
        }
    }
}

/// The lines of a paragraph around a piece of it, as a stream that cut the paragraph knows them
#[derive(Clone, Copy, Default)]
pub(crate) struct Around<'a> {
    /// Up to 2 * LINE_WINDOW lines before the line where the text begins, in order
    pub(crate) before: &'a [KnownLine],
    /// The start of the line where the text begins, which the pieces before it hold
    pub(crate) prefix: &'a str,
    /// The lines after the text, which ends at a line break: up to LINE_WINDOW of them
    pub(crate) after: &'a [&'a str],
    /// The paragraph has more than 2 * LINE_WINDOW + 1 lines, though fewer may be known
    pub(crate) long: bool,
    /// The round brackets that the tokens of the paragraph before the text opened and did not close
    pub(crate) open: usize,
}

/// The last word of a line and the letters of its end that rhyme, if the line ends with a word
type Ending<'a> = Option<(&'a str, &'a str)>;

/// The endings of the lines of a long paragraph and running counts over them, so that a window reads its rhymes from
/// its edges: the lines that rhyme with a line close to them, the first such line from each line on, and the rhyming
/// lines whose last two letters differ from those of the rhyming line before them
struct Rhymed<'a> {
    ends: Vec<Ending<'a>>,
    rhymed: Vec<usize>,
    next: Vec<usize>,
    changes: Vec<usize>,
}

impl<'a> Rhymed<'a> {
    fn new(ends: Vec<Ending<'a>>) -> Self {
        let count = ends.len();
        let (mut rhymed, mut changes) = (vec![0], vec![0]);
        let mut previous: Option<&str> = None;
        for line in 0..count {
            let rhymes = has_rhyme(&ends, line);
            rhymed.push(rhymed[line] + usize::from(rhymes));
            let letters = ends[line]
                .filter(|_| rhymes)
                .map(|(_, letters)| last_two(letters));
            changes.push(
                changes[line]
                    + usize::from(letters.is_some() && previous.is_some() && letters != previous),
            );
            if letters.is_some() {
                previous = letters;
            }
        }
        let mut next = vec![count; count + 1];
        for line in (0..count).rev() {
            next[line] = if rhymed[line + 1] > rhymed[line] {
                line
            } else {
                next[line + 1]
            };
        }
        Rhymed {
            ends,
            rhymed,
            next,
            changes,
        }
    }
}

/// Whether a line rhymes with a line close to it: the same letters of the end, another word
fn has_rhyme(ends: &[Option<(&str, &str)>], index: usize) -> bool {
    ends[index].is_some_and(|(word, letters)| {
        (index.saturating_sub(RHYME_WINDOW)..ends.len().min(index + RHYME_WINDOW + 1))
            .any(|other| ends[other].is_some_and(|(other, end)| end == letters && other != word))
    })
}

/// A line goes on with a lowercase letter after the line before it, as text wrapped at the width of a page does, not
/// after the number of a note
fn wraps_into(before: &str, after: &str) -> bool {
    after.starts_with(char::is_lowercase) && !starts_with_label(after) && !is_note_number(before)
}

/// A line that starts with a lowercase letter of a list label, not with the rest of a wrapped line: «б) Об обострении»
fn starts_with_label(line: &str) -> bool {
    let mut chars = line.chars();
    matches!((chars.next(), chars.next()), (Some(letter), Some(')')) if letter.is_lowercase())
}

/// The number of a note alone on its line, which a translation in lowercase follows without the text being wrapped:
/// «1¶первый любовник (франц.)»
fn is_note_number(line: &str) -> bool {
    let number = line.trim();
    (1..=MAX_ITEM_DIGITS).contains(&number.len())
        && number.bytes().all(|byte| byte.is_ascii_digit())
}

/// A line that does not end with punctuation: a heading, a line of a post
fn ends_open(line: &str) -> bool {
    line.chars()
        .next_back()
        .is_some_and(|c| is_word(c) || !(c.is_ascii_punctuation() || "«»„“”‘’…—–‒―−".contains(c)))
}

struct Splitter<'a> {
    text: &'a str,
    lines: &'a [Span],
    tokens: &'a [Span],
    tables: &'a Tables,
    /// The first token of every line
    line_tokens: Vec<usize>,
    /// The lines of the paragraph around the text, and its first line whole when the text begins inside it
    around: Around<'a>,
    first: String,
    /// What the lines around each line break tell of the paragraph there, or the lines of the whole paragraph when it is
    /// no longer than the window
    breaks: Vec<Lines>,
    whole: Option<Lines>,
    /// The number of lines with a capital letter up to each line, the lines around the text too, and whether a line
    /// has one in a paragraph no longer than a window: without them around a sentence, a lowercase letter starts a
    /// sentence after a mark
    capitals: OnceCell<Vec<usize>>,
    capitals_whole: OnceCell<bool>,
    /// The first token of the current sentence
    sentence: usize,
    /// The first token of the sentence before it
    previous_sentence: Option<usize>,
    /// Round brackets of the current sentence opened before the token read and not closed
    open: usize,
    /// The first token with a word of the current sentence, among the tokens read
    first_word: Option<usize>,
}

/// What the lines around a line break tell of their paragraph
#[derive(Clone, Copy, Default)]
struct Lines {
    /// Lines end with a comma before a line with a capital letter, or rhyme
    verse: bool,
    /// Some line has lowercase letters, so a line without them is a heading
    cased: bool,
    /// Some line goes on with a lowercase letter, as in text wrapped at the width of a page
    typeset: bool,
}

/// A text split into tokens, sentences and paragraphs
#[derive(Default)]
pub(crate) struct Split {
    pub(crate) tokens: Vec<Span>,
    /// The first token of every sentence
    pub(crate) starts: Vec<usize>,
    /// The first sentence of every paragraph
    pub(crate) paragraphs: Vec<usize>,
    /// The lines with how each begins, if kept
    pub(crate) lines: Option<Vec<Line>>,
}

/// Splits the tokens of a paragraph into sentences and appends them to `out`, with the period of an abbreviation
/// that ends a sentence as a token of its own
pub(crate) fn split(
    text: &str,
    lines: &[Span],
    tokens: &[Span],
    tables: &Tables,
    exceptions: &Exceptions,
    around: Around<'_>,
    out: &mut Split,
) {
    if tokens.is_empty() {
        return;
    }
    let mut splitter = Splitter {
        text,
        lines,
        tokens,
        tables,
        line_tokens: Vec::new(),
        around,
        first: String::new(),
        breaks: Vec::new(),
        whole: None,
        capitals: OnceCell::new(),
        capitals_whole: OnceCell::new(),
        sentence: 0,
        previous_sentence: None,
        open: 0,
        first_word: None,
    };
    // The first line whole, without the separators before it, as in the whole text
    let prefix = around.prefix.trim_start_matches(is_separator);
    if !prefix.is_empty() {
        splitter.first = format!("{prefix}{}", lines[0].slice(text));
    }
    if lines.len() > 1 {
        splitter.read_lines();
    }
    let first_line = out.lines.as_ref().map_or(0, Vec::len);
    if let Some(breaks) = out.lines.as_mut() {
        breaks.extend(lines.iter().enumerate().map(|(index, &span)| Line {
            span,
            break_before: (index > 0).then_some(LineBreak::Author),
        }));
    }
    out.paragraphs.push(out.starts.len());
    out.starts.push(out.tokens.len());
    let mut words = false;
    let mut next_line = 1;
    let mut index = 0;
    while index < tokens.len() {
        let (last, mut boundary) = splitter.end(index, words);
        // At a line break after the part, the rules of lines may start a sentence where the marks do not
        if !boundary && next_line < lines.len() && splitter.line_tokens[next_line] == last + 1 {
            boundary = splitter.line_boundary(next_line - 1);
        }
        for position in index..=last {
            let span = tokens[position];
            let piece = span.slice(text);
            if !words && has_word(piece) {
                words = true;
                splitter.first_word = Some(position);
            }
            match piece {
                "(" => splitter.open += 1,
                ")" => splitter.open = splitter.open.saturating_sub(1),
                _ => {}
            }
            let ends = position == last && (boundary || last + 1 == tokens.len());
            if ends
                && tables.conventions.final_period_token
                && is_abbreviation(piece)
                && !exceptions.tokens.contains(piece)
            {
                out.tokens.push(Span {
                    start: span.start,
                    end: span.end - 1,
                });
                out.tokens.push(Span {
                    start: span.end - 1,
                    end: span.end,
                });
            } else {
                out.tokens.push(span);
            }
            if next_line < lines.len() && splitter.line_tokens[next_line] == position + 1 {
                let kind = if (position == last && boundary) || !splitter.wraps(next_line - 1) {
                    LineBreak::Author
                } else {
                    LineBreak::Typeset
                };
                if let Some(breaks) = out.lines.as_mut() {
                    breaks[first_line + next_line].break_before = Some(kind);
                }
                next_line += 1;
            }
        }
        if boundary && last + 1 < tokens.len() {
            out.starts.push(out.tokens.len());
            words = false;
            splitter.previous_sentence = Some(splitter.sentence);
            splitter.sentence = last + 1;
            splitter.open = 0;
            splitter.first_word = None;
        }
        index = last + 1;
    }
}

impl Splitter<'_> {
    fn piece(&self, index: usize) -> &str {
        self.tokens[index].slice(self.text)
    }

    /// The text of a line of the text, or of a line after it: whole, though the text begins inside it
    fn line(&self, index: usize) -> &str {
        self.line_text(self.around.before.len() + index)
    }

    fn roman_lookalikes(&self) -> &[(char, char)] {
        &self.tables.conventions.roman_lookalikes
    }

    /// The token right after the one before it, without a space between
    fn attached(&self, index: usize) -> bool {
        self.tokens[index - 1].end == self.tokens[index].start
    }

    fn read_lines(&mut self) {
        let mut token = 0;
        for line in self.lines {
            while token + 1 < self.tokens.len() && self.tokens[token].start < line.start {
                token += 1;
            }
            self.line_tokens.push(token);
        }
        let known = self.around.before.len();
        let own = self.lines.len();
        let count = known + own + self.around.after.len();
        let text = |line: usize| self.line_text(line);
        let (weak, marks) = (
            &self.tables.conventions.weak_rhymes,
            &self.tables.conventions.fold_marks,
        );
        let long = self.long();
        if !long {
            // The window is the paragraph: one reading for all its line breaks
            let (mut verse, mut typeset) = (false, false);
            for line in 0..count - 1 {
                let (before, after) = (text(line), text(line + 1));
                verse |= before.ends_with([',', ';']) && begins_upper(after, false);
                typeset |= wraps_into(before, after);
            }
            if !verse && !typeset {
                let ends: Vec<_> = (0..count)
                    .map(|line| ending(text(line), weak, marks))
                    .collect();
                verse = self.rhymes(&ends, 0..count);
            }
            self.whole = Some(Lines {
                verse,
                cased: verse && (0..count).any(|line| self.lowercase(line)),
                typeset,
            });
            return;
        }
        // Running counts of the pairs of lines that tell verse and wrapped text
        let mut comma = vec![0];
        let mut lower = vec![0];
        for line in 0..count - 1 {
            let (before, after) = (text(line), text(line + 1));
            let verse = before.ends_with([',', ';']) && begins_upper(after, false);
            let wrapped = wraps_into(before, after);
            comma.push(comma[line] + usize::from(verse));
            lower.push(lower[line] + usize::from(wrapped));
        }
        // The endings of the lines with their running counts, and the running count of the lines with lowercase letters,
        // for verse only
        let mut ends: Option<Rhymed<'_>> = None;
        let mut cased: Option<Vec<usize>> = None;
        let mut breaks = Vec::with_capacity(own - 1);
        let mut last: Option<(Range<usize>, Lines)> = None;
        for line in known..known + own - 1 {
            let lines = window(count, line + 1, 2 * LINE_WINDOW);
            if let Some((range, flags)) = &last
                && *range == lines
            {
                breaks.push(*flags);
                continue;
            }
            // The pairs of lines inside the window
            let pairs = lines.start..lines.end - 1;
            let mut verse = comma[pairs.end] > comma[pairs.start];
            let typeset = lower[pairs.end] > lower[pairs.start];
            if !verse && !typeset {
                let rhymed = ends.get_or_insert_with(|| {
                    Rhymed::new(
                        (0..count)
                            .map(|line| ending(text(line), weak, marks))
                            .collect(),
                    )
                });
                // Fewer than half of the lines of the window rhyme in the paragraph: fewer do in the window
                verse = (rhymed.rhymed[lines.end] - rhymed.rhymed[lines.start]) * 2 >= lines.len()
                    && self.window_rhymes(rhymed, lines.clone());
            }
            let cased = verse && {
                let cased = cased.get_or_insert_with(|| {
                    let mut cased = vec![0];
                    for line in 0..count {
                        cased.push(cased[line] + usize::from(self.lowercase(line)));
                    }
                    cased
                });
                cased[lines.end] > cased[lines.start]
            };
            let flags = Lines {
                verse,
                cased,
                typeset,
            };
            breaks.push(flags);
            last = Some((lines, flags));
        }
        self.breaks = breaks;
    }

    /// The text of a line of the paragraph, counting the lines around the text: whole, though the text begins inside
    /// it, and only its ends for a long line before the text
    fn line_text(&self, line: usize) -> &str {
        let known = self.around.before.len();
        match line.checked_sub(known) {
            None => &self.around.before[line].text,
            Some(0) if !self.first.is_empty() => &self.first,
            Some(own) => match self.lines.get(own) {
                Some(span) => span.slice(self.text),
                None => self.around.after[own - self.lines.len()],
            },
        }
    }

    /// Whether a line of the paragraph, counting the lines around the text, has lowercase letters
    fn lowercase(&self, line: usize) -> bool {
        self.around.before.get(line).map_or_else(
            || self.line_text(line).contains(char::is_lowercase),
            |known| known.lowercase,
        )
    }

    /// Whether it has capital letters
    fn has_capitals(&self, line: usize) -> bool {
        self.around.before.get(line).map_or_else(
            || self.line_text(line).contains(char::is_uppercase),
            |known| known.capitals,
        )
    }

    /// Its length in characters without combining marks
    fn length(&self, line: usize) -> usize {
        self.around
            .before
            .get(line)
            .map_or_else(|| glyphs(self.line_text(line)), |known| known.chars)
    }

    /// What the lines around the line break after `line` tell of the paragraph
    fn lines_at(&self, line: usize) -> Lines {
        self.whole.unwrap_or_else(|| self.breaks[line])
    }

    /// Whether the paragraph is read by windows: it has more lines than one window
    fn long(&self) -> bool {
        self.around.long
            || self.around.before.len() + self.lines.len() + self.around.after.len()
                > 2 * LINE_WINDOW + 1
    }

    /// Whether a line with a capital letter is in the window of lines around the token at `index`
    fn capitals(&self, index: usize) -> bool {
        let known = self.around.before.len();
        let count = known + self.lines.len() + self.around.after.len();
        if !self.long() {
            return *self
                .capitals_whole
                .get_or_init(|| (0..count).any(|line| self.has_capitals(line)));
        }
        let capitals = self.capitals.get_or_init(|| {
            let mut capitals = vec![0];
            for line in 0..count {
                capitals.push(capitals[line] + usize::from(self.has_capitals(line)));
            }
            capitals
        });
        let line = self
            .line_tokens
            .partition_point(|&start| start <= index)
            .saturating_sub(1);
        let lines = window(count, known + line, 2 * LINE_WINDOW + 1);
        capitals[lines.end] > capitals[lines.start]
    }

    /// Whether the lines rhyme: at least half of them with a line close to them, at least four and with different
    /// endings, as a list of one grammatical form has one; or a stanza of four lines in a metre with a pair two lines
    /// apart, as a pair side by side can be a chance
    fn rhymes(&self, ends: &[Option<(&str, &str)>], lines: Range<usize>) -> bool {
        let count = ends.len();
        if count < MIN_RHYMES {
            return false;
        }
        let rhymes: Vec<(usize, &str)> = (0..count)
            .filter(|&index| has_rhyme(ends, index))
            .filter_map(|index| Some((index, ends[index]?.1)))
            .collect();
        rhymes.len() * 2 >= count
            && match rhymes.as_slice() {
                [(first, _), (second, _)] => second - first == 2 && self.metre(lines),
                [(_, letters), rest @ ..] => {
                    rest.len() + 1 >= MIN_RHYMES
                        && rest
                            .iter()
                            .any(|(_, end)| last_two(end) != last_two(letters))
                }
                [] => false,
            }
    }

    /// [`rhymes`](Self::rhymes) of a window of a long paragraph: a line rhymes in the window as in the paragraph, except
    /// next to the edges of the window, where a line close to it may be outside
    fn window_rhymes(&self, rhymed: &Rhymed<'_>, lines: Range<usize>) -> bool {
        let (start, end) = (lines.start, lines.end);
        if end - start < 2 * RHYME_WINDOW + MIN_RHYMES {
            return self.rhymes(&rhymed.ends[lines.clone()], lines);
        }
        let window = &rhymed.ends[start..end];
        let inner = start + RHYME_WINDOW..end - RHYME_WINDOW;
        let edges: Vec<&str> = (start..inner.start)
            .chain(inner.end..end)
            .filter(|&line| has_rhyme(window, line - start))
            .filter_map(|line| Some(last_two(rhymed.ends[line]?.1)))
            .collect();
        // At least half of the lines, so more than MIN_RHYMES: the endings must differ
        let count = rhymed.rhymed[inner.end] - rhymed.rhymed[inner.start] + edges.len();
        if count * 2 < end - start {
            return false;
        }
        let first = rhymed.next[inner.start];
        let mut seen = None;
        if first < inner.end {
            if rhymed.changes[inner.end] > rhymed.changes[first + 1] {
                return true;
            }
            seen = rhymed.ends[first].map(|(_, letters)| last_two(letters));
        }
        for letters in edges {
            match seen {
                Some(other) if other != letters => return true,
                Some(_) => {}
                None => seen = Some(letters),
            }
        }
        false
    }

    /// Whether all lines are within 30 % of the middle length and a mark closes the last one, which the lines of a
    /// post seldom have
    fn metre(&self, lines: Range<usize>) -> bool {
        if ends_open(self.line_text(lines.end - 1)) {
            return false;
        }
        let mut lengths: Vec<usize> = lines.map(|line| self.length(line)).collect();
        lengths.sort_unstable();
        let middle = lengths[lengths.len() / 2];
        lengths[0] * 10 >= middle * 7 && lengths[lengths.len() - 1] * 10 <= middle * 13
    }

    /// The last token of the sentence part that starts at `index`, and whether a sentence ends after it. A part is
    /// one token, or a final mark or an abbreviation with the final marks and closing quotes and brackets right
    /// after it
    fn end(&self, index: usize, words: bool) -> (usize, bool) {
        let piece = self.piece(index);
        let count = self.tokens.len();
        if index + 1 == count {
            return (index, false);
        }
        let candidate =
            matches!(piece.as_bytes().last(), Some(b'.' | b'!' | b'?')) || piece.ends_with('…');
        let stars = is_stars(piece) || (piece == "*" && index > 0 && self.piece(index - 1) == "*");
        // A closing bracket that no bracket of the sentence opened, right after a word, is a smile: «Спасибо) Завтра»;
        // after a number or a word without lowercase letters at the start of a line, it closes a list marker: «II)»
        let smile = piece == ")"
            && index > 0
            && self.attached(index)
            && !(self.line_start(index - 1)
                && !self.piece(index - 1).chars().any(char::is_lowercase))
            && !is_number(self.piece(index - 1))
            && self
                .piece(index - 1)
                .chars()
                .filter(|&c| is_alpha(c))
                .nth(1)
                .is_some()
            && !self.in_brackets();
        let emoticon = smile || is_emoticon(piece, self.tables);
        if !candidate && !stars && !emoticon {
            return (
                index,
                !self.tables.conventions.stamp_marks.is_empty() && self.stamp(index),
            );
        }
        self.end_at_mark(index, words, candidate, stars, emoticon)
    }

    /// Whether the token ends the time stamp of a message, a date, a time and a mark of the half of the day, which is a
    /// sentence whatever word follows it: «Kay Mann 04/26/2001 07:17 AM Will you», but «10:15 AM, John wrote»
    #[inline(never)]
    fn stamp(&self, index: usize) -> bool {
        let marks = &self.tables.conventions.stamp_marks;
        let groups = |piece: &str, separators: &[char]| {
            piece
                .split(separators)
                .try_fold(0, |count, group| {
                    (!group.is_empty() && group.bytes().all(|byte| byte.is_ascii_digit()))
                        .then_some(count + 1)
                })
                .unwrap_or(0)
        };
        index >= 2
            && marks.iter().any(|mark| mark == self.piece(index))
            && groups(self.piece(index - 1), &[':']) >= 2
            && groups(self.piece(index - 2), &['/', '.', '-']) == 3
            && !matches!(self.piece(index + 1), "," | ";" | ":" | "-" | ")")
    }

    /// The same for a token that can end a sentence, which most tokens are not
    #[inline(never)]
    fn end_at_mark(
        &self,
        index: usize,
        words: bool,
        candidate: bool,
        stars: bool,
        emoticon: bool,
    ) -> (usize, bool) {
        let piece = self.piece(index);
        let count = self.tokens.len();
        let words = words || has_word(piece);
        if stars {
            // A separator of stars is a sentence of its own: «* * *», «***»
            return (index, starts_upper(self.piece(index + 1)));
        }
        if emoticon {
            // An emoticon after the words of a sentence ends it before a capital letter or a mention, unless it
            // starts a line as a bullet
            if self.line_start(index) {
                return (index, false);
            }
            let next = self.piece(index + 1);
            return (
                index,
                words && (starts_upper(next) || is_mention(next) || self.is_inverted(next)),
            );
        }
        if !candidate || self.omission(index) || self.leading_dot(index) || self.sol(index) {
            return (index, false);
        }
        let mut last = index;
        while last + 1 < count
            && self.attached(last + 1)
            && (is_closing(self.piece(last + 1)) || is_final(self.piece(last + 1)))
            // A straight quote glued to an inverted mark opens: «Fin."¿Qué?"»
            && !(matches!(self.piece(last + 1), "\"" | "'")
                && last + 2 < count
                && self.attached(last + 2)
                && self.is_inverted(self.piece(last + 2)))
        {
            last += 1;
        }
        let marks = (index..=last).any(|position| is_final(self.piece(position)));
        // Emoticons after final marks stay in the sentence: «Ура! :)»
        while marks
            && last + 1 < count
            && is_emoticon(self.piece(last + 1), self.tables)
            && !self.line_start(last + 1)
        {
            last += 1;
        }
        // A reference after the final marks belongs to their sentence: «in July 1805. [6] An»
        while marks
            && self.tables.conventions.final_references
            && last + 3 < count
            && self.piece(last + 1) == "["
            && self
                .piece(last + 2)
                .bytes()
                .all(|byte| byte.is_ascii_digit())
            && self.piece(last + 3) == "]"
            && !self.line_start(last + 1)
        {
            last += 3;
        }
        // A dash glued to the mark with a space after it: a hyphen numbers an article, «Artículo 1.- Objeto», and a
        // longer dash closes a line of dialogue with its sentence, «La viuda.-- El niño»
        if self.tables.conventions.closing_dashes
            && last + 2 < count
            && self.attached(last + 1)
            && is_dash(self.piece(last + 1))
            && !self.attached(last + 2)
        {
            if self.piece(last + 1) == "-" {
                if self.piece(last) == "." {
                    return (last + 1, false);
                }
            } else if self.numbers_article(last) {
                return (last + 1, false);
            } else {
                last += 1;
            }
        }
        // A dash glued to the text after it numbers an article as well: «Artículo 1.-Objeto», «PRIMERO.—Se aprueba»
        if self.tables.conventions.closing_dashes
            && last + 2 < count
            && self.attached(last + 1)
            && self.attached(last + 2)
            && is_dash(self.piece(last + 1))
            && self.piece(last) == "."
            && starts_upper(self.piece(last + 2))
            && (self.piece(last + 1) == "-" || self.numbers_article(last))
        {
            return (last + 1, false);
        }
        if last + 1 == count {
            return (last, false);
        }
        // The source of a dateline in brackets, with the dash of its article after it: «Madrid, 3 may. (EFE).- El»
        if self.tables.conventions.closing_dashes
            && last + 5 < count
            && self.piece(last) == "."
            && last >= 2
            && self
                .piece(last - 2)
                .starts_with(|c: char| c.is_ascii_digit())
            && self.piece(last + 1) == "("
            && self.piece(last + 3) == ")"
            && self.piece(last + 4) == "."
            && self.piece(last + 5) == "-"
        {
            return (last, false);
        }
        // A source in brackets after a quotation stays in its sentence: «…» (Пушкин)
        let source =
            matches!(self.piece(last), "»" | "”" | "\"" | "''") && self.piece(last + 1) == "(";
        let boundary = if marks {
            words
                && !source
                && !self.list_number(index)
                && (self.starts(last + 1, true) || self.starts_uncased(index, last + 1))
        } else {
            is_abbreviation(piece)
                && self.starts(last + 1, false)
                && (self.ends(index)
                    || self.not_initial(index, last + 1)
                    // A lowercase abbreviation, or only a letter where names start with such words: «отвечал им. Когда же»,
                    // unlike «школа им. Пушкина»; in brackets and before quotes it refers to a title: «(см. Как работать)»
                    || (!piece.contains(char::is_uppercase)
                        && (self.tables.conventions.abbreviations_before_openers
                            || glyphs(piece) == 2)
                        && self.piece(last + 1).starts_with(is_alpha)
                        && self.opener(last + 1)
                        && !self.open_after(index, last)))
                && !self.final_abbreviation_goes_on(index)
                // A bracket after such an abbreviation explains it: «Gold Inc. (FCX)», «12 ene. (EFE)»
                && (!self.tables.conventions.written_final_abbreviations
                    || self.piece(last + 1) != "(")
        };
        (last, boundary)
    }

    fn is_inverted(&self, piece: &str) -> bool {
        self.tables.conventions.inverted_marks && matches!(piece, "¿" | "¡")
    }

    /// Whether the tokens from `index` start a sentence: a capital letter, maybe after an opening quote or bracket,
    /// and after final marks also a digit, a mention, an inverted mark or a dash before a capital letter
    fn starts(&self, index: usize, marks: bool) -> bool {
        let opens = |piece: &str| {
            piece.starts_with(|c: char| c.is_uppercase() || (marks && c.is_ascii_digit()))
        };
        let piece = self.piece(index);
        // A number glued to a period goes on: «j.ejemplo.2020», «5x16.15»
        if marks
            && self.tables.conventions.glued_numbers_go_on
            && piece.starts_with(|c: char| c.is_ascii_digit())
            && self.attached(index)
            && self.piece(index - 1) == "."
        {
            return false;
        }
        if opens(piece) {
            return true;
        }
        if piece.starts_with(is_alpha) {
            return false;
        }
        let next = |offset: usize| {
            self.tokens
                .get(index + offset)
                .map(|span| span.slice(self.text))
        };
        let mut opening = 0;
        while next(opening).is_some_and(is_opening) {
            opening += 1;
        }
        if next(opening).is_some_and(|after| self.is_inverted(after)) {
            let mut word = opening + 1;
            while next(word).is_some_and(|after| self.is_inverted(after)) {
                word += 1;
            }
            // An inverted mark opens a sentence whatever comes after it, unless an ellipsis or a mark glued to it goes on
            return (marks && !self.attached(index) && !is_ellipsis(self.piece(index - 1)))
                || next(word).is_some_and(opens);
        }
        if is_opening(piece) {
            return next(1).is_some_and(opens);
        }
        if !marks {
            return false;
        }
        if is_mention(piece) || is_signed(piece) {
            return true;
        }
        if is_ellipsis(piece) {
            // An ellipsis before a capital letter opens a sentence: «Он вышел. … Тополиный пух»
            return next(1).is_some_and(starts_upper);
        }
        if is_stars(piece) || (piece == "*" && next(1) == Some("*")) {
            return true;
        }
        if is_emphasis(piece) {
            // Emphasis in Markdown or a footnote before a capital letter: «**Итог**», «__Жирный__», «* Нумерация»
            return next(1).is_some_and(starts_upper);
        }
        if is_dash(piece) {
            // A dash at the end of a line, before a line of dialogue or the number of a stanza, closes the line before
            // it: «Кто там? —\n— Я», «гулять... —\nIII»
            if let Ok(line) = self.line_tokens.binary_search(&(index + 1))
                && (next(1).is_some_and(is_dash)
                    || is_number_line(self.line(line), self.roman_lookalikes()))
            {
                return false;
            }
            // Hyphens of a dash may stand apart: «- - Según»
            let mut offset = 1;
            while next(offset).is_some_and(is_dash) {
                offset += 1;
            }
            return match next(offset) {
                Some(after) if self.is_inverted(after) => true,
                Some(after) if is_opening(after) => next(offset + 1)
                    .is_some_and(|word| starts_upper(word) || self.is_inverted(word)),
                Some(after) => {
                    starts_upper(after)
                        || (self.tables.conventions.closing_dashes
                            && after.starts_with(|c: char| c.is_ascii_digit()))
                }
                None => false,
            };
        }
        false
    }

    /// Whether an abbreviation before a capital letter ends a sentence: one of the language that does («и т. д.»),
    /// or a lowercase one after a number, maybe through other lowercase ones («в 1914 г.», «15 тыс. руб.»)
    fn ends(&self, index: usize) -> bool {
        if self.ends_as_written(index) || self.ends_in_capitals(index) {
            return true;
        }
        let lowercase = |piece: &str| !piece.chars().any(char::is_uppercase);
        // The abbreviations before this one and the word before them, as the list keys them: «т. д.», «и пр.»
        let mut key = String::new();
        for position in (index.saturating_sub(3)..=index).rev() {
            let piece = self.piece(position);
            let abbreviation = is_abbreviation(piece) && lowercase(piece);
            // A token with inner periods keys as its parts, «т.д.» as «т д», and with capitals only where capitals in
            // the list are not as written, so that «A.M.» is no «a. m.»
            let word = if abbreviation
                || (is_abbreviation(piece)
                    && piece[..piece.len() - 1].contains('.')
                    && !self.tables.conventions.written_final_abbreviations)
            {
                piece[..piece.len() - 1]
                    .split('.')
                    .map(|part| self.tables.key(part))
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                self.tables.key(piece)
            };
            key = if key.is_empty() {
                word
            } else {
                format!("{word} {key}")
            };
            if self.tables.final_abbreviations.contains(&key) {
                return true;
            }
            if !abbreviation {
                break;
            }
        }
        // Back to a number over units: «5 млрд руб.», «60 км/ч.»
        let end = self.piece(index);
        if !lowercase(end)
            || self
                .tables
                .not_final_abbreviations
                .contains(&self.tables.key(end.trim_end_matches('.')))
        {
            return false;
        }
        for position in (index.saturating_sub(4)..index).rev() {
            let piece = self.piece(position);
            if is_number(piece) {
                return true;
            }
            let word = piece.trim_end_matches('.');
            let unit = piece == "/"
                || self.piece(position + 1) == "/"
                || (lowercase(piece)
                    && word.chars().count() <= 4
                    && word.chars().all(is_alpha)
                    && (word.len() < piece.len()
                        || self.tables.abbreviations.contains(&self.tables.key(word))));
            if !unit {
                return false;
            }
        }
        false
    }

    /// Whether the abbreviations up to this one are one that the language writes with capitals and that ends a
    /// sentence: «44 a. C.», «EE. UU.», unlike the initials «Н. Э.» next to «н. э.»
    fn ends_as_written(&self, index: usize) -> bool {
        if !self.tables.conventions.written_final_abbreviations {
            return false;
        }
        let written = &self.tables.final_abbreviations_written;
        let mut key = String::new();
        for position in (index.saturating_sub(3)..=index).rev() {
            let piece = self.piece(position);
            if !is_abbreviation(piece) {
                return false;
            }
            let parts = piece[..piece.len() - 1].replace('.', " ");
            key = if key.is_empty() {
                parts
            } else {
                format!("{parts} {key}")
            };
            if written.contains(&key) {
                return true;
            }
        }
        false
    }

    /// Whether a number comes before capitals with periods that are an abbreviation of the language in lowercase, which
    /// ends a sentence: «10:30 A.M.», «3 P. M.», «44 A.C.»; without the number they are initials: «A.M. Turing»
    fn ends_in_capitals(&self, index: usize) -> bool {
        let tables = self.tables;
        if !tables.conventions.written_final_abbreviations {
            return false;
        }
        let parts = |position: usize| {
            self.piece(position)
                .trim_end_matches('.')
                .split('.')
                .map(|part| tables.key(part))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let digit = |position: usize| {
            self.piece(position)
                .starts_with(|c: char| c.is_ascii_digit())
        };
        let capital = |position: usize| {
            is_abbreviation(self.piece(position))
                && !self.piece(position).contains(char::is_lowercase)
        };
        if index >= 1 && capital(index) && digit(index - 1) {
            return tables.final_abbreviations.contains(&parts(index));
        }
        index >= 2
            && capital(index)
            && capital(index - 1)
            && digit(index - 2)
            && tables.final_abbreviations.contains(&format!(
                "{} {}",
                parts(index - 1),
                parts(index)
            ))
    }

    /// Whether an abbreviation and the one after it make an abbreviation of the language that ends a sentence, so the
    /// first does not end one after a number: «44 a. C.»
    fn final_abbreviation_goes_on(&self, index: usize) -> bool {
        let tables = self.tables;
        // Otherwise the abbreviation after this one is an initial: «5 т. Д. Иванов»
        if !tables.conventions.written_final_abbreviations {
            return false;
        }
        let part = |position: usize| tables.key(self.piece(position).trim_end_matches('.'));
        if index + 1 >= self.tokens.len() || !is_abbreviation(self.piece(index + 1)) {
            return false;
        }
        // Back over the abbreviations before this one: «S. A. R.»
        let mut key = part(index + 1);
        for position in (index.saturating_sub(2)..=index).rev() {
            key = format!("{} {key}", part(position));
            if tables.final_abbreviations.contains(&key) {
                return true;
            }
            if !is_abbreviation(self.piece(position)) {
                break;
            }
        }
        false
    }

    /// Whether a lowercase word after the final mark at `index` starts a sentence in a paragraph without capital letters,
    /// as a chat or the output of speech recognition, «привет. как дела? норм», or in any paragraph where the language
    /// starts sentences so, «great. thank you»; but not after an ellipsis, a mark alone in brackets, «13 (?) августа», a
    /// mark glued to the word, «сах.песка», or an exclamation or a question opened inside the sentence: «pero vos,
    /// ¡miserable! que»
    fn starts_uncased(&self, index: usize, next: usize) -> bool {
        let mark = self.piece(index);
        // The inverted mark that this one closes, back to the mark before it
        let opened_inside = || {
            (self.sentence + 1..index)
                .rev()
                .take_while(|&position| !is_final(self.piece(position)))
                .any(|position| {
                    self.is_inverted(self.piece(position))
                        && self.first_word.is_some_and(|word| word < position)
                })
        };
        // In a paragraph with capitals only where the language allows it, right after the mark: «great. thank you», but
        // «"No!" she said», «(maybe?) and»
        // Where the language starts sentences so, through an opening bracket glued to the word: «fragile! (like VERY»
        let word = if self.tables.conventions.lowercase_starts
            && self.piece(next) == "("
            && next + 1 < self.tokens.len()
            && self.attached(next + 1)
        {
            next + 1
        } else {
            next
        };
        (!self.capitals(index) || (self.tables.conventions.lowercase_starts && next == index + 1))
            && !mark.contains('…')
            && !mark.contains("..")
            && self.piece(word).starts_with(char::is_lowercase)
            && !self.attached(next)
            && !(index > 0 && self.piece(index - 1) == "(")
            && !opened_inside()
    }

    /// Whether a round bracket opened in the current sentence before the token read is still open
    fn in_brackets(&self) -> bool {
        self.open > 0
    }

    /// Whether a round bracket of the sentence is still open after the closing brackets from `index` to `last`: «(см.
    /// Как работать)», but «[Великолепно! (франц.)] Ах, как хорошо»
    fn open_after(&self, index: usize, last: usize) -> bool {
        self.open
            > (index + 1..=last)
                .filter(|&position| self.piece(position) == ")")
                .count()
    }

    /// Whether the first word from `next` is one that seldom follows an initial or an abbreviation: «El», «Когда»
    fn opener(&self, next: usize) -> bool {
        !self.tables.sentence_openers.is_empty()
            && self.tokens[next..]
                .iter()
                .take(3)
                .map(|span| span.slice(self.text))
                .find(|piece| piece.starts_with(is_alpha))
                .is_some_and(|piece| {
                    self.tables
                        .sentence_openers
                        .contains(&self.tables.key(piece))
                })
    }

    /// Whether a single letter with a period before the capital letter at `next` is not an initial: a letter of
    /// another script before a word of the language, as a variable or a name («через x. Тогда», «Витамин C. Его»), a
    /// capital letter inside a sentence before a word of the language that seldom follows an initial («Felipe V. El
    /// rey»), or a capital letter after a quantity, as a unit («5 А. Напряжение»)
    fn not_initial(&self, index: usize, next: usize) -> bool {
        let opener = || self.opener(next);
        let piece = self.piece(index);
        let mut chars = piece.chars().filter(|&character| !is_mark(character));
        let (Some(letter), Some('.'), None) = (chars.next(), chars.next(), chars.next()) else {
            // Capitals with periods inside end a sentence before such a word as well: «Argentinas S.A. En 2001»
            return index > self.sentence
                && piece[..piece.len() - 1].contains('.')
                && !piece.contains(char::is_lowercase)
                && opener();
        };
        let script = self.tables.conventions.script;
        let capital = self.tokens[next..]
            .iter()
            .take(2)
            .find_map(|span| span.slice(self.text).chars().find(|&c| is_alpha(c)));
        let previous = index.checked_sub(1).map(|position| self.piece(position));
        let initials = previous.is_some_and(|piece| is_abbreviation(piece) && glyphs(piece) == 2);
        (!initials && !script.contains(letter) && capital.is_some_and(|c| script.contains(c)))
            || (!initials
                && index > self.sentence
                && letter.is_uppercase()
                // A letter glued to the next one is an initial: «А.И Солженицын», «Антикиллер Д.К»
                && !self.attached(next)
                && opener()
                && !self.open_after(index, next - 1)
                // The first item of a series after a colon stays with its text: «EXPONEN: I. La empresa»
                && !(self.tables.conventions.roman_items
                    && self.piece(index - 1) == ":"
                    && self
                        .item(index)
                        .is_some_and(|value| {
                            self.next_item(next, MAX_ITEM_TOKENS) == Some(value + 1)
                        })))
            || (letter.is_uppercase()
                && previous
                    .is_some_and(|piece| is_quantity(piece, self.tables.conventions.digit_groups))
                && !(index >= 2 && self.piece(index - 2) == ":"))
    }

    /// An ellipsis right after an opening quote or bracket marks an omission, not an end: «"…», «[…]»
    fn omission(&self, index: usize) -> bool {
        index > 0
            && self.piece(index).starts_with(['…', '.'])
            && self.piece(index) != "."
            && self.attached(index)
            && (is_opening(self.piece(index - 1)) || self.is_inverted(self.piece(index - 1)))
            && (index == 1 || !self.attached(index - 1))
    }

    /// Whether a period at `index` with a dash after it follows a number, a word in capitals or a sentence of one word,
    /// which number an article: «Artículo 1.— Objeto», «PRIMERO.– Aprobar», «Primero.— Aprobar»; other text ends with such
    /// a dash: «La viuda.-- El niño»
    fn numbers_article(&self, index: usize) -> bool {
        index > 0 && self.piece(index) == "." && {
            let before = self.piece(index - 1);
            // Past the bracket of a dateline: «MADRID, 12 ene. (EFE).— El»
            let word = if before == ")" && index >= 2 {
                self.piece(index - 2)
            } else {
                before
            };
            before.starts_with(|c: char| c.is_ascii_digit())
                || (word.contains(char::is_uppercase) && !word.contains(char::is_lowercase))
                || (index - 1 == self.sentence && self.piece(index + 1) != "--")
        }
    }

    /// A period right after a slash, in a language that keeps a slash inside tokens, before a number: «S/. 20»
    fn sol(&self, index: usize) -> bool {
        index > 0
            && self.piece(index) == "."
            && self.piece(index - 1) == "/"
            && self.attached(index)
            && self.tables.conventions.inner_marks.contains(&'/')
            && self.tokens.get(index + 1).is_some_and(|span| {
                span.slice(self.text)
                    .starts_with(|c: char| c.is_ascii_digit())
            })
    }

    /// A period with a space before it and a Latin word right after it starts a name: «.NET», «.htaccess»
    fn leading_dot(&self, index: usize) -> bool {
        index > 0
            && self.piece(index) == "."
            && !self.attached(index)
            && self.attached(index + 1)
            && self
                .piece(index + 1)
                .starts_with(|c: char| c.is_ascii_alphabetic())
    }

    /// A number with a period that marks a list item, not the end of a sentence: at the start of a line, or next
    /// to the number of another item in a line: «План. 1. Прийти. 2. Уйти.»
    fn list_number(&self, index: usize) -> bool {
        index > 0
            && self.piece(index) == "."
            && self.attached(index)
            && is_number(self.piece(index - 1))
            && ((index == 1 && self.first.is_empty())
                || self.line_start(index - 1)
                || self.in_series(index - 1))
    }

    /// Whether a number before a capital letter starts a sentence, with the number next to it in the sentence before
    /// or after or where the language numbers items so, or follows a colon as the first item of a list; the other numbers
    /// are headings, dates, answers, counts
    fn in_series(&self, number: usize) -> bool {
        let Some(value) = self.item(number) else {
            return false;
        };
        let start = number == self.sentence;
        // A paragraph without capitals goes on with a lowercase word: «план: 1. открыть файл. 2. сохранить»
        let opens = self.starts(number + 2, false)
            || (!self.capitals(number)
                && self
                    .tokens
                    .get(number + 2)
                    .is_some_and(|span| span.slice(self.text).starts_with(char::is_lowercase)));
        if start && opens && self.tables.conventions.sentence_items {
            return true;
        }
        (start || self.piece(number - 1) == ":")
            && opens
            && ((start
                && self
                    .previous_item()
                    .is_some_and(|before| before + 1 == value))
                || self.next_item(number + 2, MAX_ITEM_TOKENS) == Some(value + 1))
    }

    /// The number of the list item in the sentence before this one, at its start or after a colon
    fn previous_item(&self) -> Option<usize> {
        let first = self.previous_sentence?;
        self.item(first).or_else(|| {
            (first..self.sentence)
                .filter(|&index| self.piece(index) == ":")
                .find_map(|colon| self.item(colon + 1))
        })
    }

    /// The number of a list item at a token: up to three digits and a period right after them
    fn item(&self, index: usize) -> Option<usize> {
        let piece = self.piece(index);
        let period = || {
            self.tokens
                .get(index + 1)
                .is_some_and(|span| span.slice(self.text) == ".")
                && self.attached(index + 1)
        };
        if self.tables.conventions.roman_items {
            // A Roman number as well, whose single letter holds its period: «I. Que», «II. Que»
            let (letters, whole) = match piece.strip_suffix('.') {
                Some(letters) => (letters, true),
                None => (piece, false),
            };
            if letters.len() <= 5
                && (whole && letters.len() == 1 || !whole && period())
                && let Some(value) = roman_value(letters)
            {
                return Some(value);
            }
        }
        (piece.len() <= MAX_ITEM_DIGITS
            && piece.bytes().all(|byte| byte.is_ascii_digit())
            && period())
        .then(|| piece.parse().ok())
        .flatten()
    }

    /// The number of a list item after the first final mark from a token on, past the closing quotes and brackets
    fn next_item(&self, from: usize, limit: usize) -> Option<usize> {
        let mark = (from..self.tokens.len())
            .take(limit)
            .find(|&index| is_final(self.piece(index)))?;
        let next = (mark + 1..self.tokens.len()).find(|&index| !is_closing(self.piece(index)))?;
        self.item(next)
    }

    /// Whether a token starts a line of a paragraph of several lines
    fn line_start(&self, index: usize) -> bool {
        // The first token of a piece that begins inside a line does not start it
        (index > 0 || self.first.is_empty()) && self.line_tokens.binary_search(&index).is_ok()
    }

    /// Whether a line break starts a sentence: before a list item, at a line without words, or after a heading
    fn line_boundary(&self, line: usize) -> bool {
        let first = self.line_tokens[line + 1];
        let after = self.piece(first);
        let marker = after.chars().all(|c| BULLETS.contains(c))
            || is_signed(after)
            || after.starts_with(is_emoji)
            || after.contains('\u{20e3}')
            || (first + 1 < self.tokens.len()
                && self.attached(first + 1)
                && matches!(self.piece(first + 1), "." | ")")
                && (is_number(after) || after.chars().count() == 1));
        if marker {
            return true;
        }
        let (before, next) = (self.line(line), self.line(line + 1));
        let lookalikes = self.roman_lookalikes();
        // An Arabic number between a line without a final mark, past closing quotes and brackets, and a lowercase one
        // is the number of a page: «стал¶337¶вдыхать», but «Аминь! (лат.)¶3¶в сторону»
        let page = !is_roman(next, lookalikes)
            && !before
                .trim_end_matches(|c: char| is_closing(c.encode_utf8(&mut [0; 4])))
                .ends_with(['.', '!', '?', '…'])
            && line + 2 < self.lines.len() + self.around.after.len()
            && self.line(line + 2).starts_with(char::is_lowercase);
        if !has_word(before) || !has_word(next) || (is_number_line(next, lookalikes) && !page) {
            return true;
        }
        // A Roman number alone on a line is a sentence of its own, in verse too: «II¶Две жизни», «IV.¶Не могу»
        if is_roman(before.strip_suffix('.').unwrap_or(before), lookalikes)
            && begins_upper(next, false)
        {
            return true;
        }
        // A heading stands apart in verse too
        let flags = self.lines_at(line);
        let verse = flags.verse && (!flags.cased || before.contains(char::is_lowercase));
        // A heading ends with no preposition, article or title of `line_continuations`: the line goes on
        let goes_on = || {
            let continuations = &self.tables.line_continuations;
            !continuations.is_empty()
                && last_lowercase_word(before)
                    .is_some_and(|word| continuations.contains(&self.tables.key(word)))
        };
        // In verse a line of one letter is a word, «Я», unless it is a Roman number, «V», «L»
        let word = flags.verse
            && before.chars().nth(1).is_none()
            && before.starts_with(char::is_alphabetic)
            && !is_roman(before, lookalikes);
        !verse
            && !flags.typeset
            && ends_open(before)
            && !word
            && begins_upper(next, self.tables.conventions.section_headings)
            && !goes_on()
    }

    /// Whether a line break without a sentence boundary is a wrap at the width of the page: outside verse, the next
    /// line goes on with a lowercase letter, or some line of the paragraph does
    fn wraps(&self, line: usize) -> bool {
        let flags = self.lines_at(line);
        !flags.verse && (flags.typeset || self.line(line + 1).starts_with(char::is_lowercase))
    }
}

#[cfg(all(test, feature = "ru"))]
mod tests {
    use super::{Around, KnownLine, LINE_EDGE};
    use crate::{LineBreak, Segmenter};

    fn sentences(text: &str) -> Vec<&str> {
        Segmenter::new("ru")
            .unwrap()
            .sentenize(text)
            .iter()
            .map(|span| span.slice(text))
            .collect()
    }

    fn tokens(text: &str) -> Vec<&str> {
        Segmenter::new("ru")
            .unwrap()
            .tokenize(text)
            .iter()
            .map(|span| span.slice(text))
            .collect()
    }

    #[test]
    fn final_marks() {
        assert_eq!(
            sentences("Ура!!! Ура?! Ура... Слово – слово… и №1"),
            ["Ура!!!", "Ура?!", "Ура...", "Слово – слово… и №1"]
        );
        assert_eq!(
            sentences("Он пришел.Она ушла.Все спят. В 10.30.Начали"),
            ["Он пришел.", "Она ушла.", "Все спят.", "В 10.30.", "Начали"]
        );
        assert_eq!(
            sentences("Это важно (очень важно!). Он вышел. (Дверь хлопнула.) Все ушли."),
            [
                "Это важно (очень важно!).",
                "Он вышел.",
                "(Дверь хлопнула.)",
                "Все ушли."
            ]
        );
        assert_eq!(
            sentences("Кот спит. . . . Пёс лает! и бегает. 5 котов спят."),
            ["Кот спит. . . .", "Пёс лает! и бегает.", "5 котов спят."]
        );
        assert_eq!(
            sentences("Писал: \"… Мир велик\". Он вышел. … Пух летит […] Да."),
            [
                "Писал: \"… Мир велик\".",
                "Он вышел.",
                "… Пух летит […] Да."
            ]
        );
    }

    #[test]
    fn abbreviations_and_initials() {
        assert_eq!(
            sentences("Купили груши и т. д. Потом ушли. Это г. Москва. В 1914 г. Затем"),
            [
                "Купили груши и т. д.",
                "Потом ушли.",
                "Это г. Москва.",
                "В 1914 г.",
                "Затем"
            ]
        );
        assert_eq!(
            sentences("Цена 15 000 р. Пишите. Едем 60 км/ч. Стоим 5 млрд руб. Всё."),
            [
                "Цена 15 000 р.",
                "Пишите.",
                "Едем 60 км/ч.",
                "Стоим 5 млрд руб.",
                "Всё."
            ]
        );
        assert_eq!(
            sentences("Кот, т. е. зверь, спит. А.С.Пушкин жил в Москве.Учился в Лицее."),
            [
                "Кот, т. е. зверь, спит.",
                "А.С.Пушкин жил в Москве.",
                "Учился в Лицее."
            ]
        );
        assert_eq!(
            sentences("Вуз им. Н. Э. Баумана. Умер в 1224 г. до н. э. Затем"),
            ["Вуз им. Н. Э. Баумана.", "Умер в 1224 г. до н. э.", "Затем"]
        );
        // A particle after a hyphen takes no period: «-с» of old polite speech
        assert_eq!(
            sentences("— Не знаю-с. Так что извольте. Да-с, сударь."),
            ["— Не знаю-с.", "Так что извольте.", "Да-с, сударь."]
        );
        // A lowercase abbreviation that is also a word ends a sentence before a word that no name starts with, but
        // not in brackets or before quotes, where a title follows
        assert_eq!(
            sentences("Он не отвечал им. Когда же они ушли, он встал. Школа им. Пушкина открыта."),
            [
                "Он не отвечал им.",
                "Когда же они ушли, он встал.",
                "Школа им. Пушкина открыта."
            ]
        );
        for text in [
            "Законспектируйте статью (см. Как работать с конспектом).",
            "Закон от 18 мая с. г. «О внесении изменений» принят.",
            "Таковы рассказы Э. По.",
            "Так писал Маркс (Энгельс Ф. Об искусстве).",
        ] {
            assert_eq!(sentences(text), [text]);
        }
        // Only a bracket of this sentence counts
        assert_eq!(
            sentences("Из латыни (fium, что значит «нить». Он не отвечал им. Когда же"),
            [
                "Из латыни (fium, что значит «нить».",
                "Он не отвечал им.",
                "Когда же"
            ]
        );
        assert_eq!(
            sentences("Это витамин В. Он полезен."),
            ["Это витамин В.", "Он полезен."]
        );
        // A letter glued to the next one is an initial
        assert_eq!(
            sentences("Книгу написал А.И Солженицын."),
            ["Книгу написал А.И Солженицын."]
        );
        // A common short form of a first name keeps its period and goes on with the name
        assert_eq!(
            sentences(
                "Прочтите отрывок из книги Вл. Гиляровского. Его читали все (Дм. Дм. Минаев)."
            ),
            [
                "Прочтите отрывок из книги Вл. Гиляровского.",
                "Его читали все (Дм. Дм. Минаев)."
            ]
        );
        assert_eq!(tokens("Вяч. Иванов"), ["Вяч.", "Иванов"]);
        // A short form that is a name itself ends a sentence
        assert_eq!(
            sentences("— Спасибо, Ник. Я пойду."),
            ["— Спасибо, Ник.", "Я пойду."]
        );
        // A bracket closed right after the abbreviation no longer holds it
        assert_eq!(
            sentences("[Какое красивое лицо! (франц.)] Ах, как она хороша."),
            ["[Какое красивое лицо! (франц.)]", "Ах, как она хороша."]
        );
        assert_eq!(
            sentences("(Г-н Чернобай живет на о.) У меня тоже дом."),
            ["(Г-н Чернобай живет на о.)", "У меня тоже дом."]
        );
        assert_eq!(
            tokens("в 1914 г. Затем, т.д.Потом и т. д.!"),
            [
                "в",
                "1914",
                "г",
                ".",
                "Затем",
                ",",
                "т.",
                "д",
                ".",
                "Потом",
                "и",
                "т.",
                "д.",
                "!"
            ]
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(
            sentences("1. Введение. Текст. 2. Обзор"),
            ["1. Введение.", "Текст.", "2.", "Обзор"]
        );
        assert_eq!(
            sentences("Счёт 2:3. 4 гола забил он."),
            ["Счёт 2:3.", "4 гола забил он."]
        );
    }

    #[test]
    fn numbers_of_list_items() {
        assert_eq!(
            sentences("План. 1. Прийти. 2. Уйти. Всё."),
            ["План.", "1. Прийти.", "2. Уйти.", "Всё."]
        );
        assert_eq!(
            sentences("План. 9. «Да!» 10.Нет. 11. Да?"),
            ["План.", "9. «Да!»", "10.Нет.", "11. Да?"]
        );
        assert_eq!(
            sentences("План. 0. Ноль. 1. Один."),
            ["План.", "0. Ноль.", "1. Один."]
        );
        assert_eq!(
            sentences("План. 1. 2. 3. Конец."),
            ["План.", "1.", "2.", "3. Конец."]
        );
        // Not a series: an answer, a heading far from the next one, years, roman numerals, numbers out of order
        assert_eq!(
            sentences("Сколько? 5. Потом ушли."),
            ["Сколько?", "5.", "Потом ушли."]
        );
        assert_eq!(
            sentences("Война. 1941. Бои. 1942. Мир."),
            ["Война.", "1941.", "Бои.", "1942.", "Мир."]
        );
        assert_eq!(
            sentences("Текст. I. Начало. II. Конец."),
            ["Текст.", "I.", "Начало.", "II.", "Конец."]
        );
        assert_eq!(
            sentences("Текст. 3. Да. 1. Нет."),
            ["Текст.", "3.", "Да.", "1.", "Нет."]
        );
        assert_eq!(
            sentences("Нужно: 1. Прийти. 2. Уйти. 3. Спать."),
            ["Нужно: 1. Прийти.", "2. Уйти.", "3. Спать."]
        );
        assert_eq!(
            sentences("Результаты: 1. Иванов. 2. Петров."),
            ["Результаты: 1. Иванов.", "2. Петров."]
        );
        assert_eq!(
            sentences("Счёт: 1. Потом ушли."),
            ["Счёт: 1.", "Потом ушли."]
        );
        // Counts after labels are not a list
        assert_eq!(
            sentences("Комнат: 2. Этаж: 3. Цена договорная."),
            ["Комнат: 2.", "Этаж: 3.", "Цена договорная."]
        );
        assert_eq!(
            sentences("Ванная: 1. Спальни: 2. Гараж: 3. Сад небольшой."),
            ["Ванная: 1.", "Спальни: 2.", "Гараж: 3.", "Сад небольшой."]
        );
        assert_eq!(
            sentences("Дети: 1. Внуки: 2. Живёт в Москве."),
            ["Дети: 1.", "Внуки: 2.", "Живёт в Москве."]
        );
    }

    #[test]
    fn dialogue_and_quotes() {
        assert_eq!(
            sentences("— Ты придёшь? — спросила она. — Приду. — Придумала! — Она встала."),
            [
                "— Ты придёшь? — спросила она.",
                "— Приду.",
                "— Придумала!",
                "— Она встала."
            ]
        );
        assert_eq!(
            sentences("Она спросила: «Ты придёшь?» Я кивнул. «Стой! — крикнул он. — Не двигайся!»"),
            [
                "Она спросила: «Ты придёшь?»",
                "Я кивнул.",
                "«Стой! — крикнул он.",
                "— Не двигайся!»"
            ]
        );
        assert_eq!(
            sentences("«Не спится!» (Пушкин). Ушёл… Больше не видели. Тишина… и шум."),
            [
                "«Не спится!» (Пушкин).",
                "Ушёл…",
                "Больше не видели.",
                "Тишина… и шум."
            ]
        );
    }

    #[test]
    fn social() {
        assert_eq!(
            sentences(
                "Привет 😀 Как дела? Ура! :) Пойдём. Спасибо! @anna да. Платье)) @anna_k оцени!"
            ),
            [
                "Привет 😀",
                "Как дела?",
                "Ура! :)",
                "Пойдём.",
                "Спасибо!",
                "@anna да.",
                "Платье))",
                "@anna_k оцени!"
            ]
        );
        assert_eq!(
            sentences("Текст. * * * Новая глава. *** Конец."),
            ["Текст.", "* * *", "Новая глава.", "***", "Конец."]
        );
    }

    #[test]
    fn line_breaks() {
        assert_eq!(
            sentences("Глава 1\nВведение\nЭто текст. Он короткий."),
            ["Глава 1", "Введение", "Это текст.", "Он короткий."]
        );
        assert_eq!(
            sentences("Нужно:\n- паспорт\n• СНИЛС\n1) полис\n2. фото\nа) справка"),
            [
                "Нужно:",
                "- паспорт",
                "• СНИЛС",
                "1) полис",
                "2. фото",
                "а) справка"
            ]
        );
        assert_eq!(
            sentences("Кот спал.\r\nПёс ел.\n***\nКот ушел.\n-"),
            ["Кот спал.", "Пёс ел.", "***", "Кот ушел.", "-"]
        );
        assert_eq!(
            sentences(
                "Скажи-ка, дядя, ведь не даром\nМосква, спаленная пожаром,\nФранцузу отдана?\nВедь были"
            ),
            [
                "Скажи-ка, дядя, ведь не даром\nМосква, спаленная пожаром,\nФранцузу отдана?",
                "Ведь были"
            ]
        );
        assert_eq!(
            sentences("Абзац заканчивается\nздесь. Второй\nНачинается тут."),
            ["Абзац заканчивается\nздесь.", "Второй\nНачинается тут."]
        );
        // A lowercase letter of a list label does not make the paragraph a wrapped one: the heading stands apart
        assert_eq!(
            sentences("Текст до.\nб) Об обострении борьбы\nВ настоящее время мы видим рост."),
            [
                "Текст до.",
                "б) Об обострении борьбы",
                "В настоящее время мы видим рост."
            ]
        );
    }

    #[test]
    fn paragraphs_without_capitals() {
        assert_eq!(
            sentences("привет. как дела? норм! ну… ладно"),
            ["привет.", "как дела?", "норм!", "ну… ладно"]
        );
        for text in [
            "Привет. как дела?",
            "письмо от 13 (?) августа 1902",
            "купи 1 стакан сах.песка",
        ] {
            assert_eq!(sentences(text), [text]);
        }
        assert_eq!(
            sentences("план: 1. открыть файл. 2. сохранить его."),
            ["план: 1. открыть файл.", "2. сохранить его."]
        );
    }

    #[test]
    fn roman_numbers() {
        let roman = |piece| super::is_roman(piece, &[('Х', 'X'), ('І', 'I')]);
        assert!(
            [
                "I",
                "IV",
                "XIX",
                "XXIV",
                "XL",
                "LXXXIX",
                "XC",
                "CD",
                "MCMXLV",
                "MMMCMXCIX",
                "Х",
                "ХІ"
            ]
            .into_iter()
            .all(roman)
        );
        assert!(
            [
                "", "IIII", "IC", "VX", "XXXX", "MMMM", "IIV", "DD", "ABC", "MCMXLVZ", "И"
            ]
            .into_iter()
            .all(|piece| !roman(piece))
        );
    }

    #[test]
    fn lines_of_dialogue_numbers_and_letters() {
        // A dash at the end of a line closes the line of dialogue before it
        assert_eq!(
            sentences("Кто там? —\n— Я, — сказал он."),
            ["Кто там? —", "— Я, — сказал он."]
        );
        assert_eq!(
            sentences("Это песня. -\n   - Да ведь…"),
            ["Это песня. -", "- Да ведь…"]
        );
        // A number alone on a line heads a stanza or a chapter
        assert_eq!(
            sentences("Чтоб в груди дремали силы,\nЧтоб дыша вздымалась грудь;\n5\nЧтоб всю ночь"),
            [
                "Чтоб в груди дремали силы,\nЧтоб дыша вздымалась грудь;",
                "5",
                "Чтоб всю ночь"
            ]
        );
        assert_eq!(sentences("(Быль)\n1\nЖил-был"), ["(Быль)", "1", "Жил-был"]);
        assert_eq!(
            sentences("Посвящение\nI\nРаз у отца"),
            ["Посвящение", "I", "Раз у отца"]
        );
        // But not between a line without a final mark and a lowercase one: the number of a page
        assert_eq!(
            sentences("Он широко стал\n337\nвдыхать воздух."),
            ["Он широко стал\n337\nвдыхать воздух."]
        );
        assert_eq!(sentences("Глава\nL\nТекст"), ["Глава", "L", "Текст"]);
        // A Roman number is a sentence of its own in verse too, past XX, and in Cyrillic letters that look like it
        assert_eq!(
            sentences("Сладкий сон...\nII\nДве жизни не прожить.\nА эту, что дана,\nкак знать"),
            [
                "Сладкий сон...",
                "II",
                "Две жизни не прожить.",
                "А эту, что дана,\nкак знать"
            ]
        );
        assert_eq!(
            sentences("Хмелем осыпь молодых,\nТанцуют девушки\nXXIV\nСтадо у лесу"),
            [
                "Хмелем осыпь молодых,\nТанцуют девушки",
                "XXIV",
                "Стадо у лесу"
            ]
        );
        assert_eq!(
            sentences("Хмелем осыпь молодых,\nТанцуют девушки\nХ\nСтадо у лесу"),
            [
                "Хмелем осыпь молодых,\nТанцуют девушки",
                "Х",
                "Стадо у лесу"
            ]
        );
        assert_eq!(
            sentences("Он ушел.\nIV.\nНе могу выразить."),
            ["Он ушел.", "IV.", "Не могу выразить."]
        );
        assert_eq!(
            sentences("и ветер пел\nХI\nОтец уехал."),
            ["и ветер пел", "ХI", "Отец уехал."]
        );
        // A dash at the end of a line before a number stays with its line; a Roman number is never a page
        assert_eq!(
            sentences("Лучше пойдем-ка гулять... —\nIII\nВ доме тревога большая."),
            [
                "Лучше пойдем-ка гулять... —",
                "III",
                "В доме тревога большая."
            ]
        );
        assert_eq!(
            sentences("будить и беспокоить\nIII\nморе уходит вспять"),
            ["будить и беспокоить", "III\nморе уходит вспять"]
        );
        // A final mark in brackets ends a line before a number too: footnotes; a translation in lowercase after the
        // number of its note does not make the paragraph wrapped
        assert_eq!(
            sentences("Скупой рыцарь (англ).\n2\nАминь! (лат.)\n3\nв сторону (лат.)."),
            [
                "Скупой рыцарь (англ).",
                "2",
                "Аминь! (лат.)",
                "3\nв сторону (лат.)."
            ]
        );
        assert_eq!(
            sentences(
                "Антон Чехов\nБУМАЖНИК\nТри актера шли по дороге.\n1\nпервый любовник (франц.)"
            ),
            [
                "Антон Чехов",
                "БУМАЖНИК",
                "Три актера шли по дороге.",
                "1\nпервый любовник (франц.)"
            ]
        );
        // In verse a line of one letter is a word, not a heading; in a chat it is a message
        assert_eq!(
            sentences("Я\nСолнца, счастья шел искать,\nВ поле, в лес бежал."),
            ["Я\nСолнца, счастья шел искать,\nВ поле, в лес бежал."]
        );
        assert_eq!(
            sentences("Кто пойдёт со мной\nЯ\nИ я тоже"),
            ["Кто пойдёт со мной", "Я", "И я тоже"]
        );
        assert_eq!(
            sentences("Ну что ж. Занят так занят"),
            ["Ну что ж.", "Занят так занят"]
        );
        assert_eq!(
            tokens("болг. слово, оч. рад"),
            ["болг.", "слово", ",", "оч.", "рад"]
        );
    }

    #[test]
    fn decomposed_letters() {
        use unicode_normalization::UnicodeNormalization;
        // A letter with its combining marks is one: a decomposed «й» neither lengthens a line of a stanza in metre nor
        // ends the word before «-с», and «Ё.» is a single letter; a stress mark at the end of a rhyme does not count
        for (text, parts) in [
            (
                "Над ре́чкой ти́хой тишина́\nЛуна́ гляди́т в окно́ без сна\nШуме́ла ро́ща у пруда́\nИ ти́хо пла́кала вода́.",
                [
                    "Над ре́чкой ти́хой тишина́\nЛуна́ гляди́т в окно́ без сна\nШуме́ла ро́ща у пруда́\nИ ти́хо пла́кала вода́.",
                ]
                .as_slice(),
            ),
            (
                "Пишите в этом слове букву Ё. Это важно.",
                &["Пишите в этом слове букву Ё.", "Это важно."],
            ),
            (
                "В ночь молчаливую чудесен\nМне предстоит твой светлый лик.\nОчарованья старых песен\nОбъемлют душу в этот миг.",
                [
                    "В ночь молчаливую чудесен\nМне предстоит твой светлый лик.",
                    "Очарованья старых песен\nОбъемлют душу в этот миг.",
                ]
                .as_slice(),
            ),
            (
                "Хлам по части переписки любовной-с. Всего вернее в печь.",
                &[
                    "Хлам по части переписки любовной-с.",
                    "Всего вернее в печь.",
                ],
            ),
        ] {
            for form in [text.nfc().collect::<String>(), text.nfd().collect()] {
                let found: Vec<String> = sentences(&form)
                    .iter()
                    .map(|part| part.nfc().collect())
                    .collect();
                assert_eq!(found, parts);
            }
        }
    }

    #[test]
    fn verse_without_commas_at_line_ends() {
        let stanza = "Над тихой речкой встал туман\nИ скрыл прибрежные кусты\nОтец уехал в дальний стан\nИ сжёг за собою мосты.";
        assert_eq!(sentences(stanza), [stanza]);
        assert_eq!(
            sentences(
                "Но живу я в далеком скиту\nИ не знаю для счастья границ.\nТишиной провожаю мечту.\nИ мечта воздвигает Царицу."
            ),
            [
                "Но живу я в далеком скиту\nИ не знаю для счастья границ.",
                "Тишиной провожаю мечту.",
                "И мечта воздвигает Царицу."
            ]
        );
        assert_eq!(
            sentences("ГЛАВА XIV\nСУД\nМирская молва —\nМорская волна."),
            ["ГЛАВА XIV", "СУД", "Мирская молва —\nМорская волна."]
        );
        assert_eq!(
            sentences("III\nИ ты стоял,\nВесь в белом"),
            ["III", "И ты стоял,\nВесь в белом"]
        );
        // In a paragraph without lowercase letters, no line stands for a heading
        let capitals = "Я ПОМНЮ ЧУДНОЕ МГНОВЕНЬЕ,\nПЕРЕДО МНОЙ ЯВИЛАСЬ ТЫ\nКАК МИМОЛЁТНОЕ ВИДЕНЬЕ,\nКАК ГЕНИЙ ЧИСТОЙ КРАСОТЫ.";
        assert_eq!(sentences(capitals), [capitals]);
        assert_eq!(
            sentences(
                "THE SOFTWARE IS PROVIDED, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR\nIMPLIED. IN NO EVENT SHALL THE\nAUTHORS BE LIABLE, WHETHER IN AN ACTION OF CONTRACT,\nTORT OR OTHERWISE."
            ),
            [
                "THE SOFTWARE IS PROVIDED, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR\nIMPLIED.",
                "IN NO EVENT SHALL THE\nAUTHORS BE LIABLE, WHETHER IN AN ACTION OF CONTRACT,\nTORT OR OTHERWISE."
            ]
        );
    }

    #[test]
    fn rhymes_in_windows_of_a_long_paragraph() {
        // Verse: the line breaks before capital letters do not end sentences
        let verse = "Звезда горит\nИ ночь молчит\nТуман плывет\nИ сон идет\n".repeat(80);
        assert_eq!(sentences(&verse).len(), 1);
        // Rhymes of one ending: a list, not verse
        let list = "Мы шли домой\nСтоял зимой\nУшел вперед\nНаш хоровод\n".repeat(80);
        assert_eq!(sentences(&list).len(), 320);
    }

    #[test]
    fn lines_that_only_look_like_verse() {
        for lines in [
            ["Иван Иванов", "Петр Петров", "Олег Сидоров", "Егор Козлов"],
            [
                "Иванов 5 руб",
                "Петров 3 руб",
                "Сидоров 2 руб",
                "Козлов 1 руб",
            ],
            ["Мама", "Папа", "Бабушка", "Дедушка."],
            ["Купить молоко", "Купить хлеб", "Купить сыр", "Купить масло"],
            [
                "Спасибо за покупку!",
                "Заказ передан в доставку",
                "Ожидайте звонка курьера.",
                "С уважением, магазин",
            ],
            [
                "Вчера ходили гулять",
                "Сегодня будем читать",
                "Завтра пойдем в кино",
                "Потом ляжем спать",
            ],
            // One grammatical form, with one ending
            [
                "Вчера ходили гулять",
                "Сегодня будем читать",
                "Завтра будем играть",
                "Потом ляжем спать",
            ],
            [
                "Машину помыть",
                "Хлеба купить",
                "Кота покормить",
                "Детей забрать",
            ],
            [
                "Order received",
                "Payment accepted",
                "Parcel shipped",
                "Invoice printed",
            ],
            [
                "Dos tomates",
                "Tres cebollas",
                "Cuatro manzanas",
                "Cinco naranjas",
            ],
            // A pair side by side, or three lines of one form, in lines of one length
            [
                "Оплата картой",
                "Доставка почтой",
                "Склад закрыт",
                "Звоните нам.",
            ],
            [
                "Цена договорная",
                "Мебель новая",
                "Доставка платная",
                "Звоните сейчас.",
            ],
        ] {
            assert_eq!(sentences(&lines.join("\n")), lines);
        }
    }

    #[test]
    fn dashes_without_verse() {
        for lines in [
            [
                "Итоги квартала",
                "-----",
                "Продажи выросли",
                "Расходы упали",
                "Прибыль на месте",
            ],
            [
                "С уважением",
                "Иван Петров",
                "--",
                "Отдел продаж",
                "Телефон на сайте",
            ],
        ] {
            assert_eq!(sentences(&lines.join("\n")), lines);
        }
        assert_eq!(
            sentences("Январь 5\nФевраль -\nМарт 7\nАпрель 6\nМай 8"),
            ["Январь 5", "Февраль -\nМарт 7", "Апрель 6", "Май 8"]
        );
        assert_eq!(
            sentences("Имя -\nИван\nВозраст -\nТридцать лет\nГород -\nМосква"),
            ["Имя -\nИван", "Возраст -\nТридцать лет", "Город -\nМосква"]
        );
        assert_eq!(
            sentences(
                "Сегодня хорошая погода\nИдём гулять в парк -\nБерите детей\nВстречаемся у входа"
            ),
            [
                "Сегодня хорошая погода",
                "Идём гулять в парк -\nБерите детей",
                "Встречаемся у входа"
            ]
        );
    }

    #[test]
    fn flags_of_a_long_paragraph_by_its_lines_around_a_break() {
        // Verse at the start of a paragraph of more lines than the window does not make its far end verse: there the
        // lines are wrapped text
        let verse =
            "Мороз и солнце, день чудесный,\nЕще ты дремлешь, друг прелестный,\n".repeat(80);
        let prose = "он жил во\nфлигеле дома и тянул\nсивуху каждый\nдень.\n".repeat(80);
        let text = format!("{verse}{prose}");
        let kinds: Vec<LineBreak> = Segmenter::new("ru")
            .unwrap()
            .segment(&text)
            .lines()
            .iter()
            .filter_map(|line| line.break_before)
            .collect();
        assert_eq!(kinds[..10], [LineBreak::Author; 10]);
        // Three of every four line breaks there are wraps; the fourth, after «день.», starts a sentence
        let end = &kinds[kinds.len() - 40..];
        assert_eq!(
            end.iter()
                .filter(|&&kind| kind == LineBreak::Typeset)
                .count(),
            30
        );
    }

    #[test]
    fn line_break_kinds() {
        let kinds = |text: &str| -> Vec<LineBreak> {
            Segmenter::new("ru")
                .unwrap()
                .segment(text)
                .lines()
                .iter()
                .filter_map(|line| line.break_before)
                .collect()
        };
        assert_eq!(
            kinds("Тени становились длин-\nнее. Мы шли\nпо дороге."),
            [LineBreak::Typeset, LineBreak::Typeset]
        );
        assert_eq!(
            kinds("Провели собрание в\nМоскве. Решение\nприняли все и\n«Газпром» тоже."),
            [LineBreak::Typeset; 3]
        );
        assert_eq!(
            kinds("Мы шли\nпо дороге -\nМосква далеко."),
            [LineBreak::Typeset, LineBreak::Typeset]
        );
        assert_eq!(
            kinds("Над тихой речкой встал туман\nИ скрыл кусты\nОтец уехал в стан\nИ сжёг мосты."),
            [LineBreak::Author; 3]
        );
        assert_eq!(
            kinds(
                "Прошёл фестиваль.\nОрганизаторы довольны.\n- Да\nМосква, спаленная пожаром,\nФранцузу"
            ),
            [
                LineBreak::Author,
                LineBreak::Author,
                LineBreak::Author,
                LineBreak::Author
            ]
        );
    }

    #[test]
    fn found_by_the_review() {
        assert_eq!(
            sentences(
                "Родился 5 мая 1950 года в г. Ташкенте. Через 5 лет у акад. Сахарова отняли награды."
            ),
            [
                "Родился 5 мая 1950 года в г. Ташкенте.",
                "Через 5 лет у акад. Сахарова отняли награды."
            ]
        );
        assert_eq!(
            sentences(
                "Объём 300 куб. м. Затем всё. Офис на пр. Мира. Купили соль и пр. Потом ушли."
            ),
            [
                "Объём 300 куб. м.",
                "Затем всё.",
                "Офис на пр. Мира.",
                "Купили соль и пр.",
                "Потом ушли."
            ]
        );
        assert_eq!(
            sentences("Справки по тел. 8 (495) 123-45-67. Нет у них тел. Есть души."),
            [
                "Справки по тел. 8 (495) 123-45-67.",
                "Нет у них тел.",
                "Есть души."
            ]
        );
        assert_eq!(
            tokens("Купили и т. д\u{301}. Потом и т. д\u{301}."),
            [
                "Купили",
                "и",
                "т.",
                "д\u{301}",
                ".",
                "Потом",
                "и",
                "т.",
                "д\u{301}",
                "."
            ]
        );
        assert_eq!(
            sentences("Наши услуги:\n✅ Ремонт квартир\n✅ Покраска стен\n\nСкидки!\n🔥 Успейте"),
            [
                "Наши услуги:",
                "✅ Ремонт квартир",
                "✅ Покраска стен",
                "Скидки!",
                "🔥 Успейте"
            ]
        );
        assert_eq!(
            sentences("Программа\n1\u{fe0f}\u{20e3} Регистрация\n2\u{fe0f}\u{20e3} Доклады"),
            [
                "Программа",
                "1\u{fe0f}\u{20e3} Регистрация",
                "2\u{fe0f}\u{20e3} Доклады"
            ]
        );
    }

    #[test]
    fn letters_and_units() {
        assert_eq!(
            sentences("Через x. Тогда x = 5. Витамин C. Его много. Петра I. У него"),
            [
                "Через x.",
                "Тогда x = 5.",
                "Витамин C.",
                "Его много.",
                "Петра I.",
                "У него"
            ]
        );
        assert_eq!(
            sentences("Ток 5 А. Напряжение 220 В. Мощность. В 29-летнем А. С. Пушкине"),
            [
                "Ток 5 А.",
                "Напряжение 220 В.",
                "Мощность.",
                "В 29-летнем А. С. Пушкине"
            ]
        );
        assert_eq!(tokens("Ток 5 А. Он"), ["Ток", "5", "А", ".", "Он"]);
        // A letter of the language before a Latin word and an initial after a time, a date, a year or a score
        assert_eq!(
            sentences("Архив, т. III, с. 257. См. ч. II и г. London. Ток 1,5 А. Он"),
            [
                "Архив, т. III, с. 257.",
                "См. ч. II и г. London.",
                "Ток 1,5 А.",
                "Он"
            ]
        );
        assert_eq!(
            sentences("В 12:00 В. Путин, 12.05.2009 В. Путин, в 2020 В. Путин, 6:3 А. Зверева."),
            ["В 12:00 В. Путин, 12.05.2009 В. Путин, в 2020 В. Путин, 6:3 А. Зверева."]
        );
    }

    #[test]
    fn a_piece_reads_its_first_line_whole() {
        // A piece of a stream that begins inside a line reads the line with its start: at a dash after a sentence, and
        // at a number with a period, which does not start the line
        let segmenter = Segmenter::new("ru").unwrap();
        for (start, text) in [
            (
                "На то у губернатора Особый есть швейцар. ",
                "—\n«А где он? как назвать его?» — Макаром.\n",
            ),
            ("Глава окончена. ", "5. Потом пошли.\n"),
            (
                "Глава окончена. ",
                "5. Потом пошли.\nГлава окончена. 6. Потом.\n",
            ),
        ] {
            let whole = format!("{start}{text}");
            let piece = segmenter.segment_around(
                text.to_owned(),
                Around {
                    prefix: start,
                    ..Around::default()
                },
            );
            assert_eq!(
                (0..piece.sentence_count())
                    .map(|index| piece.sentence(index).span.slice(text))
                    .collect::<Vec<_>>(),
                sentences(&whole)[1..]
            );
        }
    }

    #[test]
    fn a_piece_knows_the_letters_of_long_lines_before_it() {
        // A piece keeps the ends of a long line before it, and of the rest only its length and its letters: a capital
        // letter in the middle of the line keeps a lowercase word after a period from starting a sentence
        let segmenter = Segmenter::new("ru").unwrap();
        let before = "кот спит у окна, и Москва за окном тоже спит, и кот спит.";
        assert!(before.len() > 2 * LINE_EDGE + 1);
        let text = "кот спит. ёж идёт.\n";
        let whole = format!("{before}\n{text}");
        let start = before.len() + 1;
        let piece = segmenter.segment_around(
            text.to_owned(),
            Around {
                before: &[KnownLine::new(before)],
                ..Around::default()
            },
        );
        assert_eq!(
            (0..piece.sentence_count())
                .map(|index| piece.sentence(index).span.slice(text))
                .collect::<Vec<_>>(),
            segmenter
                .sentenize(&whole)
                .iter()
                .filter(|span| span.end > start)
                .map(|span| whole[span.start.max(start)..span.end].trim_end())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn posts_and_markdown() {
        assert_eq!(
            sentences("Спасибо) Завтра увидимся) Пока. Он (кот) Спит. Пункты: а) Один"),
            [
                "Спасибо)",
                "Завтра увидимся)",
                "Пока.",
                "Он (кот) Спит.",
                "Пункты: а) Один"
            ]
        );
        assert_eq!(
            sentences("Это важно. **Итог** — всё. *Курсив* тоже. __Жирный__ да. ~~Нет~~ да."),
            [
                "Это важно.",
                "**Итог** — всё.",
                "*Курсив* тоже.",
                "__Жирный__ да.",
                "~~Нет~~ да."
            ]
        );
        assert_eq!(
            sentences("**Примечание:** Это важно. **Итог:** Всё. Текст. * Сноска"),
            [
                "**Примечание:** Это важно.",
                "**Итог:** Всё.",
                "Текст.",
                "* Сноска"
            ]
        );
        assert_eq!(
            sentences("План:\nI) Введение\nII) Основная часть. Пункты: I) Первый; II) Второй"),
            [
                "План:",
                "I) Введение",
                "II) Основная часть.",
                "Пункты: I) Первый; II) Второй"
            ]
        );
        assert_eq!(sentences("Люблю тебя :** Пока"), ["Люблю тебя :**", "Пока"]);
        assert_eq!(
            sentences("Привет)\nКак дела?\nAB) Оба"),
            ["Привет)", "Как дела?", "AB) Оба"]
        );
        // Only a bracket of the sentence itself keeps a smile from ending it
        assert_eq!(
            sentences("Цены растут (см. выше. Это важно. Спасибо) Пока."),
            ["Цены растут (см. выше.", "Это важно.", "Спасибо)", "Пока."]
        );
        assert_eq!(
            sentences("Также .NET и Node.js. Он ушёл .Она пришла"),
            ["Также .NET и Node.js.", "Он ушёл .", "Она пришла"]
        );
    }

    #[test]
    fn found_by_the_qa() {
        assert_eq!(
            sentences("Согласно абз. 2 п. 1 и подп. 3 прил. 1 к закону. Это 28 окт. 2026 г. Всё."),
            [
                "Согласно абз. 2 п. 1 и подп. 3 прил. 1 к закону.",
                "Это 28 окт. 2026 г.",
                "Всё."
            ]
        );
        let custom = Segmenter::new("ru").unwrap().with_tokens(["т.д."]).unwrap();
        let text = "Купили хлеб и т.д. Потом ушли.";
        let spans: Vec<&str> = custom
            .sentenize(text)
            .iter()
            .map(|span| span.slice(text))
            .collect();
        assert_eq!(spans, ["Купили хлеб и т.д.", "Потом ушли."]);
        let custom = Segmenter::new("ru").unwrap().with_tokens(["Т.Д."]).unwrap();
        let text = "Купили хлеб и Т.Д. Потом ушли.";
        assert_eq!(custom.sentenize(text).len(), 2);
        assert_eq!(
            sentences("Масса 5 т. Д. Иванов вышел."),
            ["Масса 5 т.", "Д. Иванов вышел."]
        );
        assert_eq!(
            sentences("[12:01] Вася: привет\n[12:02] Петя: здарова"),
            ["[12:01] Вася: привет", "[12:02] Петя: здарова"]
        );
        assert_eq!(
            sentences("12:01 Вася: привет\n12:02 Петя: здарова"),
            ["12:01 Вася: привет", "12:02 Петя: здарова"]
        );
        assert_eq!(
            sentences("Федеральный закон от\n27.07.2006 № 152-ФЗ вступил в силу."),
            ["Федеральный закон от\n27.07.2006 № 152-ФЗ вступил в силу."]
        );
    }

    #[test]
    fn long_runs() {
        // Linear scans: a quadratic one takes seconds on each of these
        for text in [
            "Кот спит. ".repeat(20_000),
            "1. ".repeat(20_000),
            "a\n".repeat(20_000),
            "- пункт\n".repeat(20_000),
            "* ".repeat(40_000),
            "т. ".repeat(40_000),
            "😀 ".repeat(40_000),
            "@a ".repeat(40_000),
            "в 1914 г. ".repeat(20_000),
            "1. А. 2. Б. ".repeat(20_000),
            format!("1. А {}", "б ".repeat(40_000)),
            "кот ест\nпёс пьёт\n".repeat(20_000),
            format!("Текст: {}", "1. А: 2. Б. ".repeat(20_000)),
            format!(
                "а {}: 1. Дом. 2. Сад{}",
                "б : ".repeat(20_000),
                ": 2. Сад".repeat(20_000)
            ),
        ] {
            let spans = Segmenter::new("ru").unwrap().sentenize(&text);
            assert!(!spans.is_empty());
        }
    }
}

#[cfg(all(test, feature = "es"))]
mod spanish {
    use crate::Segmenter;

    fn sentences(text: &str) -> Vec<&str> {
        Segmenter::new("es")
            .unwrap()
            .sentenize(text)
            .iter()
            .map(|span| span.slice(text))
            .collect()
    }

    fn whole(text: &str) {
        assert_eq!(sentences(text), [text]);
    }

    fn each(texts: &[&[&str]]) {
        for parts in texts {
            assert_eq!(sentences(&parts.join(" ")), *parts);
        }
    }

    #[test]
    fn found_by_the_qa_numbers_and_articles() {
        each(&[
            &["Cuesta $1,500.50 pesos.", "Es caro."],
            &["Tiene 1,500,000 habitantes."],
            &["Se le aseguraron $45,000.00 pesos."],
            &["Artículo 1.-Objeto de la ley.", "Artículo 2.-Ámbito."],
            &["PRIMERO.-Se aprueba.", "SEGUNDO.-Se notifica."],
            &["1.-Primera.", "2.-Segunda."],
            &["Artículo 1.— Objeto.", "Artículo 2.– Ámbito."],
            &["PRIMERO.— Se aprueba.", "Primero.— Se aprueba."],
            &["MADRID.– El Gobierno aprobó."],
            &["La viuda.--", "El niño lloró."],
            &["Se fue.—", "Volvió."],
            &["Uno, cuatro.", "-¿Cinco?"],
            &["MADRID, 12 ene. (EFE).- El Gobierno aprobó.", "Luego vino."],
            &["MADRID, 3 may. (EFE).- El Gobierno aprobó."],
            &["Cuesta S/. 20.", "Es caro."],
            &["Doi: 10.1016/j.ejemplo.2020.01.001.", "Recibido."],
            &["EXPONEN: I. Que tal.", "II. Que cual.", "III. Que mas."],
            &["Felipe II.", "Felipe III.", "Luego vino."],
        ]);
    }

    #[test]
    fn found_by_the_qa_abbreviations() {
        each(&[
            &["Voy al.", "Luego vino."],
            &["Es de El Al.", "Luego vino."],
            &["Pérez et al. (2010) dicen.", "Pérez et. al. dicen."],
            &["Lo dijo Pérez et al.", "Luego vino."],
            &[
                "Las FF. AA. intervinieron.",
                "Los RR. HH. y los DD. HH. no.",
            ],
            &["Las FF. AA.", "Intervinieron."],
            &["AA. VV., Historia de España.", "Madrid, 2000."],
            &["Es del PP.", "Luego vino.", "Las SS.", "Luego vino."],
            &["Vive con Ma. Elena Pérez.", "Vive con Fco. Javier Pérez."],
            &["Vive en Cd. Juárez, Fracc. Las Américas.", "Es médico."],
            &["fracc. III del art. 73.", "Núms. 5 y 6.", "Párr. 2.º."],
            &["El art. 5 fracc. III dice.", "Mz. A, Lt. 5."],
            &["Bosque, I. y Demonte, V. (dirs.) (1999).", "Gramática."],
            &["Cl. 44 # 52-165, Of. 302.", "Tel. 55 1234 Ext. 123."],
            &["Mié. 5 de mayo.", "Mar. 7 de mayo.", "Sáb. 8 de mayo."],
            &[
                "DÑA. María llegó.",
                "CNEL. Juan Pérez llegó.",
                "MTRO. Juan llegó.",
            ],
            &["Trabaja en EE UU.", "Su hermano no."],
            &["Trabaja en E.E.U.U.", "Su hermano no."],
            &["Se lo agradezco a Ud.", "Atentamente, Juan."],
            &["Empresa Ltda.", "Vende coches.", "Gold Inc. (FCX) explota."],
            &["Empresa S.A.", "En 2001 cerró.", "Empresa S.A. Vende."],
            &["Mide 5 Km.", "Pesa 3 Kg."],
            &["A las 10:30 A.M.", "Salió.", "A las 3 P. M.", "Salió."],
            &["Murió en 44 A.C.", "Luego vino."],
            &["El matemático A.M. Turing murió."],
            &["A las 12.30 A. Pérez vino."],
            &["Son 5 A.", "Pesa."],
            &["Fue Carlos I.", "La visita fue larga."],
            &["Tiene hepatitis C.", "Cabe destacar que no."],
            &[
                "Vino Ursula K. Le Guin.",
                "Vino M. De la Cruz.",
                "Vino J. Las Heras.",
            ],
            &["Jajaja :v", "Qué risa."],
            &["Jaja xD", "Qué risa."],
        ]);
    }

    #[test]
    fn found_by_the_qa_quotes_and_lines() {
        each(&[&["Hola.", "—\"¿Qué?\""], &["Felipe V.", "\"¿Es rey?\""]]);
        assert_eq!(sentences("Fin.\"¿Qué?\""), ["Fin.", "\"¿Qué?\""]);
        assert_eq!(sentences("¿¿¿Qué???¡¡¡No!!!"), ["¿¿¿Qué???", "¡¡¡No!!!"]);
        assert_eq!(
            sentences("1.1 Introducción\n1.2 Métodos\n2.1 Resultados"),
            ["1.1 Introducción", "1.2 Métodos", "2.1 Resultados"]
        );
    }

    #[test]
    fn inverted_marks() {
        assert_eq!(
            sentences("Hola. ¿Qué tal? ¡Bien! ¿o no? ¡ahora!"),
            ["Hola.", "¿Qué tal?", "¡Bien!", "¿o no?", "¡ahora!"]
        );
        whole("Si vienes, ¿me avisas?");
        whole("¡Ay! me duele.");
        whole("Bueno... ¿qué dices?");
        whole("Bueno...¿qué dices?");
        assert_eq!(sentences("Fin.¿Qué?"), ["Fin.", "¿Qué?"]);
        assert_eq!(sentences("Ganamos 🎉 ¡Vamos!"), ["Ganamos 🎉", "¡Vamos!"]);
        assert_eq!(sentences("Jajaja :D ¿Y tú?"), ["Jajaja :D", "¿Y tú?"]);
    }

    #[test]
    fn dialogue() {
        assert_eq!(
            sentences("—Hola —dijo—. ¿Qué tal? —Bien."),
            ["—Hola —dijo—.", "¿Qué tal?", "—Bien."]
        );
        whole("—¿Vienes? —preguntó María.");
        assert_eq!(
            sentences("¿Por qué? - - Según Piqué, no. - - ¿Cómo?"),
            ["¿Por qué?", "- - Según Piqué, no.", "- - ¿Cómo?"]
        );
        assert_eq!(sentences("¿Cuánto? —5 euros."), ["¿Cuánto?", "—5 euros."]);
        assert_eq!(sentences("Era tarde. —¿qué?"), ["Era tarde.", "—¿qué?"]);
    }

    #[test]
    fn dashes_glued_to_marks() {
        assert_eq!(
            sentences("Está muy baja.--Tiene fiebre."),
            ["Está muy baja.", "--Tiene fiebre."]
        );
        whole("Dijo que sí.--dijo él.");
        assert_eq!(
            sentences("La viuda.-- El niño llegó."),
            ["La viuda.--", "El niño llegó."]
        );
        assert_eq!(
            sentences("Para asombro de Mahoma.--\nOtra lengua clama."),
            ["Para asombro de Mahoma.--", "Otra lengua clama."]
        );
        whole("¡Está lejos!--\n  al ángel de la muerte.");
        whole("El Sr.--\nGarcía vino.");
        whole("IV.--\nDe los fines.");
        whole("Artículo 1.- Objeto del reglamento.");
        whole("PRIMERO.- Aprobar el plan.");
        whole("EE.UU.-China firmaron.");
    }

    #[test]
    fn abbreviations() {
        assert_eq!(
            sentences("El Sr. García y la Dra. López llegaron. Vino Dña. María."),
            [
                "El Sr. García y la Dra. López llegaron.",
                "Vino Dña. María."
            ]
        );
        assert_eq!(
            sentences("Pesas, etc. Además, no. Es el mar. Luego."),
            ["Pesas, etc.", "Además, no.", "Es el mar.", "Luego."]
        );
        assert_eq!(
            sentences("Llegó a las 3 p. m. Comimos. Murió en 44 a. C. Nació en 10 d. C. Luego."),
            [
                "Llegó a las 3 p. m.",
                "Comimos.",
                "Murió en 44 a. C.",
                "Nació en 10 d. C.",
                "Luego."
            ]
        );
        whole("Nació en el 44 a. C. en Roma.");
        assert_eq!(
            sentences("Trabaja en EE.UU. Su hermano no."),
            ["Trabaja en EE.UU.", "Su hermano no."]
        );
        assert_eq!(
            sentences("Mide 5 cm. Pesa 3 kg."),
            ["Mide 5 cm.", "Pesa 3 kg."]
        );
        whole("Véase p. 45 y pág. 7.");
        whole("Frutas, p. ej. Manzanas.");
    }

    #[test]
    fn initials_and_words_after_them() {
        whole("Vino J. L. Borges.");
        // A lowercase abbreviation goes on before such a word, as names and addresses start with articles; a lowercase
        // letter does not
        whole("Vive en la av. La Marina.");
        // In a paragraph without capitals a lowercase letter starts a sentence, unless the mark closes an exclamation
        // or a question opened inside it
        assert_eq!(
            sentences("hola. como estas? bien, gracias."),
            ["hola.", "como estas?", "bien, gracias."]
        );
        whole("pero vos, ¡miserable! que sois hombre.");
        assert_eq!(
            sentences("oye ¿vienes? no se. bueno adios"),
            ["oye ¿vienes? no se.", "bueno adios"]
        );
        assert_eq!(
            sentences("Buscó avena con h. No la halló."),
            ["Buscó avena con h.", "No la halló."]
        );
        whole("Lo dijo M. De la Cruz.");
        assert_eq!(
            sentences("El rey Juan Carlos I. Su hijo reina."),
            ["El rey Juan Carlos I.", "Su hijo reina."]
        );
        assert_eq!(
            sentences("Tomo vitamina C. Es buena."),
            ["Tomo vitamina C.", "Es buena."]
        );
        // Initials stay initials before such a word, as «J. L. Es» has one more letter before it
        whole("Vino J. L. Es.");
        // A letter that starts a sentence is a label
        whole("A. El sujeto llegó.");
        whole("I. Los hechos son estos.");
        whole("General J. Las Heras llegó.");
        whole("El matemático A.M. Turing murió.");
        whole("Vino D.C. Smith ayer.");
    }

    #[test]
    fn decomposed_letters() {
        use unicode_normalization::UnicodeNormalization;
        // A letter with its combining marks is one: a decomposed «á» neither cuts a rhyme nor hides a word of
        // `line_continuations` or of `written_abbreviations`, and «é.» is a single letter
        for (text, parts) in [
            (
                "Late despacio el corazón\nY en la noche sin razón\nLas estrellas ya se irán\nY los sueños volverán.",
                ["Late despacio el corazón\nY en la noche sin razón\nLas estrellas ya se irán\nY los sueños volverán."]
                    .as_slice(),
            ),
            (
                "La palabra lleva tilde en la é. Por eso se pronuncia así.",
                &["La palabra lleva tilde en la é.", "Por eso se pronuncia así."],
            ),
            (
                "Reunidos de una parte DÑA. María López y de otra D. Juan Pérez.",
                &["Reunidos de una parte DÑA. María López y de otra D. Juan Pérez."],
            ),
            (
                "Mi pobre alma pálida\nEra un crisálida.\nLuego mariposa\nDe color de rosa.",
                [
                    "Mi pobre alma pálida\nEra un crisálida.",
                    "Luego mariposa\nDe color de rosa.",
                ]
                .as_slice(),
            ),
            (
                "—¿Es por tu marido?—preguntó\nMiguel, fingiendo.",
                &["—¿Es por tu marido?—preguntó\nMiguel, fingiendo."],
            ),
        ] {
            for form in [text.nfc().collect::<String>(), text.nfd().collect()] {
                let found: Vec<String> = sentences(&form)
                    .iter()
                    .map(|part| part.nfc().collect())
                    .collect();
                assert_eq!(found, parts);
            }
        }
    }

    #[test]
    fn rhymes_and_lists() {
        for list in [
            "Objetivos del proyecto\nMejorar los procesos\nReducir los costos\nAumentar las ventas\nRevisar las cuentas\nCapacitar a los empleados",
            "Mejorar los resultados\nReducir los costos\nRevisar los contratos\nCapacitar a los empleados\nAtender a los mercados\nFirmar los acuerdos",
            "Contactar a los clientes\nEvaluar a los estudiantes\nReunir a los docentes\nRevisar los planes\nActualizar los manuales\nCerrar las reuniones",
            "Los niños cantan\nLas niñas bailan\nLos padres saltan\nLas madres hablan\nLos perros cazan\nLos gatos trepan",
        ] {
            assert_eq!(sentences(list).len(), 6, "{list}");
        }
        whole(
            "Cultivo una rosa blanca\nEn junio como enero\nPara el amigo sincero\nQue me da su mano franca.",
        );
        whole(
            "Amor que vino del mar\nY se fue con la marea\nQuiso mi pecho cantar\nLa pena que me rodea.",
        );
    }

    #[test]
    fn found_in_review() {
        each(&[
            &["El brote de SRAS.", "La OMS avisó."],
            &["Se me cayó el cel.", "Luego fui a comprar otro."],
            &["Hola, doc.", "Necesito ayuda."],
            &["Cel. 55 1234 5678.", "Luego vino."],
            &["Cel. (55) 1234 5678."],
            &["Pérez y cols. (2010) encontraron que no."],
            &["La Cía. Telefónica Nacional de España vino."],
            &["Pérez y Cía. Vende coches."],
            &["Véase pp. 5 y ff.", "Luego vino."],
            &[
                "Muchas gracias.",
                "(Aplausos).- Tiene la palabra el diputado.",
            ],
            &["¡Viva!", "(Aplausos).- Gracias a todos."],
            &["MADRID, 3 may. (EFE).- El Gobierno aprobó."],
            &["MADRID, 12 ene. (EFE).— El Gobierno aprobó."],
            &["EXPONEN: I. La empresa vende.", "II. El banco compra."],
            &["Hechos: I. El demandante vino.", "II. La demandada no."],
            &["Responda: A.", "El perro B.", "La gata."],
            &["Categoría: V.", "El equipo ganó."],
            &["Dijo «Hola».—", "Volvió."],
            &["Fue ayer (sí).—", "Volvió."],
            &["JUAN.— Hola."],
            &["XVII. Uno.", "XVIII. Dos.", "XIX. Tres."],
        ]);
        assert_eq!(
            sentences("Hola a todos,\n1. Primero esto\n2. Luego aquello\nGracias\nJuan"),
            [
                "Hola a todos,",
                "1. Primero esto",
                "2. Luego aquello",
                "Gracias",
                "Juan"
            ]
        );
        assert_eq!(
            sentences("Hola,\n1.2 Métodos\nTexto\nOtra línea"),
            ["Hola,\n1.2 Métodos", "Texto", "Otra línea"]
        );
    }

    #[test]
    fn signed_numbers() {
        assert_eq!(sentences("Compra:\n-2 kilos"), ["Compra:", "-2 kilos"]);
        assert_eq!(
            sentences("Hace frío. -5 grados."),
            ["Hace frío.", "-5 grados."]
        );
        whole("Hace frío, -5 grados.");
    }

    #[test]
    fn quotes_before_inverted_marks() {
        assert_eq!(
            sentences("Se fue. \"¿por qué?\""),
            ["Se fue.", "\"¿por qué?\""]
        );
        assert_eq!(
            sentences("Se fue. (\"¡sigan!\")"),
            ["Se fue.", "(\"¡sigan!\")"]
        );
        assert_eq!(
            sentences("Mide 5 cm. \"¿Qué?\""),
            ["Mide 5 cm.", "\"¿Qué?\""]
        );
        whole("Mide 5 cm. \"¿qué?\"");
        whole("Bueno... \"¿qué dices?\"");
        whole("Bueno.... ¿qué dices?");
        whole("Bueno… ¿qué dices?");
    }

    #[test]
    fn dashes_after_other_marks() {
        assert_eq!(sentences("¿Vienes?- Sí, voy."), ["¿Vienes?", "- Sí, voy."]);
        whole("Artículo 1.- Objeto de la ley.");
    }

    #[test]
    fn abbreviations_after_numbers_that_go_on() {
        whole("Vive en la calle 15 esq. Centro.");
        whole("Es la 3.ª ed. Madrid.");
        whole("C/ Mayor 5, 3.º dcha. Madrid.");
        whole("C/ Mayor 5, 2.º izqda. Barcelona.");
        whole("A las 5 sta. María.");
        assert_eq!(
            sentences("Lo dijo Pérez et al. Luego vino."),
            ["Lo dijo Pérez et al.", "Luego vino."]
        );
        for end in ["ss", "sig", "sigs", "sgte", "sgtes"] {
            let reference = format!("Véase pág. 15 y {end}.");
            assert_eq!(
                sentences(&format!("{reference} Los resultados fueron buenos.")),
                [reference.as_str(), "Los resultados fueron buenos."]
            );
        }
        whole("Véanse los arts. 5 y ss. de la ley.");
        whole("Véase pág. 15 y ss., donde se dice.");
    }

    #[test]
    fn words_in_capitals() {
        whole("EL SR. GARCÍA VINO.");
        whole("ART. 5 DE LA LEY.");
        whole("Fue en EE. UU. y luego.");
        assert_eq!(
            sentences("Es del PP. Luego vino."),
            ["Es del PP.", "Luego vino."]
        );
        assert_eq!(
            sentences("Es del PP. Y ERC perdió."),
            ["Es del PP.", "Y ERC perdió."]
        );
        whole("EL SR. Y LA SRA. GARCÍA VINIERON.");
        whole("VINO EL SR. A CASA.");
        assert_eq!(
            sentences("Es del PP. Y luego vino."),
            ["Es del PP.", "Y luego vino."]
        );
        whole("DR. Juan Pérez llegó.");
        whole("Vive en la Col. Roma.");
        whole("Vid. García, 2010.");
        whole("Calle Hidalgo 15 col. Centro.");
        whole("En la col. Americana hubo heridos.");
        whole("La Ley No. 45 rige.");
        whole("Los decretos Nos. 5 y 6 rigen.");
        assert_eq!(
            sentences("Dijo que no. Se fue."),
            ["Dijo que no.", "Se fue."]
        );
    }
}

#[cfg(all(test, feature = "en"))]
mod english {
    use crate::Segmenter;

    fn sentences(text: &str) -> Vec<&str> {
        Segmenter::new("en")
            .unwrap()
            .sentenize(text)
            .iter()
            .map(|span| span.slice(text))
            .collect()
    }

    fn each(texts: &[&[&str]]) {
        for parts in texts {
            assert_eq!(sentences(&parts.join(" ")), *parts);
        }
    }

    #[test]
    fn abbreviations() {
        each(&[
            &["Mr. Smith met Dr. Jones at 10 a.m. on Sat. the 26th."],
            &["He works for Acme Inc.", "The company is big."],
            &["This is Martin Luther King Jr.", "He changed history."],
            &[
                "The U.S. Army left.",
                "It went to the U.S.",
                "The President spoke.",
            ],
            &["They sold apples, pears, etc.", "Then they left."],
        ]);
    }

    #[test]
    fn messages_and_lists() {
        each(&[
            &["Kay Mann 04/26/2001 07:17 AM", "Will you be there?"],
            &["Kay Mann 04/26/2001 07:17 AM", "have you heard?"],
            &["The meeting is at 10:00 AM Monday."],
            &["We agreed.", "3. I expect one contract.", "4. Call me."],
            &["He was born in 1805. [6]", "He died in 1880. [7]"],
            &["He was batting .265 with 11 homers."],
        ]);
    }

    #[test]
    fn lowercase_starts() {
        each(&[
            &["Some help would be great.", "thank you :)"],
            &["\"No!\" she said."],
            &["Is it (maybe?) the end?"],
            &["Yahoo! reported profits."],
            &[
                "It was very fragile!",
                "(like VERY not in a good way) Is there any way to fix it?",
            ],
            &["We live on Main St. (near the park) now."],
        ]);
    }
}
