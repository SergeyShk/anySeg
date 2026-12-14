//! Python module `anyseg._anyseg`

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{
    Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, RwLockReadGuard, TryLockError,
};

use anyseg::{CheckedColumn, Column};
use pyo3::exceptions::{
    PyException, PyIndexError, PyOverflowError, PyTypeError, PyUnicodeEncodeError, PyValueError,
};
use pyo3::marker::Ungil;
use pyo3::prelude::*;
use pyo3::types::{
    PyBytes, PyDict, PyIterator, PyList, PyMapping, PySlice, PyString, PyTuple, PyType,
};
use pyo3::{IntoPyObjectExt, PyClass, PyClassInitializer, PyTraverseError, PyVisit, ffi};

const COLUMNS: &str = "form, lemma, upos, xpos, feats, head, deprel, deps, misc";

/// Texts longer than this, in bytes or characters, are segmented without the GIL, so that other threads run
/// meanwhile; for a short text, releasing it costs about as much as segmenting it
const DETACH: usize = 4096;

fn repr(py: Python<'_>, text: &str) -> PyResult<String> {
    Ok(PyString::new(py, text).repr()?.to_string())
}

/// Runs the work without the GIL if it is long
fn detached<T: Ungil>(py: Python<'_>, long: bool, work: impl Ungil + FnOnce() -> T) -> T {
    if long { py.detach(work) } else { work() }
}

/// A string in UTF-8
enum Encoded<'a, 'py> {
    /// Cached in the string
    Cached(&'a str),
    /// A long string, in a temporary `bytes`: `&str` would leave a copy of it cached in the string for its lifetime
    Bytes(Bound<'py, PyBytes>),
    /// A string with lone surrogates, which Python encodes to three bytes each, and its text with U+FFFD in their
    /// place: `&str` cannot hold them, and the offsets of the two are the same in bytes and in characters
    Surrogates(Bound<'py, PyBytes>, String),
}

impl<'a, 'py> Encoded<'a, 'py> {
    /// The string in UTF-8; a lone surrogate is an error
    fn strict(text: &'a Bound<'py, PyString>) -> PyResult<Self> {
        if length(text) <= DETACH {
            text.to_str().map(Encoded::Cached)
        } else {
            text.encode_utf8().map(Encoded::Bytes)
        }
    }

    fn new(text: &'a Bound<'py, PyString>) -> PyResult<Self> {
        let py = text.py();
        match Self::strict(text) {
            Err(error) if error.is_instance_of::<PyUnicodeEncodeError>(py) => {
                // SAFETY: the object is a live string, and the function returns a new `bytes` or null with an error
                // set
                let source = unsafe {
                    let bytes = ffi::PyUnicode_AsEncodedString(
                        text.as_ptr(),
                        c"utf-8".as_ptr(),
                        c"surrogatepass".as_ptr(),
                    );
                    Bound::from_owned_ptr_or_err(py, bytes)?.cast_into_unchecked::<PyBytes>()
                };
                let mut replaced = source.as_bytes().to_vec();
                // 0xED before 0xA0 and above starts a surrogate, and no other character
                for at in 0..replaced.len().saturating_sub(2) {
                    if replaced[at] == 0xED && replaced[at + 1] >= 0xA0 {
                        replaced[at..at + 3].copy_from_slice("\u{fffd}".as_bytes());
                    }
                }
                let replaced = String::from_utf8(replaced)
                    .map_err(|error| PyValueError::new_err(error.to_string()))?;
                Ok(Encoded::Surrogates(source, replaced))
            }
            other => other,
        }
    }

    /// The text for the core
    fn text(&self) -> &str {
        match self {
            Encoded::Cached(text) => text,
            // SAFETY: without an error handler Python encodes a string to valid UTF-8 only
            Encoded::Bytes(bytes) => unsafe { std::str::from_utf8_unchecked(bytes.as_bytes()) },
            Encoded::Surrogates(_, text) => text,
        }
    }

    /// The bytes of the string itself
    fn source(&self) -> &[u8] {
        match self {
            Encoded::Surrogates(source, _) => source.as_bytes(),
            _ => self.text().as_bytes(),
        }
    }
}

/// Runs the work on the text of a string for the core and on the bytes of the string itself, with the same offsets
fn with_str<R>(
    text: &Bound<'_, PyString>,
    work: impl FnOnce(&str, &[u8]) -> PyResult<R>,
) -> PyResult<R> {
    let encoded = Encoded::new(text)?;
    work(encoded.text(), encoded.source())
}

/// The string of bytes that hold UTF-8 with lone surrogates, as `Encoded::source` gives them
fn decoded<'py>(py: Python<'py>, bytes: &[u8]) -> PyResult<Bound<'py, PyString>> {
    // SAFETY: the pointer and the length are those of a live slice, and the function returns a new string or null
    // with an error set
    unsafe {
        let text = ffi::PyUnicode_DecodeUTF8(
            bytes.as_ptr().cast(),
            bytes.len() as ffi::Py_ssize_t,
            c"surrogatepass".as_ptr(),
        );
        Ok(Bound::from_owned_ptr_or_err(py, text)?.cast_into_unchecked())
    }
}

/// The number of characters of a string, without `__len__` of a subclass
fn length(text: &Bound<'_, PyString>) -> usize {
    // SAFETY: the object is a live string, for which the function cannot fail
    unsafe { ffi::PyUnicode_GetLength(text.as_ptr()) as usize }
}

/// The piece of a string between two character offsets
fn substring<'py>(
    text: &Bound<'py, PyString>,
    start: usize,
    end: usize,
) -> PyResult<Bound<'py, PyString>> {
    // SAFETY: the object is a live string, and the function returns a new string or null with an error set
    unsafe {
        let piece = ffi::PyUnicode_Substring(
            text.as_ptr(),
            start as ffi::Py_ssize_t,
            end as ffi::Py_ssize_t,
        );
        Ok(Bound::from_owned_ptr_or_err(text.py(), piece)?.cast_into_unchecked())
    }
}

/// A new object that the cycle collector does not track: spans, views and documents (which hold an exact `str`)
/// hold no references that could close a cycle, and tracking them makes every collection walk all of them
fn untracked<T: PyClass + Into<PyClassInitializer<T>>>(
    py: Python<'_>,
    value: T,
) -> PyResult<Bound<'_, T>> {
    let object = Bound::new(py, value)?;
    // SAFETY: the object is alive and of a type with garbage collection support
    unsafe { ffi::PyObject_GC_UnTrack(object.as_ptr().cast()) };
    Ok(object)
}

fn untracked_list<'py, T: PyClass + Into<PyClassInitializer<T>>>(
    py: Python<'py>,
    values: impl IntoIterator<Item = T>,
) -> PyResult<Bound<'py, PyList>> {
    let objects = values
        .into_iter()
        .map(|value| untracked(py, value))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, objects)
}

/// An integer as `isize`: one out of its range raises `overflow`, or is clamped when `overflow` is null,
/// as list indices and the bounds of `list.index` are
fn ssize(value: &Bound<'_, PyAny>, overflow: *mut ffi::PyObject) -> PyResult<isize> {
    // SAFETY: the object is alive while it is borrowed, and the function takes any object
    let index = unsafe { ffi::PyNumber_AsSsize_t(value.as_ptr(), overflow) };
    if index == -1
        && let Some(error) = PyErr::take(value.py())
    {
        return Err(error);
    }
    Ok(index)
}

fn clamped(value: &Bound<'_, PyAny>) -> PyResult<isize> {
    ssize(value, std::ptr::null_mut())
}

/// Integers of a sequence, each clamped to the range of `isize`
fn clamped_list(value: &Bound<'_, PyAny>) -> PyResult<Vec<isize>> {
    value
        .extract::<Vec<Bound<'_, PyAny>>>()?
        .iter()
        .map(clamped)
        .collect()
}

fn optional_clamped_list(value: &Bound<'_, PyAny>) -> PyResult<Option<Vec<isize>>> {
    if value.is_none() {
        return Ok(None);
    }
    clamped_list(value).map(Some)
}

fn not_picklable(object: &Bound<'_, PyAny>) -> PyResult<PyErr> {
    let name = object.get_type().fully_qualified_name()?;
    Ok(PyTypeError::new_err(format!(
        "cannot pickle '{name}' object"
    )))
}

/// Byte offsets of spans to character offsets, in one pass over the text. The spans go in order
/// and do not overlap
fn char_offsets(text: &str, spans: impl IntoIterator<Item = anyseg::Span>) -> Vec<(usize, usize)> {
    let ascii = text.is_ascii();
    let (mut byte, mut char) = (0, 0);
    let mut position = |offset: usize| {
        if ascii {
            return offset;
        }
        char += text[byte..offset].chars().count();
        byte = offset;
        char
    };
    spans
        .into_iter()
        .map(|span| (position(span.start), position(span.end)))
        .collect()
}

/// Piece of a text with its position
///
/// Example:
///     >>> from anyseg import Span
///     >>> text = "Ёж идёт"
///     >>> span = Span(3, 7, "идёт")
///     >>> span, text[span.start:span.end] == span.text
///     (Span(start=3, end=7, text='идёт'), True)
///
/// Description:
///     Positions are offsets in the characters of a Python string, as in its slices. Spans are
///     immutable, compare by all three attributes and can be pickled
///
/// Arguments:
///     start (int): Position of the first character
///     end (int): Position after the last character
///     text (str): The piece of the text
#[pyclass(frozen, eq, hash, module = "anyseg")]
#[derive(PartialEq, Eq, Hash)]
struct Span {
    #[pyo3(get)]
    start: usize,
    #[pyo3(get)]
    end: usize,
    /// UTF-8, or the bytes of `Encoded::source` for a piece with lone surrogates
    bytes: Box<[u8]>,
}

#[pymethods]
impl Span {
    #[new]
    fn new(start: usize, end: usize, text: &Bound<'_, PyString>) -> PyResult<Self> {
        Ok(Span {
            start,
            end,
            bytes: Encoded::new(text)?.source().into(),
        })
    }

    #[getter]
    fn text<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyString>> {
        decoded(py, &self.bytes)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Span(start={}, end={}, text={})",
            self.start,
            self.end,
            self.text(py)?.repr()?
        ))
    }

    fn __reduce__<'py>(
        slf: &Bound<'py, Self>,
    ) -> PyResult<(Bound<'py, PyType>, Bound<'py, PyTuple>)> {
        let py = slf.py();
        let span = slf.get();
        let arguments = (span.start, span.end, span.text(py)?).into_pyobject(py)?;
        Ok((slf.get_type(), arguments))
    }
}

/// The spans with the pieces of `source`, the bytes of the string of `text`
fn spans(text: &str, source: &[u8], spans: Vec<anyseg::Span>) -> Vec<Span> {
    char_offsets(text, spans.iter().copied())
        .into_iter()
        .zip(spans)
        .map(|((start, end), span)| Span {
            start,
            end,
            bytes: source[span.start..span.end].into(),
        })
        .collect()
}

