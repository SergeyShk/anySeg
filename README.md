<p align="center">
  <img src="https://raw.githubusercontent.com/SergeyShk/anySeg/master/docs/img/anyseg.png" alt="anySeg" width="480">
</p>

<h1 align="center">anySeg</h1>

<p align="center">
  <b>Any Segmentation</b> - fast segmentation of text into tokens and sentences, written in Rust with a Python API
</p>

<p align="center">
  <a href="https://sergeyshk.github.io/anySeg/">Documentation</a> ·
  <a href="https://pypi.org/project/anyseg/">PyPI</a> ·
  <a href="https://crates.io/crates/anyseg">crates.io</a>
</p>

<p align="center">
  <a href="https://pypi.org/project/anyseg/"><img src="https://img.shields.io/pypi/v/anyseg?logo=pypi&logoColor=FFE873" alt="Version"></a>
  <a href="https://pypi.org/project/anyseg/"><img src="https://img.shields.io/pypi/pyversions/anyseg.svg?logo=python&logoColor=FFE873" alt="Supported Python versions"></a>
  <a href="https://crates.io/crates/anyseg"><img src="https://img.shields.io/crates/v/anyseg?logo=rust" alt="Crate"></a>
  <a href="https://github.com/SergeyShk/anySeg/actions/workflows/ci.yml"><img src="https://github.com/SergeyShk/anySeg/actions/workflows/ci.yml/badge.svg" alt="Build"></a>
  <a href="https://github.com/astral-sh/ruff"><img src="https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/astral-sh/ruff/main/assets/badge/v2.json" alt="Ruff"></a>
  <a href="https://github.com/SergeyShk/anySeg/blob/master/LICENSE.txt"><img src="https://img.shields.io/github/license/sergeyshk/anyseg.svg" alt="License"></a>
  <a href="https://doi.org/10.5281/zenodo.23788634"><img src="https://zenodo.org/badge/DOI/10.5281/zenodo.23788634.svg" alt="DOI"></a>
</p>

---

