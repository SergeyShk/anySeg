# Languages

`Segmenter(lang)` takes the ISO 639-1 code of a language: `"ru"`, `"es"` or `"en"`. The rules are the same for every language: paragraphs and lines, final marks, numbers, the web, emoticons and emoji, list items and verse. A language brings its lists - abbreviations, the words that end a sentence, the parts of multiword tokens - and the conventions of one treebank of [Universal Dependencies](https://universaldependencies.org/), named in the table, where the guidelines leave a choice.

| Language | Code | Treebank | Multiword tokens | Hyphenated words |
| :-- | :-- | :-- | :-- | :-- |
| [Russian](russian.md) | `ru` | SynTagRus | - | one token: «кто-то» |
| [Spanish](spanish.md) | `es` | AnCora | «del», «dárselo» | one token: «franco-alemán» |
| [English](english.md) | `en` | EWT | «don't», «John's» | three tokens: «well», «-», «known» |

A token holds several words only where the language writes them together: Spanish «del» is «de» + «el» and «dárselo» is «dar» + «se» + «lo», English «don't» is «do» + «n't» and «John's» is «John» + «'s». The tokens stay those of the text, and a [document](document.md#word) gives the words. A hyphen splits where the treebank of the language splits it: in Russian after a first part that inflects, «Ростова-на-Дону», and in English except after a prefix, «e-mail»; a range of numbers is three tokens in Russian and English and one in Spanish.

In Python every language is in the package; in the [Rust crate](installation.md#rust) each is a Cargo feature, on by default.

=== "Code"

    ``` python
    from anyseg import Segmenter

    [span.text for span in Segmenter("ru").tokenize("Ростова-на-Дону, кто-то, 1990-1995")]
    [span.text for span in Segmenter("es").tokenize("franco-alemán, 1990-1995")]
    [span.text for span in Segmenter("en").tokenize("well-known, e-mail, 1990-1995")]
    [[word.form for word in token.words] for token in Segmenter("en").segment("I don't").tokens]
    ```

=== "Result"

    ```
    ['Ростова', '-', 'на', '-', 'Дону', ',', 'кто-то', ',', '1990', '-', '1995']
    ['franco-alemán', ',', '1990-1995']
    ['well', '-', 'known', ',', 'e-mail', ',', '1990', '-', '1995']
    [['I'], ['do', "n't"]]
    ```
