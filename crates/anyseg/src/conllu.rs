//! Reading and writing CoNLL-U

use std::borrow::Cow;
use std::error::Error;
use std::fmt;
use std::fmt::Write as _;
use std::ops::Range;

use unicode_normalization::{UnicodeNormalization, is_nfc};

use crate::Span;
use crate::document::{
    Column, Document, DocumentError, Line, LineBreak, Sentence, TooLarge, Values, Verbatim,
};
use crate::layout::{self, is_invisible, is_separator, one_line};

/// A line of CoNLL-U that cannot be read
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConlluError {
    /// The number of the line, from 1
    pub line: usize,
    /// What is wrong with it
    pub message: String,
}

impl fmt::Display for ConlluError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl Error for ConlluError {}

/// A word line, whose columns are read again when the document is made: a sentence keeps one string per word
struct Word<'a> {
    line: &'a str,
    head: Option<u32>,
    /// The number of its line
    number: usize,
}

impl<'a> Word<'a> {
    /// The form and the columns other than ID and HEAD; the line has 10 columns
    fn columns(&self) -> (&'a str, [Option<&'a str>; 7]) {
        let mut fields = self.line.split('\t').skip(1);
        let mut next = || fields.next().unwrap_or_default();
        let form = next();
        let [lemma, upos, xpos, feats] = [next(), next(), next(), next()];
        let _head = next();
        let [deprel, deps, misc] = [next(), next(), next()];
        (
            form,
            [lemma, upos, xpos, feats, deprel, deps, misc].map(field),
        )
    }
}

struct Token<'a> {
    form: &'a str,
    /// Columns 2-10 of the line of a multiword token
    multiword: Option<&'a str>,
    misc: Option<&'a str>,
    words: usize,
    /// The number of its line
    line: usize,
}

/// A sentence as its lines give it
#[derive(Default)]
struct Block<'a> {
    comments: Vec<&'a str>,
    tokens: Vec<Token<'a>>,
    words: Vec<Word<'a>>,
    empty: Vec<(usize, String)>,
    /// The number of multiword token and word lines so far
    lines: usize,
    /// The number of the first line, 0 before it
    line: usize,
}

impl Block<'_> {
    fn has_comment(&self, name: &str) -> bool {
        self.comments.iter().any(|comment| {
            comment[1..]
                .trim_start()
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        })
    }

    fn text(&self) -> Option<&str> {
        self.comments.iter().find_map(|comment| {
            let rest = comment[1..].trim_start().strip_prefix("text")?;
            let value = rest.trim_start().strip_prefix('=')?;
            Some(value.strip_prefix(' ').unwrap_or(value))
        })
    }
}

fn field(value: &str) -> Option<&str> {
    (value != "_").then_some(value)
}

fn misc_has(misc: Option<&str>, item: &str) -> bool {
    misc.is_some_and(|misc| misc.split('|').any(|value| value == item))
}

/// The value of `SpacesAfter`, if it holds only whitespace
fn spaces_after(misc: Option<&str>) -> Option<String> {
    spaces(misc, "SpacesAfter=")
}

/// The value of `SpacesAfter` or `SpacesBefore`, by its prefix, if it holds only whitespace
fn spaces(misc: Option<&str>, prefix: &str) -> Option<String> {
    let value = misc?
        .split('|')
        .find_map(|item| item.strip_prefix(prefix))?;
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some('p') => out.push('|'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out.chars().all(is_separator).then_some(out)
}

fn escape_spaces(spaces: &str) -> String {
    let mut out = String::with_capacity(spaces.len() * 2);
    for character in spaces.chars() {
        match character {
            ' ' => out.push_str("\\s"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '|' => out.push_str("\\p"),
            '\\' => out.push_str("\\\\"),
            _ => out.push(character),
        }
    }
    out
}

fn parse<'a>(
    sentence: &mut Block<'a>,
    number: usize,
    line: &'a str,
    multiword: &mut Option<(usize, usize)>,
) -> Result<(), ConlluError> {
    let error = |message: String| ConlluError {
        line: number,
        message,
    };
    let fields: Vec<&str> = line.split('\t').collect();
    if fields.len() != 10 {
        return Err(error(format!(
            "expected 10 tab-separated columns, got {}",
            fields.len()
        )));
    }
    let id = fields[0];
    if id.contains('.') {
        let empty = id.split_once('.').is_some_and(|(word, node)| {
            plain_number(word).is_some() && plain_number(node).is_some_and(|node| node > 0)
        });
        if !empty {
            return Err(error(format!("cannot read the ID {id:?}")));
        }
        sentence.empty.push((sentence.lines, line.to_owned()));
        return Ok(());
    }
    sentence.lines += 1;
    let next = sentence.words.len() + 1;
    let rest = &line[id.len() + 1..];
    if let Some((first, last)) = id.split_once('-') {
        let (Some(first), Some(last)) = (plain_number(first), plain_number(last)) else {
            return Err(error(format!("cannot read the ID {id:?}")));
        };
        if first != next || last <= first || multiword.is_some() {
            return Err(error(format!(
                "multiword token {id} does not start at word {next}"
            )));
        }
        *multiword = Some((first, last));
        sentence.tokens.push(Token {
            form: fields[1],
            multiword: Some(rest),
            misc: field(fields[9]),
            words: 0,
            line: number,
        });
        return Ok(());
    }
    if plain_number(id) != Some(next) {
        return Err(error(format!("expected word {next}, got {id:?}")));
    }
    let head = match fields[6] {
        "_" => None,
        head => Some(
            plain_number(head)
                .and_then(|head| head.try_into().ok())
                .ok_or_else(|| error(format!("cannot read the head {head:?}")))?,
        ),
    };
    sentence.words.push(Word { line, head, number });
    match *multiword {
        Some((_, last)) => {
            if let Some(token) = sentence.tokens.last_mut() {
                token.words += 1;
            }
            if next == last {
                *multiword = None;
            }
        }
        None => sentence.tokens.push(Token {
            form: fields[1],
            multiword: None,
            misc: field(fields[9]),
            words: 1,
            line: number,
        }),
    }
    Ok(())
}

/// A number as CoNLL-U writes it: digits without a sign and leading zeros
fn plain_number(text: &str) -> Option<usize> {
    let plain =
        text.bytes().all(|byte| byte.is_ascii_digit()) && (text == "0" || !text.starts_with('0'));
    plain.then(|| text.parse().ok()).flatten()
}

/// The documents of a CoNLL-U text: a `# newdoc` comment starts a document and `# newpar` a paragraph. The text
/// of a sentence is its `# text` comment or, without it, the forms of its tokens with the spaces of `SpaceAfter`
/// and `SpacesAfter`; sentences of a paragraph are joined by a space (none after `SpaceAfter=No`) and paragraphs
/// by a blank line, after which `SpacesBefore` of the first token is the indent of the paragraph. Comments, multiword
/// token lines and empty nodes are kept, so that
/// [`Document::to_conllu`] writes the text back as it was, with LF line ends. A byte
/// order mark at the start is skipped.
///
/// # Errors
///
/// [`ConlluError`] on a line that is not a comment, a blank line or a token line of 10 columns, on an ID or a head
/// that cannot be read, on a head past the words of its sentence, on IDs out of order, on a multiword token without
/// all its words, on a comment after the token lines of a sentence, on a sentence without words, on forms that do
/// not match the `# text` of their sentence or a `# text` with characters that no token has, and on a text that does
/// not end with a blank line.
pub fn read_conllu(input: &str) -> Result<Vec<Document>, ConlluError> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut documents = Vec::new();
    // The sentences of the document being read: a document is made as soon as the next one starts
    let mut sentences: Vec<Block<'_>> = Vec::new();
    let mut sentence = Block::default();
    let mut multiword = None;
    for (index, line) in input.lines().enumerate() {
        let number = index + 1;
        if line.is_empty() {
            if sentence.line > 0 {
                if sentence.words.is_empty() {
                    return Err(ConlluError {
                        line: number,
                        message: "a sentence without words".to_owned(),
                    });
                }
                if multiword.is_some() {
                    return Err(ConlluError {
                        line: number,
                        message: "a multiword token without all its words".to_owned(),
                    });
                }
                if sentence.has_comment("newdoc") && !sentences.is_empty() {
                    documents.push(document(&sentences)?);
                    sentences.clear();
                }
                sentences.push(std::mem::take(&mut sentence));
            }
        } else {
            if sentence.line == 0 {
                sentence.line = number;
            }
            if !line.starts_with('#') {
                parse(&mut sentence, number, line, &mut multiword)?;
            } else if sentence.lines > 0 || !sentence.empty.is_empty() {
                return Err(ConlluError {
                    line: number,
                    message: "a comment after token lines".to_owned(),
                });
            } else {
                sentence.comments.push(line);
            }
        }
    }
    if sentence.line > 0 {
        return Err(ConlluError {
            line: input.lines().count(),
            message: "the text does not end with a blank line".to_owned(),
        });
    }
    if !sentences.is_empty() {
        documents.push(document(&sentences)?);
    }
    Ok(documents)
}

