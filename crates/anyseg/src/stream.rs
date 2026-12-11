//! Segmentation of a text read in pieces, which gives the sentences of the whole text

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read};

use crate::layout::{self, is_separator};
use crate::sentences::{Around, KnownLine, LINE_WINDOW, LOOKAHEAD};
use crate::{Document, Segmenter};

/// The size of the buffer of the input: complete paragraphs go out in pieces of about this size, and before a read
/// that may wait for input
#[cfg(not(test))]
pub(crate) const BUFFER: usize = 1 << 16;
#[cfg(test)]
pub(crate) const BUFFER: usize = 1 << 9;

/// The length at which a text without blank lines goes out in pieces of whole sentences, no piece segmented longer than
/// 4 * PARAGRAPH, and a longer line is cut at a space, so that the memory does not grow with the input. The allocator of
/// macOS does not give back blocks of more than 4 MiB, which the tokens of larger pieces reach, at two bytes a token
#[cfg(not(test))]
pub(crate) const PARAGRAPH: usize = 1 << 18;
#[cfg(test)]
pub(crate) const PARAGRAPH: usize = 1 << 12;

/// A document of a piece of a text read in pieces: complete paragraphs, or the sentences of a paragraph without
/// blank lines that is longer than 256 KiB
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Piece {
    /// The document of the piece
    pub document: Document,
    /// The offset of the text of the document in the input, in bytes; a byte order mark at the start counts, though
    /// no document holds it
    pub start: usize,
    /// The first paragraph of the document goes on with the last one of the piece before it; its first line has no
    /// [`break_before`](crate::Line::break_before), as the first line of a paragraph
    pub continued: bool,
    /// The last paragraph of the document goes on in the next piece, cut by the length of the piece between sentences or,
    /// in a sentence longer than 256 KiB, at a line break, a space or a character: the document ends with the space
    /// after the cut, which [`ConlluWriter::cut_paragraph`](crate::ConlluWriter::cut_paragraph) writes
    pub cut: bool,
    /// The same offset in characters
    #[doc(hidden)]
    pub char_start: usize,
}

/// A piece as the cutter gives it: the document of the text segmented, of which the piece is the first sentences and
/// the first bytes. The writer of the command takes the sentences from the document itself, where the space after
/// the last of them is known
pub(crate) struct Cut {
    pub(crate) document: Document,
    pub(crate) sentences: usize,
    keep: usize,
    start: usize,
    char_start: usize,
    pub(crate) continued: bool,
    pub(crate) cut: bool,
}

impl Cut {
    fn piece(self) -> Piece {
        let document = if self.sentences == self.document.sentence_count()
            && self.keep == self.document.text().len()
        {
            self.document
        } else {
            self.document.truncated(self.sentences, self.keep)
        };
        Piece {
            document,
            start: self.start,
            continued: self.continued,
            cut: self.cut,
            char_start: self.char_start,
        }
    }
}

/// Cuts the lines of a text into pieces that are segmented as in the whole text
#[derive(Default)]
pub(crate) struct Cutter {
    /// The text read and not yet segmented
    text: String,
    /// The length of the text up to its last blank line: the paragraphs before it are complete
    ready: usize,
    /// The next piece goes on with a paragraph cut by its length
    continued: bool,
    /// The line read so far is blank: a long line comes in pieces
    blank: bool,
    /// The offset of the text in the input, in bytes and in characters
    start: usize,
    char_start: usize,
    /// Pieces of long lines of separators left out of the text: their position in it, bytes and characters
    dropped: Vec<(usize, usize, usize)>,
    /// The separators that the last cut sentence took with it: with what is read next they may end its paragraph
    after_cut: String,
    /// The text reached its limit at the end of a line: the length of the text then, and the lines read since. The text
    /// is cut when LINE_WINDOW more lines have come, so that the sentences before that length are read with the lines
    /// around them, unless a blank line or the end of the input ends the paragraph first
    ahead: Option<(usize, usize)>,
    /// The length of the text that the last cut kept
    kept: usize,
    /// The lines of the paragraph that the pieces cut so far hold: up to 2 * LINE_WINDOW of them, since a window at the
    /// end of a paragraph reaches that far back, the start of the line where the text begins, and the number of lines
    /// of the paragraph read
    before: Vec<KnownLine>,
    prefix: String,
    paragraph_lines: usize,
    /// The round brackets that the tokens of the paragraph in the pieces cut so far opened and did not close, which the
    /// tokenizer of the text that goes on with it counts on
    open: usize,
    /// The pieces cut and not yet taken
    pub(crate) pieces: VecDeque<Cut>,
}

