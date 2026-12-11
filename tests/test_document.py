import copy
import gc
import pickle
import random
import subprocess
import sys
import unicodedata
from collections.abc import Sequence
from concurrent.futures import ThreadPoolExecutor

import pytest

from anyseg import (
    Document,
    Lines,
    Paragraphs,
    Segmenter,
    Sentences,
    Span,
    Tokens,
    Words,
    read_conllu,
    segment,
)

# Two paragraphs, a line break inside the first one, an emoji, a byte order mark and two spaces
TEXT = "Ёж идёт домой\nкот спит 😀\n\n\ufeffУтро  Ночь"
TOKENS = [
    (0, 2, "Ёж"),
    (3, 7, "идёт"),
    (8, 13, "домой"),
    (14, 17, "кот"),
    (18, 22, "спит"),
    (23, 24, "😀"),
    (27, 31, "Утро"),
    (33, 37, "Ночь"),
]


def conllu(*sentences):
    """CoNLL-U of sentences given as lists of comment lines and token lines with columns in tuples"""
    lines = []
    for sentence in sentences:
        lines.extend("\t".join(line) if isinstance(line, tuple) else line for line in sentence)
        lines.append("")
    return "\n".join(lines) + "\n"


UD = conllu(
    [
        "# newdoc id = d1",
        "# sent_id = 1",
        "# text = Vino  del norte.",
        ("1", "Vino", "venir", "VERB", "_", "Mood=Ind", "0", "root", "_", "_"),
        ("2-3", "del", "_", "_", "_", "_", "_", "_", "_", "_"),
        ("2", "de", "de", "ADP", "_", "_", "4", "case", "4:case", "_"),
        ("3", "el", "el", "DET", "_", "_", "4", "det", "4:det", "_"),
        ("3.1", "vino", "venir", "VERB", "_", "_", "_", "_", "0:root", "_"),
        ("4", "norte", "norte", "NOUN", "_", "_", "1", "obl", "1:obl", "SpaceAfter=No"),
        ("5", ".", ".", "PUNCT", "_", "_", "1", "punct", "_", "_"),
    ],
    [
        "# newpar",
        "# sent_id = 2",
        ("1", "Sí", "sí", "INTJ", "_", "_", "0", "root", "_", "SpaceAfter=No"),
        ("2", ".", ".", "PUNCT", "_", "_", "1", "punct", "_", "_"),
    ],
    [
        "# newdoc",
        "# text = 10 000 рублей",
        ("1", "10 000", "10 000", "NUM", "_", "_", "2", "nummod", "_", "_"),
        ("2", "рублей", "рубль", "NOUN", "_", "_", "0", "root", "_", "_"),
    ],
)


@pytest.fixture
def doc():
    return Segmenter("ru").segment(TEXT)


def test_tokens(doc):
    assert doc.text is TEXT
    assert [(token.start, token.end, token.text) for token in doc.tokens] == TOKENS
    assert [token.index for token in doc.tokens] == list(range(8))
    assert [token.spaces_after for token in doc.tokens] == [
        " ",
        " ",
        "\n",
        " ",
        " ",
        "\n\n\ufeff",
        "  ",
        "",
    ]
    assert repr(doc.tokens[0]) == "Token(start=0, end=2, text='Ёж')"
    assert repr(doc) == "Document(tokens=8, words=8, sentences=2, paragraphs=2)"


def test_words(doc):
    assert [word.form for word in doc.words] == [text for _, _, text in TOKENS]
    assert [word.id for word in doc.words] == [1, 2, 3, 4, 5, 6, 1, 2]
    word = doc.words[6]
    assert word.token == doc.tokens[6]
    assert list(doc.tokens[6].words) == [word]
    assert word.sentence == doc.sentences[1] == doc.tokens[6].sentence
    assert (word.lemma, word.upos, word.xpos, word.feats, word.head) == (None,) * 5
    assert (word.deprel, word.deps, word.misc) == (None,) * 3
    assert repr(word) == "Word(id=1, form='Утро')"


def test_sentences_and_paragraphs(doc):
    assert [(s.start, s.end, s.text) for s in doc.sentences] == [
        (0, 24, "Ёж идёт домой\nкот спит 😀"),
        (27, 37, "Утро  Ночь"),
    ]
    sentence = doc.sentences[1]
    assert list(sentence.tokens) == list(doc.tokens[6:])
    assert list(sentence.words) == list(doc.words[6:])
    assert sentence.paragraph == doc.paragraphs[1]
    assert repr(sentence) == "Sentence(start=27, end=37, text='Утро  Ночь')"
    paragraph = doc.paragraphs[0]
    assert (paragraph.start, paragraph.end, paragraph.index) == (0, 24, 0)
    assert list(paragraph.sentences) == [doc.sentences[0]]
    assert len(paragraph.tokens) == 6
    assert repr(doc.paragraphs[1]) == "Paragraph(start=27, end=37, text='Утро  Ночь')"


def test_lines(doc):
    assert [(line.start, line.end, line.text, line.break_before) for line in doc.lines] == [
        (0, 13, "Ёж идёт домой", None),
        (14, 24, "кот спит 😀", "typeset"),
        (27, 37, "Утро  Ночь", None),
    ]
    assert (
        repr(doc.lines[1]) == "Line(start=14, end=24, text='кот спит 😀', break_before='typeset')"
    )