/// The non-whitespace characters of `form` found in order in `text` from `position`, past the separators
/// between them: the span they cover
pub(crate) fn align(text: &str, position: usize, form: &str) -> Option<Span> {
    let mut chars = text[position..].char_indices();
    let mut span: Option<Span> = None;
    for expected in form.chars().filter(|character| !character.is_whitespace()) {
        let (index, character) =
            chars.find(|&(_, character)| character == expected || !is_separator(character))?;
        if character != expected {
            return None;
        }
        let start = span.map_or(position + index, |span| span.start);
        span = Some(Span {
            start,
            end: position + index + character.len_utf8(),
        });
    }
    span
}

/// The space after a token as its MISC gives it: `SpacesAfter`, none after `SpaceAfter=No`, else `default`
fn space_after<'a>(misc: Option<&str>, default: &'a str) -> Cow<'a, str> {
    match spaces_after(misc) {
        Some(spaces) => Cow::Owned(spaces),
        None if misc_has(misc, "SpaceAfter=No") => Cow::Borrowed(""),
        None => Cow::Borrowed(default),
    }
}

fn document(sentences: &[Block<'_>]) -> Result<Document, ConlluError> {
    let token_count: usize = sentences.iter().map(|sentence| sentence.tokens.len()).sum();
    let word_count: usize = sentences.iter().map(|sentence| sentence.words.len()).sum();
    // The text of a sentence and the paragraph break or the space before it
    let text_length: usize = sentences
        .iter()
        .map(|sentence| sentence.text().map_or(0, str::len) + 2)
        .sum();
    let mut text = String::with_capacity(text_length);
    let mut tokens = Vec::with_capacity(token_count);
    let mut token_words = Vec::with_capacity(token_count + 1);
    token_words.push(0);
    let mut word_tokens = Vec::with_capacity(word_count);
    let mut forms = Values::with_capacity(word_count);
    let mut columns: [Values; 7] = std::array::from_fn(|_| Values::with_capacity(word_count));
    let mut heads = Vec::with_capacity(word_count);
    let mut sentence_tokens = Vec::with_capacity(sentences.len() + 1);
    let mut paragraph_sentences = Vec::new();
    let mut verbatim = Verbatim::default();
    for (index, sentence) in sentences.iter().enumerate() {
        let new_paragraph = index == 0 || sentence.has_comment("newpar");
        if new_paragraph {
            paragraph_sentences.push(index);
            if index > 0 {
                text.push_str("\n\n");
            }
        } else {
            let last = sentences[index - 1]
                .tokens
                .last()
                .and_then(|token| token.misc);
            text.push_str(&space_after(last, " "));
        }
        let source: Cow<'_, str> = match sentence.text() {
            Some(sentence_text) => Cow::Borrowed(sentence_text),
            None => {
                let mut built = String::new();
                for (position, token) in sentence.tokens.iter().enumerate() {
                    if position > 0 {
                        built.push_str(&space_after(sentence.tokens[position - 1].misc, " "));
                    }
                    built.push_str(token.form);
                }
                Cow::Owned(built)
            }
        };
        sentence_tokens.push(tokens.len());
        let mut cursor = 0;
        let mut words = sentence.words.iter();
        for (position, token) in sentence.tokens.iter().enumerate() {
            let found = align(&source, cursor, token.form).ok_or_else(|| ConlluError {
                line: token.line,
                message: format!(
                    "the form {:?} does not match the text of the sentence",
                    token.form
                ),
            })?;
            // The space between tokens comes from SpacesAfter when MISC has it, else from the text
            let gap = &source[cursor..found.start];
            match position {
                // The first line of a paragraph may be indented
                0 => match spaces(token.misc, "SpacesBefore=") {
                    Some(before) if new_paragraph && gap.is_empty() => text.push_str(&before),
                    _ => text.push_str(gap),
                },
                _ => text.push_str(&space_after(
                    sentence.tokens[position - 1]
                        .misc
                        .filter(|misc| misc.contains("SpacesAfter=")),
                    gap,
                )),
            }
            let span = Span {
                start: text.len(),
                end: text.len() + found.end - found.start,
            };
            text.push_str(found.slice(&source));
            cursor = found.end;
            let token_index = tokens.len();
            tokens.push(span);
            if let Some(line) = token.multiword {
                verbatim.multiword.push((token_index, line.to_owned()));
            }
            for word in words.by_ref().take(token.words) {
                if let Some(head) = word.head
                    && head as usize > sentence.words.len()
                {
                    return Err(ConlluError {
                        line: word.number,
                        message: format!(
                            "the head is {head}, but the sentence has {} words",
                            sentence.words.len()
                        ),
                    });
                }
                let (form, values) = word.columns();
                let form = (token.multiword.is_some() || form != span.slice(&text)).then_some(form);
                forms.push(form).map_err(|TooLarge| too_large(sentence))?;
                for (column, value) in columns.iter_mut().zip(values) {
                    column.push(value).map_err(|TooLarge| too_large(sentence))?;
                }
                heads.push(word.head);
                word_tokens.push(token_index);
            }
            token_words.push(word_tokens.len());
        }
        let rest = &source[cursor..];
        if !rest.chars().all(is_separator) {
            return Err(ConlluError {
                line: sentence.line,
                message: "the text of the sentence holds characters that no token has".to_owned(),
            });
        }
        text.push_str(rest);
        let comments = (!sentence.comments.is_empty()).then(|| sentence.comments.join("\n"));
        verbatim
            .comments
            .push(comments.as_deref())
            .map_err(|TooLarge| too_large(sentence))?;
        verbatim.empty.extend(
            sentence
                .empty
                .iter()
                .map(|(lines, line)| (index, *lines, line.clone())),
        );
    }
    sentence_tokens.push(tokens.len());
    paragraph_sentences.push(sentences.len());
    let mut lines = Vec::new();
    for paragraph in paragraph_sentences.windows(2) {
        let start = tokens[sentence_tokens[paragraph[0]]].start;
        let end = tokens[sentence_tokens[paragraph[1]] - 1].end;
        let parts = layout::paragraphs(&text[start..end]);
        for (position, line) in parts.iter().flatten().enumerate() {
            lines.push(Line {
                span: Span {
                    start: start + line.start,
                    end: start + line.end,
                },
                break_before: (position > 0).then_some(LineBreak::Author),
            });
        }
    }
    // Every token one word: the maps are the identity
    if word_tokens.len() == tokens.len() {
        token_words = Vec::new();
        word_tokens = Vec::new();
    }
    verbatim.comments = verbatim.comments.finished();
    Ok(Document {
        text,
        tokens: tokens.as_slice().to_vec(),
        token_words: token_words.as_slice().into(),
        word_tokens: word_tokens.as_slice().into(),
        forms: forms.finished(),
        columns: {
            let columns = columns.map(Values::finished);
            (!columns.iter().all(Values::is_empty)).then(|| Box::new(columns))
        },
        heads: if heads.iter().all(Option::is_none) {
            Vec::new()
        } else {
            heads.as_slice().to_vec()
        },
        sentence_tokens,
        paragraph_sentences,
        lines: lines.as_slice().to_vec(),
        verbatim: Some(Box::new(verbatim)),
    })
}