impl Cutter {
    /// Text at the start of the input that is not read: a byte order mark
    pub(crate) fn skip(&mut self, text: &str) {
        self.start += text.len();
        self.char_start += text.chars().count();
    }

    /// Adds a line with its line break, or a piece of a line longer than PARAGRAPH, `first` if it starts the line
    /// and `ended` if it ends it; complete paragraphs go out as pieces of about BUFFER
    pub(crate) fn line(
        &mut self,
        segment: &dyn Fn(String, Around<'_>) -> Document,
        line: &str,
        first: bool,
        ended: bool,
    ) {
        self.blank = (first || self.blank) && blank(line);
        if !self.blank {
            let mut line = line;
            if first {
                self.paragraph_lines += 1;
                if let Some((limit, lines)) = self.ahead {
                    let long = self.paragraph_lines > 2 * LINE_WINDOW + 1;
                    // Enough lines after the length, or too much text to wait for them
                    if (lines >= LINE_WINDOW && long) || self.text.len() >= 4 * PARAGRAPH {
                        let indent = line.len() - line.trim_start().len();
                        self.text.push_str(&line[..indent]);
                        self.cut_long(segment, Some(limit));
                        line = &line[indent..];
                    } else {
                        self.ahead = Some((limit, lines + 1));
                    }
                }
            }
            self.text.push_str(line);
            if !ended {
                self.cut_long(segment, None);
            } else if self.ahead.is_none() && self.text.len() >= self.limit() {
                self.ahead = Some((self.text.len(), 0));
            }
        } else if ended || closes_paragraph(&format!("\n{line}")) {
            // A blank line ends the paragraphs before it, and so does a piece of a long line of separators that holds
            // the end of a paragraph
            self.ahead = None;
            if blank(&self.text) {
                self.continued = false;
            }
            if self.text.is_empty() {
                self.skip(line);
            } else {
                self.text.push_str(line);
                self.ready = self.text.len();
            }
            // The rest of a cut paragraph goes out with the lines of the paragraph before it, which the next one has not
            if self.ready >= BUFFER || (self.continued && self.ready > 0) {
                self.cut_ready(segment);
            } else if !self.continued {
                self.end_paragraph();
            }
        } else if self.text.is_empty() {
            self.skip(line);
        } else {
            self.dropped
                .push((self.text.len(), line.len(), line.chars().count()));
        }
    }

    /// The text up to its last blank line, whose paragraphs are complete
    pub(crate) fn cut_ready(&mut self, segment: &dyn Fn(String, Around<'_>) -> Document) {
        if self.ready == 0 {
            return;
        }
        let rest = self.text.split_off(self.ready);
        let ready = std::mem::replace(&mut self.text, rest);
        self.ready = 0;
        self.kept = 0;
        let document = segment(ready, self.around(&[]));
        let (count, length) = (document.sentence_count(), document.text().len());
        self.emit(document, count, length, false);
        self.continued = false;
        self.end_paragraph();
    }

    /// The length at which the text waits for LINE_WINDOW more lines to be cut: PARAGRAPH after the text the last cut
    /// kept, or less, so that as much text again after it fits in 4 * PARAGRAPH
    fn limit(&self) -> usize {
        (self.kept + PARAGRAPH).min((3 * PARAGRAPH).saturating_sub(self.kept))
    }

    /// The lines of the paragraph around the text: before it if the text goes on with it, and `after`
    fn around<'a>(&'a self, after: &'a [&'a str]) -> Around<'a> {
        let (before, prefix, open): (&[KnownLine], &str, usize) = if self.continued {
            (&self.before, &self.prefix, self.open)
        } else {
            (&[], "", 0)
        };
        Around {
            before,
            prefix,
            after,
            long: self.paragraph_lines > 2 * LINE_WINDOW + 1,
            open,
        }
    }

    /// The paragraph ended: the next one knows no lines before it
    fn end_paragraph(&mut self) {
        self.before.clear();
        self.prefix.clear();
        self.paragraph_lines = 0;
        self.open = 0;
    }

    /// Adds the lines of the paragraph that a document takes up to `keep` to the lines before the text, and keeps the
    /// start of the line where the next text begins and the round brackets open there
    fn remember(&mut self, document: &Document, keep: usize) {
        let (text, lines) = (document.text(), document.lines());
        // The tokenizer opens a bracket at a token «(» and closes one at a token «)»; the first paragraph of the document
        // goes on with the brackets of the text before it
        let tokens = document.tokens();
        if let Some(paragraph) = (0..document.paragraph_count())
            .rev()
            .find(|&paragraph| tokens[document.paragraph(paragraph).tokens.start].start < keep)
        {
            if paragraph > 0 || !self.continued {
                self.open = 0;
            }
            let end = tokens.partition_point(|token| token.start < keep);
            for token in &tokens[document.paragraph(paragraph).tokens.start..end] {
                match token.slice(text) {
                    "(" => self.open += 1,
                    ")" => self.open = self.open.saturating_sub(1),
                    _ => {}
                }
            }
        }
        // The lines that start before the next text: the last goes on in it unless a line break ends it before
        let count = lines.partition_point(|line| line.span.start < keep);
        let partial = count > 0 && {
            let end = lines[count - 1].span.end;
            end >= keep || !text[end..keep].contains(LINE_BREAKS)
        };
        let full = count - usize::from(partial);
        // A paragraph that starts inside the document, after U+2029, has no lines before it; of more lines, the last
        // 2 * LINE_WINDOW full ones are kept
        let start = lines[..count]
            .iter()
            .rposition(|line| line.break_before.is_none())
            .unwrap_or(0)
            .max(count.saturating_sub(2 * LINE_WINDOW + 1));
        if start > 0 {
            self.before.clear();
            self.prefix.clear();
        }
        let mut prefix = std::mem::take(&mut self.prefix);
        for (index, line) in lines[start..count].iter().enumerate() {
            let taken = start + index < full;
            let piece = &text[line.span.start..if taken { line.span.end } else { keep }];
            // The first line goes on with the start of the line that the pieces before it hold
            let line = if index == 0 {
                std::mem::take(&mut prefix) + piece
            } else {
                piece.to_owned()
            };
            if taken {
                self.before.push(KnownLine::new(&line));
            } else {
                prefix = line;
            }
        }
        let excess = self.before.len().saturating_sub(2 * LINE_WINDOW);
        self.before.drain(..excess);
        // A line longer than PARAGRAPH is known by its start
        let mut end = prefix.len().min(PARAGRAPH);
        while !prefix.is_char_boundary(end) {
            end -= 1;
        }
        prefix.truncate(end);
        self.prefix = prefix;
    }

    /// The rest of the text, at the end of the input
    pub(crate) fn finish(&mut self, segment: &dyn Fn(String, Around<'_>) -> Document) {
        self.ahead = None;
        self.ready = self.text.len();
        self.cut_ready(segment);
    }

    /// A text without a blank line that reached its limit, or a piece of a line longer than PARAGRAPH (no `limit`): the
    /// sentences that end far enough before the limit, or all but the last one, go out, and the rest stays at the
    /// start of the text, where the next piece continues its paragraph. One sentence up to the limit or the end goes
    /// out whole with the separators after it, as a cut sentence: a blank line read next ends the paragraph by itself
    fn cut_long(&mut self, segment: &dyn Fn(String, Around<'_>) -> Document, limit: Option<usize>) {
        self.ahead = None;
        let mut text = std::mem::take(&mut self.text);
        // The text after the limit is not segmented: its lines are read around the text before it, and the indent of
        // the first one is the space after a sentence cut there
        let after_limit = limit.map_or_else(String::new, |limit| {
            let indent = text[limit..].len() - text[limit..].trim_start().len();
            text.split_off(limit + indent)
        });
        let after = lines_after(&text, &after_limit);
        let document = segment(text, self.around(&after));
        let count = document.sentence_count();
        // Before a limit, the sentences that end far enough from it to be read as in the whole text; the rest goes on
        let ended = limit.map_or(count, |_| {
            let tokens = document.tokens().len();
            (0..count)
                .take_while(|&sentence| {
                    document.sentence(sentence).tokens.end + LOOKAHEAD <= tokens
                })
                .count()
        });
        let (written, keep) = match count {
            0 => (0, document.text().len()),
            1 => (1, document.text().len()),
            _ => {
                let written = ended.clamp(1, count - 1);
                (written, document.sentence(written).span.start)
            }
        };
        // The last sentence may itself start a paragraph (after U+2029), and the separators dropped may end one
        let continued = match count {
            0 => self.continued && !closes_paragraph(document.text()),
            1 => !closes_paragraph(&document.text()[document.sentence(0).span.end..]),
            _ => {
                let paragraph = (0..document.paragraph_count())
                    .rev()
                    .find(|&paragraph| document.paragraph(paragraph).sentences.start <= written)
                    .unwrap_or(0);
                document.paragraph(paragraph).sentences.start < written
            }
        };
        let rest = document.text()[keep..].to_owned() + &after_limit;
        let after_cut = match count {
            1 => document.text()[document.sentence(0).span.end..].to_owned(),
            _ => String::new(),
        };
        if continued {
            self.remember(&document, keep);
        } else {
            self.end_paragraph();
        }
        self.emit(document, written, keep, continued);
        self.after_cut = after_cut;
        self.continued = continued;
        self.text = rest;
        self.kept = self.text.len();
        self.ready = 0;
    }

    /// The piece of the first `sentences` of a document of the text, whose first `keep` bytes it takes; `cut` - its last
    /// paragraph goes on in the next piece
    fn emit(&mut self, document: Document, sentences: usize, keep: usize, cut: bool) {
        let (start, char_start) = (self.start, self.char_start);
        self.char_start += document.text()[..keep].chars().count();
        self.start += keep;
        self.dropped.retain_mut(|(position, bytes, chars)| {
            if *position <= keep {
                self.start += *bytes;
                self.char_start += *chars;
                return false;
            }
            *position -= keep;
            true
        });
        if sentences == 0 {
            return;
        }
        // What the last piece kept and what was read since may end the paragraph before the first token
        let lead = document
            .tokens()
            .first()
            .map_or("", |token| &document.text()[..token.start]);
        let lead = std::mem::take(&mut self.after_cut) + lead;
        let continued = std::mem::take(&mut self.continued) && !closes_paragraph(&lead);
        self.pieces.push_back(Cut {
            document,
            sentences,
            keep,
            start,
            char_start,
            continued,
            cut,
        });
    }
}

/// The characters that end a line
const LINE_BREAKS: [char; 7] = [
    '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
];

/// The lines of the paragraph that goes on after a text cut at a line break: none if the text ends its paragraph
fn lines_after<'a>(text: &str, after: &'a str) -> Vec<&'a str> {
    if after.is_empty() || closes_paragraph(&text[text.trim_end_matches(is_separator).len()..]) {
        return Vec::new();
    }
    let after = &after[..after.find('\u{2029}').unwrap_or(after.len())];
    layout::paragraphs(after)
        .first()
        .map_or_else(Vec::new, |lines| {
            lines.iter().map(|line| line.slice(after)).collect()
        })
}