def test_sequences(doc):
    tokens = doc.tokens
    assert isinstance(tokens, Tokens)
    assert isinstance(doc.words, Words)
    assert isinstance(doc.sentences, Sentences)
    assert isinstance(doc.paragraphs, Paragraphs)
    assert isinstance(doc.lines, Lines)
    assert len(tokens) == 8
    assert tokens[-1] == tokens[7]
    middle = tokens[2:5]
    assert isinstance(middle, Tokens)
    assert [token.text for token in middle] == ["домой", "кот", "спит"]
    assert [token.text for token in middle[1:]] == ["кот", "спит"]
    assert middle[-1] == tokens[4]
    assert [token.index for token in tokens[::3]] == [0, 3, 6]
    assert [token.index for token in tokens[::-2]] == [7, 5, 3, 1]
    assert len(tokens[5:2]) == 0
    assert isinstance(tokens, Sequence)
    assert [token.index for token in reversed(middle)] == [4, 3, 2]
    assert tokens.index(tokens[3]) == 3
    assert middle.index(tokens[3]) == 1
    assert tokens.index(tokens[3], -5, -4) == 3
    assert (tokens.count(tokens[0]), middle.count(tokens[0])) == (1, 0)
    assert tokens[0] in tokens
    assert tokens[0] not in middle
    assert "Ёж" not in tokens
    assert Segmenter("ru").segment(TEXT).tokens[0] not in tokens
    for args in [(tokens[0], 1), (tokens[5], 0, 5), (doc.words[0],)]:
        with pytest.raises(ValueError, match="the value is not among the tokens"):
            tokens.index(*args)
    assert repr(doc.sentences[1].tokens) == (
        "Tokens([Token(start=27, end=31, text='Утро'), Token(start=33, end=37, text='Ночь')])"
    )
    for index in (8, -9):
        with pytest.raises(IndexError, match="tokens index out of range"):
            tokens[index]
    with pytest.raises(TypeError):
        tokens["0"]


def test_positions(doc):
    for parts in (doc.tokens, doc.sentences, doc.paragraphs, doc.lines, doc.sentences[1].tokens):
        assert parts.starts == [part.start for part in parts]
        assert parts.ends == [part.end for part in parts]
    assert doc.tokens.starts[-2:] == [27, 33]
    assert doc.sentences[1:].ends == [sentence.end for sentence in doc.sentences[1:]]
    copy = Document.from_tokens(doc.text, doc.tokens.starts, doc.tokens.ends)
    assert [token.text for token in copy.tokens] == [token.text for token in doc.tokens]
    assert not hasattr(doc.words, "starts")


def test_views_compare_by_document(doc):
    other = Segmenter("ru").segment(TEXT)
    assert doc.tokens[0] == doc.tokens[0]
    assert doc.tokens[0] != doc.tokens[1]
    assert doc.tokens[0] != other.tokens[0]
    assert doc.words[0] != doc.tokens[0]
    assert len({doc.tokens[0], doc.tokens[0], doc.tokens[1], other.tokens[0]}) == 3
    assert len({doc.lines[0], doc.lines[0]}) == len({doc.paragraphs[0], doc.paragraphs[0]}) == 1


def test_columns(doc):
    assert doc.column("form") == [text for _, _, text in TOKENS]
    assert doc.column("lemma") == doc.column("head") == [None] * 8
    doc.set_columns(
        upos=["NOUN", "VERB", "ADV", "NOUN", "VERB", "SYM", "NOUN", "NOUN"],
        head=[2, 0, 2, 2, 0, 5, 0, 1],
        lemma=("ёж", None, None, None, None, None, None, None),
    )
    assert doc.column("upos")[:2] == ["NOUN", "VERB"]
    assert doc.column("head")[-1] == 1
    assert repr(doc.words[0]) == "Word(id=1, form='Ёж', lemma='ёж', upos='NOUN', head=2)"
    doc.set_columns(lemma=[None] * 8)
    assert doc.words[0].lemma is None
    with pytest.raises(ValueError, match=r"^unknown column 'id', expected one of: form, lemma"):
        doc.column("id")


@pytest.mark.parametrize(
    ("columns", "error", "message"),
    [
        ({"upos": ["X"]}, ValueError, "upos has 1 values for 8 words"),
        ({"feats": [""] * 8}, ValueError, "feats of word 0 is empty or holds whitespace"),
        (
            {"misc": ["a\tb"] * 8},
            ValueError,
            "misc of word 0 is empty or holds a tab or a line break",
        ),
        ({"upos": ["NO UN"] * 8}, ValueError, "upos of word 0 is empty or holds whitespace"),
        (
            {"lemma": ["a\nb"] * 8},
            ValueError,
            "lemma of word 0 is empty or holds a tab or a line break",
        ),
        ({"head": [7] * 8}, ValueError, "head of word 0 is 7, but its sentence has 6 words"),
        ({"head": [-1] * 8}, ValueError, "head of word 0 is -1, not 0 or a word ID"),
        ({"form": ["x"] * 8}, ValueError, "'form' cannot be set, expected: lemma, upos"),
        ({"lemma": [1] * 8}, TypeError, None),
        ({"head": ["1"] * 8}, TypeError, None),
        ({"upos": "NOUN"}, TypeError, None),
    ],
)
def test_wrong_columns(doc, columns, error, message):
    with pytest.raises(error, match=message):
        doc.set_columns(**{"upos": ["X"] * 8, **columns})
    assert doc.column("upos") == [None] * 8


def test_from_tokens():
    text = "😀 Ёж\n\nкот идёт"
    doc = Document.from_tokens(text, [0, 2, 6, 10], [1, 4, 9, 14], sentence_starts=[1])
    assert doc.text is text
    assert [token.text for token in doc.tokens] == ["😀", "Ёж", "кот", "идёт"]
    assert [sentence.text for sentence in doc.sentences] == ["😀", "Ёж", "кот идёт"]
    assert [len(paragraph.sentences) for paragraph in doc.paragraphs] == [2, 1]
    doc = Document.from_tokens(text, (0, 2, 6, 10), (1, 4, 9, 14))
    assert [sentence.text for sentence in doc.sentences] == ["😀 Ёж", "кот идёт"]
    assert len(Document.from_tokens(" ", [], []).sentences) == 0