fn too_large(sentence: &Block<'_>) -> ConlluError {
    ConlluError {
        line: sentence.line,
        message: "the values of a document exceed 2 GiB".to_owned(),
    }
}

impl Document {
    /// The document in CoNLL-U. A document read from CoNLL-U is written as it was read, with the columns set
    /// since. Otherwise every sentence gets `# sent_id` (its number from 1) and `# text`, the first one
    /// `# newdoc`, every paragraph `# newpar`, and the space after a token inside a paragraph goes to MISC:
    /// `SpaceAfter=No` when there is none and `SpacesAfter` when it is not one space, and the indent of the first
    /// line of a paragraph goes to `SpacesBefore` of its first token. There the invisible characters are left out, line breaks other than CR and LF become LF and whitespace other than
    /// tabs becomes a space; `# text` is the tokens with these spaces, line breaks turned into spaces. Forms,
    /// `# text` and column values are in Unicode NFC, as CoNLL-U requires; the document keeps its text.
    pub fn to_conllu(&self) -> String {
        self.conllu(ConlluWriter::new())
    }

    /// The document in CoNLL-U as [`to_conllu`](Self::to_conllu) writes it, with `# newdoc id = ID` and
    /// `# sent_id = ID-N` (the ID in NFC), so that the sentences of several documents in one file have distinct
    /// IDs. A document read from CoNLL-U keeps its own comments and ignores the ID.
    ///
    /// # Errors
    ///
    /// [`DocumentError`] if the ID is empty or holds whitespace.
    pub fn to_conllu_with_id(&self, id: &str) -> Result<String, DocumentError> {
        ConlluWriter::with_id(id).map(|writer| self.conllu(writer))
    }

    fn conllu(&self, mut writer: ConlluWriter) -> String {
        let mut out = String::new();
        writer.write(self, 0..self.sentence_count(), &mut out);
        out
    }

    /// `# text` of a sentence: its tokens with the spaces between them as MISC gives them, line breaks turned
    /// into spaces
    fn sentence_text(&self, sentence: &Sentence) -> String {
        let mut out = String::new();
        for token in sentence.tokens.clone() {
            if token > sentence.tokens.start {
                match &self.text[self.tokens[token - 1].end..self.tokens[token].start] {
                    " " => out.push(' '),
                    gap => out.push_str(&one_line(&normalize(gap))),
                }
            }
            out.push_str(&nfc(&clean(self.tokens[token].slice(&self.text))));
        }
        out
    }

