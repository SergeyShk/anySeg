# English

`Segmenter("en")` splits English text by the [Universal Dependencies](https://universaldependencies.org/) guidelines and, where they are silent, by the conventions of [EWT](https://github.com/UniversalDependencies/UD_English-EWT), the English Web Treebank of blogs, reviews, newsgroups, answers and e-mail. Where the treebanks disagree, the rule follows EWT.

## Tokens { #tokens }

### Words

A word keeps its accents, and a word with an apostrophe inside is one token.

=== "Code"

    ``` python
    from anyseg import Segmenter

    segmenter = Segmenter("en")
    [span.text for span in segmenter.tokenize("O'Neil, rock'n'roll, y'all, o'clock, naïve, café")]
    ```

=== "Result"

    ```
    ["O'Neil", ',', "rock'n'roll", ',', "y'all", ',', "o'clock", ',', 'naïve', ',', 'café']
    ```

### Abbreviations and initials { #abbreviations }

A common abbreviation keeps its period: «Mr.», «Dr.», «e.g.», «i.e.», «etc.»; so does an initial: «J.». Written without spaces, an abbreviation is one token: «U.S.», «p.m.». At the end of a sentence, its period is a token of its own. «No.» and «ca.» keep the period only before a digit: «No. 5», «ca. 1600», but «No. He left».

=== "Code"

    ``` python
    text = "Mr. Smith, Dr. J. Brown, e.g. this, i.e. that, the U.S. Army"
    [span.text for span in segmenter.tokenize(text)]
    [span.text for span in segmenter.tokenize("He bought apples, oranges, etc.")]
    [span.text for span in segmenter.tokenize("See No. 5 and ca. 1600. No. He left.")]
    ```

=== "Result"

    ```
    ['Mr.', 'Smith', ',', 'Dr.', 'J.', 'Brown', ',', 'e.g.', 'this', ',', 'i.e.', 'that', ',', 'the', 'U.S.', 'Army']
    ['He', 'bought', 'apples', ',', 'oranges', ',', 'etc', '.']
    ['See', 'No.', '5', 'and', 'ca.', '1600', '.', 'No', '.', 'He', 'left', '.']
    ```

### Multiword tokens { #multiword }

A token can hold several words, as the UD guidelines ask for the words that English writes together. The tokens stay those of the text, and a [document](document.md#word) gives their words:

*   a contraction is a word and its clitic, with a straight or a typographic apostrophe: «don't» is «do» + «n't», «can't» is «ca» + «n't», «I'm» is «I» + «'m»; so are «'re», «'ve», «'ll» and «'d»;
*   a possessive is a word and «'s», «John's», or the apostrophe alone after a plural, «parents'». After a single quote that opened a quotation, the apostrophe closes it: «'my parents'»;
*   «gonna», «wanna», «gotta», «cannot», «dunno» and contractions without the apostrophe, «dont», «isnt», are in a table.

A number keeps its «'s» in one word: «the 80's».

=== "Code"

    ``` python
    text = "I don't know. It's John's car, not my parents'. We're gonna win, I cannot lose."
    doc = segmenter.segment(text)
    [(token.text, [word.form for word in token.words]) for token in doc.multiword_tokens]
    print(segmenter.segment("I can't go").to_conllu(), end="")
    ```

=== "Result"

    ```
    [("don't", ['do', "n't"]), ("It's", ['It', "'s"]), ("John's", ['John', "'s"]), ("parents'", ['parents', "'"]), ("We're", ['We', "'re"]), ('gonna', ['gon', 'na']), ('cannot', ['can', 'not'])]
    # newdoc
    # newpar
    # sent_id = 1
    # text = I can't go
    1	I	_	_	_	_	_	_	_	_
    2-3	can't	_	_	_	_	_	_	_	_
    2	ca	_	_	_	_	_	_	_	_
    3	n't	_	_	_	_	_	_	_	_
    4	go	_	_	_	_	_	_	_	_
    ```

### Hyphens and marks inside a token { #hyphens }

A hyphen between words is a token of its own, «well-known» is «well», «-», «known», except after a prefix: «e-mail», «non-profit», «co-op», «re-elect». A range of numbers splits too, «1990-1995», but a phone number and a ZIP code are one token: «555-1234», «77042-2016». A slash stays inside a token between digits, «11/28/2000», «24/7», and is a token of its own between words, «and/or». An ampersand stays inside a token: «AT&T».

=== "Code"

    ``` python
    text = "well-known, e-mail, non-profit, 1990-1995, 555-1234, 77042-2016"
    [span.text for span in segmenter.tokenize(text)]
    [span.text for span in segmenter.tokenize("11/28/2000, 24/7, and/or, AT&T")]
    ```

=== "Result"

    ```
    ['well', '-', 'known', ',', 'e-mail', ',', 'non-profit', ',', '1990', '-', '1995', ',', '555-1234', ',', '77042-2016']
    ['11/28/2000', ',', '24/7', ',', 'and', '/', 'or', ',', 'AT&T']
    ```

### Numbers

One token each are numbers with commas between groups of three digits and a decimal point, decimals without their zero, times, ordinal numbers, decades and codes: «2,000», «1,500.50», «.265», «10:30», «1st», «80s», «'90s», «32A». A unit glued to a number is a token of its own: «7pm», «$3M», «5k», «10:30am». A number sign before a number is a token of its own, «#1», and a degree sign and the letter of the scale are two: «20°C».

=== "Code"

    ``` python
    text = "2,000, 1,500.50, 10:30, 1st, 80s, '90s, 32A, 7pm, $3M, 5k, #1, 20°C"
    [span.text for span in segmenter.tokenize(text)]
    ```

=== "Result"

    ```
    ['2,000', ',', '1,500.50', ',', '10:30', ',', '1st', ',', '80s', ',', "'90s", ',', '32A', ',', '7', 'pm', ',', '$', '3', 'M', ',', '5', 'k', ',', '#', '1', ',', '20', '°', 'C']
    ```

### The web

URLs, `mailto:` links among them, e-mail addresses, domains, file names, mentions and hashtags are one token each, without the punctuation that ends a sentence. So are the names of newsgroups, «comp.sources.unix», and the addresses of mail archives: one with a host of a local network, «Rice@ENRON», and one with its name cut by «...», «franz371...@gmail.com».

=== "Code"

    ``` python
    text = "Write to kay@enron.com or Rice@ENRON, see https://example.com/a?b=1 and report.doc, @john #win."
    [span.text for span in segmenter.tokenize(text)]
    [span.text for span in segmenter.tokenize("comp.sources.unix, franz371...@gmail.com")]
    ```

=== "Result"

    ```
    ['Write', 'to', 'kay@enron.com', 'or', 'Rice@ENRON', ',', 'see', 'https://example.com/a?b=1', 'and', 'report.doc', ',', '@john', '#win', '.']
    ['comp.sources.unix', ',', 'franz371...@gmail.com']
    ```

### Marks and symbols

A run of final marks is one token: «...», «?!», «!!». An emoticon and a run of emoji with their modifiers are one token each. A name with an exclamation mark, «Yahoo!», «Jeopardy!», is one token and ends no sentence.

=== "Code"

    ``` python
    [span.text for span in segmenter.tokenize("Really?! Wait... :) 👍🏻 ❤️ Yahoo! Mail, wow!!")]
    ```

=== "Result"

    ```
    ['Really', '?!', 'Wait', '...', ':)', '👍🏻', '❤️', 'Yahoo!', 'Mail', ',', 'wow', '!!']
    ```

## Sentences { #sentences }

A paragraph always starts a sentence. Inside it, a sentence ends at final marks - «.», «!», «?», «…» and their runs, with the closing quotes and brackets right after them - before a capital letter or a digit, maybe after an opening quote or a bracket. A lowercase word right after «.», «!» or «?», or in a round bracket opened right after them, starts a sentence too, as chats and posts write: «hey. how are you?», «It would be great. thank you», «It was fragile! (like VERY) Is there a fix?». After an ellipsis or a closing quote or bracket it goes on: «I waited... then I left», «"No!" she said».

=== "Code"

    ``` python
    text = 'Where are you? I\'m home! "Really?" she asked. He left.'
    [span.text for span in segmenter.sentenize(text)]
    [span.text for span in segmenter.sentenize("hey. how are you? fine thanks")]
    [span.text for span in segmenter.sentenize("I waited... then I left. It was late.")]
    ```

=== "Result"

    ```
    ['Where are you?', "I'm home!", '"Really?" she asked.', 'He left.']
    ['hey.', 'how are you?', 'fine thanks']
    ['I waited... then I left.', 'It was late.']
    ```

### Abbreviations { #sentence-abbreviations }

An abbreviation ends a sentence before a capital letter in these cases:

*   the language lists it as one that usually stands at the end: «etc.», «et al.», «Inc.», «Corp.», «Co.», «Ltd.», «Jr.», «a.m.», «p.m.»;
*   it follows a number, as a unit does, unless it is a title or a word of a reference - «Mr.», «Dr.», «St.», «Ch.», «Vol.»: «He lifted 10 lbs. Then», but «In 2005 Mr. Smith»;
*   capitals with periods stand before a word that seldom follows them: «She lives in the U.S. The rent», but «The U.S. Army».

Other abbreviations and initials do not end a sentence: «Mr. Smith», «J. R. R. Tolkien».

=== "Code"

    ``` python
    text = "He came at 5 p.m. The rest left. Mr. Smith works for Acme Inc. The firm grew."
    [span.text for span in segmenter.sentenize(text)]
    text = "He lifted 10 lbs. Then he rested. She lives in the U.S. The U.S. Army came."
    [span.text for span in segmenter.sentenize(text)]
    ```

=== "Result"

    ```
    ['He came at 5 p.m.', 'The rest left.', 'Mr. Smith works for Acme Inc.', 'The firm grew.']
    ['He lifted 10 lbs.', 'Then he rested.', 'She lives in the U.S.', 'The U.S. Army came.']
    ```

### Mail and posts { #mail }

The time stamp of a message - a date, a time and «AM» or «PM» - is a sentence of its own before a word, as in the headers of mail that a text joins in one line; before a comma or a colon it goes on: «On 12/14/2001 10:15 AM, John wrote». A reference in square brackets after the final marks stays in their sentence: «born in 1805. [6]». An emoticon or an emoji stays in the sentence before it, and a mention after final marks starts a sentence.

=== "Code"

    ``` python
    text = "Kay Mann 04/26/2001 07:17 AM Will you come? On 12/14/2001 10:15 AM, John Smith wrote: Hi."
    [span.text for span in segmenter.sentenize(text)]
    [span.text for span in segmenter.sentenize("He was born in July 1805. [6] He died in 1870.")]
    [span.text for span in segmenter.sentenize("Thanks :) See you. Great job 👍 Let's go. @john yes.")]
    ```

=== "Result"

    ```
    ['Kay Mann 04/26/2001 07:17 AM', 'Will you come?', 'On 12/14/2001 10:15 AM, John Smith wrote: Hi.']
    ['He was born in July 1805. [6]', 'He died in 1870.']
    ['Thanks :)', 'See you.', 'Great job 👍', "Let's go.", '@john yes.']
    ```

### Numbered items

A number with a period at the start of a paragraph or a line marks a list item and stays in its sentence, as the UD guidelines ask, and so does a number at the start of a sentence before a capital letter: «We agreed. 3. I expect». Any other number with a period ends its sentence: «In 1990. The year».

=== "Code"

    ``` python
    text = "We agreed on three points. 3. I expect one more. In 1990. The year was hard."
    [span.text for span in segmenter.sentenize(text)]
    ```

=== "Result"

    ```
    ['We agreed on three points.', '3. I expect one more.', 'In 1990.', 'The year was hard.']
    ```

## Paragraphs and lines { #lines }

A paragraph is the part of the text between blank lines (or the paragraph separator U+2029). Inside a paragraph, a line break is a space, except where it starts a sentence: before a list item - a bullet, a number with a minus, an emoji, «1)», «1.» - at a line without words, at a number of a chapter alone on a line, and after a line without final punctuation before a line with a capital letter: a heading, a line of a post. This rule is silent in text wrapped at the width of the page and in verse: a paragraph reads as verse when some line ends with a comma or a semicolon before a line with a capital letter, or when its lines rhyme.

=== "Code"

    ``` python
    [span.text for span in segmenter.sentenize("Chapter 1\nIntroduction\nThe text. It is short.")]
    [span.text for span in segmenter.sentenize("Shopping:\n- bread\n-2 eggs\n1) milk\n✅ fruit")]
    verse = "Twinkle, twinkle, little star,\nHow I wonder what you are!\nUp above the world so high,\nLike a diamond in the sky."
    [span.text for span in segmenter.sentenize(verse)]
    ```

=== "Result"

    ```
    ['Chapter 1', 'Introduction', 'The text.', 'It is short.']
    ['Shopping:', '- bread', '-2 eggs', '1) milk', '✅ fruit']
    ['Twinkle, twinkle, little star,\nHow I wonder what you are!', 'Up above the world so high,\nLike a diamond in the sky.']
    ```

Every line of a [document](document.md#line) tells how it begins: `"author"` for a break the author made - a verse line, a list item, a paragraph per line - and `"typeset"` for a wrap at the width of the page, as in text extracted from PDF:

=== "Code"

    ``` python
    pdf = "The company raised its pro-\nfits by 15%. It is\na record."
    [span.text for span in segmenter.sentenize(pdf)]
    [line.break_before for line in segmenter.segment(pdf).lines]
    ```

=== "Result"

    ```
    ['The company raised its pro-\nfits by 15%.', 'It is\na record.']
    [None, 'typeset', 'typeset']
    ```