@pytest.mark.parametrize(
    ("text", "starts", "ends", "sentence_starts", "message"),
    [
        ("ab", [0], [1, 2], None, "1 starts and 2 ends"),
        ("ab", [1], [1], None, "token 0: is empty"),
        ("ab", [0], [3], None, "token 0: ends after the text"),
        ("ab", [0, 0], [1, 2], None, "token 1: overlaps or precedes the token before it"),
        (" ab", [0], [2], None, "token 0: starts or ends with whitespace"),
        ("a\n\nb", [0], [4], None, "token 0: runs over a paragraph boundary"),
        ("ab", [-1], [1], None, "token 0: starts before the text"),
        ("a b", [2], [3], None, "token 0: the text before it holds characters that no token has"),
        (
            "a b",
            [0],
            [1],
            None,
            "the text after the last token holds characters that no token has",
        ),
        ("a b", [0, 2], [1, 3], [2], "sentence starts must be increasing token indices"),
        ("a b", [0, 2], [1, 3], [1, 1], "sentence starts must be increasing token indices"),
    ],
)
def test_wrong_tokens(text, starts, ends, sentence_starts, message):
    with pytest.raises(ValueError, match=f"^{message}$"):
        Document.from_tokens(text, starts, ends, sentence_starts=sentence_starts)


def test_generated_conllu(doc):
    doc.set_columns(upos=["NOUN", "VERB", "ADV", "NOUN", "VERB", "SYM", "NOUN", "NOUN"])
    assert doc.to_conllu() == conllu(
        [
            "# newdoc",
            "# newpar",
            "# sent_id = 1",
            "# text = Ёж идёт домой кот спит 😀",
            ("1", "Ёж", "_", "NOUN", "_", "_", "_", "_", "_", "_"),
            ("2", "идёт", "_", "VERB", "_", "_", "_", "_", "_", "_"),
            ("3", "домой", "_", "ADV", "_", "_", "_", "_", "_", "SpacesAfter=\\n"),
            ("4", "кот", "_", "NOUN", "_", "_", "_", "_", "_", "_"),
            ("5", "спит", "_", "VERB", "_", "_", "_", "_", "_", "_"),
            ("6", "😀", "_", "SYM", "_", "_", "_", "_", "_", "_"),
        ],
        [
            "# newpar",
            "# sent_id = 2",
            "# text = Утро  Ночь",
            ("1", "Утро", "_", "NOUN", "_", "_", "_", "_", "_", "SpacesAfter=\\s\\s"),
            ("2", "Ночь", "_", "NOUN", "_", "_", "_", "_", "_", "_"),
        ],
    )
    (back,) = read_conllu(doc.to_conllu())
    assert [token.text for token in back.tokens] == [text for _, _, text in TOKENS]
    assert back.column("upos") == doc.column("upos")
    assert [len(paragraph.sentences) for paragraph in back.paragraphs] == [1, 1]


def test_document_id(doc):
    lines = doc.to_conllu(doc_id="d1").splitlines()
    assert [line for line in lines if line.startswith(("# newdoc", "# sent_id"))] == [
        "# newdoc id = d1",
        "# sent_id = d1-1",
        "# sent_id = d1-2",
    ]
    assert doc.to_conllu(doc_id="е\u0308ж").startswith("# newdoc id = ёж\n")
    for doc_id in ["", "d 1"]:
        with pytest.raises(ValueError, match="is empty or holds whitespace"):
            doc.to_conllu(doc_id=doc_id)
    (read,) = read_conllu(UD.split("# newdoc\n")[0])
    assert read.to_conllu(doc_id="x") == read.to_conllu()


def test_conllu_of_a_piece_of_a_paragraph():
    doc = segment("   Ёж идёт.\n   ", lang="ru")
    written = doc.to_conllu(doc_id="d1", continued=True, cut=True)
    assert written.startswith("# sent_id = d1-1\n")
    assert [line.split("\t")[9] for line in written.splitlines() if line[:1].isdigit()] == [
        "_",
        "SpaceAfter=No",
        "SpacesAfter=\\n\\s\\s\\s",
    ]
    assert doc.to_conllu(continued=False, cut=False) == doc.to_conllu()


def test_conllu_in_nfc():
    text = "Мои\u0306 е\u0308ж"
    doc = segment(text, lang="ru")
    doc.set_columns(lemma=["мои\u0306", None], misc=["Gloss=my own", None])
    written = doc.to_conllu()
    assert "# text = Мой ёж\n" in written
    assert "1\tМой\tмой\t_\t_\t_\t_\t_\t_\tGloss=my own\n" in written
    assert doc.text is text
    (read,) = read_conllu(UD.split("# newdoc\n")[0])
    read.set_columns(misc=["MWE=a b", *read.column("misc")[1:]])
    assert read.words[0].misc == "MWE=a b"


def test_spaces_in_conllu():
    written = segment("а\u00a0б\u200bв\u2028г", lang="ru").to_conllu()
    assert "# text = а бв г\n" in written
    assert [line.split("\t")[9] for line in written.splitlines() if line[:1].isdigit()] == [
        "_",
        "SpaceAfter=No",
        "SpacesAfter=\\n",
        "_",
    ]
    doc = Document.from_tokens(
        "Ёж идёт.\nКот спит.", [0, 3, 9, 13], [2, 8, 12, 18], sentence_starts=[2]
    )
    (back,) = read_conllu(doc.to_conllu())
    assert back.text == doc.text
    assert [(line.text, line.break_before) for line in back.lines] == [
        ("Ёж идёт.", None),
        ("Кот спит.", "author"),
    ]


def test_indented_paragraphs_in_conllu():
    text = "   Стих один,\n   стих два.\n\n     Строфа два,\n   строка."
    written = segment(text, lang="ru").to_conllu()
    assert "1\tСтих\t_\t_\t_\t_\t_\t_\t_\tSpacesBefore=\\s\\s\\s\n" in written
    assert read_conllu(written)[0].text == text