    /// A sentence in CoNLL-U, `# sent_id` numbered `number`, `# newdoc` before it when `newdoc` and no `# newpar`
    /// when it goes on with the paragraph before it (`continued`)
    fn write_sentence(
        &self,
        index: usize,
        id: Option<&str>,
        number: usize,
        place: Place,
        out: &mut String,
    ) {
        let Place {
            newdoc,
            continued,
            cut,
        } = place;
        let sentence = self.sentence(index);
        let verbatim = self.verbatim.as_deref();
        match verbatim {
            Some(verbatim) => {
                for comment in verbatim
                    .comments
                    .get(index)
                    .into_iter()
                    .flat_map(|comments| comments.split('\n'))
                {
                    out.push_str(comment);
                    out.push('\n');
                }
            }
            None => {
                let paragraph = self.sentence_paragraph(index);
                if newdoc {
                    match id {
                        Some(id) => {
                            let _ = writeln!(out, "# newdoc id = {id}");
                        }
                        None => out.push_str("# newdoc\n"),
                    }
                }
                if self.paragraph_sentences[paragraph] == index && !continued {
                    out.push_str("# newpar\n");
                }
                match id {
                    Some(id) => {
                        let _ = writeln!(out, "# sent_id = {id}-{number}");
                    }
                    None => {
                        let _ = writeln!(out, "# sent_id = {number}");
                    }
                }
                let _ = writeln!(out, "# text = {}", self.sentence_text(&sentence));
            }
        }
        let empty: &[(usize, usize, String)] = verbatim.map_or(&[], |verbatim| {
            let first = verbatim.empty.partition_point(|node| node.0 < index);
            let end = verbatim.empty.partition_point(|node| node.0 <= index);
            &verbatim.empty[first..end]
        });
        let mut empty = empty.iter().peekable();
        let mut lines = 0;
        let mut flush = |lines: usize, out: &mut String| {
            while let Some((_, _, line)) = empty.next_if(|node| node.1 <= lines) {
                out.push_str(line);
                out.push('\n');
            }
        };
        for token in sentence.tokens.clone() {
            let words = self.token_words(token);
            let layout = match verbatim {
                Some(_) => None,
                // A piece that goes on with a paragraph has no indent
                None => self.layout_cut(
                    token,
                    !(continued && token == sentence.tokens.start),
                    cut && token + 1 == self.tokens.len(),
                ),
            };
            if words.len() > 1 {
                flush(lines, out);
                let first = words.start - sentence.words.start + 1;
                let _ = write!(out, "{first}-{}\t", first + words.len() - 1);
                match verbatim.and_then(|verbatim| {
                    verbatim
                        .multiword
                        .binary_search_by_key(&token, |(token, _)| *token)
                        .ok()
                        .map(|position| &verbatim.multiword[position].1)
                }) {
                    Some(line) => out.push_str(line),
                    None => out.push_str(&self.multiword_columns(token, layout.as_deref())),
                }
                out.push('\n');
                lines += 1;
            }
            for word in words.clone() {
                flush(lines, out);
                // A document read from CoNLL-U is written as it was, a segmented one in NFC
                let generated = verbatim.is_none();
                let misc = self
                    .column(Column::Misc, word)
                    .map(|misc| written(generated, misc));
                let misc = match (&layout, words.len()) {
                    (Some(layout), 1) => Some(merge(misc.as_deref(), layout)),
                    _ => misc.map(Cow::into_owned),
                };
                let value = |column| written(generated, self.column(column, word).unwrap_or("_"));
                let _ = write!(
                    out,
                    "{}\t{}\t{}\t{}\t{}\t{}\t",
                    word - sentence.words.start + 1,
                    written(generated, &clean(self.form(word))),
                    value(Column::Lemma),
                    value(Column::Upos),
                    value(Column::Xpos),
                    value(Column::Feats),
                );
                match self.head(word) {
                    Some(head) => {
                        let _ = write!(out, "{head}");
                    }
                    None => out.push('_'),
                }
                let _ = writeln!(
                    out,
                    "\t{}\t{}\t{}",
                    value(Column::Deprel),
                    value(Column::Deps),
                    misc.as_deref().unwrap_or("_"),
                );
                lines += 1;
            }
        }
        flush(usize::MAX, out);
        out.push('\n');
    }

    /// Columns 2-10 of the line of a multiword token, with MISC of the space after it
    fn multiword_columns(&self, token: usize, layout: Option<&str>) -> String {
        let form = self.tokens[token].slice(&self.text);
        format!(
            "{}\t_\t_\t_\t_\t_\t_\t_\t{}",
            nfc(&clean(form)),
            layout.unwrap_or("_")
        )
    }

    /// Columns 2-10 of the line of a multiword token as a segmented document writes them, for a document read from
    /// CoNLL-U whose token gets new words
    pub(crate) fn multiword_line(&self, token: usize) -> String {
        self.multiword_columns(token, self.layout(token, true).as_deref())
    }

    /// MISC of the spaces around a token: after it inside its paragraph and, with `indent`, the indent of the
    /// paragraph it starts
    pub(crate) fn layout(&self, token: usize, indent: bool) -> Option<String> {
        self.layout_cut(token, indent, false)
    }

    /// The same; `cut` - the sentence goes on in the next document, and the space after its last token is the text
    /// after it
    fn layout_cut(&self, token: usize, indent: bool, cut: bool) -> Option<String> {
        let sentence = self.token_sentence(token);
        let before = indent
            .then(|| self.spaces_before(token, sentence))
            .flatten();
        let after = self.space_after(token, sentence, cut);
        match (after, before) {
            (Some(after), Some(before)) => Some(format!("{after}|{before}")),
            (after, before) => after.or(before),
        }
    }

    /// `SpaceAfter=No` or `SpacesAfter` for the space after a token inside its paragraph, or after the last token of
    /// the document when its sentence is `cut`
    fn space_after(&self, token: usize, sentence: usize, cut: bool) -> Option<String> {
        let end = match self.tokens.get(token + 1) {
            Some(next) => next.start,
            None if cut => self.text.len(),
            None => return None,
        };
        if self.sentence_tokens[sentence + 1] == token + 1 && end < self.text.len() {
            let paragraph = self.sentence_paragraph(sentence);
            if self.paragraph_sentences[paragraph + 1] == sentence + 1 {
                return None;
            }
        }
        let gap = &self.text[self.tokens[token].end..end];
        if gap == " " {
            return None;
        }
        match normalize(gap).as_str() {
            "" => Some("SpaceAfter=No".to_owned()),
            " " => None,
            spaces => Some(format!("SpacesAfter={}", escape_spaces(spaces))),
        }
    }

    /// `SpacesBefore` for the indent of the first line of a paragraph, at its first token
    fn spaces_before(&self, token: usize, sentence: usize) -> Option<String> {
        if self.sentence_tokens[sentence] != token
            || self.paragraph_sentences[self.sentence_paragraph(sentence)] != sentence
        {
            return None;
        }
        let previous = token
            .checked_sub(1)
            .map_or(0, |token| self.tokens[token].end);
        let gap = &self.text[previous..self.tokens[token].start];
        let breaks = [
            '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
        ];
        let spaces = normalize(gap.rsplit(breaks).next().unwrap_or(gap));
        (!spaces.is_empty()).then(|| format!("SpacesBefore={}", escape_spaces(&spaces)))
    }
}