/// Segmenter of texts in one language
///
/// Example:
///     >>> from anyseg import Segmenter
///     >>> segmenter = Segmenter("ru")
///     >>> segmenter.tokenize("Ёж идёт")
///     [Span(start=0, end=2, text='Ёж'), Span(start=3, end=7, text='идёт')]
///     >>> [span.text for span in segmenter.sentenize("Ёж идёт. Кот спит в 1914 г. Затем")]
///     ['Ёж идёт.', 'Кот спит в 1914 г.', 'Затем']
///     >>> segmenter = Segmenter("ru", abbreviations=["сущ."], tokens=["C++"])
///     >>> [span.text for span in segmenter.tokenize("сущ. C++")]
///     ['сущ.', 'C++']
///
/// Description:
///     Tokens and sentences are spans of the text, which is never changed. A lone surrogate counts
///     as U+FFFD, and the spans keep it. A segmenter is immutable, can be shared between threads
///     and pickled, and equals the segmenters of the same language and lists
///
/// Arguments:
///     lang (str): ISO 639-1 code of the language: "ru", "es", "en"
///     abbreviations (Iterable[str] | None): More words that keep a period after them, given with
///         the period or without it, in any case
///     tokens (Iterable[str] | None): Strings that are one token each: they match as written where
///         a token would start and no letter or digit adjoins them; of several, the longest
///
/// Methods:
///     tokenize: Tokens of a text
///     sentenize: Sentences of a text
///     segment: Document of a text
///     pipe: Documents of texts
///     stream: Documents of the pieces of a file
///
/// Raises:
///     ValueError: If the language is not supported, an abbreviation is not a word of letters or a
///         token is empty, has whitespace or control characters or starts or ends with an invisible
///         separator
///     TypeError: If abbreviations or tokens is a string or holds something else
#[pyclass(frozen, eq, hash, module = "anyseg")]
#[derive(PartialEq, Eq, Hash)]
struct Segmenter {
    inner: anyseg::Segmenter,
}

/// The strings of an iterable that is not a string itself
fn strings(value: Option<&Bound<'_, PyAny>>, name: &str) -> PyResult<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_instance_of::<PyString>() {
        return Err(PyTypeError::new_err(format!(
            "{name} must be an iterable of strings, not a string"
        )));
    }
    value
        .try_iter()?
        .map(|item| item?.extract::<String>())
        .collect()
}

#[pymethods]
impl Segmenter {
    #[new]
    #[pyo3(signature = (lang, *, abbreviations = None, tokens = None))]
    fn new(
        py: Python<'_>,
        lang: &str,
        abbreviations: Option<Bound<'_, PyAny>>,
        tokens: Option<Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let Ok(inner) = anyseg::Segmenter::new(lang) else {
            let codes: Vec<&str> = anyseg::Language::ALL
                .iter()
                .map(|language| language.code())
                .collect();
            return Err(PyValueError::new_err(format!(
                "unsupported language {}, expected one of: {}",
                repr(py, lang)?,
                codes.join(", ")
            )));
        };
        let abbreviations = strings(abbreviations.as_ref(), "abbreviations")?;
        let tokens = strings(tokens.as_ref(), "tokens")?;
        let inner = inner
            .with_abbreviations(abbreviations)
            .and_then(|inner| inner.with_tokens(tokens));
        match inner {
            Ok(inner) => Ok(Segmenter { inner }),
            Err(anyseg::InvalidEntry::Abbreviation(word)) => Err(PyValueError::new_err(format!(
                "abbreviation {} is not a word of letters with an optional final period",
                repr(py, &word)?
            ))),
            Err(anyseg::InvalidEntry::Token(token)) => Err(PyValueError::new_err(format!(
                "token {} is empty, has whitespace or control characters or starts or ends with an invisible separator",
                repr(py, &token)?
            ))),
            Err(error) => Err(PyValueError::new_err(error.to_string())),
        }
    }

    /// ISO 639-1 code of the language
    #[getter]
    fn lang(&self) -> &'static str {
        self.inner.language().code()
    }

    /// Abbreviations added to the language, sorted: lowercase, without the period and the marks that
    /// the language leaves out of its lists
    #[getter]
    fn abbreviations<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.inner.abbreviations())
    }

    /// Strings that are one token each, sorted
    #[getter]
    fn tokens<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.inner.tokens())
    }

    /// Tokens of a text
    ///
    /// Description:
    ///     Whitespace, control characters and the invisible characters (zero width space, byte
    ///     order mark, and outside a word a soft hyphen, zero width (non-)joiner, word joiner and
    ///     the marks of the direction of text) separate tokens and are in none. Words keep their combining marks and soft hyphens;
    ///     numbers with decimal marks, dates and times, URLs, e-mail addresses, file names,
    ///     mentions, hashtags, emoticons and runs of emoji are one token each. Abbreviations and
    ///     initials keep their period, except at the end of a sentence. The lists and conventions
    ///     of the language decide which words are abbreviations and how hyphens, ranges, digit
    ///     groups, final marks and other marks inside a word split
    ///
    /// Arguments:
    ///     text (str): Text
    ///
    /// Returns:
    ///     list[Span]: Tokens in order
    fn tokenize<'py>(
        &self,
        py: Python<'py>,
        text: &Bound<'py, PyString>,
    ) -> PyResult<Bound<'py, PyList>> {
        with_str(text, |text, source| {
            let spans = detached(py, text.len() > DETACH, || {
                spans(text, source, self.inner.tokenize(text))
            });
            untracked_list(py, spans)
        })
    }

    /// Sentences of a text
    ///
    /// Description:
    ///     A sentence runs from the start of its first token to the end of its last. A paragraph,
    ///     the part of the text between blank lines, starts a sentence; inside it a sentence ends
    ///     at final marks (".", "?!", "...") with the closing quotes and brackets after them, when
    ///     the start of a sentence follows, such as a capital letter or a digit, maybe after a dash
    ///     or an opening quote. An abbreviation ends a sentence before a capital letter when the
    ///     language lists it or it follows a number, and an initial as a rule does not; the lists
    ///     and conventions of the language decide the rest. A line break starts a sentence before a
    ///     list item or a line of dialogue, at a line without words and after a line without final
    ///     punctuation before a capital letter, except in verse and in text wrapped at the width of
    ///     the page (a line of the paragraph goes on with a lowercase letter)
    ///
    /// Arguments:
    ///     text (str): Text
    ///
    /// Returns:
    ///     list[Span]: Sentences in order
    fn sentenize<'py>(
        &self,
        py: Python<'py>,
        text: &Bound<'py, PyString>,
    ) -> PyResult<Bound<'py, PyList>> {
        with_str(text, |text, source| {
            let spans = detached(py, text.len() > DETACH, || {
                spans(text, source, self.inner.sentenize(text))
            });
            untracked_list(py, spans)
        })
    }

    /// Document of a text
    ///
    /// Description:
    ///     Tokens as tokenize gives them, their words, sentences as sentenize gives them,
    ///     paragraphs and their lines. A token holds one word, except where the language joins
    ///     several in one token: Spanish "del" is "de" and "el", English "don't" is "do" and
    ///     "n't"; a string of the list tokens stays one word. Outside verse, in a paragraph where
    ///     some line goes on with a lowercase letter, a line that does not start a sentence is a
    ///     wrap at the width of the page ("typeset"); other lines are breaks of the author
    ///
    /// Arguments:
    ///     text (str): Text
    ///
    /// Returns:
    ///     Document: Segmented text
    fn segment<'py>(
        &self,
        py: Python<'py>,
        text: Bound<'py, PyString>,
    ) -> PyResult<Bound<'py, Document>> {
        let parts = with_str(&text, |text, _| {
            Ok(detached(py, text.len() > DETACH, || {
                Parts::new(self.inner.segment(text))
            }))
        })?;
        untracked(py, Document::new(parts, &text)?)
    }

    /// Documents of texts
    ///
    /// Description:
    ///     The documents of segment in the order of the texts. The texts are taken from the
    ///     iterable as the documents are asked for, batch_size at a time, and a batch is segmented
    ///     without the GIL on up to threads threads, at most one per core and per 4 KB of the
    ///     batch. A text that is not a string raises its error after the documents of the texts
    ///     before it, and ends the iteration; so does an error of the iterable, except that an
    ///     interrupt comes at once. The iterator is not thread-safe: a call while another runs
    ///     raises ValueError
    ///
    /// Arguments:
    ///     texts (Iterable[str]): Texts
    ///     threads (int): Number of threads that segment a batch
    ///     batch_size (int): Number of texts in a batch
    ///
    /// Returns:
    ///     Iterator[Document]: Documents in order
    ///
    /// Raises:
    ///     ValueError: If threads or batch_size is less than 1
    ///     TypeError: If texts is a string or not iterable, or a text is not a string
    #[pyo3(signature = (texts, *, threads = 1, batch_size = 1000))]
    fn pipe<'py>(
        slf: &Bound<'py, Self>,
        texts: &Bound<'py, PyAny>,
        #[pyo3(from_py_with = clamped)] threads: isize,
        #[pyo3(from_py_with = clamped)] batch_size: isize,
    ) -> PyResult<Bound<'py, Pipe>> {
        if texts.is_instance_of::<PyString>() {
            return Err(PyTypeError::new_err(
                "texts must be an iterable of strings, not a string",
            ));
        }
        for (name, value) in [("threads", threads), ("batch_size", batch_size)] {
            if value < 1 {
                return Err(PyValueError::new_err(format!(
                    "{name} must be at least 1, not {value}"
                )));
            }
        }
        let pipe = Pipe {
            segmenter: slf.clone().unbind(),
            threads: threads as usize,
            batch_size: batch_size as usize,
            state: Mutex::new(Batches {
                texts: Some(texts.try_iter()?.unbind()),
                taken: 0,
                ready: VecDeque::new(),
                error: None,
            }),
        };
        Bound::new(slf.py(), pipe)
    }

    /// Documents of the pieces of a file
    ///
    /// Description:
    ///     The file is read as the documents are asked for, without reading it whole: complete
    ///     paragraphs come in pieces of about 64 KiB, and a paragraph without blank lines longer
    ///     than 256 KiB in pieces of whole sentences. The documents have the sentences and words of
    ///     the whole text, except next to the cuts of a paragraph that long, as the page of the
    ///     command anyseg says (https://sergeyshk.github.io/anySeg/cli/); so that the memory does
    ///     not grow with the text, a sentence or a word longer than 256 KiB is cut, and a run of
    ///     whitespace that long at the start of a line is left out. The iterator tells where the
    ///     last document starts in the text of the file, whether it goes on with the paragraph of
    ///     the document before it and whether its paragraph goes on in the next one. A file in
    ///     binary mode is read as UTF-8, and gives a complete paragraph as soon as it comes, from a
    ///     pipe as well; in text mode a read waits for 64 KiB or the end. The documents are
    ///     segmented without the GIL; the iterator is not thread-safe: a call while another runs
    ///     raises ValueError
    ///
    /// Arguments:
    ///     file (SupportsRead[str] | SupportsRead[bytes]): File open for reading, in text or
    ///         binary mode, or another object whose read(size) gives strings or bytes
    ///
    /// Returns:
    ///     Stream: Iterator over the documents in order
    ///
    /// Raises:
    ///     TypeError: If the file has no method read
    ///
    /// Example:
    ///     >>> import io
    ///     >>> from anyseg import Segmenter
    ///     >>> file = io.StringIO("Ёж идёт.\n\nКот спит.\n" * 3000)
    ///     >>> stream = Segmenter("ru").stream(file)
    ///     >>> sum(len(document.sentences) for document in stream)
    ///     6000
    fn stream<'py>(
        &self,
        py: Python<'py>,
        file: Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, Stream>> {
        if !file.hasattr("read")? {
            let name = file.get_type().name()?;
            return Err(PyTypeError::new_err(format!(
                "file must have a method read, {name} has none"
            )));
        }
        let error = Arc::new(Mutex::new(None));
        let reader = FileReader {
            // read1 of a buffered binary file gives what has come without waiting for the whole size, from a pipe or a
            // terminal; a reader of codecs passes read1 to the bytes under it
            method: if file.is_instance(&py.import("io")?.getattr("BufferedIOBase")?)? {
                "read1"
            } else {
                "read"
            },
            file: file.clone().unbind(),
            pending: Vec::new(),
            at: 0,
            error: Arc::clone(&error),
        };
        let stream = Stream {
            file: file.unbind(),
            error,
            state: Mutex::new(Streaming {
                pieces: Some(anyseg::Stream::new(self.inner.clone(), reader)),
                start: 0,
                continued: false,
                cut: false,
            }),
        };
        Bound::new(py, stream)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let mut out = format!("Segmenter({}", repr(py, self.lang())?);
        for (name, list) in [
            ("abbreviations", self.abbreviations(py)?),
            ("tokens", self.tokens(py)?),
        ] {
            if !list.is_empty() {
                out.push_str(&format!(", {name}={}", list.repr()?));
            }
        }
        out.push(')');
        Ok(out)
    }

    fn __reduce__<'py>(
        slf: &Bound<'py, Self>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        let py = slf.py();
        let segmenter = slf.get();
        let lists = PyDict::new(py);
        lists.set_item("abbreviations", segmenter.abbreviations(py)?)?;
        lists.set_item("tokens", segmenter.tokens(py)?)?;
        let new = py.import("copyreg")?.getattr("__newobj_ex__")?;
        let arguments = (slf.get_type(), (segmenter.lang(),), lists).into_pyobject(py)?;
        Ok((new, arguments))
    }
}