/// A text of nothing but separators
pub(crate) fn blank(text: &str) -> bool {
    text.chars().all(is_separator)
}

/// The separators after a sentence hold the end of its paragraph: U+2029 or a blank line
pub(crate) fn closes_paragraph(separators: &str) -> bool {
    layout::paragraphs(&format!("x{separators}x")).len() > 1
}

/// Reads a line of the input with its line break (LF, CR or CRLF) into `bytes`, or a piece of a line longer than
/// PARAGRAPH, which ends after a space or else at a character, and keeps the rest of it in `carry`; `true` - the
/// line ended, `None` - the input did. Before a read that may wait for input (an empty buffer) `wait` runs. After the
/// end of the input (`end`) nothing is read: in a terminal a line without a line break ends with one Ctrl+D
pub(crate) fn read_line<R: Read, E: From<io::Error>>(
    reader: &mut BufReader<R>,
    bytes: &mut Vec<u8>,
    carry: &mut Vec<u8>,
    end: &mut bool,
    mut wait: impl FnMut() -> Result<(), E>,
) -> Result<Option<bool>, E> {
    bytes.append(carry);
    // A CR ended the buffer: the line feed of CRLF may begin the next one
    let mut after_cr = false;
    while !*end {
        if bytes.len() >= PARAGRAPH && !after_cr {
            let cut = bytes
                .iter()
                .rposition(|&byte| byte == b' ' || byte == b'\t')
                .map(|at| at + 1)
                .or_else(|| (1..bytes.len()).rev().find(|&at| bytes[at] & 0xC0 != 0x80))
                .unwrap_or(bytes.len());
            *carry = bytes.split_off(cut);
            return Ok(Some(false));
        }
        if reader.buffer().is_empty() {
            wait()?;
        }
        let available = match reader.fill_buf() {
            Ok(available) => available,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.into()),
        };
        if available.is_empty() {
            *end = true;
            break;
        }
        if after_cr {
            if available[0] == b'\n' {
                bytes.push(b'\n');
                reader.consume(1);
            }
            break;
        }
        // No further than PARAGRAPH: the pieces of a long line do not depend on the size of the reads
        let room = available.len().min(PARAGRAPH - bytes.len());
        let (length, done) = match available[..room]
            .iter()
            .position(|&byte| byte == b'\n' || byte == b'\r')
        {
            Some(at) if available[at] == b'\r' => match available.get(at + 1) {
                Some(b'\n') => (at + 2, true),
                Some(_) => (at + 1, true),
                None => {
                    after_cr = true;
                    (at + 1, false)
                }
            },
            Some(at) => (at + 1, true),
            None => (room, false),
        };
        bytes.extend_from_slice(&available[..length]);
        reader.consume(length);
        if done {
            break;
        }
    }
    Ok((!bytes.is_empty()).then_some(true))
}

