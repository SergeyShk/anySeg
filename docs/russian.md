# Russian

`Segmenter("ru")` splits Russian text by the [Universal Dependencies](https://universaldependencies.org/) guidelines and, where they are silent, by the conventions of [SynTagRus](https://github.com/UniversalDependencies/UD_Russian-SynTagRus). Where the treebanks disagree, the rule follows what most of them do.

## Tokens { #tokens }

### Words

A word keeps its stress marks and soft hyphens, and a word with an apostrophe is one token.

=== "Code"

    ``` python
    from anyseg import Segmenter

    segmenter = Segmenter("ru")
    [span.text for span in segmenter.tokenize("Ку́рица, До­ма, О'Нил, д’Артаньян")]
    ```

=== "Result"

    ```
    ['Ку́рица', ',', 'До\xadма', ',', "О'Нил", ',', 'д’Артаньян']
    ```

### Abbreviations and initials { #abbreviations }

A common abbreviation keeps its period: «г.», «т.», «е.», «тыс.», «руб.», «им.», «окт.», and a common short form of a first name with a capital letter: «Вл.», «Дм.», «Мих.»; so does a single letter - an initial «А.» or a lowercase letter of an abbreviation, except the word «я» and the particle after a hyphen: «знаю-с.» gives «знаю», «-», «с», «.». At the end of a sentence, the period of an abbreviation is a token of its own: «т. д.» at the end gives «т.», «д», «.». More abbreviations can be [added to the segmenter](segmenter.md#lists).

=== "Code"

    ``` python
    [span.text for span in segmenter.tokenize("В 1914 г. в Москве, т. е. в 2 тыс. км от А.С. Пушкина")]
    [span.text for span in segmenter.tokenize("Купили груши и т. д.")]
    [span.text for span in segmenter.tokenize("Это я.")]
    ```

=== "Result"

    ```
    ['В', '1914', 'г.', 'в', 'Москве', ',', 'т.', 'е.', 'в', '2', 'тыс.', 'км', 'от', 'А.', 'С.', 'Пушкина']
    ['Купили', 'груши', 'и', 'т.', 'д', '.']
    ['Это', 'я', '.']
    ```

### Hyphenated words { #hyphens }

A hyphenated word is one token: «кто-то», «кое-как», «мини-сауна», «вице-губернатор», «еле-еле», «Ту-154». It splits at the hyphen in these cases:

*   a particle after a hyphen - «-то», «-ка», «-таки», «-с», «-де»: «Вася-то», «скажи-ка»; indefinite pronouns and adverbs keep their «-то» («кто-то», «где-то»), and set phrases stay whole («всё-таки»);
*   a range or an approximate number: «1941-1945», «XIX-XX», «2,5-3,5», «два-три»;
*   a compound whose first part inflects, as the UD guidelines ask, where the segmenter can see it without a dictionary: two parts that end alike, as inflected forms do («учеными-энтузиастами», «человека-паука»), a word and a number («Формулы-1»), a name with «-на-» («Ростова-на-Дону»). Other compounds stay whole: «женщины-врача».

=== "Code"

    ``` python
    [span.text for span in segmenter.tokenize("кто-то, кое-как, мини-сауна, еле-еле, Ту-154")]
    [span.text for span in segmenter.tokenize("Вася-то, скажи-ка, всё-таки")]
    [span.text for span in segmenter.tokenize("1941-1945, XIX-XX, два-три, 2,5-3,5")]
    [span.text for span in segmenter.tokenize("Ростова-на-Дону, учеными-энтузиастами, Формулы-1")]
    ```

=== "Result"

    ```
    ['кто-то', ',', 'кое-как', ',', 'мини-сауна', ',', 'еле-еле', ',', 'Ту-154']
    ['Вася', '-', 'то', ',', 'скажи', '-', 'ка', ',', 'всё-таки']
    ['1941', '-', '1945', ',', 'XIX', '-', 'XX', ',', 'два', '-', 'три', ',', '2,5', '-', '3,5']
    ['Ростова', '-', 'на', '-', 'Дону', ',', 'учеными', '-', 'энтузиастами', ',', 'Формулы', '-', '1']
    ```

### Numbers

Decimal numbers, also without their zero («.45»), numbers with groups of digits separated by spaces, dates with dots, times, three or more groups of digits joined by hyphens, as in phone numbers, and a number with a percent sign and an ending - «20%-ный» - are one token each. A phone number written with spaces or brackets and a date with slashes split.

=== "Code"

    ``` python
    text = "4,5 и 1.5, 3 000 руб., 12.10.2026, 12:30, +7-495-123-45-67, 8 800 555 35 35, 15%, 20%-ный"
    [span.text for span in segmenter.tokenize(text)]
    ```

=== "Result"

    ```
    ['4,5', 'и', '1.5', ',', '3 000', 'руб.', ',', '12.10.2026', ',', '12:30', ',', '+7-495-123-45-67', ',', '8', '800', '555', '35', '35', ',', '15', '%', ',', '20%-ный']
    ```

### The web

URLs, e-mail addresses, domains and file names, mentions and hashtags are one token each, and so is a name of a service with a period: «Яндекс.Маркете». The punctuation that ends a sentence and a closing bracket that a URL did not open stay out of it.

=== "Code"

    ``` python
    text = "Пишите на info@example.ru, сайт https://example.ru/news?id=5, файл config.yaml, @anna и #шопинг на Яндекс.Маркете"
    [span.text for span in segmenter.tokenize(text)]
    ```

=== "Result"

    ```
    ['Пишите', 'на', 'info@example.ru', ',', 'сайт', 'https://example.ru/news?id=5', ',', 'файл', 'config.yaml', ',', '@anna', 'и', '#шопинг', 'на', 'Яндекс.Маркете']
    ```

### Marks and symbols

A run of final marks is one token: «?!», «...», «!!!». So are an emoticon, a run of emoji with their modifiers, «°C» and a quote written as an HTML entity.

=== "Code"

    ``` python
    [span.text for span in segmenter.tokenize("Ура!!! Что?! Ну... 20°C :) ))) 👍🏻 ❤️ &quot;кот&quot;")]
    ```

=== "Result"

    ```
    ['Ура', '!!!', 'Что', '?!', 'Ну', '...', '20', '°C', ':)', ')))', '👍🏻', '❤️', '&quot;', 'кот', '&quot;']
    ```

## Sentences { #sentences }

A paragraph always starts a sentence. Inside it, a sentence ends at final marks - «.», «!», «?», «…» and their runs, with the closing quotes and brackets right after them - when a capital letter, a digit, an opening quote or bracket before a capital letter, or a dash before a capital letter follows - but not a source in brackets after a quotation: «…!» (Пушкин). A lowercase letter goes on with the sentence: the words of the author after a line of dialogue («— спросил он») and a thought after an ellipsis. In a paragraph without capital letters (in a long one, in the lines around) - a chat, the output of speech recognition - it starts a sentence after «.», «!», «?» and a space, but not after an ellipsis or a mark alone in brackets: «привет. как дела? норм», «13 (?) августа». A period without a space before a capital letter ends a sentence too.

=== "Code"

    ``` python
    text = "Кот спит. Пёс лает! «Куда?» — спросил он. — Домой! — Он ушёл."
    [span.text for span in segmenter.sentenize(text)]
    [span.text for span in segmenter.sentenize("Ну и ну… и что? Тишина… Потом шум.")]
    [span.text for span in segmenter.sentenize("Он пришел.Она ушла. В 10.30.Начали.")]
    ```

=== "Result"

    ```
    ['Кот спит.', 'Пёс лает!', '«Куда?» — спросил он.', '— Домой!', '— Он ушёл.']
    ['Ну и ну… и что?', 'Тишина…', 'Потом шум.']
    ['Он пришел.', 'Она ушла.', 'В 10.30.', 'Начали.']
    ```

### Abbreviations { #sentence-abbreviations }

An abbreviation ends a sentence before a capital letter when the language lists it as one that usually stands at the end - «т. д.», «т. п.», «др.», «и пр.», «проч.», «н. э.», «тел.» - or when it follows a number: «в 1914 г.», «15 000 р.», «60 км/ч.». Other abbreviations and initials do not end a sentence: «г. Москва», «А. С. Пушкин», «Вл. Соловьев». A single letter that is not an initial does: a Latin letter before a Russian word, as a variable or a name - «через x. Тогда», «Петра I. У него» - and a capital letter after a quantity, as a unit: «5 А. Напряжение», but not after a year, a date or a time: «в 12:00 В. Путин». Before a word that no name starts with - a pronoun, a conjunction, a preposition, a particle - a sentence ends after a single capital letter, «витамин В. Он», and after a lowercase abbreviation: «отвечал им. Когда же», where «им» is a pronoun, but «школа им. Пушкина». In brackets neither ends a sentence, nor does the abbreviation before quotes, as a title follows: «(см. Как работать)», «(Энгельс Ф. Об искусстве)», «с. г. "О законе"».

=== "Code"

    ``` python
    text = "Купили груши и т. д. Потом ушли. Это было в г. Москва. В 1914 г. Затем всё. Пушкин А. С. Лермонтов"
    [span.text for span in segmenter.sentenize(text)]
    [span.text for span in segmenter.sentenize("Цена 15 000 р. Пишите. Едем 60 км/ч. Всё.")]
    [span.text for span in segmenter.sentenize("Обозначим через x. Тогда ток 5 А. Напряжение 220 В.")]
    ```

=== "Result"

    ```
    ['Купили груши и т. д.', 'Потом ушли.', 'Это было в г. Москва.', 'В 1914 г.', 'Затем всё.', 'Пушкин А. С. Лермонтов']
    ['Цена 15 000 р.', 'Пишите.', 'Едем 60 км/ч.', 'Всё.']
    ['Обозначим через x.', 'Тогда ток 5 А.', 'Напряжение 220 В.']
    ```

### Posts and messages

An emoticon or an emoji after final marks stays in the sentence; without them, it ends a sentence before a capital letter, as a period would. So does a closing bracket that no bracket opened, right after a word: «Спасибо) Завтра». A mention after final marks or an emoticon starts a sentence, and so does emphasis in Markdown before a capital letter: «**Итог**», «*Курсив*», «__Жирный__». A separator of stars - «* * *», «***» - is a sentence of its own on a line of its own, or after final marks before a capital letter.

=== "Code"

    ``` python
    text = "Привет 😀 Как дела? Ура! :) Пойдём. Спасибо! @anna да."
    [span.text for span in segmenter.sentenize(text)]
    [span.text for span in segmenter.sentenize("Текст. * * * Новая глава.")]
    [span.text for span in segmenter.sentenize("Спасибо) Завтра увидимся. **Итог:** Всё хорошо.")]
    ```

=== "Result"

    ```
    ['Привет 😀', 'Как дела?', 'Ура! :)', 'Пойдём.', 'Спасибо!', '@anna да.']
    ['Текст.', '* * *', 'Новая глава.']
    ['Спасибо)', 'Завтра увидимся.', '**Итог:** Всё хорошо.']
    ```

### Numbered items

A number with a period at the start of a paragraph or a line marks a list item and stays in its sentence, as the UD guidelines ask. So does a number of up to three digits inside a line before a capital letter: at the start of a sentence, when the sentence before or after it has the number next to it, and after a colon, when the sentence after it starts with the next number. Any other number with a period after the end of a sentence, before a capital letter, is a sentence of its own: a heading, a year, an answer.

=== "Code"

    ``` python
    [span.text for span in segmenter.sentenize("План. 1. Прийти. 2. Уйти.")]
    [span.text for span in segmenter.sentenize("1. Введение. Текст. 2. Обзор")]
    ```

=== "Result"

    ```
    ['План.', '1. Прийти.', '2. Уйти.']
    ['1. Введение.', 'Текст.', '2.', 'Обзор']
    ```

## Paragraphs and lines { #lines }

A paragraph is the part of the text between blank lines (or the paragraph separator U+2029). Inside a paragraph, a line break is a space, except where it starts a sentence:

*   before a list item - a bullet, an emoji, «1)», «1.», «а)» - or a line of dialogue; a dash at the end of the line before a line of dialogue closes that line: «Кто там? —»;
*   at a line without words: «***», «-», and before a number alone on a line, the number of a stanza or a chapter: «5», «IV.» - but not the number of a page, an Arabic one between a line without a final mark and a lowercase one; after a Roman number alone on a line, with a period or without, before a capital letter: «II¶Две жизни не прожить». A Roman number is one in its standard form, «XXIV», with Cyrillic «Х» and «І» for the Roman letters they look like;
*   after a line without final punctuation before a line with a capital letter: a heading, a line of a post. This rule is silent in text wrapped at the width of the page, where some line goes on with a lowercase letter other than that of a list label «б)», and in verse, except after a line without lowercase letters in a paragraph that has them, which is a heading. In verse a line of one letter is a word, not a heading, unless it is a Roman number: «Я», but «V». A paragraph reads as verse when some line ends with a comma or a semicolon before a line with a capital letter, or when its lines rhyme; a long paragraph reads so, and as wrapped text, by the lines around each line break. Verse without rhymes and such marks splits by lines, as a post does.