def test_read_conllu():
    docs = read_conllu(UD)
    assert len(docs) == 2
    assert "".join(doc.to_conllu() for doc in docs) == UD
    assert [doc.text for doc in read_conllu("\ufeff" + UD)] == [doc.text for doc in docs]
    doc = docs[0]
    assert doc.text == "Vino  del norte.\n\nSí."
    token = doc.tokens[1]
    assert (token.start, token.end, token.text, token.spaces_after) == (6, 9, "del", " ")
    assert [word.form for word in token.words] == ["de", "el"]
    assert [word.id for word in doc.words] == [1, 2, 3, 4, 5, 1, 2]
    word = doc.words[2]
    assert (word.lemma, word.upos, word.head, word.deprel, word.deps, word.token) == (
        "el",
        "DET",
        4,
        "det",
        "4:det",
        token,
    )
    assert doc.words[3].misc == "SpaceAfter=No"
    assert [sentence.text for sentence in doc.sentences] == ["Vino  del norte.", "Sí."]
    assert len(doc.paragraphs) == len(doc.lines) == 2
    assert [len(token.words) for token in doc.tokens] == [1, 2, 1, 1, 1, 1]
    assert [word.sentence.index for word in doc.words] == [0, 0, 0, 0, 0, 1, 1]
    assert [word.form for word in doc.sentences[0].words] == ["Vino", "de", "el", "norte", "."]
    assert [token.sentence.index for token in doc.paragraphs[1].tokens] == [1, 1]
    assert docs[1].tokens[0].text == "10 000"
    doc.set_columns(upos=["AUX", *doc.column("upos")[1:]])
    assert (
        doc.to_conllu()
        == UD.split("\n\n# newdoc\n")[0].replace("VERB\t_\tMood", "AUX\t_\tMood", 1) + "\n\n"
    )


def test_conllu_forms_and_empty_fields():
    # A form other than the text of its token, and an empty field, written back as they were
    text = conllu(
        ["# text = 10\u00a0000 руб", ("1", "10 000", "", *["_"] * 7), ("2", "руб", *["_"] * 8)]
    )
    doc = read_conllu(text)[0]
    assert [token.text for token in doc.tokens] == ["10\u00a0000", "руб"]
    assert [word.form for word in doc.words] == ["10 000", "руб"]
    assert (doc.words[0].lemma, doc.words[1].lemma) == ("", None)
    assert doc.to_conllu() == text


@pytest.mark.parametrize(
    ("text", "message"),
    [
        ("1\ta\n\n", "line 1: expected 10 tab-separated columns, got 2"),
        (conllu([("2", "a", *["_"] * 8)]), "line 1: expected word 1, got '2'"),
        (conllu(["# text = a", ("1", "b", *["_"] * 8)]), "line 2: the form 'b' does not match"),
        (conllu([("1-2", "ab", *["_"] * 8)]), "line 2: a sentence without words"),
        (
            conllu([("1-2", "ab", *["_"] * 8), ("1", "a", *["_"] * 8), ("2", "b", *"____3___")]),
            "line 3: the head is 3, but the sentence has 2 words",
        ),
        ("1\ta\t_\t_\t_\t_\t_\t_\t_\t_\n", "line 1: the text does not end with a blank line"),
    ],
)
def test_wrong_conllu(text, message):
    with pytest.raises(ValueError, match=message.replace("'", '"')):
        read_conllu(text)


def test_random_texts():
    segmenter = Segmenter("ru")
    rng = random.Random(1)
    alphabet = "ab Ёж\u0301😀.\n\n\r\t\u00a0\u2028\u2029\ufeff\u200b"
    for _ in range(300):
        text = "".join(rng.choices(alphabet, k=rng.randrange(60)))
        doc = segmenter.segment(text)
        spans = [(span.start, span.end) for span in segmenter.tokenize(text)]
        assert [(token.start, token.end) for token in doc.tokens] == spans
        sentences = [(span.start, span.end) for span in segmenter.sentenize(text)]
        assert [(sentence.start, sentence.end) for sentence in doc.sentences] == sentences
        assert len(doc.words) == len(doc.tokens)
        for paragraph in doc.paragraphs:
            lines = [line for line in doc.lines if paragraph.start <= line.start < paragraph.end]
            assert lines[0].break_before is None
            assert (lines[0].start, lines[-1].end) == (paragraph.start, paragraph.end)
            assert all(line.break_before in ("author", "typeset") for line in lines[1:])
        for token in doc.tokens:
            assert any(line.start <= token.start and token.end <= line.end for line in doc.lines)
        if doc.tokens:
            (back,) = read_conllu(doc.to_conllu())
            forms = [unicodedata.normalize("NFC", token.text) for token in doc.tokens]
            assert [token.text for token in back.tokens] == forms


def test_threads():
    doc = segment(" ".join(f"слово{number}" for number in range(2000)), lang="ru")
    upos = [["NOUN"] * 2000, ["VERB"] * 2000]

    def work(number):
        if number % 5 == 0:
            doc.set_columns(upos=upos[number % 2])
            return None
        values = {word.upos for word in doc.words[::97]}
        assert len(values) <= 2
        return [token.text for token in doc.tokens[number : number + 3]]

    with ThreadPoolExecutor(8) as pool:
        results = list(pool.map(work, range(200)))
    assert results[1] == ["слово1", "слово2", "слово3"]


def same(first, second):
    """Whether two documents have the same parts, columns and CoNLL-U"""
    parts = ("tokens", "words", "sentences", "paragraphs", "lines")
    return (
        first.text == second.text
        and all(
            list(map(repr, getattr(first, part))) == list(map(repr, getattr(second, part)))
            for part in parts
        )
        and all(
            first.column(column) == second.column(column)
            for column in ("form", "lemma", "upos", "xpos", "feats", "head", "deprel", "deps")
        )
        and first.column("misc") == second.column("misc")
        and first.to_conllu() == second.to_conllu()
    )