/// Writes documents into one CoNLL-U: the pieces of a long text, or several texts, with `# sent_id` numbered through
/// all of them. Every sentence is written as [`Document::to_conllu`] writes it; a document read from CoNLL-U keeps its
/// own comments, while the numbers go on past its sentences.
///
/// ```
/// # #[cfg(feature = "ru")] {
/// use anyseg::{ConlluWriter, Segmenter};
///
/// let segmenter = Segmenter::new("ru").unwrap();
/// let mut writer = ConlluWriter::new();
/// let mut out = String::new();
/// for piece in ["Ёж идёт. Кот спит.", "Утро настало."] {
///     let doc = segmenter.segment(piece);
///     writer.write(&doc, 0..doc.sentence_count(), &mut out);
/// }
/// assert!(out.starts_with("# newdoc\n# newpar\n# sent_id = 1\n"));
/// assert!(out.contains("\n# newpar\n# sent_id = 3\n"));
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConlluWriter {
    id: Option<String>,
    /// The number of sentences written: the last `# sent_id`
    sentences: usize,
    /// The next sentence starts a document
    newdoc: bool,
    /// The next sentence goes on with the paragraph of the last one
    continued: bool,
    /// The paragraph of the last sentence of the next write goes on in the next document
    cut: bool,
}

impl ConlluWriter {
    /// The writer of a text: its first sentence gets `# newdoc`.
    pub fn new() -> Self {
        ConlluWriter {
            id: None,
            sentences: 0,
            newdoc: true,
            continued: false,
            cut: false,
        }
    }

    /// The writer of a text with `# newdoc id = ID` and `# sent_id = ID-N` (the ID in NFC).
    ///
    /// # Errors
    ///
    /// [`DocumentError`] if the ID is empty or holds whitespace.
    pub fn with_id(id: &str) -> Result<Self, DocumentError> {
        if id.is_empty() || id.contains(char::is_whitespace) {
            return Err(DocumentError(format!(
                "document ID {id:?} is empty or holds whitespace"
            )));
        }
        Ok(ConlluWriter {
            id: Some(nfc(id).into_owned()),
            ..Self::new()
        })
    }

    /// The next sentence starts a document: it gets `# newdoc`; the numbers of the sentences go on.
    pub fn start_document(&mut self) {
        self.newdoc = true;
    }

    /// The next sentence goes on with the paragraph of the last one written, of a text cut in pieces: it gets no
    /// `# newpar`, even if it starts a paragraph of its document, and no `# newdoc`, even from a new writer.
    pub fn continue_paragraph(&mut self) {
        self.continued = true;
        self.newdoc = false;
    }

    /// The paragraph of the last sentence of the next write is cut by the length of a piece and goes on in the next
    /// document: the space after its last token, if no token of the document follows, is the text after it, which the
    /// reader of the CoNLL-U puts back. See [`Piece::cut`](crate::Piece::cut).
    pub fn cut_paragraph(&mut self) {
        self.cut = true;
    }

    /// Appends sentences of a document to `out`.
    ///
    /// # Panics
    ///
    /// If a sentence is out of the document.
    pub fn write(&mut self, doc: &Document, sentences: Range<usize>, out: &mut String) {
        let last = sentences.end.checked_sub(1);
        let cut = std::mem::take(&mut self.cut);
        for sentence in sentences {
            self.sentences += 1;
            let newdoc = std::mem::take(&mut self.newdoc);
            let continued = std::mem::take(&mut self.continued);
            let id = self.id.as_deref();
            let place = Place {
                newdoc,
                continued,
                cut: cut && Some(sentence) == last,
            };
            doc.write_sentence(sentence, id, self.sentences, place, out);
        }
    }
}

/// Where a sentence stands among the ones written before and after it
#[derive(Clone, Copy)]
struct Place {
    /// It starts a document
    newdoc: bool,
    /// It goes on with the paragraph of the sentence before it
    continued: bool,
    /// It goes on in the next document
    cut: bool,
}

impl Default for ConlluWriter {
    fn default() -> Self {
        Self::new()
    }
}

/// The space between two tokens as CoNLL-U keeps it: tabs, CR and LF as they are, the other line breaks as LF,
/// the other whitespace as a space, the invisible separators left out
fn normalize(gap: &str) -> String {
    gap.chars()
        .filter_map(|character| match character {
            _ if is_invisible(character) => None,
            '\t' | '\r' | '\n' => Some(character),
            '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some('\n'),
            _ if character.is_control() => None,
            _ => Some(' '),
        })
        .collect()
}

/// MISC of a word with the spaces after and before it, unless it already says them
fn merge(misc: Option<&str>, layout: &str) -> String {
    let Some(misc) = misc else {
        return layout.to_owned();
    };
    let side = |item: &str| {
        if item.starts_with("SpaceAfter=") || item.starts_with("SpacesAfter=") {
            Some(true)
        } else if item.starts_with("SpacesBefore=") {
            Some(false)
        } else {
            None
        }
    };
    let mut out = misc.to_owned();
    for item in layout.split('|') {
        if !misc.split('|').any(|said| side(said) == side(item)) {
            out.push('|');
            out.push_str(item);
        }
    }
    out
}

/// A text in Unicode NFC
fn nfc(text: &str) -> Cow<'_, str> {
    if text.is_ascii() || is_nfc(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect())
    }
}

/// A value of a segmented document as CoNLL-U writes it: in NFC
fn written(generated: bool, value: &str) -> Cow<'_, str> {
    match generated {
        true => nfc(value),
        false => Cow::Borrowed(value),
    }
}