/// The bytes of a file of Python, read with its method read1 or read: strings in UTF-8
struct FileReader {
    method: &'static str,
    file: Py<PyAny>,
    /// What the last read gave and was not taken yet
    pending: Vec<u8>,
    at: usize,
    /// The error of Python that stopped the reading, for the iterator to raise
    error: Arc<Mutex<Option<PyErr>>>,
}

impl std::io::Read for FileReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.at == self.pending.len() {
            let read = Python::attach(|py| -> PyResult<Vec<u8>> {
                let chunk = self.file.bind(py).call_method1(self.method, (1 << 16,))?;
                if let Ok(bytes) = chunk.cast::<PyBytes>() {
                    return Ok(bytes.as_bytes().to_vec());
                }
                match chunk.cast::<PyString>() {
                    // A lone surrogate reads as U+FFFD, as in segment: one character and three bytes as well
                    Ok(text) => Ok(Encoded::new(text)?.text().as_bytes().to_vec()),
                    Err(_) => Err(PyTypeError::new_err(format!(
                        "read of the file gave {}, not str or bytes",
                        chunk.get_type().name()?
                    ))),
                }
            });
            match read {
                Ok(bytes) => (self.pending, self.at) = (bytes, 0),
                Err(error) => {
                    *self.error.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                    return Err(std::io::Error::other("the file failed"));
                }
            }
        }
        let count = buffer.len().min(self.pending.len() - self.at);
        buffer[..count].copy_from_slice(&self.pending[self.at..self.at + count]);
        self.at += count;
        Ok(count)
    }
}

/// Iterator over the documents of the pieces of a file, made by `Segmenter.stream`
///
/// Description:
///     start, continued and cut tell about the last document given: where its text starts in the
///     text of the file, in characters, whether its first paragraph goes on with the last one of
///     the document before it, a paragraph without blank lines longer than 256 KiB, and whether
///     its last paragraph goes on in the next document. The first line of a document that goes on
///     with a paragraph has no break_before, as the first line of a paragraph; the text of a
///     document cut in a paragraph ends with the whitespace after the cut. Written by to_conllu with
///     continued and cut, the documents are CoNLL-U that reads back as the whole text
#[pyclass(frozen, module = "anyseg")]
struct Stream {
    file: Py<PyAny>,
    error: Arc<Mutex<Option<PyErr>>>,
    state: Mutex<Streaming>,
}

struct Streaming {
    /// `None` once the file ends or fails
    pieces: Option<anyseg::Stream<anyseg::Segmenter, FileReader>>,
    start: usize,
    continued: bool,
    cut: bool,
}

#[pymethods]
impl Stream {
    fn __iter__(slf: Bound<'_, Self>) -> Bound<'_, Self> {
        slf
    }

    fn __next__<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, Document>>> {
        // As a generator: a call while another runs, in this thread or another, is an error, not a wait
        let Some(mut state) = self.state() else {
            return Err(PyValueError::new_err("the stream is already running"));
        };
        let Some(pieces) = state.pieces.as_mut() else {
            return Ok(None);
        };
        let next = py.detach(|| {
            pieces.next().map(|piece| {
                piece.map(|piece| {
                    (
                        piece.char_start,
                        piece.continued,
                        piece.cut,
                        Parts::new(piece.document),
                    )
                })
            })
        });
        match next {
            None => {
                state.pieces = None;
                Ok(None)
            }
            Some(Ok((start, continued, cut, parts))) => {
                (state.start, state.continued, state.cut) = (start, continued, cut);
                drop(state);
                let text = PyString::new(py, parts.inner.text());
                untracked(py, Document::new(parts, &text)?).map(Some)
            }
            Some(Err(error)) => {
                state.pieces = None;
                let raised = self
                    .error
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                Err(raised.unwrap_or_else(|| match error.kind() {
                    std::io::ErrorKind::InvalidData => PyValueError::new_err(error.to_string()),
                    _ => error.into(),
                }))
            }
        }
    }

    /// Position of the first character of the last document in the text of the file
    #[getter]
    fn start(&self) -> usize {
        self.state().map_or(0, |state| state.start)
    }

    /// The first paragraph of the last document goes on with the last one of the document before it
    #[getter]
    fn continued(&self) -> bool {
        self.state().is_some_and(|state| state.continued)
    }

    /// The last paragraph of the last document goes on in the next one, cut by the length of a piece
    #[getter]
    fn cut(&self) -> bool {
        self.state().is_some_and(|state| state.cut)
    }

    fn __reduce__(slf: &Bound<'_, Self>) -> PyResult<()> {
        Err(not_picklable(slf.as_any())?)
    }

    // The file is any object, which may hold the stream itself; the reader holds it too until the stream ends
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.file)?;
        if self.state().is_some_and(|state| state.pieces.is_some()) {
            visit.call(&self.file)?;
        }
        Ok(())
    }

    fn __clear__(&self) {
        if let Some(mut state) = self.state() {
            state.pieces = None;
        }
    }
}

impl Stream {
    /// The state, unless a call holds it
    fn state(&self) -> Option<MutexGuard<'_, Streaming>> {
        match self.state.try_lock() {
            Ok(state) => Some(state),
            Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

/// Iterator over the documents of texts, made by `Segmenter.pipe`
#[pyclass(frozen, module = "anyseg")]
struct Pipe {
    segmenter: Py<Segmenter>,
    threads: usize,
    batch_size: usize,
    state: Mutex<Batches>,
}

struct Batches {
    /// `None` once the texts end or fail
    texts: Option<Py<PyIterator>>,
    /// The number of texts taken so far
    taken: usize,
    ready: VecDeque<Document>,
    /// The error of the text after the ready documents
    error: Option<PyErr>,
}

#[pymethods]
impl Pipe {
    fn __iter__(slf: Bound<'_, Self>) -> Bound<'_, Self> {
        slf
    }

    fn __next__<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, Document>>> {
        // As a generator: a call while another runs, in this thread or another, is an error, not a wait
        let Some(mut state) = self.state() else {
            return Err(PyValueError::new_err("the pipe is already running"));
        };
        if state.ready.is_empty() && state.error.is_none() && state.texts.is_some() {
            self.fill(py, &mut state)?;
        }
        // An interrupt or an exit does not wait for the documents of the texts before it
        if let Some(error) = state
            .error
            .take_if(|error| !error.is_instance_of::<PyException>(py))
        {
            return Err(error);
        }
        if let Some(document) = state.ready.pop_front() {
            return untracked(py, document).map(Some);
        }
        state.error.take().map_or(Ok(None), Err)
    }

    fn __reduce__(slf: &Bound<'_, Self>) -> PyResult<()> {
        Err(not_picklable(slf.as_any())?)
    }

    // The texts are any iterator, which may hold the pipe itself
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.segmenter)?;
        if let Some(state) = self.state() {
            visit.call(&state.texts)?;
            for document in &state.ready {
                visit.call(&document.text)?;
            }
        }
        Ok(())
    }

    fn __clear__(&self) {
        if let Some(mut state) = self.state() {
            state.texts = None;
            state.ready.clear();
            state.error = None;
        }
    }
}

impl Pipe {
    /// The state, unless a call holds it
    fn state(&self) -> Option<MutexGuard<'_, Batches>> {
        match self.state.try_lock() {
            Ok(state) => Some(state),
            Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    /// Takes the next batch of texts and segments it into ready documents
    fn fill(&self, py: Python<'_>, state: &mut Batches) -> PyResult<()> {
        let Some(texts) = state.texts.as_ref() else {
            return Ok(());
        };
        let mut texts = texts.bind(py).clone();
        let mut strings = Vec::new();
        let mut failure = None;
        while strings.len() < self.batch_size {
            match texts.next() {
                None => break,
                Some(Err(error)) => {
                    failure = Some(error);
                    break;
                }
                Some(Ok(item)) => match item.cast_into::<PyString>() {
                    Ok(text) => strings.push(text),
                    Err(error) => {
                        let name = error.into_inner().get_type().name()?;
                        failure = Some(PyTypeError::new_err(format!(
                            "text {} is {name}, not a string",
                            state.taken + strings.len()
                        )));
                        break;
                    }
                },
            }
        }
        let mut encoded = Vec::with_capacity(strings.len());
        for text in &strings {
            match Encoded::new(text) {
                Ok(text) => encoded.push(text),
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        let views: Vec<&str> = encoded.iter().map(Encoded::text).collect();
        let segmenter = &self.segmenter.get().inner;
        let parts = py.detach(|| segment_all(segmenter, &views, self.threads));
        state.taken += parts.len();
        for (parts, text) in parts.into_iter().zip(&strings) {
            state.ready.push_back(Document::new(parts, text)?);
        }
        if failure.is_some() || strings.len() < self.batch_size {
            state.texts = None;
        }
        state.error = failure;
        Ok(())
    }
}

/// The number of threads that run at once on this machine
fn cores() -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, usize::from))
}

/// The parts of the documents of texts in order, segmented on up to `threads` threads
fn segment_all(segmenter: &anyseg::Segmenter, texts: &[&str], threads: usize) -> Vec<Parts> {
    let segment = |text: &str| Parts::new(segmenter.segment(text));
    // A thread costs about as much as segmenting a short text: at most one per core and per DETACH bytes
    let size: usize = texts.iter().map(|text| text.len()).sum();
    let threads = threads.min(cores()).min(texts.len()).min(size / DETACH + 1);
    if threads <= 1 {
        return texts.iter().map(|text| segment(text)).collect();
    }
    // Every thread takes the next text, so that a long text does not hold up the others
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(text) = texts.get(index) else {
                return done;
            };
            done.push((index, segment(text)));
        }
    };
    let mut done: Vec<(usize, Parts)> = std::thread::scope(|scope| {
        // The calling thread works too, and a thread that the system refuses is one less
        let workers: Vec<_> = (1..threads)
            .filter_map(|_| std::thread::Builder::new().spawn_scoped(scope, work).ok())
            .collect();
        let mut done = work();
        for worker in workers {
            done.extend(
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            );
        }
        done
    });
    done.sort_unstable_by_key(|&(index, _)| index);
    done.into_iter().map(|(_, parts)| parts).collect()
}