@pytest.mark.parametrize("protocol", range(pickle.HIGHEST_PROTOCOL + 1))
def test_pickle(doc, protocol):
    conllu = (
        "# newpar\n# sent_id = a\n# text = Del ёж\n1-2\tDel\t_\t_\t_\t_\t_\t_\t_\t_\n"
        "1\tde\tde\tADP\t_\t_\t0\troot\t_\t_\n2\tel\t_\t_\t_\t_\t1\t_\t_\t_\n"
        "2.1\tx\t_\t_\t_\t_\t_\t_\t_\t_\n3\tёж\t_\t_\t_\t_\t_\t_\t_\t_\n\n"
    )
    wrapped = Segmenter("ru").segment("Кот шёл\nдомой. Ёж спит\nтут.\n\nУтро")
    annotated = Segmenter("ru").segment(TEXT)
    annotated.set_columns(lemma=["ёж", *[None] * (len(annotated.words) - 1)])
    annotated.set_columns(head=[0, *[None] * (len(annotated.words) - 1)])
    surrogate = Segmenter("ru").segment(f"Ёж {chr(0xD83D)} идёт.")
    for value in (
        doc,
        wrapped,
        annotated,
        surrogate,
        read_conllu(conllu)[0],
        Segmenter("ru").segment(""),
        Segmenter("ru").segment("Кот спит. " * 1000),
        Document.from_tokens("Ёж идёт", [0, 3], [2, 7]),
    ):
        restored = pickle.loads(pickle.dumps(value, protocol))
        assert type(restored) is Document
        assert same(restored, value)
    # The columns go with the document and the copy has its own
    restored = pickle.loads(pickle.dumps(annotated, protocol))
    assert restored.column("lemma")[0] == "ёж"
    assert restored.words[0].head == 0
    restored.set_columns(lemma=[None] * len(annotated.words))
    assert annotated.column("lemma")[0] == "ёж"


@pytest.mark.parametrize("function", [copy.copy, copy.deepcopy])
def test_copy(doc, function):
    assert same(function(doc), doc)


def test_pickle_damaged():
    doc = Segmenter("ru").segment(TEXT)
    function, (text, state) = doc.__reduce__()
    assert same(function(text, state), doc)
    for wrong, message in (
        (state[:-1], "damaged"),
        (state + b"\0", "damaged"),
        (b"", "damaged"),
        (b"\xff" + state[1:], "the format 255"),
    ):
        with pytest.raises(ValueError, match=message):
            function(text, wrong)
    with pytest.raises(ValueError, match="damaged"):
        function("Ёж", state)


@pytest.mark.parametrize("protocol", range(pickle.HIGHEST_PROTOCOL + 1))
def test_parts_are_not_picklable(doc, protocol):
    for value in (doc.tokens, doc.tokens[0], doc.words[0], doc.lines, iter(doc.sentences)):
        with pytest.raises(
            TypeError, match=f"cannot pickle 'anyseg.{type(value).__name__}' object"
        ):
            pickle.dumps(value, protocol)


def test_lone_surrogate_next_to_a_multiword_token():
    text = f"del {chr(0xD800)}x"
    document = Segmenter("es").segment(text)
    forms = ["de", "el", chr(0xD800), "x"]
    assert [word.form for word in document.words] == forms
    assert document.column("form") == forms
    # U+FFFD in the text stays as it is next to a lone surrogate
    document = Segmenter("es").segment(f"del {chr(0xD800)}x \ufffd y")
    forms = ["de", "el", chr(0xD800), "x", "\ufffd", "y"]
    assert [word.form for word in document.words] == forms
    assert document.column("form") == forms
    assert pickle.loads(pickle.dumps(document)).column("form") == forms


def test_lone_surrogate():
    # The document keeps its text and its parts show it; CoNLL-U, in UTF-8, has U+FFFD
    high, low = chr(0xD83D), chr(0xDE00)
    for text in (f"Ёж {high}. Кот {low}{high}", "а " * 5000 + high):
        doc = segment(text, lang="ru")
        assert doc.text == text
        assert [token.text for token in doc.tokens] == [
            text[start:end] for start, end in zip(doc.tokens.starts, doc.tokens.ends, strict=True)
        ]
        assert doc.column("form") == [token.text for token in doc.tokens]
        assert [word.form for word in doc.words] == doc.column("form")
        assert high in doc.sentences[-1].text
        assert high in doc.paragraphs[0].text
        assert high in doc.lines[0].text
        assert "\\ud83d" in repr(doc.words[-1])
        conllu = doc.to_conllu()
        assert "\ufffd" in conllu
        assert conllu.encode()
    doc = Document.from_tokens(f"а {high}", [0, 2], [1, 3])
    assert doc.tokens[1].text == high
    # Between the tokens it is a character that no token has
    with pytest.raises(ValueError, match="no token has"):
        Document.from_tokens(f"а {high}", [0], [1])

    class Text(str):
        pass

    assert segment(Text(f"Ёж {high}"), lang="ru").text == f"Ёж {high}"
    assert Document.from_tokens(Text(f"а {high}"), [0, 2], [1, 3]).tokens[1].text == high
    # CoNLL-U has a form per word, written back as it is read
    with pytest.raises(UnicodeEncodeError):
        read_conllu(f"1\t{high}\t_\t_\t_\t_\t_\t_\t_\t_\n\n")


def test_not_tracked_by_the_collector(doc):
    sentence = doc.sentences[0]
    values = [
        *Segmenter("ru").tokenize("Ёж идёт"),
        doc.tokens,
        doc.tokens[1:],
        *doc.tokens[::2],
        *doc.words,
        sentence,
        sentence.tokens,
        sentence.paragraph,
        doc.words[0].token,
        iter(doc.lines),
    ]
    assert not any(gc.is_tracked(value) for value in values)