/// The pieces of a text read from a reader, in order: see [`Segmenter::stream`]
pub struct Stream<S, R> {
    segmenter: S,
    reader: BufReader<R>,
    cutter: Cutter,
    bytes: Vec<u8>,
    carry: Vec<u8>,
    /// The input ended
    end: bool,
    /// The reading ended, at the end of the input or at an error
    done: bool,
    /// The error that ended it, given after the pieces before it
    error: Option<io::Error>,
    /// The number of the current line, from 1, and whether the next read starts a line
    number: usize,
    starts: bool,
}

impl<S: AsRef<Segmenter>, R: Read> Stream<S, R> {
    /// The pieces of the text of a reader in UTF-8, segmented by a segmenter that the stream owns or borrows
    pub fn new(segmenter: S, reader: R) -> Self {
        Stream {
            segmenter,
            reader: BufReader::with_capacity(BUFFER, reader),
            cutter: Cutter::default(),
            bytes: Vec::new(),
            carry: Vec::new(),
            end: false,
            done: false,
            error: None,
            number: 0,
            starts: true,
        }
    }

    /// Reads the next line into the cutter; `false` at the end of the input
    fn read(&mut self) -> io::Result<bool> {
        let segmenter = self.segmenter.as_ref();
        let segment = |text: String, around: Around<'_>| segmenter.segment_around(text, around);
        let cutter = &mut self.cutter;
        self.bytes.clear();
        let Some(ended) = read_line(
            &mut self.reader,
            &mut self.bytes,
            &mut self.carry,
            &mut self.end,
            || {
                cutter.cut_ready(&segment);
                Ok::<(), io::Error>(())
            },
        )?
        else {
            cutter.finish(&segment);
            return Ok(false);
        };
        let first = std::mem::replace(&mut self.starts, ended);
        self.number += usize::from(first);
        let Ok(line) = std::str::from_utf8(&self.bytes) else {
            // The complete paragraphs before the line go out before the error
            cutter.cut_ready(&segment);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("line {}: not UTF-8", self.number),
            ));
        };
        let line = match line.strip_prefix('\u{feff}') {
            Some(rest) if self.number == 1 && first => {
                cutter.skip("\u{feff}");
                rest
            }
            _ => line,
        };
        cutter.line(&segment, line, first, ended);
        Ok(true)
    }
}