/// Segmented text: tokens, words, sentences, paragraphs and lines
///
/// Example:
///     >>> from anyseg import Document, Segmenter
///     >>> doc = Segmenter("ru").segment("Ёж идёт домой\n\nКот спит")
///     >>> doc.tokens[1], doc.sentences[1].text
///     (Token(start=3, end=7, text='идёт'), 'Кот спит')
///     >>> doc.set_columns(upos=["NOUN", "VERB", "ADV", "NOUN", "VERB"], head=[2, 0, 2, 2, 0])
///     >>> doc.words[1]
///     Word(id=2, form='идёт', upos='VERB', head=0)
///     >>> doc = Document.from_tokens("Ёж идёт\n\nдомой", [0, 3, 9], [2, 7, 14])
///     >>> [sentence.text for sentence in doc.sentences]
///     ['Ёж идёт', 'домой']
///
/// Description:
///     The text is never changed: tokens are its spans, and positions are offsets in the
///     characters of the Python string. A token holds one word or, for a multiword token,
///     several; words have the columns of CoNLL-U, empty until set. Sentences hold whole tokens,
///     paragraphs (the parts of the text between blank lines) hold whole sentences, and lines are
///     those of the paragraphs. Tokens, words and the other parts are views of the document;
///     set_columns is its only change, and a document can be shared between threads and pickled
///
/// Methods:
///     column: Values of a column of the words
///     set_columns: Set columns of the words
///     from_tokens: Document of the tokens of a text
///     with_words: Document with other words in some tokens
///     with_sentences: Document with other sentences
///     slice: Document of a part of the text
///     to_conllu: Document in CoNLL-U
#[pyclass(frozen, module = "anyseg")]
struct Document {
    /// The columns, the forms of words that differ from their tokens and CoNLL-U; the views read the rest from
    /// the fields that never change, without the lock, which threads would contend for
    inner: RwLock<anyseg::Document>,
    text: Py<PyString>,
    /// Character offsets of the tokens and the lines
    tokens: Vec<(usize, usize)>,
    lines: Vec<(usize, usize)>,
    structure: Structure,
}

/// The parts of a document that never change
struct Structure {
    /// The first token of every sentence, and the number of tokens
    sentence_tokens: Vec<usize>,
    /// The first sentence of every paragraph, and the number of sentences
    paragraph_sentences: Vec<usize>,
    /// The first word of every token and the number of words, and the token of every word, shared with the document;
    /// both empty when every token is one word
    token_words: Arc<[usize]>,
    word_tokens: Arc<[usize]>,
    breaks: Vec<Option<anyseg::LineBreak>>,
    /// Some word has a form other than the text of its token: found when a form is first read
    forms: OnceLock<bool>,
    /// The text of the core has U+FFFD, as a lone surrogate reads there: found when a form is first read
    replaced: OnceLock<bool>,
}

impl Structure {
    fn new(inner: &anyseg::Document) -> Self {
        let tokens = inner.tokens().len();
        let sentences = inner.sentence_count();
        let (token_words, word_tokens) = inner.word_maps();
        Structure {
            sentence_tokens: (0..sentences)
                .map(|sentence| inner.sentence(sentence).tokens.start)
                .chain([tokens])
                .collect(),
            paragraph_sentences: (0..inner.paragraph_count())
                .map(|paragraph| inner.paragraph(paragraph).sentences.start)
                .chain([sentences])
                .collect(),
            token_words,
            word_tokens,
            breaks: inner.lines().iter().map(|line| line.break_before).collect(),
            forms: OnceLock::new(),
            replaced: OnceLock::new(),
        }
    }

    fn token_count(&self) -> usize {
        self.sentence_tokens.last().copied().unwrap_or(0)
    }

    fn word_count(&self) -> usize {
        if self.word_tokens.is_empty() {
            self.token_count()
        } else {
            self.word_tokens.len()
        }
    }

    fn sentence_count(&self) -> usize {
        self.sentence_tokens.len().saturating_sub(1)
    }

    fn paragraph_count(&self) -> usize {
        self.paragraph_sentences.len().saturating_sub(1)
    }

    /// The first word of a token, or the number of words after the last token
    fn first_word(&self, token: usize) -> usize {
        if self.token_words.is_empty() {
            token
        } else {
            self.token_words[token]
        }
    }

    fn token_words(&self, token: usize) -> Range<usize> {
        self.first_word(token)..self.first_word(token + 1)
    }

    fn word_token(&self, word: usize) -> usize {
        if self.word_tokens.is_empty() {
            word
        } else {
            self.word_tokens[word]
        }
    }

    fn sentence_tokens(&self, sentence: usize) -> Range<usize> {
        self.sentence_tokens[sentence]..self.sentence_tokens[sentence + 1]
    }

    fn sentence_words(&self, sentence: usize) -> Range<usize> {
        let tokens = self.sentence_tokens(sentence);
        self.first_word(tokens.start)..self.first_word(tokens.end)
    }

    fn token_sentence(&self, token: usize) -> usize {
        self.sentence_tokens
            .partition_point(|&start| start <= token)
            - 1
    }

    fn paragraph_sentences(&self, paragraph: usize) -> Range<usize> {
        self.paragraph_sentences[paragraph]..self.paragraph_sentences[paragraph + 1]
    }

    fn paragraph_tokens(&self, paragraph: usize) -> Range<usize> {
        let sentences = self.paragraph_sentences(paragraph);
        self.sentence_tokens[sentences.start]..self.sentence_tokens[sentences.end]
    }

    fn sentence_paragraph(&self, sentence: usize) -> usize {
        self.paragraph_sentences
            .partition_point(|&start| start <= sentence)
            - 1
    }
}

/// A document of the core with the character offsets of its tokens and lines and its structure, made without the
/// GIL
struct Parts {
    inner: anyseg::Document,
    tokens: Vec<(usize, usize)>,
    lines: Vec<(usize, usize)>,
    structure: Structure,
}

impl Parts {
    fn new(inner: anyseg::Document) -> Self {
        let tokens = char_offsets(inner.text(), inner.tokens().iter().copied());
        let lines = char_offsets(inner.text(), inner.lines().iter().map(|line| line.span));
        let structure = Structure::new(&inner);
        Parts {
            inner,
            tokens,
            lines,
            structure,
        }
    }
}

impl Document {
    /// The document with the string it was made from, or a new one: a subclass of `str` may have attributes,
    /// and a cycle through them and the untracked views would never be collected
    fn new(parts: Parts, text: &Bound<'_, PyString>) -> PyResult<Self> {
        let text = if text.is_exact_instance_of::<PyString>() {
            text.clone().unbind()
        } else {
            // SAFETY: the object is a live string, and the function returns a new exact string or null with an error
            // set
            unsafe {
                Bound::from_owned_ptr_or_err(text.py(), ffi::PyUnicode_FromObject(text.as_ptr()))?
                    .cast_into_unchecked::<PyString>()
                    .unbind()
            }
        };
        Ok(Document {
            inner: RwLock::new(parts.inner),
            text,
            tokens: parts.tokens,
            lines: parts.lines,
            structure: parts.structure,
        })
    }

    /// The text of the document between two character offsets
    fn piece<'py>(
        &self,
        py: Python<'py>,
        (start, end): (usize, usize),
    ) -> PyResult<Bound<'py, PyString>> {
        substring(self.text.bind(py), start, end)
    }

    fn read(&self) -> RwLockReadGuard<'_, anyseg::Document> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// The form of a word; the text of its token is a piece of the string itself, with its lone surrogates
    fn form<'py>(&self, py: Python<'py>, word: usize) -> PyResult<Bound<'py, PyString>> {
        let token = self.structure.word_token(word);
        if self.has_forms() {
            let replaced = self.has_replaced();
            let inner = self.read();
            let form = inner.form(word);
            if !replaced || !std::ptr::eq(form, inner.tokens()[token].slice(inner.text())) {
                return Ok(PyString::new(py, form));
            }
        }
        self.piece(py, self.tokens[token])
    }

    fn has_replaced(&self) -> bool {
        *self
            .structure
            .replaced
            .get_or_init(|| self.read().text().contains('\u{FFFD}'))
    }

    /// Some word has a form other than the text of its token
    fn has_forms(&self) -> bool {
        *self.structure.forms.get_or_init(|| {
            let inner = self.read();
            (0..inner.word_count()).any(|word| {
                let token = inner.tokens()[inner.word_token(word)].slice(inner.text());
                !std::ptr::eq(inner.form(word), token)
            })
        })
    }

    fn cover(&self, tokens: &Range<usize>) -> (usize, usize) {
        (self.tokens[tokens.start].0, self.tokens[tokens.end - 1].1)
    }

    /// The byte offset in the text of the core of a character offset, counted from the nearest token boundary
    /// before it, so that the cost is that of the space between tokens
    fn byte_offset(&self, inner: &anyseg::Document, position: usize) -> usize {
        let after = self.tokens.partition_point(|&(start, _)| start <= position);
        let (char, byte) = match after.checked_sub(1) {
            None => (0, 0),
            Some(token) => {
                let ((start, end), span) = (self.tokens[token], inner.tokens()[token]);
                if end <= position {
                    (end, span.end)
                } else {
                    (start, span.start)
                }
            }
        };
        let text = inner.text();
        text[byte..]
            .char_indices()
            .nth(position - char)
            .map_or(text.len(), |(offset, _)| byte + offset)
    }

    /// A new document made by a change of the core one, with the same text, tokens and lines
    fn changed<'py>(
        slf: &Bound<'py, Self>,
        change: impl Send + FnOnce(anyseg::Document) -> Result<anyseg::Document, anyseg::DocumentError>,
    ) -> PyResult<Bound<'py, Document>> {
        let py = slf.py();
        let doc = slf.get();
        let text = doc.text.bind(py);
        let inner = detached(py, length(text) > DETACH, || change(doc.read().clone()))
            .map_err(|error| PyValueError::new_err(error.to_string()))?;
        let parts = Parts {
            structure: Structure::new(&inner),
            inner,
            tokens: doc.tokens.clone(),
            lines: doc.lines.clone(),
        };
        untracked(py, Document::new(parts, text)?)
    }
}