![Three paragraphs: verse, where a sentence goes on across the lines the author broke; text wrapped at the width of the page; a list and a heading, where every line starts a sentence](img/lines.svg)

=== "Code"

    ``` python
    [span.text for span in segmenter.sentenize("Глава 1\nВведение\nЭто текст главы. Он короткий.")]
    [span.text for span in segmenter.sentenize("Нужно взять:\n- паспорт\n- СНИЛС\n1) полис\n✅ фото")]
    verse = "Скажи-ка, дядя, ведь не даром\nМосква, спалённая пожаром,\nФранцузу отдана?\nВедь были ж схватки боевые"
    [span.text for span in segmenter.sentenize(verse)]
    rhymes = "Над тихой речкой встал туман\nИ скрыл прибрежные кусты\nОтец уехал в дальний стан\nИ сжёг за собою мосты."
    [span.text for span in segmenter.sentenize(rhymes)]
    ```

=== "Result"

    ```
    ['Глава 1', 'Введение', 'Это текст главы.', 'Он короткий.']
    ['Нужно взять:', '- паспорт', '- СНИЛС', '1) полис', '✅ фото']
    ['Скажи-ка, дядя, ведь не даром\nМосква, спалённая пожаром,\nФранцузу отдана?', 'Ведь были ж схватки боевые']
    ['Над тихой речкой встал туман\nИ скрыл прибрежные кусты\nОтец уехал в дальний стан\nИ сжёг за собою мосты.']
    ```

Every line of a [document](document.md#line) tells how it begins: `"author"` for a break the author made - a verse line, a list item, a paragraph per line - and `"typeset"` for a wrap at the width of the page, as in text extracted from PDF: outside verse, in a paragraph where some line goes on with a lowercase letter, a line that does not start a sentence.

=== "Code"

    ``` python
    pdf = "Компания увеличила при-\nбыль на 15 %. Это\nрекорд."
    [span.text for span in segmenter.sentenize(pdf)]
    [line.break_before for line in segmenter.segment(pdf).lines]
    ```

=== "Result"

    ```
    ['Компания увеличила при-\nбыль на 15 %.', 'Это\nрекорд.']
    [None, 'typeset', 'typeset']
    ```