impl<S: AsRef<Segmenter>, R: Read> Iterator for Stream<S, R> {
    type Item = io::Result<Piece>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(cut) = self.cutter.pieces.pop_front() {
                return Some(Ok(cut.piece()));
            }
            if self.done {
                return self.error.take().map(Err);
            }
            // The next read may wait for input: the complete paragraphs go out first
            if self.reader.buffer().is_empty() && !self.end {
                let segmenter = self.segmenter.as_ref();
                self.cutter.cut_ready(&|text: String, around: Around<'_>| {
                    segmenter.segment_around(text, around)
                });
                if !self.cutter.pieces.is_empty() {
                    continue;
                }
            }
            match self.read() {
                Ok(true) => {}
                Ok(false) => self.done = true,
                Err(err) => {
                    self.done = true;
                    self.error = Some(err);
                }
            }
        }
    }
}

#[cfg(all(test, feature = "ru", feature = "es"))]
mod tests {
    use super::*;
    use crate::Span;

    /// The pieces of a text give the tokens, words, sentences and paragraphs of the whole text, at their offsets
    fn same_as_whole(language: &str, text: &str) -> Vec<Piece> {
        same_tokens(language, text, true)
    }

    /// The same, or only the tokens and words if a sentence of the text is longer than PARAGRAPH, which is cut
    fn same_tokens(language: &str, text: &str, sentences_too: bool) -> Vec<Piece> {
        let segmenter = Segmenter::new(language).unwrap();
        let whole = segmenter.segment(text);
        let pieces: Vec<Piece> = segmenter
            .stream(text.as_bytes())
            .collect::<io::Result<_>>()
            .unwrap();
        let (mut tokens, mut sentences, mut words, mut paragraphs) = (vec![], vec![], vec![], 0);
        let shifted = |span: Span, start: usize| (span.start + start, span.end + start);
        for piece in &pieces {
            let doc = &piece.document;
            assert_eq!(
                &text[piece.start..piece.start + doc.text().len()],
                doc.text()
            );
            assert_eq!(text[..piece.start].chars().count(), piece.char_start);
            tokens.extend(doc.tokens().iter().map(|&span| shifted(span, piece.start)));
            sentences.extend(
                (0..doc.sentence_count())
                    .map(|index| shifted(doc.sentence(index).span, piece.start)),
            );
            words.extend((0..doc.word_count()).map(|word| doc.form(word).to_owned()));
            paragraphs += doc.paragraph_count() - usize::from(piece.continued);
        }
        let expected = |doc: &Document| {
            (
                doc.tokens()
                    .iter()
                    .map(|&span| shifted(span, 0))
                    .collect::<Vec<_>>(),
                (0..doc.sentence_count())
                    .map(|index| shifted(doc.sentence(index).span, 0))
                    .collect::<Vec<_>>(),
                (0..doc.word_count())
                    .map(|word| doc.form(word).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        let (whole_tokens, whole_sentences, whole_words) = expected(&whole);
        let first = |a: &[(usize, usize)], b: &[(usize, usize)]| {
            a.iter()
                .zip(b)
                .position(|(x, y)| x != y)
                .map(|at| (at, a[at], b[at]))
        };
        assert_eq!(
            (tokens.len(), first(&tokens, &whole_tokens)),
            (whole_tokens.len(), None),
            "tokens of {text:.60?}"
        );
        assert!(words == whole_words, "words of {text:.60?}");
        if sentences_too {
            assert_eq!(
                (sentences.len(), first(&sentences, &whole_sentences)),
                (whole_sentences.len(), None),
                "sentences of {text:.60?}"
            );
            assert_eq!(paragraphs, whole.paragraph_count());
        }
        pieces
    }

    #[test]
    fn pieces_are_the_whole_text() {
        let paragraphs = "Кот спит. Ёж идёт.\n\nУтро «настало».\r\n\r\n".repeat(200);
        let pieces = same_as_whole("ru", &paragraphs);
        assert!(pieces.len() > 5 && pieces.iter().all(|piece| !piece.continued));
        same_as_whole("ru", &format!("\u{feff}\n\n  {paragraphs}"));
        same_as_whole(
            "es",
            &"Vengo del mar. Quiero decírselo.\n\nAl fin.\n".repeat(300),
        );
        // A paragraph without blank lines goes out in pieces of whole sentences that continue it
        let long = "Мама мыла раму. Папа читал.\n".repeat(PARAGRAPH / 10);
        let pieces = same_as_whole("ru", &long);
        assert!(pieces.len() > 2 && pieces[1..].iter().all(|piece| piece.continued));
        // And so does a line longer than PARAGRAPH; one sentence longer than it is cut
        same_as_whole("ru", &"Мама мыла раму. ".repeat(PARAGRAPH / 4));
        let pieces = same_tokens("ru", &"мама мыла раму. ".repeat(PARAGRAPH / 4), false);
        assert!(pieces.len() > 1 && pieces[1..].iter().all(|piece| piece.continued));
        same_as_whole("ru", "");
        same_as_whole("ru", " \n\n ");
    }

    #[test]
    fn long_paragraphs_read_with_the_lines_around_a_cut() {
        // Headings stand apart where no line around goes on with a lowercase letter, and go on around such a line:
        // the pieces of a paragraph of many lines read the lines around their cuts as the whole text does
        let mut text = String::new();
        for chapter in 0..1500 {
            text.push_str(&format!("Глава {chapter}\nТекст главы идет тут.\n"));
            if chapter % 150 == 0 {
                text.push_str("Строка кончается\nи продолжается.\n");
            }
        }
        let pieces = same_as_whole("ru", &text);
        assert!(pieces.len() > 5 && pieces[1..].iter().all(|piece| piece.continued));
        // Lines of many tokens: the lines after a cut, which go out with the next piece, tell the wrapped text before it
        let mut text = String::new();
        for chapter in 0..400 {
            text.push_str(&format!(
                "Глава {chapter}\nТекст идет тут, и он идет дальше. И еще дальше, и снова. И опять, и потом еще.\n"
            ));
            if chapter % 30 == 29 {
                text.push_str("Строка кончается\nи продолжается.\n");
            }
        }
        same_as_whole("ru", &text);
        // A paragraph separator ends the lines around: the wrapped lines before it do not make the headings typeset
        let wrapped: String = (1..350)
            .map(|line| match line % 50 {
                0 => "Строка кончается\nи продолжается.\n",
                _ => "Текст идет тут.\n",
            })
            .collect();
        let headings: String = (0..300)
            .map(|chapter| format!("Глава {chapter}\nТекст главы идет тут.\n"))
            .collect();
        same_as_whole("ru", &format!("{}\u{2029}{headings}", wrapped.trim_end()));
        // A window at the end of a paragraph reaches 2 * LINE_WINDOW lines back, past the cut before it
        let headings: String = (0..230)
            .map(|chapter| match chapter {
                130 => format!(
                    "Глава {chapter}\nТекст главы идет тут.\nСтрока кончается\nи продолжается.\n"
                ),
                _ => format!("Глава {chapter}\nТекст главы идет тут.\n"),
            })
            .collect();
        same_as_whole(
            "ru",
            &format!(
                "{}\u{2029}{}",
                headings.trim_end(),
                "Текст идет тут.\n".repeat(300)
            ),
        );
        // Lines that rhyme around a line longer than PARAGRAPH
        let long = "Слова идут. ".repeat(PARAGRAPH / 10);
        same_as_whole(
            "ru",
            &format!("Мы шли домой\n{long}Конец\nСтоял зимой\nУшел вперед\n"),
        );
    }

    #[test]
    fn brackets_opened_before_a_cut() {
        // A bracket opened far before closes one bracket of a run after the cut, and the rest of the run is a smile, as in
        // the whole text
        let text = format!(
            "Вот (скобка без пары.\n{}Режет правду)))) Лидер подал иск.\n",
            "Мама мыла раму.\n".repeat(PARAGRAPH / 4)
        );
        assert!(same_as_whole("ru", &text).len() > 2);
        // And a run of brackets past a line longer than PARAGRAPH
        let long = format!("(Скобка {}", "слово ".repeat(PARAGRAPH / 3));
        same_tokens("ru", &format!("{long}конец)))) Лидер подал иск.\n"), false);
    }

    #[test]
    fn sentences_before_a_cut_read_the_tokens_after_it() {
        // The first item of a series stays with its text when the next item follows its final mark, past the cut
        let block = format!(
            "EXPONEN: I. La empresa{}\nfin. II. Otra cosa.\n",
            "\ny la casa, y la casa, y la casa,".repeat(12)
        );
        same_as_whole("es", &block.repeat(20));
    }

    #[test]
    fn complete_paragraphs_before_a_line_not_utf8() {
        let segmenter = Segmenter::new("ru").unwrap();
        let mut input = "Кот спит.\n\nЁж идёт.\n\n".repeat(3).into_bytes();
        let good = input.len();
        input.extend_from_slice(b"\xff\n\nTail.\n");
        let items: Vec<io::Result<Piece>> = segmenter.stream(&input[..]).collect();
        let given: usize = items
            .iter()
            .filter_map(|item| item.as_ref().ok())
            .map(|piece| piece.document.text().len())
            .sum();
        assert_eq!(given, good);
        assert!(items.last().is_some_and(Result::is_err));
    }

    #[test]
    fn not_utf8() {
        let segmenter = Segmenter::new("ru").unwrap();
        let mut stream = segmenter.stream(&b"\xd0\x81\xd0\xb6.\n\xff\n"[..]);
        let error = stream.next().unwrap().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "line 2: not UTF-8");
        assert!(stream.next().is_none());
    }

    /// Gives one chunk per read and counts the reads
    struct Chunks(Vec<&'static [u8]>, std::rc::Rc<std::cell::Cell<usize>>);

    impl Read for Chunks {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.1.set(self.1.get() + 1);
            if self.0.is_empty() {
                return Ok(0);
            }
            let chunk = self.0.remove(0);
            buffer[..chunk.len()].copy_from_slice(chunk);
            Ok(chunk.len())
        }
    }

    #[test]
    fn complete_paragraphs_before_a_read_that_may_wait() {
        let segmenter = Segmenter::new("ru").unwrap();
        let reads = std::rc::Rc::default();
        let input = Chunks(
            vec!["Кот спит.\n\n".as_bytes(), b"\xff\n"],
            std::rc::Rc::clone(&reads),
        );
        let mut stream = segmenter.stream(input);
        let first = stream.next().unwrap().unwrap();
        assert_eq!((first.document.text(), reads.get()), ("Кот спит.\n\n", 1));
        // An error comes after the pieces before it
        assert_eq!(
            stream.next().unwrap().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(stream.next().is_none());
    }

    /// Gives at most so many bytes per read
    struct Short<'a>(&'a [u8], usize);

    impl Read for Short<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let length = self.0.len().min(self.1).min(buffer.len());
            buffer[..length].copy_from_slice(&self.0[..length]);
            self.0 = &self.0[length..];
            Ok(length)
        }
    }