/// A column of the core from a list of strings, without a copy of its values on the way
fn checked_column(
    column: Column,
    values: &Bound<'_, PyAny>,
    words: usize,
) -> PyResult<CheckedColumn> {
    let values = values.extract::<Vec<Option<Bound<'_, PyString>>>>()?;
    let mut failure = None;
    let strings = values.iter().map(|value| {
        value
            .as_ref()
            .and_then(|value| value.to_str().map_err(|error| failure = Some(error)).ok())
    });
    let checked = CheckedColumn::new(column, strings, words);
    if let Some(error) = failure {
        return Err(error);
    }
    checked.map_err(|error| PyValueError::new_err(error.to_string()))
}

/// The words of tokens from a mapping, in the order of the tokens; `what` names a token in an error
fn words_of_tokens(words: &Bound<'_, PyAny>, what: &str) -> PyResult<Vec<(usize, Vec<String>)>> {
    let words = words
        .cast::<PyMapping>()
        .map_err(|_| PyTypeError::new_err("words must be a mapping of tokens to their forms"))?;
    let mut tokens = Vec::new();
    for item in words.items()?.iter() {
        let (token, forms): (Bound<'_, PyAny>, Vec<String>) = item.extract()?;
        let token = clamped(&token)?;
        let token = usize::try_from(token)
            .map_err(|_| PyValueError::new_err(format!("{what} {token} is not in the document")))?;
        tokens.push((token, forms));
    }
    tokens.sort_unstable_by_key(|(token, _)| *token);
    Ok(tokens)
}

/// Sentence starts as indices of tokens
fn token_indices(starts: Vec<isize>) -> PyResult<Vec<usize>> {
    starts
        .into_iter()
        .map(|start| {
            usize::try_from(start).map_err(|_| {
                PyValueError::new_err("sentence starts must be increasing token indices")
            })
        })
        .collect()
}

/// The parts of a document of the tokens given in characters, checked
fn parts_of_tokens(
    string: &str,
    starts: &[isize],
    ends: &[isize],
    sentence_starts: Option<&[usize]>,
    words: Option<Vec<(usize, Vec<String>)>>,
) -> PyResult<Parts> {
    let length = string.chars().count() as isize;
    let mut previous = 0;
    for (index, (&start, &end)) in starts.iter().zip(ends).enumerate() {
        let message = if start < 0 {
            "starts before the text"
        } else if start >= end {
            "is empty"
        } else if end > length {
            "ends after the text"
        } else if start < previous {
            "overlaps or precedes the token before it"
        } else {
            previous = end;
            continue;
        };
        return Err(PyValueError::new_err(format!("token {index}: {message}")));
    }
    let mut offsets = string
        .char_indices()
        .map(|(offset, _)| offset)
        .chain([string.len()]);
    let (mut char, mut byte) = (0, offsets.next().unwrap_or(0));
    let mut to_byte = |position: usize| {
        while char < position {
            byte = offsets.next().unwrap_or(string.len());
            char += 1;
        }
        byte
    };
    let tokens = starts
        .iter()
        .zip(ends)
        .map(|(&start, &end)| anyseg::Span {
            start: to_byte(start as usize),
            end: to_byte(end as usize),
        })
        .collect();
    let inner = anyseg::Document::from_tokens(string.to_owned(), tokens, sentence_starts)
        .and_then(|document| document.with_multiword_tokens(words.unwrap_or_default()))
        .map_err(|error| PyValueError::new_err(error.to_string()))?;
    Ok(Parts::new(inner))
}

#[pymethods]
impl Document {
    #[getter]
    fn text(&self, py: Python<'_>) -> Py<PyString> {
        self.text.clone_ref(py)
    }

    #[getter]
    fn tokens<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, Tokens>> {
        let end = slf.get().tokens.len();
        untracked(slf.py(), Tokens::new(slf, 0..end))
    }

    #[getter]
    fn words<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, Words>> {
        let end = slf.get().structure.word_count();
        untracked(slf.py(), Words::new(slf, 0..end))
    }

    /// Tokens of several words, in order
    #[getter]
    fn multiword_tokens<'py>(slf: &Bound<'py, Self>) -> PyResult<Vec<Bound<'py, Token>>> {
        let structure = &slf.get().structure;
        if structure.token_words.is_empty() {
            return Ok(Vec::new());
        }
        (0..structure.token_words.len() - 1)
            .filter(|&index| structure.token_words[index + 1] - structure.token_words[index] > 1)
            .map(|index| {
                untracked(
                    slf.py(),
                    Token {
                        doc: slf.clone().unbind(),
                        index,
                    },
                )
            })
            .collect()
    }

    #[getter]
    fn sentences<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, Sentences>> {
        let end = slf.get().structure.sentence_count();
        untracked(slf.py(), Sentences::new(slf, 0..end))
    }

    #[getter]
    fn paragraphs<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, Paragraphs>> {
        let end = slf.get().structure.paragraph_count();
        untracked(slf.py(), Paragraphs::new(slf, 0..end))
    }

    #[getter]
    fn lines<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, Lines>> {
        let end = slf.get().lines.len();
        untracked(slf.py(), Lines::new(slf, 0..end))
    }

    /// Values of a column of the words
    ///
    /// Arguments:
    ///     name (str): Column of CoNLL-U: form, lemma, upos, xpos, feats, head, deprel, deps
    ///         or misc
    ///
    /// Returns:
    ///     list[str | None] | list[int | None]: One value per word, None for an empty one; heads
    ///         are numbers
    ///
    /// Raises:
    ///     ValueError: If there is no such column
    fn column<'py>(&self, py: Python<'py>, name: &str) -> PyResult<Bound<'py, PyList>> {
        if name == "form" {
            let forms = if self.has_forms() && !self.has_replaced() {
                let inner = self.read();
                (0..inner.word_count())
                    .map(|word| PyString::new(py, inner.form(word)))
                    .collect::<Vec<_>>()
            } else {
                (0..self.structure.word_count())
                    .map(|word| self.form(py, word))
                    .collect::<PyResult<Vec<_>>>()?
            };
            return PyList::new(py, forms);
        }
        // Strings and integers only under the lock: a list may start a collection, whose finalizers may
        // release the GIL to a thread that waits for the lock
        let values: Vec<Bound<'py, PyAny>> = {
            let inner = self.read();
            let words = 0..inner.word_count();
            match name {
                "head" => words
                    .map(|word| inner.head(word).into_bound_py_any(py))
                    .collect::<PyResult<_>>()?,
                _ => match Column::from_name(name) {
                    Some(column) => words
                        .map(|word| inner.column(column, word).into_bound_py_any(py))
                        .collect::<PyResult<_>>()?,
                    None => {
                        return Err(PyValueError::new_err(format!(
                            "unknown column {}, expected one of: {COLUMNS}",
                            repr(py, name)?
                        )));
                    }
                },
            }
        };
        PyList::new(py, values)
    }

    /// Set columns of the words
    ///
    /// Description:
    ///     All columns are set at once, or none if a value is wrong. None empties a value; the
    ///     forms come from the tokens and cannot be set
    ///
    /// Arguments:
    ///     **columns (list[str | None] | list[int | None]): One value per word for every column:
    ///         lemma, upos, xpos, feats, head, deprel, deps or misc; a head is 0 or the ID of a
    ///         word of its sentence
    ///
    /// Raises:
    ///     ValueError: If there is no such column, a list has not one value per word, a value is
    ///         empty, a lemma or MISC holds a tab or a line break or another value holds
    ///         whitespace, or a head is out of its sentence
    ///     TypeError: If a value is neither a string nor None, or a head is not an integer
    #[pyo3(signature = (**columns))]
    fn set_columns(&self, py: Python<'_>, columns: Option<&Bound<'_, PyDict>>) -> PyResult<()> {
        let mut values = Vec::new();
        let mut heads = None;
        for (name, column) in columns.into_iter().flatten() {
            let name: String = name.extract()?;
            if name == "head" {
                let mut converted = Vec::new();
                for (word, head) in column
                    .extract::<Vec<Option<Bound<'_, PyAny>>>>()?
                    .into_iter()
                    .enumerate()
                {
                    let Some(head) = head else {
                        converted.push(None);
                        continue;
                    };
                    let id = match head.extract::<i64>() {
                        Ok(id) => u32::try_from(id).ok(),
                        Err(error) if error.is_instance_of::<PyOverflowError>(py) => None,
                        Err(error) => return Err(error),
                    };
                    let Some(id) = id else {
                        return Err(PyValueError::new_err(format!(
                            "head of word {word} is {head}, not 0 or a word ID"
                        )));
                    };
                    converted.push(Some(id));
                }
                heads = Some(converted);
            } else if let Some(column_name) = Column::from_name(&name) {
                let words = self.structure.word_count();
                values.push(checked_column(column_name, &column, words)?);
            } else {
                return Err(PyValueError::new_err(format!(
                    "{} cannot be set, expected: {}",
                    repr(py, &name)?,
                    COLUMNS.replace("form, ", "")
                )));
            }
        }
        // The writer waits for the lock without the GIL, so that the readers holding it can finish
        py.detach(|| {
            self.inner
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .set_checked_columns(values, heads)
        })
        .map_err(|error| PyValueError::new_err(error.to_string()))
    }

    /// Document of the tokens of a text
    ///
    /// Description:
    ///     A token holds one word, except those given in words. Paragraphs are the parts of the
    ///     text between blank lines, and every paragraph starts a sentence; without sentence
    ///     starts a paragraph is one sentence
    ///
    /// Arguments:
    ///     text (str): Text
    ///     starts (list[int]): Positions of the first characters of the tokens
    ///     ends (list[int]): Positions after their last characters
    ///     sentence_starts (list[int] | None): Indices of the tokens that start sentences
    ///     words (Mapping[int, Sequence[str]] | None): Forms of the words of the multiword tokens,
    ///         by the index of the token
    ///
    /// Returns:
    ///     Document: Document of the tokens
    ///
    /// Raises:
    ///     ValueError: If the lists differ in length, a token is empty, out of the text, overlaps
    ///         the token before it, starts or ends with whitespace or runs over a paragraph
    ///         boundary, the text between the tokens holds anything but whitespace, the
    ///         sentence starts are not increasing token indices, words names a token that is
    ///         not in the document or has fewer than two forms, or a form is empty or holds a
    ///         tab or a line break
    ///     TypeError: If a list holds something other than integers, or words is not a mapping
    ///         of integers to sequences of strings
    #[staticmethod]
    #[pyo3(signature = (text, starts, ends, *, sentence_starts=None, words=None))]
    fn from_tokens<'py>(
        text: Bound<'py, PyString>,
        #[pyo3(from_py_with = clamped_list)] starts: Vec<isize>,
        #[pyo3(from_py_with = clamped_list)] ends: Vec<isize>,
        #[pyo3(from_py_with = optional_clamped_list)] sentence_starts: Option<Vec<isize>>,
        words: Option<Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, Document>> {
        if starts.len() != ends.len() {
            return Err(PyValueError::new_err(format!(
                "{} starts and {} ends",
                starts.len(),
                ends.len()
            )));
        }
        let sentence_starts = sentence_starts.map(token_indices).transpose()?;
        let words = words
            .as_ref()
            .map(|words| words_of_tokens(words, "multiword token"))
            .transpose()?;
        let py = text.py();
        let parts = with_str(&text, |string, _| {
            detached(py, string.len() > DETACH, || {
                parts_of_tokens(string, &starts, &ends, sentence_starts.as_deref(), words)
            })
        })?;
        untracked(py, Document::new(parts, &text)?)
    }

    /// Document with other words in some tokens
    ///
    /// Description:
    ///     Several forms make a multiword token, whatever the text of the token, and one form, the
    ///     text of the token, a token of one word. The other words keep their forms and columns,
    ///     the new ones have none but the spaces after a token in misc of a document read from
    ///     CoNLL-U, which keeps its comments. The document itself does not change
    ///
    /// Arguments:
    ///     words (Mapping[int, Sequence[str]]): Forms of the words, by the index of the token
    ///
    /// Returns:
    ///     Document: New document
    ///
    /// Raises:
    ///     ValueError: If the document has heads, enhanced dependencies or empty nodes, which
    ///         refer to the IDs of words, words names a token that is not in the document or has
    ///         no forms, a form is empty or holds a tab or a line break, or a single form is not
    ///         the text of its token, whitespace aside
    ///     TypeError: If words is not a mapping of integers to sequences of strings
    ///
    /// Example:
    ///     >>> from anyseg import Segmenter
    ///     >>> doc = Segmenter("es").segment("Cómpraselo ya.")
    ///     >>> doc = doc.with_words({0: ["Compra", "se", "lo"]})
    ///     >>> [word.form for word in doc.words]
    ///     ['Compra', 'se', 'lo', 'ya', '.']
    fn with_words<'py>(
        slf: &Bound<'py, Self>,
        words: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, Document>> {
        let words = words_of_tokens(words, "token")?;
        Self::changed(slf, |inner| inner.with_words(words))
    }

    /// Document with other sentences
    ///
    /// Description:
    ///     Sentences start at the given tokens, as in from_tokens, and every paragraph starts one.
    ///     Tokens, words, their columns, paragraphs and lines stay; a document read from CoNLL-U
    ///     with other sentences is written as a segmented one, with its comments and the lines of
    ///     its multiword tokens made anew. The document itself does not change
    ///
    /// Arguments:
    ///     starts (Sequence[int]): Indices of the tokens that start sentences
    ///
    /// Returns:
    ///     Document: New document
    ///
    /// Raises:
    ///     ValueError: If the document has heads, enhanced dependencies or empty nodes, which
    ///         refer to the IDs of words, or the starts are not increasing token indices
    ///     TypeError: If starts holds something other than integers
    ///
    /// Example:
    ///     >>> from anyseg import Segmenter
    ///     >>> doc = Segmenter("ru").segment("Ёж идёт. Кот спит.")
    ///     >>> [sentence.text for sentence in doc.with_sentences([0]).sentences]
    ///     ['Ёж идёт. Кот спит.']
    fn with_sentences<'py>(
        slf: &Bound<'py, Self>,
        #[pyo3(from_py_with = clamped_list)] starts: Vec<isize>,
    ) -> PyResult<Bound<'py, Document>> {
        let starts = token_indices(starts)?;
        Self::changed(slf, |inner| inner.with_sentences(&starts))
    }

    /// Document of a part of the text
    ///
    /// Description:
    ///     The part holds the tokens, the words with their columns, the sentences, the paragraphs
    ///     and the lines of the document between two positions, which count from its start. A
    ///     sentence, a paragraph or a line that the part cuts is cut too: the IDs of the words of a
    ///     sentence and their heads count from its first word in the part. A part of whole
    ///     sentences of a document read from CoNLL-U keeps their comments and empty nodes; a part
    ///     that cuts a sentence is written as a segmented document. Words keep misc as read, so the
    ///     indent of a paragraph in SpacesBefore comes back when the CoNLL-U of a part without it is
    ///     read. The start and the end of a sentence or a paragraph give it as a document. The
    ///     document itself does not change
    ///
    /// Arguments:
    ///     start (int): Position of the first character of the part
    ///     end (int): Position after its last character
    ///
    /// Returns:
    ///     Document: Document of the part
    ///
    /// Raises:
    ///     ValueError: If the part is not within the text with its start not after its end, cuts a
    ///         token, cuts a sentence and holds enhanced dependencies or empty nodes, which refer
    ///         to the IDs of words, or cuts a sentence in which the head of a word is out of the
    ///         part
    ///     TypeError: If start or end is not an integer
    ///
    /// Example:
    ///     >>> from anyseg import Segmenter
    ///     >>> doc = Segmenter("ru").segment("Ёж идёт. Кот спит.")
    ///     >>> sentence = doc.sentences[1]
    ///     >>> part = doc.slice(sentence.start, sentence.end)
    ///     >>> part.text, part.tokens.starts
    ///     ('Кот спит.', [0, 4, 8])
    fn slice<'py>(
        slf: &Bound<'py, Self>,
        #[pyo3(from_py_with = clamped)] start: isize,
        #[pyo3(from_py_with = clamped)] end: isize,
    ) -> PyResult<Bound<'py, Document>> {
        let py = slf.py();
        let doc = slf.get();
        let text = doc.text.bind(py);
        let size = length(text);
        if start < 0 || start > end || end as usize > size {
            return Err(PyValueError::new_err(format!(
                "the part {start}..{end} is not within the text of {size} characters"
            )));
        }
        let (start, end) = (start as usize, end as usize);
        let parts = detached(py, end - start > DETACH, || {
            let part = {
                let inner = doc.read();
                inner.slice(anyseg::Span {
                    start: doc.byte_offset(&inner, start),
                    end: doc.byte_offset(&inner, end),
                })
            };
            part.map(Parts::new)
        })
        .map_err(|error| PyValueError::new_err(error.to_string()))?;
        untracked(py, Document::new(parts, &substring(text, start, end)?)?)
    }

    /// Document in CoNLL-U
    ///
    /// Description:
    ///     A document read from CoNLL-U is written as it was read, with the columns set since.
    ///     Otherwise every sentence gets the comments sent_id and text, the first one newdoc and
    ///     every paragraph newpar, and the space after a token inside a paragraph goes to MISC:
    ///     SpaceAfter=No when there is none and SpacesAfter when it is not one space, and the
    ///     indent of the first line of a paragraph goes to SpacesBefore. There the invisible
    ///     characters are left out, line breaks other than CR and LF become LF and
    ///     whitespace other than tabs becomes a space; the comment text is the tokens with these
    ///     spaces, line breaks turned into spaces. Forms, the comment text and column values are in
    ///     Unicode NFC, as CoNLL-U requires, and a lone surrogate is U+FFFD; the document keeps its
    ///     text
    ///
    /// Arguments:
    ///     doc_id (str | None): ID of the document: newdoc gets it and sent_id becomes ID-N (the ID
    ///         in NFC), so that sentences of several documents in one file have distinct IDs; a
    ///         document read from CoNLL-U keeps its comments
    ///     continued (bool): The first sentence goes on with the paragraph of the sentence written
    ///         before it, in the document of a stream before this one, as Stream.continued tells:
    ///         it gets neither newdoc nor newpar, and its first token no indent
    ///     cut (bool): The last paragraph goes on in the next document of a stream, as Stream.cut
    ///         tells: the whitespace that ends the text goes to MISC of the last token, so that the
    ///         CoNLL-U reads back with it
    ///
    /// Returns:
    ///     str: Sentences in CoNLL-U, each followed by a blank line
    ///
    /// Raises:
    ///     ValueError: If the ID is empty or holds whitespace
    #[pyo3(signature = (*, doc_id=None, continued=false, cut=false))]
    fn to_conllu(
        &self,
        py: Python<'_>,
        doc_id: Option<&str>,
        continued: bool,
        cut: bool,
    ) -> PyResult<String> {
        let long = length(self.text.bind(py)) > DETACH;
        detached(py, long, || {
            let inner = self.read();
            let mut writer = match doc_id {
                None => anyseg::ConlluWriter::new(),
                Some(id) => anyseg::ConlluWriter::with_id(id)?,
            };
            if continued {
                writer.continue_paragraph();
            }
            if cut {
                writer.cut_paragraph();
            }
            let mut out = String::new();
            writer.write(&inner, 0..inner.sentence_count(), &mut out);
            Ok(out)
        })
        .map_err(|error: anyseg::DocumentError| PyValueError::new_err(error.to_string()))
    }

    fn __reduce__<'py>(
        slf: &Bound<'py, Self>,
    ) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyTuple>)> {
        let py = slf.py();
        let doc = slf.get();
        let text = doc.text.bind(py);
        let state = detached(py, length(text) > DETACH, || doc.read().to_state());
        let restore = py.import("anyseg._anyseg")?.getattr("_restore_document")?;
        let arguments = (text, PyBytes::new(py, &state)).into_pyobject(py)?;
        Ok((restore, arguments))
    }

    fn __repr__(&self) -> String {
        let structure = &self.structure;
        format!(
            "Document(tokens={}, words={}, sentences={}, paragraphs={})",
            self.tokens.len(),
            structure.word_count(),
            structure.sentence_count(),
            structure.paragraph_count()
        )
    }
}