def test_lazy_iteration(doc):
    tokens = iter(doc.tokens)
    assert iter(tokens) is tokens
    assert next(tokens).text == "Ёж"
    assert [token.text for token in tokens] == [text for _, _, text in TOKENS[1:]]
    assert next(tokens, None) is None
    shared = iter(segment(" ".join(f"слово{number}" for number in range(5000)), lang="ru").tokens)
    with ThreadPoolExecutor(4) as pool:
        parts = list(pool.map(lambda _: [token.index for token in shared], range(4)))
    assert sorted(index for part in parts for index in part) == list(range(5000))


def test_huge_integers(doc):
    with pytest.raises(IndexError):
        doc.tokens[10**30]
    with pytest.raises(IndexError):
        doc.tokens[-(10**30)]
    assert doc.tokens.index(doc.tokens[1], -(10**30), 10**30) == 1
    with pytest.raises(ValueError, match="head of word 0 is 1180591620717411303424"):
        doc.set_columns(head=[2**70] + [None] * (len(doc.words) - 1))
    for starts in ([-1], [10**30]):
        with pytest.raises(ValueError, match="sentence starts must be increasing"):
            Document.from_tokens("Ёж идёт", [0, 3], [2, 7], sentence_starts=starts)
    with pytest.raises(ValueError, match="token 1: ends after the text"):
        Document.from_tokens("Ёж идёт", [0, 3], [2, 10**30])


def test_long_texts():
    # Texts this long are segmented without the GIL, from a temporary copy in UTF-8
    piece = "Ёж идёт домой. Кот спит.\n\n"
    text = piece * 400
    segmenter = Segmenter("ru")
    size = sys.getsizeof(text)
    tokens = segmenter.tokenize(text)
    sentences = segmenter.sentenize(text)
    doc = segmenter.segment(text)
    assert sys.getsizeof(text) == size
    assert len(tokens) == 2800 and len(sentences) == 800
    assert tokens[-1] == Span(len(text) - 3, len(text) - 2, ".")
    assert [sentence.text for sentence in sentences[-2:]] == ["Ёж идёт домой.", "Кот спит."]
    assert [(token.start, token.end) for token in doc.tokens] == [(t.start, t.end) for t in tokens]
    (back,) = read_conllu(doc.to_conllu())
    assert [token.text for token in back.tokens] == [token.text for token in tokens]


def test_column_and_set_columns_from_threads():
    # A list made under the lock may start a collection whose finalizers release the GIL; a second reader
    # then waits for the lock with the GIL, after the writer: the process hung on Python 3.11
    script = """
import threading, time
from anyseg import segment
doc = segment(" ".join(f"слово{i}" for i in range(50)), lang="ru")
stop = threading.Event()
class Cycle:
    __slots__ = ("me", "__weakref__")
    def __init__(self):
        self.me = self
    def __del__(self):
        time.sleep(0)
def reader():
    kept, calls = [], 0
    while not stop.is_set():
        if calls % 20 == 0:
            Cycle()
        kept.append(doc.column("upos"))
        calls += 1
def writer():
    values = [["NOUN"] * 50, ["VERB"] * 50]
    while not stop.is_set():
        doc.set_columns(upos=values[0])
        values.reverse()
threads = [threading.Thread(target=work) for work in (reader, reader, writer)]
for thread in threads:
    thread.start()
time.sleep(3)
stop.set()
for thread in threads:
    thread.join()
"""
    subprocess.run([sys.executable, "-c", script], check=True, timeout=60)


def test_text_of_a_subclass():
    # Attributes of a subclass of str could close a cycle through the views, which the collector does not track
    class Text(str):
        pass

    def documents():
        return sum(type(value) is Document for value in gc.get_objects())

    gc.collect()
    before = documents()
    for _ in range(100):
        text = Text("Ёж идёт домой. Кот спит.")
        doc = segment(text, lang="ru")
        text.first = doc.tokens[0]
        assert type(doc.text) is str and doc.text == text
    del text, doc
    gc.collect()
    assert documents() == before
    plain = "Ёж идёт"
    assert segment(plain, lang="ru").text is plain


def test_multiword_tokens():
    doc = Segmenter("es").segment("Él vino del mar, decírselo. Al fin")
    assert [token.text for token in doc.tokens] == [
        "Él",
        "vino",
        "del",
        "mar",
        ",",
        "decírselo",
        ".",
        "Al",
        "fin",
    ]
    assert doc.column("form") == [
        "Él",
        "vino",
        "de",
        "el",
        "mar",
        ",",
        "decir",
        "se",
        "lo",
        ".",
        "A",
        "el",
        "fin",
    ]
    token = doc.tokens[2]
    assert (token.start, token.end) == (8, 11)
    assert [word.form for word in token.words] == ["de", "el"]
    word = doc.words[3]
    assert (word.id, word.form, word.token.text) == (4, "el", "del")
    assert [word.id for word in doc.sentences[1].words] == [1, 2, 3]
    doc.set_columns(upos=["X"] * 13)
    with pytest.raises(ValueError, match="9 values for 13 words"):
        doc.set_columns(upos=["X"] * 9)
    assert doc.words[3].upos == "X"


def test_multiword_tokens_in_conllu():
    text = "Vengo del mar"
    doc = Segmenter("es").segment(text)
    conllu = doc.to_conllu()
    assert "2-3\tdel\t_\t_\t_\t_\t_\t_\t_\t_\n2\tde\t" in conllu
    read = read_conllu(conllu)[0]
    assert read.text == text
    assert read.column("form") == doc.column("form")
    assert [token.text for token in read.tokens] == [token.text for token in doc.tokens]


def test_multiword_tokens_in_a_pickle():
    doc = Segmenter("es").segment("Vengo del mar")
    copy = pickle.loads(pickle.dumps(doc))
    assert copy.column("form") == doc.column("form")
    assert copy.to_conllu() == doc.to_conllu()


def test_multiword_tokens_of_pipe():
    segmenter = Segmenter("es")
    texts = ["Vengo del mar", "Voy al cine"]
    for document, text in zip(segmenter.pipe(texts), texts, strict=True):
        assert document.column("form") == segmenter.segment(text).column("form")
        assert len(document.words) == 4
        assert len(document.tokens) == 3


