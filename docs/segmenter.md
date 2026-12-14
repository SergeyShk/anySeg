# Segmenter

``` {.python .signature}
Segmenter(lang, *, abbreviations=None, tokens=None)
```

Segmenter of texts in one language: it gives the tokens and the sentences of a text as spans of it, and the [document](document.md) of a text. The text is never changed, and a lone surrogate, as in JSON cut in the middle of a character, counts as U+FFFD and stays in the spans. A segmenter is immutable: create it once and use it throughout the program, from several threads at once, which segment long texts in parallel; it can be pickled and equals the segmenters of the same language and lists.

Exceptions:

- `ValueError` - the language is not supported, an [abbreviation](#lists) is not a word of letters, or a [token](#lists) is empty, has whitespace or control characters or starts or ends with an invisible separator;
- `TypeError` - `abbreviations` or `tokens` is a string or holds something other than strings.

=== "Code"

    ``` python
    from anyseg import Segmenter

    segmenter = Segmenter("ru")
    segmenter.tokenize("Ёж идёт домой")
    ```

=== "Result"

    ```
    [Span(start=0, end=2, text='Ёж'), Span(start=3, end=7, text='идёт'), Span(start=8, end=13, text='домой')]
    ```

## Parameters

| Parameter | Type | Default | Description |
| :-------- | :--- | :------ | :---------- |
| `lang` | `str` | - | ISO 639-1 code of the language: `"ru"`, `"es"`, `"en"` ([Languages](languages.md)) |
| `abbreviations` | `Iterable[str]` | `None` | [More abbreviations](#lists): words that keep a period after them |
| `tokens` | `Iterable[str]` | `None` | [Strings that are one token each](#lists) |

The object keeps them read-only: `lang` is the code of the language, `abbreviations` and `tokens` are sorted tuples of the lists.

## Lists of your own { #lists }

The rules of a language know the common abbreviations and the usual kinds of tokens; a text of a special field may need more.

*   **Abbreviations** are words that keep a period after them: `"сущ"` or `"сущ."`, in any case. Such a word with its period is one token and ends a sentence as the abbreviations of the language do: [Russian](russian.md#sentence-abbreviations), [Spanish](spanish.md#sentence-abbreviations), [English](english.md#sentence-abbreviations). The segmenter keeps them lowercase, without the period and the marks that the language leaves out of its lists.
*   **Tokens** are strings that are one token each, as written: `"C++"`, `"т.н."`. A string matches where a token would start and no letter or digit adjoins it; of several strings that match at one place, the longest wins. Such a token is one word.

=== "Code"

    ``` python
    custom = Segmenter("ru", abbreviations=["сущ."], tokens=["C++", "т.н."])
    [span.text for span in custom.tokenize("Язык C++ - т.н. сущ. язык")]
    custom
    ```

=== "Result"

    ```
    ['Язык', 'C++', '-', 'т.н.', 'сущ.', 'язык']
    Segmenter('ru', abbreviations=('сущ',), tokens=('C++', 'т.н.'))
    ```

## Methods

<div class="metric-card" markdown>

### Tokens of a text { #tokenize }

`tokenize` · `list[Span]`
{ .metric-meta }

``` {.python .signature}
tokenize(text)
```

The tokens of the text in order. Whitespace, control characters and the invisible characters - zero width space, byte order mark, and outside a word a soft hyphen, zero width (non-)joiner, word joiner and the marks of the direction of text - separate the tokens and are in none of them. How a language splits its text, see [Russian](russian.md), [Spanish](spanish.md) and [English](english.md).

| Parameter | Type | Default | Description |
| :-------- | :--- | :------ | :---------- |
| `text` | `str` | - | Text |

=== "Code"

    ``` python
    [span.text for span in segmenter.tokenize("Ёж идёт, т. е. бежит: https://example.ru 😀")]
    ```

=== "Result"

    ```
    ['Ёж', 'идёт', ',', 'т.', 'е.', 'бежит', ':', 'https://example.ru', '😀']
    ```

</div>

<div class="metric-card" markdown>

### Sentences of a text { #sentenize }

`sentenize` · `list[Span]`
{ .metric-meta }

``` {.python .signature}
sentenize(text)
```

The sentences of the text in order, each from the start of its first token to the end of its last one. A paragraph - the part of the text between blank lines - always starts a sentence; inside it, final marks, abbreviations, emoticons and line breaks end sentences by the rules of the language: [Russian](russian.md#sentences), [Spanish](spanish.md#sentences), [English](english.md#sentences).

| Parameter | Type | Default | Description |
| :-------- | :--- | :------ | :---------- |
| `text` | `str` | - | Text |

=== "Code"

    ``` python
    text = "Кот спал в 1914 г. Затем ушёл. «Куда?» — спросил пёс."
    [span.text for span in segmenter.sentenize(text)]
    segmenter.sentenize(" Ёж идёт. Кот спит ")
    ```

=== "Result"

    ```
    ['Кот спал в 1914 г.', 'Затем ушёл.', '«Куда?» — спросил пёс.']
    [Span(start=1, end=9, text='Ёж идёт.'), Span(start=10, end=18, text='Кот спит')]
    ```

</div>

<div class="metric-card" markdown>

### Document of a text { #segment }

`segment` · `Document`
{ .metric-meta }

``` {.python .signature}
segment(text)
```

The [document](document.md) of the text: its tokens as `tokenize` gives them, their words, its sentences as `sentenize` gives them, its paragraphs and their lines. A token holds several words where the language writes them together: [Spanish](spanish.md#multiword) «del» is «de» and «el», [English](english.md#multiword) «don't» is «do» and «n't». The document keeps the text and gives the parts as views of it.

| Parameter | Type | Default | Description |
| :-------- | :--- | :------ | :---------- |
| `text` | `str` | - | Text |

=== "Code"

    ``` python
    doc = segmenter.segment("Ёж идёт домой.\n\nКот спит")
    [sentence.text for sentence in doc.sentences], len(doc.tokens)
    [word.form for word in Segmenter("es").segment("Vengo del mar").words]
    ```

=== "Result"

    ```
    (['Ёж идёт домой.', 'Кот спит'], 6)
    ['Vengo', 'de', 'el', 'mar']
    ```

</div>

<div class="metric-card" markdown>

### Documents of texts { #pipe }

`pipe` · `Iterator[Document]`
{ .metric-meta }

``` {.python .signature}
pipe(texts, *, threads=1, batch_size=1000)
```

The documents of many texts, as `segment` gives them, in the order of the texts. The texts are taken from the iterable as the documents are asked for, `batch_size` at a time, and every batch is segmented without the GIL, on up to `threads` threads - at most one per core and per 4 KB of the batch: other Python threads run meanwhile, and several threads speed up a large collection of texts even with the GIL. A text that is not a string raises its error after the documents of the texts before it and ends the iteration, as does an error of the iterable; an interrupt such as `KeyboardInterrupt` comes at once. One iterator serves one thread at a time: a call while another runs raises `ValueError`.

| Parameter | Type | Default | Description |
| :-------- | :--- | :------ | :---------- |
| `texts` | `Iterable[str]` | - | Texts |
| `threads` | `int` | `1` | Number of threads that segment a batch |
| `batch_size` | `int` | `1000` | Number of texts in a batch |

Exceptions:

- `ValueError` - `threads` or `batch_size` is less than 1;
- `TypeError` - `texts` is a string or not iterable, or a text is not a string.

=== "Code"

    ``` python
    texts = ["Ёж идёт домой. Кот спит", "Утро", "Ночь  наступила"]
    [len(doc.sentences) for doc in segmenter.pipe(texts, threads=2)]
    ```

=== "Result"

    ```
    [2, 1, 1]
    ```

</div>

<div class="metric-card" markdown>

### Documents of a file { #stream }

`stream` · `Stream`
{ .metric-meta }

``` {.python .signature}
stream(file)
```

The documents of a large text read from a file as they are asked for, without reading it whole. Complete paragraphs come in pieces of about 64 KiB, and a paragraph without blank lines longer than 256 KiB in pieces of whole sentences. The documents have the sentences and words of the whole text, except next to the cuts of a paragraph that long, as [`anyseg`](cli.md) says; so that the memory does not grow with the text, a sentence or a word longer than 256 KiB is cut, and a run of whitespace that long at the start of a line is left out. A file in binary mode is read as UTF-8 and gives a complete paragraph as soon as it comes, from a pipe as well, while in text mode a read waits for 64 KiB or the end: for input that comes in parts, read `sys.stdin.buffer`, not `sys.stdin`. Every document is segmented without the GIL; one iterator serves one thread at a time, as `pipe` does.

The iterator tells about the last document it gave: `start` is the position of its first character in the text of the file, `continued` is whether its first paragraph goes on with the last one of the document before it, and `cut` whether its last paragraph goes on in the next document. The first line of a document that goes on with a paragraph has no `break_before`, as the first line of a paragraph, and the text of a document cut in a paragraph ends with the whitespace after the cut. Written by [`to_conllu`](document.md#to_conllu) with `continued` and `cut`, the documents are CoNLL-U that reads back as the whole text.

![The documents of a file: short paragraphs in pieces of about 64 KiB, and a paragraph without blank lines longer than 256 KiB in pieces of whole sentences that go on with it](img/stream.svg)

| Parameter | Type | Default | Description |
| :-------- | :--- | :------ | :---------- |
| `file` | `SupportsRead[str] | SupportsRead[bytes]` | - | File open for reading, in text or binary mode, or another object whose `read(size)` gives strings or bytes |

Exceptions:

- `TypeError` - the file has no method `read`, or `read` gives something other than strings or bytes;
- `ValueError` - a line of a file in binary mode is not UTF-8. An error of `read` comes as it is.

=== "Code"

    ``` python
    import io

    file = io.StringIO("Ёж идёт домой.\n\nКот спит.\n" * 10000)
    stream = segmenter.stream(file)
    documents = list(stream)
    len(documents), sum(len(doc.sentences) for doc in documents), stream.start
    ```

=== "Result"

    ```
    (9, 20000, 259990)
    ```

</div>

## Functions

`tokenize(text, *, lang)`, `sentenize(text, *, lang)` and `segment(text, *, lang)` do the same as the methods of `Segmenter(lang)`: the module keeps one segmenter per language. The language is a keyword argument and has no default.

=== "Code"

    ``` python
    from anyseg import sentenize, tokenize

    [span.text for span in tokenize("Мама мыла раму", lang="ru")]
    [span.text for span in sentenize("Мама мыла раму. Кот спит", lang="ru")]
    ```

=== "Result"

    ```
    ['Мама', 'мыла', 'раму']
    ['Мама мыла раму.', 'Кот спит']
    ```

## Span

``` {.python .signature}
Span(start, end, text)
```

A piece of a text with its position: `start` is the position of its first character, `end` the position after the last one, and `text` the piece. Positions are offsets in the characters of the Python string, as in its slices: `text[span.start:span.end] == span.text`. Spans are immutable, compare by all three attributes and can be pickled.

=== "Code"

    ``` python
    from anyseg import Span

    text = "Ёж идёт"
    span = Span(3, 7, "идёт")
    span, text[span.start : span.end] == span.text
    ```

=== "Result"

    ```
    (Span(start=3, end=7, text='идёт'), True)
    ```

## Rust

The segmenter is the Rust crate `anyseg`, with every language behind a Cargo feature, on by default: `ru` (Russian), `es` (Spanish) and `en` (English). It has the same `Segmenter` with `tokenize`, `sentenize` and `segment`, and gives positions in bytes of the UTF-8 string. `segment_string` takes a `String` without copying it, `stream` gives the documents of a text read from a reader in pieces, as in Python, and `ConlluWriter` writes documents - the pieces of a long text - into one CoNLL-U, with the sentences numbered through them and the space after a paragraph cut by the length of a piece (`Piece::cut`, `ConlluWriter::cut_paragraph`).

``` rust
use anyseg::Segmenter;

let segmenter = Segmenter::new("ru").unwrap();
let text = "Мама мыла раму";
let tokens: Vec<&str> = segmenter.tokenize(text).iter().map(|span| span.slice(text)).collect();
assert_eq!(tokens, ["Мама", "мыла", "раму"]);
```