/// Views compare equal when they show the same part of the same document
macro_rules! view {
    ($view:ident) => {
        impl PartialEq for $view {
            fn eq(&self, other: &Self) -> bool {
                self.doc.as_ptr() == other.doc.as_ptr() && self.index == other.index
            }
        }

        impl Eq for $view {}

        impl Hash for $view {
            fn hash<H: Hasher>(&self, state: &mut H) {
                (self.doc.as_ptr() as usize).hash(state);
                self.index.hash(state);
            }
        }
    };
}

macro_rules! sequence {
    ($name:ident, $view:ident, $iterator:ident, $what:literal) => {
        sequence!(@impl $name, $view, $iterator, $what, []);
    };
    ($name:ident, $view:ident, $iterator:ident, $what:literal, positions) => {
        sequence!(@impl $name, $view, $iterator, $what, [
            /// Positions of the first characters, a new list on every access
            #[getter]
            fn starts<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
                let positions = $view::positions(self.doc.get(), self.start..self.end);
                PyList::new(py, positions.into_iter().map(|(start, _)| start))
            }

            /// Positions after the last characters, a new list on every access
            #[getter]
            fn ends<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
                let positions = $view::positions(self.doc.get(), self.start..self.end);
                PyList::new(py, positions.into_iter().map(|(_, end)| end))
            }
        ]);
    };
    (@impl $name:ident, $view:ident, $iterator:ident, $what:literal, [$($extra:tt)*]) => {
        #[doc = concat!("Sequence of the ", $what, " of a document or of a part of it")]
        #[pyclass(frozen, sequence, module = "anyseg")]
        struct $name {
            doc: Py<Document>,
            start: usize,
            end: usize,
        }

        #[pymethods]
        impl $name {
            fn __len__(&self) -> usize {
                self.end - self.start
            }

            fn __getitem__<'py>(
                &self,
                py: Python<'py>,
                key: &Bound<'py, PyAny>,
            ) -> PyResult<Bound<'py, PyAny>> {
                let length = (self.end - self.start) as isize;
                if let Ok(slice) = key.cast::<PySlice>() {
                    let indices = slice.indices(length)?;
                    if indices.step == 1 {
                        let start = self.start + indices.start as usize;
                        let part = $name {
                            doc: self.doc.clone_ref(py),
                            start,
                            end: start + indices.slicelength,
                        };
                        return Ok(untracked(py, part)?.into_any());
                    }
                    let views = (0..indices.slicelength).map(|position| $view {
                        doc: self.doc.clone_ref(py),
                        index: (self.start as isize
                            + indices.start
                            + position as isize * indices.step) as usize,
                    });
                    return Ok(untracked_list(py, views)?.into_any());
                }
                // SAFETY: the exception type is a static object of the interpreter
                let index = ssize(key, unsafe { ffi::PyExc_IndexError })?;
                let position = if index < 0 { index + length } else { index };
                if !(0..length).contains(&position) {
                    return Err(PyIndexError::new_err(concat!($what, " index out of range")));
                }
                let view = $view {
                    doc: self.doc.clone_ref(py),
                    index: self.start + position as usize,
                };
                Ok(untracked(py, view)?.into_any())
            }

            fn __iter__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, $iterator>> {
                let iterator = $iterator {
                    doc: self.doc.clone_ref(py),
                    next: AtomicUsize::new(self.start),
                    end: self.end,
                };
                untracked(py, iterator)
            }

            fn __contains__(&self, value: &Bound<'_, PyAny>) -> bool {
                self.position(value).is_some()
            }

            /// Position of a view in the sequence
            #[pyo3(signature = (value, start=0, stop=isize::MAX, /))]
            fn index(
                &self,
                value: &Bound<'_, PyAny>,
                #[pyo3(from_py_with = clamped)] start: isize,
                #[pyo3(from_py_with = clamped)] stop: isize,
            ) -> PyResult<usize> {
                let length = (self.end - self.start) as isize;
                let bound = |index: isize| {
                    if index < 0 {
                        (index + length).max(0)
                    } else {
                        index.min(length)
                    }
                };
                match self.position(value) {
                    Some(position)
                        if (bound(start)..bound(stop)).contains(&(position as isize)) =>
                    {
                        Ok(position)
                    }
                    _ => Err(PyValueError::new_err(concat!(
                        "the value is not among the ",
                        $what
                    ))),
                }
            }

            /// Number of times a view is in the sequence: 0 or 1
            #[pyo3(signature = (value, /))]
            fn count(&self, value: &Bound<'_, PyAny>) -> usize {
                usize::from(self.position(value).is_some())
            }

            fn __reduce__(slf: &Bound<'_, Self>) -> PyResult<()> {
                Err(not_picklable(slf.as_any())?)
            }

            $($extra)*

            fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
                let views = (self.start..self.end).map(|index| $view {
                    doc: self.doc.clone_ref(py),
                    index,
                });
                Ok(format!(
                    "{}({})",
                    stringify!($name),
                    untracked_list(py, views)?.repr()?
                ))
            }
        }

        impl $name {
            fn new(doc: &Bound<'_, Document>, range: std::ops::Range<usize>) -> Self {
                $name {
                    doc: doc.clone().unbind(),
                    start: range.start,
                    end: range.end,
                }
            }

            /// The position of a view of the same document in the sequence
            fn position(&self, value: &Bound<'_, PyAny>) -> Option<usize> {
                let view = value.cast::<$view>().ok()?.get();
                (view.doc.as_ptr() == self.doc.as_ptr()
                    && (self.start..self.end).contains(&view.index))
                .then(|| view.index - self.start)
            }
        }

        #[doc = concat!("Iterator over the ", $what, " of a sequence")]
        #[pyclass(frozen, module = "anyseg")]
        struct $iterator {
            doc: Py<Document>,
            next: AtomicUsize,
            end: usize,
        }

        #[pymethods]
        impl $iterator {
            fn __iter__(slf: Bound<'_, Self>) -> Bound<'_, Self> {
                slf
            }

            fn __next__<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, $view>>> {
                // Every index goes to one call, from any thread; past the end the counter only grows
                let index = self.next.fetch_add(1, Ordering::Relaxed);
                if index >= self.end {
                    return Ok(None);
                }
                let view = $view {
                    doc: self.doc.clone_ref(py),
                    index,
                };
                untracked(py, view).map(Some)
            }

            fn __reduce__(slf: &Bound<'_, Self>) -> PyResult<()> {
                Err(not_picklable(slf.as_any())?)
            }
        }
    };
}