def test_from_tokens_with_multiword_tokens():
    doc = Document.from_tokens("Vengo del mar", [0, 6, 10], [5, 9, 13], words={1: ("de", "el")})
    assert doc.column("form") == ["Vengo", "de", "el", "mar"]
    assert [word.form for word in doc.tokens[1].words] == ["de", "el"]
    doc = Document.from_tokens("Vengo", [0], [5], words={})
    assert len(doc.words) == 1


@pytest.mark.parametrize(
    ("words", "error", "message"),
    [
        ({3: ["a", "b"]}, ValueError, "multiword token 3"),
        ({-1: ["a", "b"]}, ValueError, "multiword token -1"),
        ({10**30: ["a", "b"]}, ValueError, "multiword token"),
        ({0: ["a"]}, ValueError, "fewer than two forms"),
        ({0: ["a", ""]}, ValueError, "is empty or holds"),
        ({0: ["a", "b\tc"]}, ValueError, "is empty or holds"),
        ({0: ["a", "b\nc"]}, ValueError, "is empty or holds"),
        ({0: "ab"}, TypeError, "str"),
        ({0: [1, 2]}, TypeError, "str"),
        ({"0": ["a", "b"]}, TypeError, "int"),
        ([(0, ["a", "b"])], TypeError, "mapping"),
    ],
)
def test_from_tokens_with_wrong_multiword_tokens(words, error, message):
    with pytest.raises(error, match=message):
        Document.from_tokens("a b c", [0, 2, 4], [1, 3, 5], words=words)


def test_multiword_tokens_at_once():
    doc = Segmenter("es").segment("Vengo del mar, voy al cine")
    assert [token.text for token in doc.multiword_tokens] == ["del", "al"]
    assert [token.index for token in doc.multiword_tokens] == [1, 5]
    assert Segmenter("ru").segment("Вася идёт").multiword_tokens == []


def test_no_multiword_tokens_in_russian():
    doc = Segmenter("ru").segment("Вася del")
    assert len(doc.words) == len(doc.tokens) == 2


def test_with_words():
    doc = Segmenter("es").segment("Cómpraselo del mar. Ven")
    doc.set_columns(upos=["VERB", "ADP", "DET", "NOUN", "PUNCT", "VERB"])
    word = doc.words[2]
    changed = doc.with_words({0: ["Compra", "se", "lo"], 1: ["del"]})
    assert changed.column("form") == ["Compra", "se", "lo", "del", "mar", ".", "Ven"]
    assert changed.column("upos") == [None, None, None, None, "NOUN", "PUNCT", "VERB"]
    assert [token.text for token in changed.multiword_tokens] == ["Cómpraselo"]
    assert [word.id for word in changed.sentences[0].words] == [1, 2, 3, 4, 5, 6]
    assert [token.text for token in changed.tokens] == [token.text for token in doc.tokens]
    assert changed.text is doc.text
    # The document and its words stay as they were
    assert doc.column("form") == ["Cómpraselo", "de", "el", "mar", ".", "Ven"]
    assert (word.form, word.upos) == ("el", "DET")
    assert same(pickle.loads(pickle.dumps(changed)), changed)
    read = read_conllu(changed.to_conllu())[0]
    assert read.column("form") == changed.column("form")
    assert read.column("upos") == changed.column("upos")
    # One form makes a token of one word
    assert doc.with_words({0: ["Cómpraselo"]}).column("form")[:2] == ["Cómpraselo", "de"]
    assert same(doc.with_words({}), doc)


@pytest.mark.parametrize(
    ("words", "error", "message"),
    [
        ({3: ["a"]}, ValueError, "token 3 is not in the document"),
        ({-1: ["a"]}, ValueError, "token -1 is not in the document"),
        ({10**30: ["a"]}, ValueError, "is not in the document"),
        ({0: []}, ValueError, "token 0 has no forms"),
        ({0: ["a", ""]}, ValueError, "is empty or holds"),
        ({0: ["a\nb"]}, ValueError, "is empty or holds"),
        ({1: ["B"]}, ValueError, "the single form of token 1 is not its text"),
        ({0: "ab"}, TypeError, "str"),
        ({"0": ["a"]}, TypeError, "int"),
        ([(0, ["a"])], TypeError, "mapping"),
    ],
)
def test_with_wrong_words(words, error, message):
    with pytest.raises(error, match=message):
        Document.from_tokens("a b c", [0, 2, 4], [1, 3, 5]).with_words(words)


def test_with_words_and_sentences_of_a_parsed_document():
    parsed = Segmenter("ru").segment("Ёж идёт")
    parsed.set_columns(head=[2, 0])
    message = "heads, enhanced dependencies or empty nodes cannot change"
    for document in (parsed, read_conllu(UD)[0]):
        with pytest.raises(ValueError, match=message):
            document.with_words({0: ["a", "b"]})
        with pytest.raises(ValueError, match=message):
            document.with_sentences([1])


def test_with_sentences():
    doc = Segmenter("ru").segment("Ёж идёт. Кот спит.\n\nУтро.")
    doc.set_columns(upos=["NOUN", *[None] * 7])
    sentence = doc.sentences[1]
    joined = doc.with_sentences([0])
    assert [sentence.text for sentence in joined.sentences] == ["Ёж идёт. Кот спит.", "Утро."]
    split = joined.with_sentences([1, 3])
    assert [sentence.text for sentence in split.sentences] == [
        "Ёж",
        "идёт.",
        "Кот спит.",
        "Утро.",
    ]
    assert [paragraph.text for paragraph in split.paragraphs] == ["Ёж идёт. Кот спит.", "Утро."]
    assert split.column("upos") == doc.column("upos")
    assert sentence.text == "Кот спит."
    assert same(pickle.loads(pickle.dumps(split)), split)
    # The same sentences keep the comments of a document read from CoNLL-U
    read = read_conllu(split.to_conllu().replace("# sent_id = 2", "# sent_id = b"))[0]
    assert "# sent_id = b" in read.with_sentences([1, 3]).to_conllu()
    assert "# sent_id = b" not in read.with_sentences([1]).to_conllu()
    for starts in ([8], [1, 1], [2, 1], [-1]):
        with pytest.raises(ValueError, match="sentence starts must be increasing token indices"):
            doc.with_sentences(starts)
    with pytest.raises(TypeError):
        doc.with_sentences(["a"])