**anySeg** segments text into tokens, words and sentences with their positions in the source text: a Rust core and a Python package without dependencies. The text is never changed - every token and sentence is a span of the original string - and the tokens follow the conventions of [Universal Dependencies](https://universaldependencies.org/), so the results can be compared with the treebanks and with the tools trained on them. One package serves all languages: the rules are shared, and a language brings its lists. Russian, Spanish and English are here.

From Python, tokens and sentences come out at 3.1-4.2 M tokens per second, six times faster than razdel and more than ten times faster than spaCy; the Rust crate gives 12.9-13.2 M. On the test files of the Russian treebanks of UD, token F1 is 99.1-99.8, above every other tool on Taiga, GSD and PUD, and the sentence boundaries are above razdel on all four sets. On the Spanish ones, word F1 is 99.77-99.92, above every other tool on GSD and PUD, and no other rule-based tool of the comparison builds the words of multiword tokens. On the English ones, word F1 is 99.26-99.93, above every other tool on EWT and PUD, and the sentence boundaries are above every other rule-based tool on EWT and GUM.

* **Tokens** ([Russian](https://sergeyshk.github.io/anySeg/russian/#tokens), [Spanish](https://sergeyshk.github.io/anySeg/spanish/#tokens), [English](https://sergeyshk.github.io/anySeg/english/#tokens)) - words with their marks and soft hyphens, hyphenated words, numbers, dates and times, URLs, e-mail addresses, mentions, hashtags, emoticons and emoji, abbreviations and initials with their period
* **Multiword tokens** ([Spanish](https://sergeyshk.github.io/anySeg/spanish/#multiword), [English](https://sergeyshk.github.io/anySeg/english/#multiword)) - the words that a language writes together: «del» is «de» + «el», «dárselo» is «dar» + «se» + «lo», «don't» is «do» + «n't»
* **Sentences** ([Russian](https://sergeyshk.github.io/anySeg/russian/#sentences), [Spanish](https://sergeyshk.github.io/anySeg/spanish/#sentences), [English](https://sergeyshk.github.io/anySeg/english/#sentences)) - final marks with the quotes and brackets after them, inverted marks, abbreviations that end a sentence, lines of dialogue, list items, headings, verse, posts and mail
* **[Paragraphs and lines](https://sergeyshk.github.io/anySeg/russian/#lines)** - paragraphs between blank lines, and every line marked as a break of the author or a wrap at the width of the page, as in text from PDF
* **[Document model](https://sergeyshk.github.io/anySeg/document/)** - tokens, words with the columns of [CoNLL-U](https://universaldependencies.org/format.html), sentences, paragraphs and lines; reading and writing CoNLL-U, a document read from it written back as it was; a new document with other words or sentences, or of a part of the text
* **[Large files](https://sergeyshk.github.io/anySeg/segmenter/#stream)** - the documents of a file read in pieces, with the memory bounded and the sentences of the whole text
* **[Lists of your own](https://sergeyshk.github.io/anySeg/segmenter/#lists)** - more abbreviations and strings that are one token each
* **[Command](https://sergeyshk.github.io/anySeg/cli/)** - `anyseg` for the terminal and pipelines: tokens, sentences or CoNLL-U of files and the standard input
* **[Comparison](https://sergeyshk.github.io/anySeg/comparison/)** - quality and speed against razdel, NLTK, spaCy, Stanza, trankit, SaT and other tools

> [!NOTE]
> Early version: before 1.0 the API may change between 0.x versions.

## Installation

Python 3.11 or newer is required.

```bash
pip install anyseg
```

Or with [uv](https://docs.astral.sh/uv/):

```bash
uv add anyseg
```

Wheels are built for Linux (Alpine included), macOS and Windows, the free-threaded Python 3.14t and 3.15t included (3.13t is not supported); installing them does not require Rust. On other platforms pip builds the package from source, which requires [Rust](https://www.rust-lang.org/tools/install) 1.88 or newer. The segmenter is also the Rust crate [`anyseg`](https://crates.io/crates/anyseg). See the [Installation](https://sergeyshk.github.io/anySeg/installation/) page.

## Quick start

```python
>>> from anyseg import Segmenter, tokenize

>>> segmenter = Segmenter("ru")
>>> [span.text for span in segmenter.sentenize("Кот спал в 1914 г. Затем ушёл, т. е. исчез.")]
['Кот спал в 1914 г.', 'Затем ушёл, т. е. исчез.']
>>> segmenter.tokenize("Ёж идёт домой")
[Span(start=0, end=2, text='Ёж'), Span(start=3, end=7, text='идёт'), Span(start=8, end=13, text='домой')]
>>> [span.text for span in tokenize("Ростова-на-Дону, кто-то, 2,5-3,5 млн", lang="ru")]
['Ростова', '-', 'на', '-', 'Дону', ',', 'кто-то', ',', '2,5', '-', '3,5', 'млн']
>>> [span.text for span in tokenize("¿Vienes del mar? Dámelo, Sr. Pérez.", lang="es")]
['¿', 'Vienes', 'del', 'mar', '?', 'Dámelo', ',', 'Sr.', 'Pérez', '.']
>>> [span.text for span in tokenize("I don't know Mr. Smith's well-known e-mail.", lang="en")]
['I', "don't", 'know', 'Mr.', "Smith's", 'well', '-', 'known', 'e-mail', '.']
```

Create the segmenter once and use it throughout the program: it is immutable, can be shared between threads and pickled. Positions are offsets in the characters of a Python string, `text[span.start:span.end] == span.text`; the Rust crate gives them in bytes.

A document holds the tokens, the words with the columns of CoNLL-U, the sentences, the paragraphs and their lines:

```python
>>> doc = segmenter.segment("Ёж идёт домой\n\nКот спит")
>>> [sentence.text for sentence in doc.sentences]
['Ёж идёт домой', 'Кот спит']
>>> doc.set_columns(upos=["NOUN", "VERB", "ADV", "NOUN", "VERB"])
>>> doc.words[1]
Word(id=2, form='идёт', upos='VERB')
>>> [word.form for word in Segmenter("es").segment("¿Vienes del mar?").words]
['¿', 'Vienes', 'de', 'el', 'mar', '?']
>>> [word.form for word in Segmenter("en").segment("I don't know.").words]
['I', 'do', "n't", 'know', '.']
```

From the terminal, `anyseg -l ru -f conllu text.txt` writes the text in CoNLL-U. `segmenter.pipe(texts, threads=4)` gives the documents of many texts, segmented in batches without the GIL on several threads, and `segmenter.stream(file)` the documents of a large file as it is read. `doc.to_conllu()` writes a document in CoNLL-U, and `read_conllu(text)` reads documents from it. A segmenter takes more abbreviations and strings that are one token each: `Segmenter("ru", abbreviations=["сущ"], tokens=["C++"])`.

## Comparison

On the test files of the treebanks of Universal Dependencies 2.19, F1 (* marks neural tools). Russian, the neural tools trained on SynTagRus:

| Tool | Tokens, SynTagRus | Tokens, Taiga | Sentence ends, SynTagRus | Sentence ends, Taiga | Tokens/s from Python |
| :-- | --: | --: | --: | --: | --: |
| **anySeg 0.7** | 99.61 | **99.11** | **99.61** | **95.94** | **3.05 M** |
| razdel 0.5.0 | 98.73 | 95.74 | 99.41 | 85.58 | 489 k |
| NLTK 3.10.4 | 98.93 | 96.57 | 97.61 | 82.59 | 195 k |
| spaCy 3.8.16 | 98.38 | 96.85 | 89.60 | 76.18 | 225 k |
| Stanza 1.15.0 * | **99.75** | 95.55 | 99.51 | 95.71 | 2.1 k |
| trankit 1.1.2 * | 99.74 | 95.54 | 99.55 | 94.79 | 1.4 k |

Spanish:

| Tool | Tokens, AnCora | Words, AnCora | Words, GSD | Sentence ends, AnCora | Sentence ends, GSD | Tokens/s from Python |
| :-- | --: | --: | --: | --: | --: | --: |
| **anySeg 0.7** | 99.93 | 99.92 | **99.85** | 99.54 | 96.74 | **4.18 M** |
| NLTK 3.10.4 | 99.80 | 96.50 | 96.33 | 98.58 | 96.51 | 266 k |
| spaCy 3.8.16 | 99.90 | 96.60 | 96.39 | 89.01 | 92.31 | 371 k |
| Stanza 1.15.0 * | **99.99** | **99.95** | 99.80 | **99.59** | 97.37 | 13 k |
| UDPipe 1.4 * | 99.92 | 97.13 | 96.81 | 99.42 | 96.02 | 17 k |
| SaT 12-layer * | - | - | - | 99.36 | **99.65** | 0.3 k |

English:

| Tool | Tokens, EWT | Words, EWT | Words, GUM | Sentence ends, EWT | Sentence ends, GUM | Tokens/s from Python |
| :-- | --: | --: | --: | --: | --: | --: |
| **anySeg 0.7** | **99.46** | **99.26** | 99.57 | 93.28 | 98.20 | 3.67 M |
| NLTK 3.10.4 | 94.78 | 96.34 | 98.15 | 80.27 | 92.41 | 198 k |
| spaCy 3.8.16 | 95.64 | 97.41 | 99.47 | 79.27 | 91.61 | 253 k |
| sentencex 1.0.32 | - | - | - | 91.96 | 97.40 | **19.94 M** |
| Stanza 1.15.0 * | 99.33 | 99.10 | **99.69** | 95.22 | 98.28 | 19 k |
| SaT 12-layer * | - | - | - | **95.75** | **98.36** | 0.3 k |

From Rust, the crate gives 13.2 M tokens per second with sentences on Russian, and 12.9-13.2 M with words on Spanish and English. All tools and sets, and how it is measured: [Comparison](https://sergeyshk.github.io/anySeg/comparison/).

## Development

The project uses [uv](https://docs.astral.sh/uv/) to manage dependencies, [maturin](https://www.maturin.rs/) to build the Rust module and [ruff](https://docs.astral.sh/ruff/) for linting and formatting. [Rust](https://www.rust-lang.org/tools/install) 1.88 or newer is required.

```bash
git clone https://github.com/SergeyShk/anySeg.git
cd anySeg

make deps        # create the environment, install the dependencies and build the Rust module
make test        # run the Python tests, the examples of the docstrings, the README and the documentation, and the Rust tests
make lint        # ruff, mypy, stubtest, rustfmt and clippy
```

The full list of commands is `make help`. Before submitting changes, install the hooks that run the linters on commit and the tests on push:

```bash
uv run pre-commit install
```

## Contributing

Bug reports, ideas and pull requests are welcome - the [issues](https://github.com/SergeyShk/anySeg/issues) are open. The workflow and the checks to run before submitting a pull request are in [CONTRIBUTING.md](https://github.com/SergeyShk/anySeg/blob/master/CONTRIBUTING.md); the rules of conduct are in the [code of conduct](https://github.com/SergeyShk/anySeg/blob/master/CODE_OF_CONDUCT.md).

<details>
<summary><b>Project structure</b></summary>

<br>

*   **crates/anyseg** - the core in Rust: tokens, sentences, the document model and CoNLL-U, with the lists of every language in `data/` behind a Cargo feature
*   **crates/anyseg-py** - the Python module `anyseg._anyseg` built with PyO3
*   **python/anyseg** - the Python package
*   **scripts** - checking the installed package before publishing, and the licenses of the compiled crates
*   **docs** - MkDocs documentation
*   **tests** - tests of the Python package

</details>

## Authors

*   Sergey Shkarin (kouki.sergey@gmail.com)

## License

The code and the lists of the languages are distributed under the [MIT](https://github.com/SergeyShk/anySeg/blob/master/LICENSE.txt) license.

## Citation

If you use **anySeg** in research or software, please cite it with the following BibTeX entry - citations help the development and support of the project. The same metadata is in [CITATION.cff](https://github.com/SergeyShk/anySeg/blob/master/CITATION.cff), which GitHub shows under the "Cite this repository" button. The concept DOI [10.5281/zenodo.23788634](https://doi.org/10.5281/zenodo.23788634) on Zenodo points to all versions of the package; the DOI of a version is on the page of its release.

```bibtex
@software{anySeg,
  author = {Sergey Shkarin},
  title = {{anySeg, fast segmentation of text into tokens and sentences}},
  year = 2026,
  doi = {10.5281/zenodo.23788634},
  url = {https://github.com/SergeyShk/anySeg}
}
```