sequence!(Tokens, Token, TokenIterator, "tokens", positions);
sequence!(Words, Word, WordIterator, "words");
sequence!(
    Sentences,
    Sentence,
    SentenceIterator,
    "sentences",
    positions
);
sequence!(
    Paragraphs,
    Paragraph,
    ParagraphIterator,
    "paragraphs",
    positions
);
sequence!(Lines, Line, LineIterator, "lines", positions);

/// The character offsets of the parts of one kind of a document
trait Positions {
    fn positions(doc: &Document, parts: Range<usize>) -> Vec<(usize, usize)>;
}

impl Positions for Token {
    fn positions(doc: &Document, parts: Range<usize>) -> Vec<(usize, usize)> {
        doc.tokens[parts].to_vec()
    }
}

impl Positions for Sentence {
    fn positions(doc: &Document, parts: Range<usize>) -> Vec<(usize, usize)> {
        parts
            .map(|index| doc.cover(&doc.structure.sentence_tokens(index)))
            .collect()
    }
}

impl Positions for Paragraph {
    fn positions(doc: &Document, parts: Range<usize>) -> Vec<(usize, usize)> {
        parts
            .map(|index| doc.cover(&doc.structure.paragraph_tokens(index)))
            .collect()
    }
}

impl Positions for Line {
    fn positions(doc: &Document, parts: Range<usize>) -> Vec<(usize, usize)> {
        doc.lines[parts].to_vec()
    }
}

/// Token of a document: a span of its text
///
/// Example:
///     >>> from anyseg import Segmenter
///     >>> token = Segmenter("ru").segment("Ёж  идёт").tokens[0]
///     >>> token, token.spaces_after, token.words[0].form
///     (Token(start=0, end=2, text='Ёж'), '  ', 'Ёж')
///
/// Description:
///     A token holds one word or, for a multiword token, several. Tokens compare equal when they
///     are the same token of the same document
#[pyclass(frozen, eq, hash, module = "anyseg")]
struct Token {
    doc: Py<Document>,
    index: usize,
}

view!(Token);

#[pymethods]
impl Token {
    /// Position of the token in the document, from 0
    #[getter]
    fn index(&self) -> usize {
        self.index
    }

    /// Position of the first character
    #[getter]
    fn start(&self) -> usize {
        self.doc.get().tokens[self.index].0
    }

    /// Position after the last character
    #[getter]
    fn end(&self) -> usize {
        self.doc.get().tokens[self.index].1
    }

    #[getter]
    fn text<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyString>> {
        let doc = self.doc.get();
        doc.piece(py, doc.tokens[self.index])
    }

    /// Text between the token and the next one, or the end of the text
    #[getter]
    fn spaces_after<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyString>> {
        let doc = self.doc.get();
        let end = doc
            .tokens
            .get(self.index + 1)
            .map_or_else(|| length(doc.text.bind(py)), |next| next.0);
        doc.piece(py, (doc.tokens[self.index].1, end))
    }

    #[getter]
    fn words<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Words>> {
        let words = self.doc.get().structure.token_words(self.index);
        untracked(py, Words::new(self.doc.bind(py), words))
    }

    #[getter]
    fn sentence<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Sentence>> {
        let index = self.doc.get().structure.token_sentence(self.index);
        let doc = self.doc.clone_ref(py);
        untracked(py, Sentence { doc, index })
    }

    fn __reduce__(slf: &Bound<'_, Self>) -> PyResult<()> {
        Err(not_picklable(slf.as_any())?)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Token(start={}, end={}, text={})",
            self.start(),
            self.end(),
            self.text(py)?.repr()?
        ))
    }
}

/// Word of a document with its columns of CoNLL-U
///
/// Example:
///     >>> from anyseg import read_conllu
///     >>> conllu = "1\tdel\tde\tADP\t_\t_\t0\troot\t_\t_\n\n"
///     >>> word = read_conllu(conllu)[0].words[0]
///     >>> word, word.lemma, word.feats
///     (Word(id=1, form='del', lemma='de', upos='ADP', head=0, deprel='root'), 'de', None)
///
/// Description:
///     Empty columns are None. The form of a word is the text of its token, except for the words
///     of a multiword token and for a form read from CoNLL-U that differs from the text. Words
///     compare equal when they are the same word of the same document
#[pyclass(frozen, eq, hash, module = "anyseg")]
struct Word {
    doc: Py<Document>,
    index: usize,
}

view!(Word);

impl Word {
    fn value<'py>(&self, py: Python<'py>, column: Column) -> Option<Bound<'py, PyString>> {
        let inner = self.doc.get().read();
        inner
            .column(column, self.index)
            .map(|value| PyString::new(py, value))
    }
}

#[pymethods]
impl Word {
    /// Position of the word in the document, from 0
    #[getter]
    fn index(&self) -> usize {
        self.index
    }

    /// ID of the word in its sentence, from 1
    #[getter]
    fn id(&self) -> usize {
        let structure = &self.doc.get().structure;
        let sentence = structure.token_sentence(structure.word_token(self.index));
        self.index - structure.sentence_words(sentence).start + 1
    }

    #[getter]
    fn form<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyString>> {
        self.doc.get().form(py, self.index)
    }

    #[getter]
    fn lemma<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyString>> {
        self.value(py, Column::Lemma)
    }

    #[getter]
    fn upos<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyString>> {
        self.value(py, Column::Upos)
    }