def test_slice(doc):
    # Positions count from the start of the part, in characters
    part = doc.slice(23, len(TEXT))
    assert part.text == TEXT[23:]
    assert [(token.start, token.end, token.text) for token in part.tokens] == [
        (start - 23, end - 23, text) for start, end, text in TOKENS[5:]
    ]
    assert [sentence.text for sentence in part.sentences] == ["😀", "Утро  Ночь"]
    assert [word.id for word in part.words] == [1, 1, 2]
    doc.set_columns(upos=[f"U{word}" for word in range(8)], head=[2, 0, 2, 5, 2, 5, 0, 1])
    # A sentence across a typeset line keeps the kind of its lines
    part = doc.slice(0, 24)
    assert (part.text, len(part.sentences), len(part.paragraphs)) == (TEXT[:24], 1, 1)
    assert [(line.text, line.break_before) for line in part.lines] == [
        ("Ёж идёт домой", None),
        ("кот спит 😀", "typeset"),
    ]
    assert part.column("upos") == doc.column("upos")[:6]
    assert part.column("head") == doc.column("head")[:6]
    # The line cuts a sentence: the IDs of its words and the heads count from its first word
    part = doc.slice(0, 13)
    assert [(word.id, word.head) for word in part.words] == [(1, 2), (2, 0), (3, 2)]
    assert [(line.text, line.break_before) for line in part.lines] == [("Ёж идёт домой", None)]
    with pytest.raises(ValueError, match="the head of word 4 is out of the part"):
        doc.slice(14, 24)
    assert same(doc.slice(0, len(TEXT)), doc)
    assert same(pickle.loads(pickle.dumps(part)), part)
    blank = doc.slice(24, 27)
    assert (blank.text, len(blank.tokens), len(blank.sentences), len(blank.lines)) == (
        "\n\n﻿",
        0,
        0,
        0,
    )


def test_slice_of_multiword_tokens():
    doc = Segmenter("es").segment("Él vino del mar, decírselo. Al fin")
    part = doc.slice(8, 15)
    assert [(token.text, [word.form for word in token.words]) for token in part.tokens] == [
        ("del", ["de", "el"]),
        ("mar", ["mar"]),
    ]
    assert [word.id for word in part.words] == [1, 2, 3]
    sentence = doc.sentences[1]
    part = doc.slice(sentence.start, sentence.end)
    assert [token.text for token in part.multiword_tokens] == ["Al"]
    assert part.column("form") == ["A", "el", "fin"]


def test_slice_read_from_conllu():
    doc = read_conllu(UD)[0]
    # Whole sentences are written as the document writes them, with their comments and empty nodes
    parts = [doc.slice(sentence.start, sentence.end) for sentence in doc.sentences]
    assert "".join(part.to_conllu() for part in parts) == doc.to_conllu()
    assert "3.1\tvino" in parts[0].to_conllu()
    with pytest.raises(ValueError, match="cannot hold enhanced dependencies or empty nodes"):
        doc.slice(0, 9)
    # A part that cuts a sentence is written as a segmented document
    sentence = doc.sentences[1]
    part = doc.slice(sentence.start, sentence.end - 1)
    conllu = part.to_conllu()
    assert conllu.startswith("# newdoc\n# newpar\n# sent_id = 1\n# text = Sí\n1\tSí\tsí\tINTJ\t")
    (back,) = read_conllu(conllu)
    assert (back.text, back.column("head"), back.to_conllu()) == ("Sí", [0], conllu)


def test_slice_with_lone_surrogates():
    high, low = chr(0xD83D), chr(0xDE00)
    text = f"Ёж {high}. Кот {low}{high}"
    doc = segment(text, lang="ru")
    sentence = doc.sentences[1]
    part = doc.slice(sentence.start, sentence.end)
    assert part.text == text[sentence.start : sentence.end]
    assert [token.text for token in part.tokens] == [token.text for token in sentence.tokens]
    assert part.column("form") == [token.text for token in sentence.tokens]


def test_slice_of_a_long_text():
    # A long part is made without the GIL; every sentence of a long text is a part of its own
    text = "Ёж идёт домой. Кот спит.\n\n" * 400
    doc = segment(text, lang="ru")
    whole = doc.slice(0, len(text))
    assert whole.tokens.starts == doc.tokens.starts
    parts = [doc.slice(sentence.start, sentence.end) for sentence in doc.sentences]
    assert [part.text for part in parts] == [sentence.text for sentence in doc.sentences]
    assert sum(len(part.tokens) for part in parts) == len(doc.tokens)


@pytest.mark.parametrize(
    ("start", "end", "message"),
    [
        (-1, 2, "the part -1..2 is not within the text of 37 characters"),
        (3, 2, "the part 3..2 is not within the text of 37 characters"),
        (0, 38, "the part 0..38 is not within the text of 37 characters"),
        (0, 10**30, "the part 0..9223372036854775807 is not within"),
        (1, 7, "the part cuts token 0"),
        (0, 5, "the part cuts token 1"),
    ],
)
def test_wrong_slice(doc, start, end, message):
    with pytest.raises(ValueError, match=message):
        doc.slice(start, end)


@pytest.mark.parametrize(("start", "end"), [("a", 2), (0, 1.5), (None, 2)])
def test_slice_of_wrong_types(doc, start, end):
    with pytest.raises(TypeError):
        doc.slice(start, end)