    #[test]
    fn pieces_do_not_depend_on_the_size_of_reads() {
        let segmenter = Segmenter::new("es").unwrap();
        let text = "casa perro derecho gato libro mesa ".repeat(PARAGRAPH / 10);
        let texts = |reader: &mut dyn Read| -> Vec<String> {
            segmenter
                .stream(reader)
                .map(|piece| piece.unwrap().document.text().to_owned())
                .collect()
        };
        let whole = texts(&mut text.as_bytes());
        assert!(whole.len() > 2);
        for size in [1, 300, 500, 1000] {
            assert_eq!(
                texts(&mut Short(text.as_bytes(), size)),
                whole,
                "reads of {size}"
            );
        }
    }

    /// The CoNLL-U of the pieces of a text, written as the pieces tell, read back
    fn read_back(language: &str, text: &str) -> (Vec<Piece>, String) {
        let pieces: Vec<Piece> = Segmenter::new(language)
            .unwrap()
            .stream(text.as_bytes())
            .collect::<io::Result<_>>()
            .unwrap();
        let mut writer = crate::ConlluWriter::new();
        let mut conllu = String::new();
        for piece in &pieces {
            if piece.continued {
                writer.continue_paragraph();
            }
            if piece.cut {
                writer.cut_paragraph();
            }
            writer.write(
                &piece.document,
                0..piece.document.sentence_count(),
                &mut conllu,
            );
        }
        let read = crate::read_conllu(&conllu).unwrap();
        let text = read
            .iter()
            .map(Document::text)
            .collect::<Vec<_>>()
            .join("\n\n");
        (pieces, text)
    }