    #[getter]
    fn xpos<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyString>> {
        self.value(py, Column::Xpos)
    }

    #[getter]
    fn feats<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyString>> {
        self.value(py, Column::Feats)
    }

    /// ID of the head word in the sentence, 0 for the root
    #[getter]
    fn head(&self) -> Option<u32> {
        self.doc.get().read().head(self.index)
    }

    #[getter]
    fn deprel<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyString>> {
        self.value(py, Column::Deprel)
    }

    #[getter]
    fn deps<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyString>> {
        self.value(py, Column::Deps)
    }

    #[getter]
    fn misc<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyString>> {
        self.value(py, Column::Misc)
    }

    #[getter]
    fn token<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Token>> {
        let index = self.doc.get().structure.word_token(self.index);
        let doc = self.doc.clone_ref(py);
        untracked(py, Token { doc, index })
    }

    #[getter]
    fn sentence<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Sentence>> {
        let structure = &self.doc.get().structure;
        let index = structure.token_sentence(structure.word_token(self.index));
        let doc = self.doc.clone_ref(py);
        untracked(py, Sentence { doc, index })
    }

    fn __reduce__(slf: &Bound<'_, Self>) -> PyResult<()> {
        Err(not_picklable(slf.as_any())?)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let form = self.form(py)?.repr()?;
        let inner = self.doc.get().read();
        let mut out = format!("Word(id={}, form={form}", inner.word_id(self.index));
        for column in [Column::Lemma, Column::Upos, Column::Xpos, Column::Feats] {
            if let Some(value) = inner.column(column, self.index) {
                out.push_str(&format!(", {}={}", column.name(), repr(py, value)?));
            }
        }
        if let Some(head) = inner.head(self.index) {
            out.push_str(&format!(", head={head}"));
        }
        for column in [Column::Deprel, Column::Deps, Column::Misc] {
            if let Some(value) = inner.column(column, self.index) {
                out.push_str(&format!(", {}={}", column.name(), repr(py, value)?));
            }
        }
        out.push(')');
        Ok(out)
    }
}

/// Sentence of a document: from the start of its first token to the end of its last one
///
/// Example:
///     >>> from anyseg import Segmenter
///     >>> sentence = Segmenter("ru").segment("Ёж идёт\n\nКот спит").sentences[1]
///     >>> sentence, [token.text for token in sentence.tokens]
///     (Sentence(start=9, end=17, text='Кот спит'), ['Кот', 'спит'])
///
/// Description:
///     A sentence holds whole tokens. Sentences compare equal when they are the same sentence of
///     the same document
#[pyclass(frozen, eq, hash, module = "anyseg")]
struct Sentence {
    doc: Py<Document>,
    index: usize,
}

view!(Sentence);

#[pymethods]
impl Sentence {
    /// Position of the sentence in the document, from 0
    #[getter]
    fn index(&self) -> usize {
        self.index
    }

    /// Position of the first character
    #[getter]
    fn start(&self) -> usize {
        let doc = self.doc.get();
        doc.cover(&doc.structure.sentence_tokens(self.index)).0
    }

    /// Position after the last character
    #[getter]
    fn end(&self) -> usize {
        let doc = self.doc.get();
        doc.cover(&doc.structure.sentence_tokens(self.index)).1
    }

    #[getter]
    fn text<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyString>> {
        let doc = self.doc.get();
        doc.piece(py, doc.cover(&doc.structure.sentence_tokens(self.index)))
    }

    #[getter]
    fn tokens<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Tokens>> {
        let tokens = self.doc.get().structure.sentence_tokens(self.index);
        untracked(py, Tokens::new(self.doc.bind(py), tokens))
    }

    #[getter]
    fn words<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Words>> {
        let words = self.doc.get().structure.sentence_words(self.index);
        untracked(py, Words::new(self.doc.bind(py), words))
    }

    #[getter]
    fn paragraph<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Paragraph>> {
        let index = self.doc.get().structure.sentence_paragraph(self.index);
        let doc = self.doc.clone_ref(py);
        untracked(py, Paragraph { doc, index })
    }

    fn __reduce__(slf: &Bound<'_, Self>) -> PyResult<()> {
        Err(not_picklable(slf.as_any())?)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Sentence(start={}, end={}, text={})",
            self.start(),
            self.end(),
            self.text(py)?.repr()?
        ))
    }
}

/// Paragraph of a document: a part of its text between blank lines
///
/// Example:
///     >>> from anyseg import Segmenter
///     >>> paragraph = Segmenter("ru").segment("Ёж идёт\n\nКот спит").paragraphs[1]
///     >>> paragraph, len(paragraph.sentences)
///     (Paragraph(start=9, end=17, text='Кот спит'), 1)
///
/// Description:
///     A paragraph holds whole sentences and goes from the start of its first token to the end
///     of its last one. Paragraphs compare equal when they are the same paragraph of the same
///     document
#[pyclass(frozen, eq, hash, module = "anyseg")]
struct Paragraph {
    doc: Py<Document>,
    index: usize,
}

view!(Paragraph);

#[pymethods]
impl Paragraph {
    /// Position of the paragraph in the document, from 0
    #[getter]
    fn index(&self) -> usize {
        self.index
    }

    /// Position of the first character
    #[getter]
    fn start(&self) -> usize {
        let doc = self.doc.get();
        doc.cover(&doc.structure.paragraph_tokens(self.index)).0
    }

    /// Position after the last character
    #[getter]
    fn end(&self) -> usize {
        let doc = self.doc.get();
        doc.cover(&doc.structure.paragraph_tokens(self.index)).1
    }

    #[getter]
    fn text<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyString>> {
        let doc = self.doc.get();
        doc.piece(py, doc.cover(&doc.structure.paragraph_tokens(self.index)))
    }

    #[getter]
    fn sentences<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Sentences>> {
        let sentences = self.doc.get().structure.paragraph_sentences(self.index);
        untracked(py, Sentences::new(self.doc.bind(py), sentences))
    }

    #[getter]
    fn tokens<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, Tokens>> {
        let tokens = self.doc.get().structure.paragraph_tokens(self.index);
        untracked(py, Tokens::new(self.doc.bind(py), tokens))
    }

    fn __reduce__(slf: &Bound<'_, Self>) -> PyResult<()> {
        Err(not_picklable(slf.as_any())?)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Paragraph(start={}, end={}, text={})",
            self.start(),
            self.end(),
            self.text(py)?.repr()?
        ))
    }
}

/// Line of a paragraph of a document
///
/// Example:
///     >>> from anyseg import Segmenter
///     >>> Segmenter("ru").segment("Утро\nНочь").lines[1]
///     Line(start=5, end=9, text='Ночь', break_before='author')
///
/// Description:
///     A line goes without the whitespace around it. Its break_before is None for the first line
///     of a paragraph, "author" for a break the author made (a verse line, a list item, a
///     paragraph per line) and "typeset" for a wrap at the width of the page, as in text extracted
///     from PDF. Lines compare equal when they are the same line of the same document
#[pyclass(frozen, eq, hash, module = "anyseg")]
struct Line {
    doc: Py<Document>,
    index: usize,
}

view!(Line);

#[pymethods]
impl Line {
    /// Position of the line in the document, from 0
    #[getter]
    fn index(&self) -> usize {
        self.index
    }

    /// Position of the first character
    #[getter]
    fn start(&self) -> usize {
        self.doc.get().lines[self.index].0
    }

    /// Position after the last character
    #[getter]
    fn end(&self) -> usize {
        self.doc.get().lines[self.index].1
    }

    #[getter]
    fn text<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyString>> {
        let doc = self.doc.get();
        doc.piece(py, doc.lines[self.index])
    }

    /// How the line begins: None for the first line of a paragraph, "author" or "typeset"
    #[getter]
    fn break_before(&self) -> Option<&'static str> {
        self.doc.get().structure.breaks[self.index].map(anyseg::LineBreak::name)
    }

    fn __reduce__(slf: &Bound<'_, Self>) -> PyResult<()> {
        Err(not_picklable(slf.as_any())?)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let break_before = match self.break_before() {
            Some(name) => format!("'{name}'"),
            None => "None".to_owned(),
        };
        Ok(format!(
            "Line(start={}, end={}, text={}, break_before={break_before})",
            self.start(),
            self.end(),
            self.text(py)?.repr()?
        ))
    }
}

/// Documents of a text in CoNLL-U, described by `anyseg.read_conllu`
#[pyfunction]
fn read_conllu<'py>(
    py: Python<'py>,
    text: &Bound<'py, PyString>,
) -> PyResult<Vec<Bound<'py, Document>>> {
    let encoded = Encoded::strict(text)?;
    let text = encoded.text();
    let documents = detached(py, text.len() > DETACH, || {
        anyseg::read_conllu(text)
            .map(|documents| documents.into_iter().map(Parts::new).collect::<Vec<_>>())
    })
    .map_err(|error| PyValueError::new_err(error.to_string()))?;
    documents
        .into_iter()
        .map(|parts| {
            let text = PyString::new(py, parts.inner.text());
            untracked(py, Document::new(parts, &text)?)
        })
        .collect()
}

/// The document of a pickle, written by `Document.__reduce__`
#[pyfunction]
fn _restore_document<'py>(
    text: Bound<'py, PyString>,
    state: &[u8],
) -> PyResult<Bound<'py, Document>> {
    let py = text.py();
    let parts = with_str(&text, |string, _| {
        detached(py, string.len() > DETACH, || {
            anyseg::Document::from_state(string.to_owned(), state).map(Parts::new)
        })
        .map_err(|error| PyValueError::new_err(error.to_string()))
    })?;
    untracked(py, Document::new(parts, &text)?)
}

/// The anyseg command with its arguments, without the name of the program: the exit code
#[pyfunction]
fn _main(py: Python<'_>, args: Vec<std::ffi::OsString>) -> u8 {
    let version = env!("CARGO_PKG_VERSION").replace("-dev.", ".dev");
    py.detach(|| anyseg::cli::run(args, &version))
}

#[pymodule(gil_used = false)]
fn _anyseg(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Span>()?;
    m.add_class::<Segmenter>()?;
    m.add_class::<Document>()?;
    m.add_class::<Token>()?;
    m.add_class::<Word>()?;
    m.add_class::<Sentence>()?;
    m.add_class::<Paragraph>()?;
    m.add_class::<Line>()?;
    m.add_class::<Tokens>()?;
    m.add_class::<Words>()?;
    m.add_class::<Sentences>()?;
    m.add_class::<Paragraphs>()?;
    m.add_class::<Lines>()?;
    m.add_class::<Stream>()?;
    m.add_function(wrap_pyfunction!(read_conllu, m)?)?;
    m.add_function(wrap_pyfunction!(_restore_document, m)?)?;
    m.add_function(wrap_pyfunction!(_main, m)?)?;
    m.add(
        "__version__",
        env!("CARGO_PKG_VERSION").replace("-dev.", ".dev"),
    )?;
    Ok(())
}