/// A form fit for a column of CoNLL-U: tabs and line breaks turned into spaces
fn clean(form: &str) -> Cow<'_, str> {
    const BREAKS: [char; 8] = [
        '\t', '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    if form.contains(BREAKS) {
        one_line(form).replace('\t', " ").into()
    } else {
        form.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UD: &str = "\
# newdoc id = d1
# sent_id = 1
# text = Vino  del norte, ¿no?
1\tVino\tvenir\tVERB\t_\tMood=Ind\t0\troot\t_\t_
2-3\tdel\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No
2\tde\tde\tADP\t_\t_\t4\tcase\t4:case\t_
3\tel\tel\tDET\t_\t_\t4\tdet\t4:det\t_
3.1\tvino\tvenir\tVERB\t_\t_\t_\t_\t0:root\t_
4\tnorte\tnorte\tNOUN\t_\t_\t1\tobl\t1:obl\tSpaceAfter=No
5\t,\t,\tPUNCT\t_\t_\t7\tpunct\t_\t_
6\t¿\t¿\tPUNCT\t_\t_\t7\tpunct\t_\tSpaceAfter=No
7\tno\tno\tADV\t_\t_\t1\tadvmod\t_\tSpaceAfter=No
8\t?\t?\tPUNCT\t_\t_\t1\tpunct\t_\t_

# newpar
# sent_id = 2
1\tSí\tsí\tINTJ\t_\t_\t0\troot\t_\tSpaceAfter=No
2\t.\t.\tPUNCT\t_\t_\t1\tpunct\t_\t_

# newdoc
# sent_id = 3
# text = 10 000 рублей
1\t10 000\t10 000\tNUM\t_\t_\t2\tnummod\t_\t_
2\tрублей\tрубль\tNOUN\t_\t_\t0\troot\t_\t_

";

    #[test]
    fn numbers_are_plain() {
        let line = |id: &str, head: &str| format!("{id}\tx\t_\t_\t_\t_\t{head}\t_\t_\t_\n");
        let read = |text: String| read_conllu(&format!("# text = x\n{text}\n"));
        assert!(read(line("1", "0")).is_ok());
        for id in ["+1", "01", "x"] {
            assert!(read(line(id, "0")).is_err(), "{id}");
        }
        for head in ["+0", "00", "-1"] {
            assert!(read(line("1", head)).is_err(), "{head}");
        }
        // A head past the words of its sentence, as `set_heads` says, though the document has more; an empty node is no
        // word of it
        let second = format!(
            "{}\n# text = x x\n{}{}{}",
            line("1", "0"),
            line("1", "0"),
            line("1.1", "_"),
            line("2", "3")
        );
        assert_eq!(
            read(second).unwrap_err().to_string(),
            "line 7: the head is 3, but the sentence has 2 words"
        );
        // The line of the word, not of its multiword token
        let multiword = format!(
            "1-2\tx\t_\t_\t_\t_\t_\t_\t_\t_\n{}{}",
            line("1", "0"),
            line("2", "3")
        );
        assert_eq!(
            read(multiword).unwrap_err().to_string(),
            "line 4: the head is 3, but the sentence has 2 words"
        );
        for empty in ["0.1", "1.1", "1.2"] {
            assert!(read(line("1", "0") + &line(empty, "_")).is_ok(), "{empty}");
        }
        for empty in ["x.y", ".", "1.", ".1", "1.a", "1-2.5", "1.0", "+1.1"] {
            assert!(read(line("1", "0") + &line(empty, "_")).is_err(), "{empty}");
        }
        for range in ["+1-+2", "01-02", "1-+2"] {
            let words = line("1", "0") + &line("2", "1");
            assert!(read(line(range, "_") + &words).is_err(), "{range}");
        }
    }

    #[test]
    fn round_trip() {
        let documents = read_conllu(UD).unwrap();
        assert_eq!(documents.len(), 2);
        let written: String = documents.iter().map(Document::to_conllu).collect();
        assert_eq!(written, UD);
        let with_mark = format!("\u{feff}{UD}");
        assert_eq!(read_conllu(&with_mark).unwrap(), documents);
    }

    #[test]
    fn read_document() {
        let doc = &read_conllu(UD).unwrap()[0];
        assert_eq!(doc.text(), "Vino  del norte, ¿no?\n\nSí.");
        let tokens: Vec<&str> = doc
            .tokens()
            .iter()
            .map(|span| span.slice(doc.text()))
            .collect();
        assert_eq!(
            tokens,
            ["Vino", "del", "norte", ",", "¿", "no", "?", "Sí", "."]
        );
        assert_eq!(doc.token_words(1), 1..3);
        assert_eq!(
            (doc.form(1), doc.form(2), doc.form(3)),
            ("de", "el", "norte")
        );
        assert_eq!(doc.column(Column::Deps, 1), Some("4:case"));
        assert_eq!(doc.head(0), Some(0));
        assert_eq!(doc.word_id(2), 3);
        assert_eq!((doc.sentence_count(), doc.paragraph_count()), (2, 2));
        assert_eq!(doc.lines().len(), 2);
        assert_eq!(
            read_conllu(UD).unwrap()[1].tokens()[0].slice("10 000 рублей"),
            "10 000"
        );
    }

    #[test]
    fn separators_between_forms() {
        let input = "# text = а\u{feff}б \u{200b} в\n1\tа\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n\
                     2\tб\t_\t_\t_\t_\t_\t_\t_\t_\n3\t\u{200b}\t_\t_\t_\t_\t_\t_\t_\t_\n\
                     4\tв\t_\t_\t_\t_\t_\t_\t_\t_\n\n";
        let doc = &read_conllu(input).unwrap()[0];
        let tokens: Vec<&str> = doc
            .tokens()
            .iter()
            .map(|span| span.slice(doc.text()))
            .collect();
        assert_eq!(tokens, ["а", "б", "\u{200b}", "в"]);
        assert_eq!(doc.to_conllu(), input);
    }

    #[test]
    fn text_without_comment() {
        let input = "1\tА\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n2\t,\t_\t_\t_\t_\t_\t_\t_\tSpacesAfter=\\s\\n\n3\tб\t_\t_\t_\t_\t_\t_\t_\t_\n\n";
        let doc = &read_conllu(input).unwrap()[0];
        assert_eq!(doc.text(), "А, \nб");
        assert_eq!(doc.to_conllu(), input);
        // Every token is one word: the maps are the identity and take no memory
        assert!(doc.token_words.is_empty() && doc.word_tokens.is_empty());
        assert_eq!(
            (doc.word_count(), doc.token_words(2), doc.word_token(2)),
            (3, 2..3, 2)
        );
    }

    #[test]
    #[cfg(feature = "ru")]
    fn writer() {
        let segmenter = crate::Segmenter::new("ru").unwrap();
        let doc = segmenter.segment("Ёж идёт. Кот спит.\n\nУтро");
        // In parts, the same as the whole document
        let mut out = String::new();
        let mut writer = ConlluWriter::default();
        writer.write(&doc, 0..1, &mut out);
        writer.write(&doc, 1..3, &mut out);
        assert_eq!(out, doc.to_conllu());
        // The numbers go through the pieces, a piece may continue a paragraph or start a document
        let piece = segmenter.segment("Дождь.");
        let mut out = String::new();
        let mut writer = ConlluWriter::with_id("е\u{308}").unwrap();
        writer.write(&doc, 0..1, &mut out);
        writer.continue_paragraph();
        writer.write(&piece, 0..1, &mut out);
        writer.write(&piece, 0..1, &mut out);
        writer.start_document();
        writer.write(&piece, 0..0, &mut out);
        writer.write(&piece, 0..1, &mut out);
        let comments: Vec<&str> = out
            .lines()
            .filter(|line| line.starts_with("# ") && !line.starts_with("# text"))
            .collect();
        assert_eq!(
            comments,
            [
                "# newdoc id = ё",
                "# newpar",
                "# sent_id = ё-1",
                "# sent_id = ё-2",
                "# newpar",
                "# sent_id = ё-3",
                "# newdoc id = ё",
                "# newpar",
                "# sent_id = ё-4",
            ]
        );
        // A piece that goes on with a paragraph starts no document, written by a writer of its own as well
        let mut out = String::new();
        let mut writer = ConlluWriter::new();
        writer.continue_paragraph();
        writer.write(&piece, 0..1, &mut out);
        assert!(out.starts_with("# sent_id = 1\n"));
        for id in ["", "a b"] {
            assert_eq!(
                ConlluWriter::with_id(id).unwrap_err(),
                doc.to_conllu_with_id(id).unwrap_err()
            );
        }
    }

    #[test]
    #[cfg(feature = "ru")]
    fn generated() {
        let text = "Ёж идёт,\nдомой.  Утро\n\n«Кот»";
        let mut doc = crate::Segmenter::new("ru").unwrap().segment(text);
        doc.set_columns(
            vec![(
                Column::Misc,
                vec![
                    None,
                    Some("Gloss=go".to_owned()),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                ],
            )],
            None,
        )
        .unwrap();
        assert_eq!(
            doc.to_conllu(),
            "# newdoc\n# newpar\n# sent_id = 1\n# text = Ёж идёт, домой.\n\
             1\tЁж\t_\t_\t_\t_\t_\t_\t_\t_\n\
             2\tидёт\t_\t_\t_\t_\t_\t_\t_\tGloss=go|SpaceAfter=No\n\
             3\t,\t_\t_\t_\t_\t_\t_\t_\tSpacesAfter=\\n\n\
             4\tдомой\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n\
             5\t.\t_\t_\t_\t_\t_\t_\t_\tSpacesAfter=\\s\\s\n\n\
             # sent_id = 2\n# text = Утро\n\
             1\tУтро\t_\t_\t_\t_\t_\t_\t_\t_\n\n\
             # newpar\n# sent_id = 3\n# text = «Кот»\n\
             1\t«\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n\
             2\tКот\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n\
             3\t»\t_\t_\t_\t_\t_\t_\t_\t_\n\n"
        );
        let back = &read_conllu(&doc.to_conllu()).unwrap()[0];
        let tokens = |doc: &Document| -> Vec<String> {
            doc.tokens()
                .iter()
                .map(|span| span.slice(doc.text()).to_owned())
                .collect()
        };
        assert_eq!(tokens(back), tokens(&doc));
        assert_eq!((back.sentence_count(), back.paragraph_count()), (3, 2));
    }

    #[test]
    fn generated_multiword() {
        let mut doc = read_conllu(UD).unwrap().remove(0);
        doc.verbatim = None;
        let written = doc.to_conllu();
        assert!(
            written.starts_with(
                "# newdoc\n# newpar\n# sent_id = 1\n# text = Vino  del norte, ¿no?\n\
                 1\tVino\tvenir\tVERB\t_\tMood=Ind\t0\troot\t_\tSpacesAfter=\\s\\s\n\
                 2-3\tdel\t_\t_\t_\t_\t_\t_\t_\t_\n\
                 2\tde\tde\tADP\t_\t_\t4\tcase\t4:case\t_\n"
            ),
            "{written}"
        );
        assert!(
            written.ends_with(
                "# newpar\n# sent_id = 2\n# text = Sí.\n\
                 1\tSí\tsí\tINTJ\t_\t_\t0\troot\t_\tSpaceAfter=No\n\
                 2\t.\t.\tPUNCT\t_\t_\t1\tpunct\t_\t_\n\n"
            ),
            "{written}"
        );
    }

    #[test]
    fn blocks_without_words() {
        let multiword = "1-2\tаб\t_\t_\t_\t_\t_\t_\t_\t_\n";
        let empty = "1.1\tа\t_\t_\t_\t_\t_\t_\t_\t_\n";
        let word = "1\tв\t_\t_\t_\t_\t_\t_\t_\t_\n";
        for (input, line, message) in [
            (format!("{multiword}\n"), 2, "a sentence without words"),
            (format!("{empty}\n{word}\n"), 2, "a sentence without words"),
            (
                format!("{word}\n{multiword}"),
                3,
                "the text does not end with a blank line",
            ),
            (
                format!("{empty}# x\n{word}\n"),
                2,
                "a comment after token lines",
            ),
        ] {
            assert_eq!(
                read_conllu(&input).unwrap_err(),
                ConlluError {
                    line,
                    message: message.to_owned()
                },
                "{input:?}"
            );
        }
    }

    #[test]
    fn spaces_after_lines() {
        let input = "# text = Ёж идёт.\n1\tЁж\t_\t_\t_\t_\t_\t_\t_\tSpacesAfter=\\n\n\
                     2\tидёт\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n3\t.\t_\t_\t_\t_\t_\t_\t_\tSpacesAfter=\\n\n\n\
                     # text = Кот\n1\tКот\t_\t_\t_\t_\t_\t_\t_\tSpacesAfter=x\n\n";
        let doc = &read_conllu(input).unwrap()[0];
        assert_eq!(doc.text(), "Ёж\nидёт.\nКот");
        let lines: Vec<(&str, Option<LineBreak>)> = doc
            .lines()
            .iter()
            .map(|line| (line.span.slice(doc.text()), line.break_before))
            .collect();
        assert_eq!(
            lines,
            [
                ("Ёж", None),
                ("идёт.", Some(LineBreak::Author)),
                ("Кот", Some(LineBreak::Author))
            ]
        );
        assert_eq!(doc.to_conllu(), input);
    }

    #[test]
    #[cfg(feature = "ru")]
    fn indented_paragraphs() {
        // The indent of the first line of a paragraph goes to SpacesBefore, with the other spaces of its token
        let text = "  Ёж.\n   Кот\n\n\t Утро «да»\n\n \u{200e}Del";
        let segmenter = crate::Segmenter::new("ru").unwrap();
        let mut doc = segmenter.segment(text);
        let conllu = doc.to_conllu();
        let misc: Vec<&str> = conllu
            .lines()
            .filter(|line| line.starts_with(|c: char| c.is_ascii_digit()))
            .map(|line| line.rsplit('\t').next().unwrap_or_default())
            .collect();
        assert_eq!(
            misc,
            [
                "SpaceAfter=No|SpacesBefore=\\s\\s",
                "SpacesAfter=\\n\\s\\s\\s",
                "_",
                "SpacesBefore=\\t\\s",
                "SpaceAfter=No",
                "SpaceAfter=No",
                "_",
                "SpacesBefore=\\s",
            ]
        );
        assert_eq!(
            read_conllu(&conllu).unwrap()[0].text(),
            text.replace('\u{200e}', "")
        );
        // MISC of the word keeps what it says, and a multiword token carries the indent on its line
        let mut misc = vec![None; doc.word_count()];
        misc[0] = Some("SpacesBefore=\\s");
        misc[3] = Some("Gloss=morning");
        doc.set_columns([(Column::Misc, misc)], None).unwrap();
        let conllu = doc.to_conllu();
        assert!(
            conllu.contains("\tSpacesBefore=\\s|SpaceAfter=No\n"),
            "{conllu}"
        );
        assert!(
            conllu.contains("\tGloss=morning|SpacesBefore=\\t\\s\n"),
            "{conllu}"
        );
        #[cfg(feature = "es")]
        {
            let spanish = crate::Segmenter::new("es").unwrap().segment("  Del mar");
            let conllu = spanish.to_conllu();
            assert!(
                conllu.contains("\n1-2\tDel\t_\t_\t_\t_\t_\t_\t_\tSpacesBefore=\\s\\s\n"),
                "{conllu}"
            );
            assert_eq!(read_conllu(&conllu).unwrap()[0].text(), "  Del mar");
        }
    }

    #[test]
    #[cfg(feature = "ru")]
    fn no_indent_in_a_piece_of_a_paragraph() {
        let segmenter = crate::Segmenter::new("ru").unwrap();
        let mut writer = ConlluWriter::new();
        let mut out = String::new();
        for (index, piece) in ["Кот спит.", "  Ёж идёт."].into_iter().enumerate() {
            let doc = segmenter.segment(piece);
            if index > 0 {
                writer.continue_paragraph();
            }
            writer.write(&doc, 0..doc.sentence_count(), &mut out);
        }
        assert!(!out.contains("SpacesBefore"), "{out}");
        assert!(
            segmenter
                .segment("  Ёж идёт.")
                .to_conllu()
                .contains("SpacesBefore=\\s\\s")
        );
    }

    #[test]
    #[cfg(feature = "ru")]
    fn generated_spaces() {
        let text = "а\u{a0}б\u{200b}в\u{2028}г \u{feff}\u{3000}д\r\nе\tж\u{a0}\u{a0}з.\nЮ";
        let mut doc = crate::Segmenter::new("ru").unwrap().segment(text);
        let tokens: Vec<&str> = doc.tokens().iter().map(|span| span.slice(text)).collect();
        assert_eq!(tokens, ["а", "б", "в", "г", "д", "е", "ж", "з.", "Ю"]);
        doc = Document::from_tokens(text.to_owned(), doc.tokens().to_vec(), Some(&[8])).unwrap();
        let misc: Vec<String> = doc
            .to_conllu()
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .map(|line| line.rsplit('\t').next().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(
            misc,
            [
                "_",
                "SpaceAfter=No",
                "SpacesAfter=\\n",
                "SpacesAfter=\\s\\s",
                "SpacesAfter=\\r\\n",
                "SpacesAfter=\\t",
                "SpacesAfter=\\s\\s",
                "SpacesAfter=\\n",
                "_"
            ]
        );
        assert!(doc.to_conllu().contains("# text = а бв г  д е\tж  з.\n"));
        let back = &read_conllu(&doc.to_conllu()).unwrap()[0];
        assert_eq!((back.sentence_count(), back.lines().len()), (2, 4));
    }

    #[test]
    fn generated_nfc() {
        let text = "Мои\u{306} е\u{308}ж\u{2028}при-\u{2028}мер";
        let tokens = vec![
            Span { start: 0, end: 8 },
            Span { start: 9, end: 15 },
            Span { start: 18, end: 34 },
        ];
        let mut doc = Document::from_tokens(text.to_owned(), tokens, None).unwrap();
        doc.set_columns(
            vec![(
                Column::Lemma,
                vec![Some("мои\u{306}".to_owned()), None, None],
            )],
            None,
        )
        .unwrap();
        let written = doc.to_conllu();
        assert!(written.contains("# text = Мой ёж при- мер\n"), "{written}");
        assert!(written.contains("1\tМой\tмой\t"), "{written}");
        assert!(written.contains("3\tпри- мер\t"), "{written}");
        assert_eq!(doc.text(), text);
    }

    #[test]
    fn document_ids() {
        let doc = read_conllu("1\tа\t_\t_\t_\t_\t_\t_\t_\t_\n\n")
            .unwrap()
            .remove(0);
        let doc =
            Document::from_tokens(doc.text().to_owned(), doc.tokens().to_vec(), None).unwrap();
        assert_eq!(
            doc.to_conllu_with_id("d-1").unwrap(),
            "# newdoc id = d-1\n# newpar\n# sent_id = d-1-1\n# text = а\n1\tа\t_\t_\t_\t_\t_\t_\t_\t_\n\n"
        );
        let decomposed = doc.to_conllu_with_id("е\u{308}ж").unwrap();
        assert!(decomposed.starts_with("# newdoc id = ёж\n# newpar\n# sent_id = ёж-1\n"));
        for id in ["", "d 1", "d\t1"] {
            assert_eq!(
                doc.to_conllu_with_id(id).unwrap_err(),
                DocumentError(format!("document ID {id:?} is empty or holds whitespace"))
            );
        }
    }

    #[test]
    fn errors() {
        for (input, line, message) in [
            ("1\tа\n\n", 1, "expected 10 tab-separated columns, got 2"),
            (
                "2\tа\t_\t_\t_\t_\t_\t_\t_\t_\n\n",
                1,
                "expected word 1, got \"2\"",
            ),
            (
                "1\tа\t_\t_\t_\t_\tx\t_\t_\t_\n\n",
                1,
                "cannot read the head \"x\"",
            ),
            (
                "1-2\tаб\t_\t_\t_\t_\t_\t_\t_\t_\n1\tа\t_\t_\t_\t_\t_\t_\t_\t_\n\n",
                3,
                "a multiword token without all its words",
            ),
            (
                "# text = а\n1\tб\t_\t_\t_\t_\t_\t_\t_\t_\n\n",
                2,
                "the form \"б\" does not match the text of the sentence",
            ),
            (
                "# text = а б\n1\tа\t_\t_\t_\t_\t_\t_\t_\t_\n\n",
                1,
                "the text of the sentence holds characters that no token has",
            ),
            (
                "1\tа\t_\t_\t_\t_\t_\t_\t_\t_\n# x\n\n",
                2,
                "a comment after token lines",
            ),
            ("# x\n\n", 2, "a sentence without words"),
            (
                "1\tа\t_\t_\t_\t_\t_\t_\t_\t_\n",
                1,
                "the text does not end with a blank line",
            ),
        ] {
            assert_eq!(
                read_conllu(input).unwrap_err(),
                ConlluError {
                    line,
                    message: message.to_owned()
                },
                "{input:?}"
            );
        }
    }
}