    #[test]
    fn cut_paragraphs_keep_the_space_after_the_cut() {
        // One sentence of many lines, a sentence per line and lines with an indent: the CoNLL-U of the pieces reads
        // back as the text, with the line breaks and indents at the cuts
        for (language, line) in [
            ("es", "casa perro derecho gato\n"),
            ("es", "Esto es una frase corta.\n"),
            ("ru", "  мама мыла раму\n"),
            ("ru", "\tМама мыла раму.\n"),
        ] {
            let text = line.repeat(10 * PARAGRAPH / line.len());
            let (pieces, read) = read_back(language, &text);
            assert!(pieces.len() > 2, "{line:?}");
            let (last, cut) = pieces.split_last().unwrap();
            assert!(!last.cut && cut.iter().all(|piece| piece.cut), "{line:?}");
            assert_eq!(read, text.trim_end(), "{line:?}");
        }
        // A paragraph that ends right after the length is reached, at the end or at a blank line, is not cut there
        let line = "casa perro derecho gato\n";
        let full = line.repeat(PARAGRAPH / line.len() + 1);
        for text in [full.clone(), format!("{full}\nOtra cosa.\n")] {
            let (pieces, read) = read_back("es", &text);
            assert!(
                !pieces[0].cut && pieces[0].document.sentence_count() == 1,
                "{text:.30?}"
            );
            assert_eq!(read, text.trim_end());
        }
    }

    #[test]
    fn owned_segmenter() {
        let stream = Stream::new(Segmenter::new("ru").unwrap(), &b"\xd0\x81\xd0\xb6.\n"[..]);
        let pieces: Vec<Piece> = stream.collect::<io::Result<_>>().unwrap();
        assert_eq!(pieces[0].document.text(), "Ёж.\n");
    }
}
