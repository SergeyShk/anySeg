//! The data of the languages: conventions and lists in text files built into the binary, read once per language

#![cfg_attr(
    not(any(feature = "ru", feature = "es", feature = "en")),
    allow(dead_code, unused_imports)
)]

use std::hash::{BuildHasherDefault, Hasher};
use std::sync::OnceLock;

use unicode_normalization::UnicodeNormalization;

use crate::Language;
use crate::layout::is_format_mark;

const FX_SEED: u64 = 0x517c_c1b7_2722_0a95;

/// FxHash, as the keys are short words and the tables never change: text is only looked up in them
#[derive(Clone, Copy, Default)]
pub(crate) struct Fx(u64);

impl Hasher for Fx {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut hash = self.0;
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            hash = (hash.rotate_left(5) ^ u64::from_le_bytes(*word)).wrapping_mul(FX_SEED);
        }
        for &byte in rest {
            hash = (hash.rotate_left(5) ^ u64::from(byte)).wrapping_mul(FX_SEED);
        }
        self.0 = hash;
    }
    #[inline]
    fn write_u8(&mut self, byte: u8) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(byte)).wrapping_mul(FX_SEED);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

pub(crate) type HashSet<K> = std::collections::HashSet<K, BuildHasherDefault<Fx>>;
pub(crate) type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Fx>>;

const COMMON_WEB_SUFFIXES: &str = include_str!("../data/common/web_suffixes.txt");
const COMMON_EMOTICONS: &str = include_str!("../data/common/emoticons.txt");

/// How a language cuts a word at a hyphen
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Hyphens {
    /// Never: «sociedad-estado»
    #[default]
    Whole,
    /// Always, except after the prefixes and in the words of the lists: «al-Qaeda», but «e-mail»
    Split,
    /// When both parts inflect or a particle or a numeral follows: «учеными-энтузиастами», «Вася-то», «два-три»
    Inflected,
}

/// How a language groups the digits of a long number
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DigitGroups {
    /// «3 000», «3 000,5»
    Space,
    /// «1.012,72»
    #[default]
    Point,
    /// «1,000,000.50»
    Comma,
}

/// The alphabet of a language
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Script {
    #[default]
    Latin,
    Cyrillic,
}

impl Script {
    /// Whether a letter belongs to the alphabet
    pub(crate) fn contains(self, letter: char) -> bool {
        match self {
            Script::Latin => letter.is_ascii_alphabetic() || matches!(letter, '\u{c0}'..='\u{24f}'),
            Script::Cyrillic => matches!(letter, '\u{400}'..='\u{52f}'),
        }
    }
}

/// What a language decides about the cuts that are not lists of words
#[derive(Debug)]
pub(crate) struct Conventions {
    pub(crate) hyphens: Hyphens,
    /// The particle after a hyphen that the words of [`Tables::indefinite`] keep
    pub(crate) indefinite_particle: String,
    /// Two groups of digits at a hyphen are a range of three tokens: «2-3»
    pub(crate) digit_ranges: bool,
    /// Two Roman numbers at a hyphen are a range of three tokens: «XIX-XX»
    pub(crate) roman_ranges: bool,
    /// A run of different final marks is one token: «?!»; otherwise a token for each mark: «?», «.»
    pub(crate) mixed_final_marks: bool,
    /// An abbreviation with periods inside it is a token for each part: «т.», «е.»; otherwise one: «EE.UU.»
    pub(crate) split_dotted: bool,
    /// The period of an abbreviation at the end of a sentence is a token of its own: «г», «.»
    pub(crate) final_period_token: bool,
    /// A number with a percent sign and an ending after a hyphen is one word: «20%-ный»
    pub(crate) percent_endings: bool,
    pub(crate) digit_groups: DigitGroups,
    /// Commas between groups of three digits and a point before the decimals are a number too: «1,500,000.50»
    pub(crate) comma_groups: bool,
    /// The numbers of digits that make groups separated by spaces a phone number
    pub(crate) phone_digits: Option<(usize, usize)>,
    /// A group of three or five digits and one of four joined by a hyphen are a code, not a range: a phone number
    /// «345-9945», a ZIP code «77042-2016»
    pub(crate) hyphen_codes: bool,
    /// An e-mail address may have a host without a domain, in capitals: «Rice@ENRON»
    pub(crate) local_hosts: bool,
    /// An e-mail address whose local part is cut with «...», as archives of mail mask it, is one token:
    /// «franz371...@gmail.com»
    pub(crate) masked_mail: bool,
    /// A number after «#» is a sign and a number, not a hashtag: «#1»
    pub(crate) number_signs: bool,
    /// The extension of a file after a space, with its period, is a token: «.doc»
    pub(crate) file_extensions: bool,
    /// A lowercase word after a final mark starts a sentence in a paragraph with capital letters as well
    pub(crate) lowercase_starts: bool,
    /// A number with a period at the start of a sentence before a capital letter numbers a list item with no series
    pub(crate) sentence_items: bool,
    /// An apostrophe is in the token of a number: «'90s», «80's»
    pub(crate) digit_apostrophes: bool,
    /// A run of «<» or of «>» is one token: «<<»
    pub(crate) angle_runs: bool,
    /// A reference in square brackets after the final marks belongs to their sentence
    pub(crate) final_references: bool,
    /// Marks of a half of the day that end the time stamp of a message after a date and a time, which is a sentence
    pub(crate) stamp_marks: Vec<String>,
    pub(crate) script: Script,
    /// Marks that are not part of a word in the lists, after canonical decomposition
    pub(crate) fold_marks: Vec<char>,
    /// Letters that make one token with a degree sign
    pub(crate) degree_letters: String,
    /// Marks that a verb loses when enclitics join it, after canonical decomposition
    pub(crate) enclitic_host_marks: Vec<char>,
    /// Letters of which a verb that takes enclitics has one before its ending; none: any verb
    pub(crate) enclitic_stem_letters: Vec<char>,
    /// Enclitics that come first of two, never second
    pub(crate) enclitic_first_only: Vec<String>,
    /// A token with a first capital letter after a word or a comma is a name, which stays whole
    pub(crate) capital_after_word_whole: bool,
    /// A dash glued to a final mark with a space after it closes its line, and a dash opens a line before a digit
    pub(crate) closing_dashes: bool,
    /// Marks that stay inside a token between letters or digits
    pub(crate) inner_marks: Vec<char>,
    /// Marks that stay inside a token between digits only
    pub(crate) digit_marks: Vec<char>,
    /// A number glued to the period before it goes on with the sentence
    pub(crate) glued_numbers_go_on: bool,
    /// A line that starts with the number of a section without a period after it can be a heading: «1.2 Métodos»
    pub(crate) section_headings: bool,
    /// A Roman number with a period can mark a list item inside a line, as a number does
    pub(crate) roman_items: bool,
    /// Letters that a language uses as a mouth of an emoticon too: «:v»
    pub(crate) emoticon_mouths: String,
    /// A degree sign is an ordinal ending too, with an optional period before it: «1.°», «1°», «N°»
    pub(crate) ordinal_degree: bool,
    /// A sign before a digit after a space is in the number
    pub(crate) signed_numbers: bool,
    /// What follows the period of an ordinal number in one token
    pub(crate) ordinal_endings: Vec<String>,
    /// Superscript digits are tokens of their own
    pub(crate) split_superscripts: bool,
    /// Top-level domains that are words, which start a sentence with a first capital letter
    pub(crate) capital_words: Vec<String>,
    /// A word in capitals is no abbreviation of the lists unless a digit or another word in capitals follows
    pub(crate) capitals_need_context: bool,
    /// «¿» and «¡» open a sentence
    pub(crate) inverted_marks: bool,
    /// The capitals in the list of final abbreviations are as written, and an abbreviation does not end a sentence
    /// before the capital letter that makes one of them
    pub(crate) written_final_abbreviations: bool,
    /// Any lowercase abbreviation ends a sentence before a word of `sentence_openers`, not only a single letter
    pub(crate) abbreviations_before_openers: bool,
    /// Endings of grammatical forms, which make a rhyme with one more letter
    pub(crate) weak_rhymes: Vec<String>,
    /// An apostrophe after a word that ends with «s» and before no letter is in its token: «parents'»
    pub(crate) possessive_apostrophe: bool,
    /// Letters of the script of the language that stand for the Roman ones they look like, with them
    pub(crate) roman_lookalikes: Vec<(char, char)>,
}

impl Default for Conventions {
    fn default() -> Self {
        Conventions {
            hyphens: Hyphens::default(),
            indefinite_particle: String::new(),
            digit_ranges: false,
            roman_ranges: false,
            mixed_final_marks: true,
            split_dotted: false,
            final_period_token: true,
            percent_endings: false,
            digit_groups: DigitGroups::default(),
            comma_groups: false,
            phone_digits: None,
            hyphen_codes: false,
            stamp_marks: Vec::new(),
            angle_runs: false,
            digit_apostrophes: false,
            sentence_items: false,
            lowercase_starts: false,
            local_hosts: false,
            masked_mail: false,
            number_signs: false,
            file_extensions: false,
            final_references: false,
            script: Script::default(),
            fold_marks: Vec::new(),
            degree_letters: "CF".to_owned(),
            enclitic_host_marks: Vec::new(),
            enclitic_stem_letters: Vec::new(),
            enclitic_first_only: Vec::new(),
            capital_after_word_whole: false,
            closing_dashes: false,
            inner_marks: Vec::new(),
            digit_marks: Vec::new(),
            glued_numbers_go_on: false,
            section_headings: false,
            roman_items: false,
            emoticon_mouths: String::new(),
            ordinal_degree: false,
            signed_numbers: false,
            ordinal_endings: Vec::new(),
            split_superscripts: false,
            capital_words: Vec::new(),
            capitals_need_context: false,
            inverted_marks: false,
            written_final_abbreviations: false,
            abbreviations_before_openers: false,
            weak_rhymes: Vec::new(),
            possessive_apostrophe: false,
            roman_lookalikes: Vec::new(),
        }
    }
}

fn wrong<T>(line: &str) -> T {
    panic!("wrong value of the convention {line:?}")
}

impl Conventions {
    /// Whether the keys of the lists keep all marks
    pub(crate) fn folds_nothing(&self) -> bool {
        self.fold_marks.is_empty()
    }

    /// The conventions in a file of `key = value` lines; what a file leaves out takes the default. The files are
    /// part of the build, and a test reads each of them
    fn read(text: &str) -> Self {
        let mut conventions = Conventions::default();
        for line in lines(text) {
            let (key, value) = line
                .split_once('=')
                .map(|(key, value)| (key.trim(), value.trim()))
                .unwrap_or_else(|| panic!("no `=` in the convention {line:?}"));
            let flag = |yes: &str, no: &str| {
                if value == yes {
                    true
                } else if value == no {
                    false
                } else {
                    wrong(line)
                }
            };
            match key {
                "hyphens" => {
                    conventions.hyphens = match value {
                        "whole" => Hyphens::Whole,
                        "split" => Hyphens::Split,
                        "inflected" => Hyphens::Inflected,
                        _ => wrong(line),
                    }
                }
                "indefinite_particle" => conventions.indefinite_particle = value.to_owned(),
                "digit_ranges" => conventions.digit_ranges = flag("split", "whole"),
                "roman_ranges" => conventions.roman_ranges = flag("split", "whole"),
                "final_marks" => conventions.mixed_final_marks = flag("mixed", "same"),
                "dotted" => conventions.split_dotted = flag("split", "whole"),
                "possessive_apostrophe" => conventions.possessive_apostrophe = flag("yes", "no"),
                "final_period" => conventions.final_period_token = flag("token", "inside"),
                "percent_endings" => conventions.percent_endings = flag("yes", "no"),
                "digit_groups" => {
                    conventions.digit_groups = match value {
                        "space" => DigitGroups::Space,
                        "point" => DigitGroups::Point,
                        "comma" => DigitGroups::Comma,
                        _ => wrong(line),
                    }
                }
                "comma_groups" => conventions.comma_groups = flag("yes", "no"),
                "hyphen_codes" => conventions.hyphen_codes = flag("yes", "no"),
                "local_hosts" => conventions.local_hosts = flag("yes", "no"),
                "masked_mail" => conventions.masked_mail = flag("yes", "no"),
                "number_signs" => conventions.number_signs = flag("yes", "no"),
                "file_extensions" => conventions.file_extensions = flag("yes", "no"),
                "lowercase_starts" => conventions.lowercase_starts = flag("yes", "no"),
                "sentence_items" => conventions.sentence_items = flag("yes", "no"),
                "digit_apostrophes" => conventions.digit_apostrophes = flag("yes", "no"),
                "angle_runs" => conventions.angle_runs = flag("whole", "single"),
                "final_references" => conventions.final_references = flag("yes", "no"),
                "stamp_marks" => {
                    conventions.stamp_marks = value.split_whitespace().map(str::to_owned).collect();
                }
                "phone_digits" => {
                    conventions.phone_digits = (value != "none").then(|| {
                        value
                            .split_once('-')
                            .and_then(|(low, high)| Some((low.parse().ok()?, high.parse().ok()?)))
                            .unwrap_or_else(|| wrong(line))
                    });
                }
                "script" => {
                    conventions.script = match value {
                        "latin" => Script::Latin,
                        "cyrillic" => Script::Cyrillic,
                        _ => wrong(line),
                    }
                }
                "fold_marks" | "enclitic_host_marks" => {
                    let marks = value
                        .split_whitespace()
                        .map(|mark| {
                            mark.strip_prefix("U+")
                                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                                .and_then(char::from_u32)
                                .unwrap_or_else(|| wrong(line))
                        })
                        .collect();
                    if key == "fold_marks" {
                        conventions.fold_marks = marks;
                    } else {
                        conventions.enclitic_host_marks = marks;
                    }
                }
                "degree_letters" => conventions.degree_letters = value.to_owned(),
                "roman_lookalikes" => {
                    conventions.roman_lookalikes = value
                        .split_whitespace()
                        .map(|pair| {
                            let mut letters = pair.chars();
                            match (letters.next(), letters.next(), letters.next()) {
                                (
                                    Some(lookalike),
                                    Some(roman @ ('I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M')),
                                    None,
                                ) => (lookalike, roman),
                                _ => wrong(line),
                            }
                        })
                        .collect();
                }
                "enclitic_first_only" => {
                    conventions.enclitic_first_only =
                        value.split_whitespace().map(str::to_owned).collect();
                }
                "enclitic_stem_letters" => {
                    conventions.enclitic_stem_letters = value
                        .split_whitespace()
                        .filter_map(|letter| letter.chars().next())
                        .collect();
                }
                "dashes" => conventions.closing_dashes = flag("closing", "opening"),
                "inner_marks" => {
                    conventions.inner_marks = value
                        .split_whitespace()
                        .filter_map(|mark| mark.chars().next())
                        .collect();
                }
                "digit_marks" => {
                    conventions.digit_marks = value
                        .split_whitespace()
                        .filter_map(|mark| mark.chars().next())
                        .collect();
                }
                "glued_numbers" => conventions.glued_numbers_go_on = flag("go_on", "start"),
                "section_headings" => conventions.section_headings = flag("yes", "no"),
                "roman_items" => conventions.roman_items = flag("yes", "no"),
                "emoticon_mouths" => conventions.emoticon_mouths = value.to_owned(),
                "ordinal_degree" => conventions.ordinal_degree = flag("yes", "no"),
                "signed_numbers" => conventions.signed_numbers = flag("yes", "no"),
                "ordinal_endings" => {
                    conventions.ordinal_endings =
                        value.split_whitespace().map(str::to_owned).collect();
                }
                "superscripts" => conventions.split_superscripts = flag("split", "whole"),
                "capital_words" => {
                    conventions.capital_words =
                        value.split_whitespace().map(str::to_owned).collect();
                }
                "capital_abbreviations" => {
                    conventions.capitals_need_context = flag("context", "any");
                }
                "inverted_marks" => conventions.inverted_marks = flag("yes", "no"),
                "openers_after" => {
                    conventions.abbreviations_before_openers = flag("abbreviations", "letters");
                }
                "final_abbreviations" => {
                    conventions.written_final_abbreviations = flag("written", "any_case");
                }
                "weak_rhymes" => {
                    conventions.weak_rhymes = value.split_whitespace().map(str::to_owned).collect();
                    if conventions
                        .weak_rhymes
                        .iter()
                        .any(|end| end.chars().count() != 2)
                    {
                        wrong::<()>(line);
                    }
                }
                "capital_after_word" => {
                    conventions.capital_after_word_whole = flag("whole", "words");
                }
                _ => panic!("unknown convention {line:?}"),
            }
        }
        conventions
    }
}

/// The words of a token that holds several
#[derive(Debug)]
pub(crate) struct Multiword {
    pub(crate) words: Vec<String>,
    /// The token may be a name: it stays whole in capitals after a word as well
    pub(crate) may_be_name: bool,
}

/// The files of a language; what a language has no use for stays empty
#[derive(Clone, Copy, Default)]
struct Files {
    conventions: &'static str,
    abbreviations: &'static str,
    not_abbreviations: &'static str,
    particles: &'static str,
    indefinite: &'static str,
    whole: &'static str,
    numerals: &'static str,
    prefixes: &'static str,
    endings: &'static str,
    linkers: &'static str,
    final_abbreviations: &'static str,
    sentence_openers: &'static str,
    line_continuations: &'static str,
    written_abbreviations: &'static str,
    digit_abbreviations: &'static str,
    not_final_abbreviations: &'static str,
    dotted_names: &'static str,
    homoglyphs: &'static str,
    web_suffixes: &'static str,
    emoticons: &'static str,
    multiword: &'static str,
    multiword_names: &'static str,
    multiword_exceptions: &'static str,
    enclitics: &'static str,
    enclitic_hosts: &'static str,
    enclitic_exceptions: &'static str,
    clitics: &'static str,
    units: &'static str,
    newsgroups: &'static str,
    marked_names: &'static str,
}

/// The conventions and the lists of a language that the mechanism consults
#[derive(Debug)]
pub(crate) struct Tables {
    pub(crate) conventions: Conventions,
    /// Words that keep a period after them inside the token
    pub(crate) abbreviations: HashSet<String>,
    /// Lowercase single letters that never take such a period
    pub(crate) not_abbreviations: HashSet<String>,
    /// Abbreviations as they are written, whatever comes after them
    pub(crate) written_abbreviations: HashSet<String>,
    /// Words that take a period as an abbreviation only before a digit
    pub(crate) digit_abbreviations: HashSet<String>,
    /// Units of measure that are tokens of their own after the number glued to them: «7pm»
    pub(crate) units: HashSet<String>,
    /// Names that end with an exclamation mark, which stays in their token and ends no sentence: «yahoo!»
    pub(crate) marked_names: HashSet<String>,
    /// Hierarchies of newsgroups, the first labels of their names: «comp» of «comp.sources.unix»
    pub(crate) newsgroups: HashSet<String>,
    /// Abbreviations that do not end a sentence after a number
    pub(crate) not_final_abbreviations: HashSet<String>,
    /// Particles after a hyphen that are tokens of their own
    pub(crate) particles: HashSet<String>,
    /// Words that keep the particle «-то» of an indefinite word
    pub(crate) indefinite: HashSet<String>,
    /// Hyphenated words that stay whole whatever the rules say
    pub(crate) whole: HashSet<String>,
    /// The number of parts of the longest word of `whole`
    pub(crate) whole_parts: usize,
    /// Numerals: two of them, or a word and a numeral, split at a hyphen
    pub(crate) numerals: HashSet<String>,
    /// First parts that do not inflect: their hyphenated words stay whole
    pub(crate) prefixes: HashSet<String>,
    /// Letters that end inflected forms
    pub(crate) endings: HashSet<String>,
    /// Words between two hyphens that split a name at both: «Ростова-на-Дону»
    pub(crate) linkers: HashSet<String>,
    /// Abbreviations, as the keys of their words joined by spaces, that end a sentence before a capital letter
    pub(crate) final_abbreviations: HashSet<String>,
    /// The same, written with capitals, for tokens with these capitals
    pub(crate) final_abbreviations_written: HashSet<String>,
    /// Words with a capital letter that follow no initial
    pub(crate) sentence_openers: HashSet<String>,
    /// Words that no heading ends with: a line without a final mark that ends with one goes on
    pub(crate) line_continuations: HashSet<String>,
    /// Names joined to the next word by a period: «Яндекс.Маркет»
    pub(crate) dotted_names: HashSet<String>,
    /// Latin letters that stand for letters of the language in its words
    homoglyphs: HashMap<char, char>,
    /// Top-level domains and file extensions that make a name with a period one token
    pub(crate) web_suffixes: HashSet<String>,
    /// Emoticons that are not a face of eyes and a mouth
    pub(crate) emoticons: Vec<String>,
    /// Whether an emoticon starts with a byte
    emoticon_starts: [bool; 256],
    /// The lengths of the emoticons in bytes, as bits
    emoticon_lengths: u64,
    /// The ends of the tokens that may hold several words: for the last byte, a mask over the byte before it
    pub(crate) multiword_ends: [u32; 256],
    /// The ends of the enclitics, in the same way
    pub(crate) enclitic_ends: [u32; 256],
    /// The last bytes of the verbs that take enclitics
    pub(crate) host_ends: [bool; 256],
    /// The tokens that hold several words
    pub(crate) multiword: HashMap<String, Multiword>,
    /// Tokens of `multiword` that stay whole, and the words after which they do
    pub(crate) multiword_exceptions: HashMap<String, Vec<String>>,
    /// Pronouns that join the end of a verb, the longest first
    pub(crate) enclitics: Vec<String>,
    /// Words that join the end of a token after an apostrophe, the longest first
    pub(crate) clitics: Vec<String>,
    /// What a verb that takes enclitics ends with after a stem letter, without the marks it loses
    pub(crate) enclitic_endings: Vec<String>,
    /// The same with a mark of those: the verb keeps it
    pub(crate) enclitic_marked_endings: Vec<String>,
    /// What no verb that takes enclitics ends with
    pub(crate) enclitic_refused_endings: Vec<String>,
    /// Whole verbs that take enclitics
    pub(crate) enclitic_verbs: HashSet<String>,
    /// Words that look like a verb with enclitics
    pub(crate) enclitic_exceptions: HashSet<String>,
}

/// A word lowercase, without the marks of the language and soft hyphens
fn fold(word: &str, marks: &[char]) -> String {
    if word.chars().all(plain) {
        return word.chars().flat_map(char::to_lowercase).collect();
    }
    normalized_fold(word, marks)
}

/// Words of ASCII and the Russian alphabet fold without normalization, unless a language drops the marks of «й», «ё»
fn plain(character: char) -> bool {
    character.is_ascii() || matches!(character, 'А'..='я' | 'Ё' | 'ё')
}

fn normalized_fold(word: &str, marks: &[char]) -> String {
    word.nfd()
        .filter(|&character| {
            character != '\u{ad}' && !is_format_mark(character) && !marks.contains(&character)
        })
        .nfc()
        .flat_map(char::to_lowercase)
        .collect()
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

impl Tables {
    fn new(files: Files) -> Self {
        let conventions = Conventions::read(files.conventions);
        let marks = conventions.fold_marks.clone();
        let list = |text: &str| -> HashSet<String> {
            lines(text).map(|line| fold(line, &marks)).collect()
        };
        let emoticons: Vec<String> = lines(COMMON_EMOTICONS)
            .chain(lines(files.emoticons))
            .map(str::to_owned)
            .collect();
        let mut emoticon_starts = [false; 256];
        let mut emoticon_lengths = 0;
        for emoticon in &emoticons {
            emoticon_starts[usize::from(emoticon.as_bytes()[0])] = true;
            emoticon_lengths |= 1 << emoticon.len();
        }
        let whole = list(files.whole);
        let mut enclitics: Vec<String> = lines(files.enclitics).map(str::to_owned).collect();
        enclitics.sort_by_key(|enclitic| std::cmp::Reverse(enclitic.len()));
        let mut clitics: Vec<String> = lines(files.clitics).map(str::to_lowercase).collect();
        clitics.sort_by_key(|clitic| std::cmp::Reverse(clitic.len()));
        let hosts = || lines(files.enclitic_hosts);
        let marked = |ending: &&str| {
            ending
                .nfd()
                .any(|character| conventions.enclitic_host_marks.contains(&character))
        };
        let endings: Vec<&str> = hosts().filter_map(|host| host.strip_prefix('-')).collect();
        let mut multiword_exceptions: HashMap<String, Vec<String>> = HashMap::default();
        for line in lines(files.multiword_exceptions) {
            if let Some((word, token)) = line.split_once(char::is_whitespace) {
                multiword_exceptions
                    .entry(fold(token.trim(), &marks))
                    .or_default()
                    .push(fold(word, &marks));
            }
        }
        let table = |text: &'static str, may_be_name: bool| {
            let marks = &marks;
            lines(text).map(move |line| {
                let mut parts = line.split_whitespace().map(str::to_owned);
                let token = parts.next().unwrap_or_default();
                let words = parts.collect();
                (fold(&token, marks), Multiword { words, may_be_name })
            })
        };
        let multiword: HashMap<String, Multiword> = table(files.multiword, false)
            .chain(table(files.multiword_names, true))
            .collect();
        // Homoglyphs change a key after its letters are read, so that no end is known
        let any_end = lines(files.homoglyphs).next().is_some();
        let mut multiword_ends = [if any_end { u32::MAX } else { 0 }; 256];
        let mut enclitic_ends = multiword_ends;
        let note = |table: &mut [u32; 256], word: &str| {
            if let [.., before, last] = word.as_bytes() {
                table[usize::from(*last)] |= 1 << (before & 31);
            } else if let [last] = word.as_bytes() {
                // A letter alone may follow any letter
                table[usize::from(*last)] = u32::MAX;
            }
        };
        for word in multiword.keys() {
            note(&mut multiword_ends, word);
        }
        for word in &enclitics {
            note(&mut enclitic_ends, word);
            note(&mut multiword_ends, word);
        }
        for clitic in &clitics {
            note(&mut multiword_ends, clitic);
        }
        let mut host_ends = [any_end; 256];
        for host in hosts().filter(|host| !host.starts_with('!')) {
            if let Some(last) = host.as_bytes().last() {
                host_ends[usize::from(*last)] = true;
            }
        }
        Tables {
            host_ends,
            multiword_exceptions,
            multiword,
            multiword_ends,
            enclitic_ends,
            enclitics,
            enclitic_endings: endings
                .iter()
                .filter(|ending| !marked(ending))
                .map(|ending| (*ending).to_owned())
                .collect(),
            enclitic_marked_endings: endings
                .iter()
                .filter(|ending| marked(ending))
                .map(|ending| (*ending).to_owned())
                .collect(),
            enclitic_refused_endings: hosts()
                .filter_map(|host| host.strip_prefix('!'))
                .map(str::to_owned)
                .collect(),
            enclitic_verbs: hosts()
                .filter(|host| !host.starts_with(['-', '!']))
                .map(str::to_owned)
                .collect(),
            enclitic_exceptions: list(files.enclitic_exceptions),
            clitics,
            abbreviations: list(files.abbreviations),
            not_abbreviations: list(files.not_abbreviations),
            // As written, in the composed and the decomposed forms: «DÑA»
            written_abbreviations: lines(files.written_abbreviations)
                .flat_map(|line| [line.to_owned(), line.nfd().collect()])
                .collect(),
            digit_abbreviations: list(files.digit_abbreviations),
            units: list(files.units),
            newsgroups: list(files.newsgroups),
            marked_names: list(files.marked_names),
            not_final_abbreviations: list(files.not_final_abbreviations),
            particles: list(files.particles),
            indefinite: list(files.indefinite),
            whole_parts: whole
                .iter()
                .map(|word| word.matches('-').count() + 1)
                .max()
                .unwrap_or(0),
            whole,
            numerals: list(files.numerals),
            prefixes: list(files.prefixes),
            endings: list(files.endings),
            linkers: list(files.linkers),
            final_abbreviations: lines(files.final_abbreviations)
                .map(|line| {
                    line.split(|c: char| c == '.' || c.is_whitespace())
                        .filter(|word| !word.is_empty())
                        .map(|word| fold(word, &marks))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect(),
            final_abbreviations_written: lines(files.final_abbreviations)
                .filter(|line| line.contains(char::is_uppercase))
                .map(|line| {
                    line.split(|c: char| c == '.' || c.is_whitespace())
                        .filter(|word| !word.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect(),
            sentence_openers: list(files.sentence_openers),
            line_continuations: list(files.line_continuations),
            dotted_names: list(files.dotted_names),
            homoglyphs: lines(files.homoglyphs)
                .filter_map(|line| {
                    let mut chars = line
                        .split_whitespace()
                        .filter_map(|part| part.chars().next());
                    Some((chars.next()?, chars.next()?))
                })
                .collect(),
            web_suffixes: list(COMMON_WEB_SUFFIXES)
                .into_iter()
                .chain(list(files.web_suffixes))
                .collect(),
            emoticons,
            emoticon_starts,
            emoticon_lengths,
            conventions,
        }
    }

    /// Whether an emoticon of the lists can start with this byte
    pub(crate) fn starts_emoticon(&self, byte: u8) -> bool {
        self.emoticon_starts[usize::from(byte)]
    }

    /// Whether a token is an emoticon of the lists; decided by its first byte and its length first, as it runs for
    /// every token
    #[inline]
    pub(crate) fn is_listed_emoticon(&self, piece: &str) -> bool {
        let bytes = piece.as_bytes();
        bytes
            .first()
            .is_some_and(|&first| self.emoticon_starts[usize::from(first)])
            && bytes.len() < 64
            && self.emoticon_lengths >> bytes.len() & 1 == 1
            && self.emoticons.iter().any(|emoticon| emoticon == piece)
    }

    /// The key of a word in the lists: lowercase, without the marks of the language and soft hyphens, and, in a word
    /// with letters other than Latin ones, with the Latin letters that stand for letters of the language replaced
    pub(crate) fn key(&self, word: &str) -> String {
        let folded = fold(word, &self.conventions.fold_marks);
        if self.homoglyphs.is_empty()
            || !folded
                .chars()
                .any(|character| character.is_alphabetic() && !character.is_ascii())
        {
            return folded;
        }
        folded
            .chars()
            .map(|character| *self.homoglyphs.get(&character).unwrap_or(&character))
            .collect()
    }
}

/// The tables of a language, read on the first call
pub(crate) fn tables(language: Language) -> &'static Tables {
    match language {
        #[cfg(feature = "ru")]
        Language::Russian => {
            static RUSSIAN: OnceLock<Tables> = OnceLock::new();
            RUSSIAN.get_or_init(|| {
                Tables::new(Files {
                    conventions: include_str!("../data/ru/conventions.txt"),
                    abbreviations: include_str!("../data/ru/abbreviations.txt"),
                    not_abbreviations: include_str!("../data/ru/not_abbreviations.txt"),
                    particles: include_str!("../data/ru/hyphen_particles.txt"),
                    indefinite: include_str!("../data/ru/indefinite.txt"),
                    whole: include_str!("../data/ru/hyphen_whole.txt"),
                    numerals: include_str!("../data/ru/numerals.txt"),
                    prefixes: include_str!("../data/ru/hyphen_prefixes.txt"),
                    endings: include_str!("../data/ru/inflection_endings.txt"),
                    linkers: include_str!("../data/ru/hyphen_linkers.txt"),
                    final_abbreviations: include_str!("../data/ru/final_abbreviations.txt"),
                    sentence_openers: include_str!("../data/ru/sentence_openers.txt"),
                    written_abbreviations: include_str!("../data/ru/written_abbreviations.txt"),
                    dotted_names: include_str!("../data/ru/dotted_names.txt"),
                    homoglyphs: include_str!("../data/ru/homoglyphs.txt"),
                    web_suffixes: include_str!("../data/ru/web_suffixes.txt"),
                    emoticons: include_str!("../data/ru/emoticons.txt"),
                    ..Files::default()
                })
            })
        }
        #[cfg(feature = "es")]
        Language::Spanish => {
            static SPANISH: OnceLock<Tables> = OnceLock::new();
            SPANISH.get_or_init(|| {
                Tables::new(Files {
                    conventions: include_str!("../data/es/conventions.txt"),
                    abbreviations: include_str!("../data/es/abbreviations.txt"),
                    not_abbreviations: include_str!("../data/es/not_abbreviations.txt"),
                    final_abbreviations: include_str!("../data/es/final_abbreviations.txt"),
                    sentence_openers: include_str!("../data/es/sentence_openers.txt"),
                    line_continuations: include_str!("../data/es/line_continuations.txt"),
                    written_abbreviations: include_str!("../data/es/written_abbreviations.txt"),
                    digit_abbreviations: include_str!("../data/es/digit_abbreviations.txt"),
                    not_final_abbreviations: include_str!("../data/es/not_final_abbreviations.txt"),
                    multiword: include_str!("../data/es/multiword.txt"),
                    multiword_names: include_str!("../data/es/multiword_names.txt"),
                    multiword_exceptions: include_str!("../data/es/multiword_exceptions.txt"),
                    enclitics: include_str!("../data/es/enclitics.txt"),
                    enclitic_hosts: include_str!("../data/es/enclitic_hosts.txt"),
                    enclitic_exceptions: include_str!("../data/es/enclitic_exceptions.txt"),
                    web_suffixes: include_str!("../data/es/web_suffixes.txt"),
                    emoticons: include_str!("../data/es/emoticons.txt"),
                    ..Files::default()
                })
            })
        }
        #[cfg(feature = "en")]
        Language::English => {
            static ENGLISH: OnceLock<Tables> = OnceLock::new();
            ENGLISH.get_or_init(|| {
                Tables::new(Files {
                    conventions: include_str!("../data/en/conventions.txt"),
                    abbreviations: include_str!("../data/en/abbreviations.txt"),
                    not_abbreviations: include_str!("../data/en/not_abbreviations.txt"),
                    prefixes: include_str!("../data/en/hyphen_prefixes.txt"),
                    final_abbreviations: include_str!("../data/en/final_abbreviations.txt"),
                    not_final_abbreviations: include_str!("../data/en/not_final_abbreviations.txt"),
                    digit_abbreviations: include_str!("../data/en/digit_abbreviations.txt"),
                    sentence_openers: include_str!("../data/en/sentence_openers.txt"),
                    written_abbreviations: include_str!("../data/en/written_abbreviations.txt"),
                    clitics: include_str!("../data/en/clitics.txt"),
                    units: include_str!("../data/en/number_units.txt"),
                    newsgroups: include_str!("../data/en/newsgroups.txt"),
                    marked_names: include_str!("../data/en/marked_names.txt"),
                    multiword: include_str!("../data/en/multiword.txt"),
                    ..Files::default()
                })
            })
        }
    }
}

#[cfg(all(test, feature = "ru"))]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let tables = tables(Language::Russian);
        assert_eq!(tables.key("Чтó"), "что");
        assert_eq!(tables.key("Ку\u{301}\u{ad}рица"), "курица");
        assert_eq!(tables.key("Ёлка й"), "ёлка й");
        assert_eq!(tables.key("Com"), "com");
        assert!(tables.final_abbreviations.contains("т д"));
    }

    #[test]
    fn plain_words_fold_without_normalization() {
        let characters: Vec<char> = (0..=0x10ffff)
            .filter_map(char::from_u32)
            .filter(|&character| plain(character))
            .collect();
        for &language in Language::ALL {
            let marks = &tables(language).conventions.fold_marks;
            for &first in &characters {
                let word = first.to_string();
                assert_eq!(
                    fold(&word, marks),
                    normalized_fold(&word, marks),
                    "{word:?}"
                );
                for &second in &characters {
                    let word = format!("{first}{second}");
                    assert_eq!(
                        fold(&word, marks),
                        normalized_fold(&word, marks),
                        "{word:?}"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod conventions {
    use super::*;
    use crate::tokens::Exceptions;

    fn language(conventions: &'static str) -> Tables {
        Tables::new(Files {
            conventions,
            ..Files::default()
        })
    }

    fn tokens<'a>(tables: &Tables, text: &'a str) -> Vec<&'a str> {
        crate::split_text(
            text,
            tables,
            &Exceptions::default(),
            false,
            Default::default(),
        )
        .tokens
        .iter()
        .map(|span| span.slice(text))
        .collect()
    }

    fn sentence_count(tables: &Tables, text: &str) -> usize {
        crate::split_text(
            text,
            tables,
            &Exceptions::default(),
            false,
            Default::default(),
        )
        .starts
        .len()
    }

    fn first_sentence<'a>(tables: &Tables, text: &'a str) -> &'a str {
        let split = crate::split_text(
            text,
            tables,
            &Exceptions::default(),
            false,
            Default::default(),
        );
        let end = split
            .starts
            .get(1)
            .map_or(split.tokens.len(), |&start| start);
        &text[split.tokens[0].start..split.tokens[end - 1].end]
    }

    #[test]
    fn url_schemes() {
        // A scheme of a URL is no convention of a language
        assert_eq!(
            tokens(&language(""), "Пишите: mailto:info@example.ru"),
            ["Пишите", ":", "mailto:info@example.ru"]
        );
    }

    #[test]
    fn hyphens() {
        assert_eq!(
            tokens(&language(""), "sociedad-estado Wi-Fi"),
            ["sociedad-estado", "Wi-Fi"]
        );
        let tables = Tables::new(Files {
            conventions: "hyphens = split",
            prefixes: "e\nnon",
            whole: "wi-fi",
            ..Files::default()
        });
        assert_eq!(
            tokens(&tables, "al-Qaeda e-mail Wi-Fi non-human year-old"),
            [
                "al",
                "-",
                "Qaeda",
                "e-mail",
                "Wi-Fi",
                "non-human",
                "year",
                "-",
                "old"
            ]
        );
    }

    #[test]
    fn whole_words_of_several_parts() {
        let whole = "mother-in-law\nsars-cov-2\nwi-fi";
        for conventions in ["hyphens = split", "hyphens = inflected"] {
            let tables = Tables::new(Files {
                conventions,
                whole,
                numerals: "in\nlaw\ncov",
                ..Files::default()
            });
            assert_eq!(
                tokens(&tables, "mother-in-law SARS-CoV-2 Wi-Fi"),
                ["mother-in-law", "SARS-CoV-2", "Wi-Fi"],
                "{conventions}"
            );
        }
        let tables = Tables::new(Files {
            conventions: "hyphens = split",
            whole,
            ..Files::default()
        });
        // A part of a listed word and a chain around one are not the word
        assert_eq!(
            tokens(&tables, "in-law step-mother-in-law"),
            [
                "in", "-", "law", "step", "-", "mother", "-", "in", "-", "law"
            ]
        );
        // A linear scan: a quadratic one takes seconds
        let long = format!("{}a", "a-".repeat(40_000));
        assert_eq!(tokens(&tables, &long).concat(), long);
    }

    #[test]
    fn ranges() {
        assert_eq!(
            tokens(&language(""), "6-4 1.5-2.5 713-654-0365 XIX-XX"),
            ["6-4", "1.5-2.5", "713-654-0365", "XIX-XX"]
        );
        assert_eq!(
            tokens(
                &language("digit_ranges = split\nroman_ranges = split"),
                "6-4 1.5-2.5 713-654-0365 XIX-XX"
            ),
            [
                "6",
                "-",
                "4",
                "1.5",
                "-",
                "2.5",
                "713-654-0365",
                "XIX",
                "-",
                "XX"
            ]
        );
    }

    #[test]
    fn final_marks() {
        assert_eq!(
            tokens(&language(""), "Ya?! Qué?."),
            ["Ya", "?!", "Qué", "?."]
        );
        let tables = language("final_marks = same");
        let text = "Ya?! Qué?. No!!! Sí... Bien";
        assert_eq!(
            tokens(&tables, text),
            [
                "Ya", "?", "!", "Qué", "?", ".", "No", "!!!", "Sí", "...", "Bien"
            ]
        );
        assert_eq!(sentence_count(&tables, text), 5);
    }

    #[test]
    fn dotted_abbreviations() {
        assert_eq!(
            tokens(
                &language(""),
                "EE.UU. y S.A., Ph.D. en a.m. o E.E.UU y A.B... Fin.la"
            ),
            [
                "EE.UU.", "y", "S.A.", ",", "Ph.D.", "en", "a.m.", "o", "E.E.UU", "y", "A.B",
                "...", "Fin", ".", "la"
            ]
        );
        assert_eq!(
            tokens(&language("dotted = split"), "S.A. y"),
            ["S.", "A.", "y"]
        );
        // A sentence glued to a short word is not an abbreviation
        assert_eq!(
            tokens(&language(""), "Lo vi.Yo no, it.He, no.Y, de.la"),
            [
                "Lo", "vi", ".", "Yo", "no", ",", "it", ".", "He", ",", "no", ".", "Y", ",", "de",
                ".", "la"
            ]
        );
        assert_eq!(sentence_count(&language(""), "Lo vi.Yo no"), 2);
        assert_eq!(
            tokens(&language(""), "EE.UU.La casa, U.S.He said"),
            ["EE.UU.", "La", "casa", ",", "U.S.", "He", "said"]
        );
        // A part with capitals, a final period and a part that is no word are an abbreviation
        assert_eq!(
            tokens(
                &language(""),
                "a Ph.D in math, Mr.T y ee.uu. o cc.oo. s.XX x"
            ),
            [
                "a", "Ph.D", "in", "math", ",", "Mr.T", "y", "ee.uu.", "o", "cc.oo.", "s.XX", "x"
            ]
        );
        assert_eq!(sentence_count(&language(""), "a Ph.D in math"), 1);
        assert_eq!(
            tokens(&language(""), "M.Sc. p.ej. d.C. LL.D. K.O. x"),
            ["M.Sc.", "p.ej.", "d.C.", "LL.D.", "K.O.", "x"]
        );
        // After a hyphen, in one token or after the token of the hyphen
        assert_eq!(
            tokens(&language(""), "Un grupo pro-EE.UU. llegó"),
            ["Un", "grupo", "pro-EE.UU.", "llegó"]
        );
        assert_eq!(
            sentence_count(&language(""), "Un grupo pro-EE.UU. llegó"),
            1
        );
        assert_eq!(
            tokens(&language("hyphens = split"), "anti-U.S. policy"),
            ["anti", "-", "U.S.", "policy"]
        );
        // A linear scan: a quadratic one takes seconds
        let long = "a.".repeat(40_000);
        assert_eq!(tokens(&language(""), &long).concat(), long);
    }

    #[test]
    fn final_period() {
        let text = "Vino de EE.UU. Fue a EE.UU.";
        assert_eq!(
            tokens(&language(""), text),
            ["Vino", "de", "EE.UU.", "Fue", "a", "EE.UU", "."]
        );
        assert_eq!(
            tokens(&language("final_period = inside"), text),
            ["Vino", "de", "EE.UU.", "Fue", "a", "EE.UU."]
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(
            tokens(&language(""), "1.012,72 16.877.402,99 1,5,3 3 000 20%-ish"),
            [
                "1.012,72",
                "16.877.402,99",
                "1,5",
                ",",
                "3",
                "3",
                "000",
                "20",
                "%",
                "-",
                "ish"
            ]
        );
        assert_eq!(
            tokens(&language("digit_groups = space"), "3 000,5 1.012,72"),
            ["3 000,5", "1.012", ",", "72"]
        );
        assert_eq!(
            tokens(
                &language("digit_groups = comma"),
                "1,000,000.50 3 000 1.5.2"
            ),
            ["1,000,000.50", "3", "000", "1.5.2"]
        );
        assert_eq!(
            tokens(&language("percent_endings = yes"), "20%-ish"),
            ["20%-ish"]
        );
        // Commas between numbers and a comma after a group that is not of three digits are not groups
        assert_eq!(
            tokens(&language("digit_groups = comma"), "18,19,20 7,5 1,000,5"),
            ["18", ",", "19", ",", "20", "7", ",", "5", "1,000", ",", "5"]
        );
        assert_eq!(
            tokens(&language(""), "3.5,4.5 12.05,7 1.012.345,6"),
            ["3.5", ",", "4.5", "12.05", ",", "7", "1.012.345,6"]
        );
    }

    #[test]
    fn phones() {
        let text = "8 800 555 35 35";
        assert_eq!(
            tokens(&language("digit_groups = space"), text),
            ["8 800 555", "35", "35"]
        );
        assert_eq!(
            tokens(
                &language("digit_groups = space\nphone_digits = 10-11"),
                text
            ),
            ["8", "800", "555", "35", "35"]
        );
        assert_eq!(
            tokens(&language("digit_groups = space\nphone_digits = none"), text),
            ["8 800 555", "35", "35"]
        );
    }

    #[test]
    fn units_after_numbers() {
        let count =
            |conventions: &'static str, text: &str| sentence_count(&language(conventions), text);
        assert_eq!(count("digit_groups = space", "Hay 1 000 000 A. Luego"), 2);
        assert_eq!(count("", "Hay 1012,72 A. Luego"), 2);
        assert_eq!(count("", "Hay 1.012,72 A. Luego"), 2);
        assert_eq!(count("", "Hay 1.000.000 A. Luego"), 2);
        assert_eq!(count("digit_groups = comma", "Hay 1,000,000 A. Luego"), 2);
        assert_eq!(count("digit_groups = comma", "Hay 1,000.50 A. Luego"), 2);
        // A date is not a quantity: the letter after it is an initial
        assert_eq!(count("", "El 12.05.2009 A. Luego"), 1);
        assert_eq!(count("digit_groups = space", "El 12.05.2009 A. Luego"), 1);
    }

    #[test]
    fn final_abbreviations_with_capitals() {
        let tables = Tables::new(Files {
            final_abbreviations: "EE.UU.\na.m.",
            ..Files::default()
        });
        assert_eq!(sentence_count(&tables, "Vino a.m. Fue"), 2);
        assert_eq!(sentence_count(&tables, "Vino de EE.UU. Fue"), 2);
        assert_eq!(sentence_count(&language(""), "Vino de EE.UU. Fue"), 1);
    }

    #[test]
    fn scripts() {
        let latin = language("");
        assert_eq!(sentence_count(&latin, "Vitamina β. Entonces"), 2);
        assert_eq!(sentence_count(&latin, "A través de x. Entonces"), 1);
        let cyrillic = language("script = cyrillic");
        assert_eq!(sentence_count(&cyrillic, "через x. Тогда"), 2);
        assert_eq!(sentence_count(&latin, "через x. Тогда"), 1);
    }

    #[test]
    fn marks_of_the_keys() {
        assert_eq!(language("").key("Más\u{ad}"), "más");
        assert_eq!(language("").key("Ma\u{301}s"), "más");
        assert_eq!(language("fold_marks = U+0301").key("Más"), "mas");
    }

    #[test]
    fn degrees() {
        assert_eq!(
            tokens(&language(""), "20°C 20°С"),
            ["20", "°C", "20", "°", "С"]
        );
        assert_eq!(
            tokens(&language("degree_letters = CFС"), "20°С"),
            ["20", "°С"]
        );
    }

    #[test]
    fn lists_of_the_language() {
        let neutral = language("");
        assert_eq!(
            tokens(&neutral, "example.com сайт.рф"),
            ["example.com", "сайт", ".", "рф"]
        );
        assert_eq!(sentence_count(&neutral, "Hola <3 Adiós"), 2);
        assert_eq!(sentence_count(&neutral, "Hola о_О Adiós"), 1);
        let tables = Tables::new(Files {
            web_suffixes: "рф",
            emoticons: "о_О",
            ..Files::default()
        });
        assert_eq!(tokens(&tables, "сайт.рф"), ["сайт.рф"]);
        assert_eq!(sentence_count(&tables, "Hola о_О Adiós"), 2);
        // Whatever byte an emoticon of the lists starts with
        let tables = Tables::new(Files {
            emoticons: "(^_^)\n>_<\n⌐■_■",
            ..Files::default()
        });
        for text in ["Hola >_< Adiós", "Hola (^_^) Adiós", "Hola ⌐■_■ Adiós"] {
            assert_eq!(sentence_count(&tables, text), 2, "{text}");
        }
    }

    #[test]
    fn spanish_rules_are_conventions() {
        let tokens_of = |conventions: &'static str, text: &str| -> Vec<String> {
            tokens(&language(conventions), text)
                .into_iter()
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(tokens_of("", "km/h"), ["km", "/", "h"]);
        assert_eq!(tokens_of("inner_marks = /", "km/h"), ["km/h"]);
        assert_eq!(tokens_of("", "12/31"), ["12", "/", "31"]);
        assert_eq!(
            tokens_of("digit_marks = /", "12/31 km/h"),
            ["12/31", "km", "/", "h"]
        );
        assert_eq!(tokens_of("", "de -5"), ["de", "-", "5"]);
        assert_eq!(tokens_of("signed_numbers = yes", "de -5"), ["de", "-5"]);
        assert_eq!(tokens_of("", "1.er"), ["1", ".", "er"]);
        assert_eq!(tokens_of("ordinal_endings = er", "1.er"), ["1.er"]);
        assert_eq!(tokens_of("", "km²"), ["km²"]);
        assert_eq!(tokens_of("superscripts = split", "km²"), ["km", "²"]);
        assert_eq!(tokens_of("", "casa.De"), ["casa.De"]);
        assert_eq!(
            tokens_of("capital_words = de", "casa.De"),
            ["casa", ".", "De"]
        );
        assert_eq!(sentence_count(&language(""), "Era tarde.-- El niño"), 2);
        assert_eq!(
            sentence_count(&language("dashes = closing"), "Es 1.- Objeto"),
            1
        );
        assert_eq!(sentence_count(&language(""), "Es 1.- Objeto"), 2);
        assert_eq!(sentence_count(&language(""), "Sí? —5 euros"), 1);
        assert_eq!(
            sentence_count(&language("dashes = closing"), "Sí? —5 euros"),
            2
        );
    }

    #[test]
    fn inverted_marks_are_a_convention() {
        let text = "Hola. ¿Qué tal?";
        assert_eq!(sentence_count(&language(""), text), 1);
        assert_eq!(sentence_count(&language("inverted_marks = yes"), text), 2);
    }

    #[test]
    fn capitals_in_a_list_change_nothing_by_themselves() {
        let tables = |conventions| {
            Tables::new(Files {
                conventions,
                abbreviations: "т\n",
                final_abbreviations: "ЪЪЪ.\nт. д.\n",
                ..Files::default()
            })
        };
        let text = "Вес 5 т. Д. Иванов пришёл.";
        assert_eq!(sentence_count(&tables(""), text), 2);
        assert_eq!(
            sentence_count(&tables("final_abbreviations = written"), text),
            1
        );
    }

    #[test]
    fn weak_rhymes_are_a_convention() {
        let text = "Vive en casas\nCome los panes\nMira las mantas\nDame las redes.\n";
        assert_eq!(sentence_count(&language(""), text), 1);
        assert_eq!(sentence_count(&language("weak_rhymes = as es"), text), 4);
    }

    #[test]
    fn languages_state_what_has_no_neutral_default() {
        for file in [
            include_str!("../data/ru/conventions.txt"),
            include_str!("../data/es/conventions.txt"),
            include_str!("../data/en/conventions.txt"),
        ] {
            for key in ["final_marks", "final_period", "degree_letters"] {
                assert!(
                    lines(file).any(|line| line.starts_with(key)),
                    "no {key} in {file}"
                );
            }
        }
    }

    #[test]
    fn english_rules_are_conventions() {
        let tokens_of = |conventions: &'static str, text: &str| -> Vec<String> {
            tokens(&language(conventions), text)
                .into_iter()
                .map(str::to_owned)
                .collect()
        };
        let split = "digit_ranges = split\n";
        assert_eq!(tokens_of(split, "345-9945"), ["345", "-", "9945"]);
        assert_eq!(tokens_of(split, "77042-2016"), ["77042", "-", "2016"]);
        assert_eq!(
            tokens_of(
                "digit_ranges = split\nhyphen_codes = yes",
                "345-9945 77042-2016 1990-1995"
            ),
            ["345-9945", "77042-2016", "1990", "-", "1995"]
        );
        assert_eq!(tokens_of("", "<<File>>"), ["<", "<", "File", ">", ">"]);
        assert_eq!(
            tokens_of("angle_runs = whole", "<<File>>"),
            ["<<", "File", ">>"]
        );
        assert_eq!(
            tokens_of("", "the '90s, 80's"),
            ["the", "'", "90s", ",", "80", "'", "s"]
        );
        assert_eq!(
            tokens_of("digit_apostrophes = yes", "the '90s, 80's"),
            ["the", "'90s", ",", "80's"]
        );
        assert_eq!(tokens_of("", "parents' house"), ["parents", "'", "house"]);
        assert_eq!(
            tokens_of(
                "possessive_apostrophe = yes",
                "parents' house, 'my parents'"
            ),
            ["parents'", "house", ",", "'", "my", "parents", "'"]
        );
        assert_eq!(tokens_of("", "Rice@ENRON"), ["Rice", "@ENRON"]);
        assert_eq!(tokens_of("local_hosts = yes", "Rice@ENRON"), ["Rice@ENRON"]);
        let masked = "Write to franz371...@gmail.com or john.smi...@cogeco.ca";
        assert_eq!(
            tokens_of("", masked),
            [
                "Write",
                "to",
                "franz371",
                "...",
                "@gmail.com",
                "or",
                "john",
                ".",
                "smi",
                "...",
                "@cogeco.ca"
            ]
        );
        assert_eq!(
            tokens_of("masked_mail = yes", masked),
            [
                "Write",
                "to",
                "franz371...@gmail.com",
                "or",
                "john.smi...@cogeco.ca"
            ]
        );
        assert_eq!(tokens_of("", "#1"), ["#1"]);
        assert_eq!(
            tokens_of("number_signs = yes", "#1 #one"),
            ["#", "1", "#one"]
        );
        assert_eq!(tokens_of("", "Rights .doc"), ["Rights", ".", "doc"]);
        assert_eq!(
            tokens_of("file_extensions = yes", "Rights .doc"),
            ["Rights", ".doc"]
        );
        let stamp = "Kay Mann 04/26/2001 07:17 AM Will you come?";
        assert_eq!(sentence_count(&language("digit_marks = /"), stamp), 1);
        assert_eq!(
            sentence_count(&language("digit_marks = /\nstamp_marks = AM PM"), stamp),
            2
        );
        let header = "On 12/14/2001 10:15 AM, John Smith wrote: Hi.";
        assert_eq!(
            first_sentence(&language("digit_marks = /\nstamp_marks = AM PM"), header),
            "On 12/14/2001 10:15 AM, John Smith wrote: Hi."
        );
        let reference = "He was born in 1805. [6] He died.";
        assert_eq!(
            first_sentence(&language(""), reference),
            "He was born in 1805."
        );
        assert_eq!(
            first_sentence(&language("final_references = yes"), reference),
            "He was born in 1805. [6]"
        );
        let item = "We agreed. 3. I expect one.";
        assert_eq!(sentence_count(&language(""), item), 3);
        assert_eq!(sentence_count(&language("sentence_items = yes"), item), 2);
        let lowercase = "It would be great. thank you";
        assert_eq!(sentence_count(&language(""), lowercase), 1);
        assert_eq!(
            sentence_count(&language("lowercase_starts = yes"), lowercase),
            2
        );
        assert_eq!(
            sentence_count(&language("lowercase_starts = yes"), "\"No!\" she said."),
            1
        );
    }

    #[test]
    fn english_lists() {
        let tables = Tables::new(Files {
            units: "pm\nk\n",
            newsgroups: "alt\n",
            marked_names: "yahoo!\n",
            ..Files::default()
        });
        assert_eq!(
            tokens(
                &tables,
                "7pm 10:30pm 5k 32A 1st alt.animals.cat Yahoo! reported"
            ),
            [
                "7",
                "pm",
                "10:30",
                "pm",
                "5",
                "k",
                "32A",
                "1st",
                "alt.animals.cat",
                "Yahoo!",
                "reported"
            ]
        );
        assert_eq!(
            tokens(&language(""), "7pm alt.animals.cat"),
            ["7pm", "alt", ".", "animals", ".", "cat"]
        );
        assert_eq!(sentence_count(&tables, "Yahoo! Reported profits."), 1);
    }

    #[test]
    fn line_continuations() {
        let tables = Tables::new(Files {
            line_continuations: "de\n",
            ..Files::default()
        });
        // A line that ends with a word of the list goes on before a capital letter, a heading does not
        assert_eq!(sentence_count(&tables, "Era un hombre de\nMadrid alto."), 1);
        assert_eq!(
            sentence_count(&tables, "Capítulo primero\nEra un hombre alto."),
            2
        );
    }

    #[test]
    fn capital_abbreviations_as_written() {
        let tables = Tables::new(Files {
            conventions: "final_abbreviations = written\n",
            final_abbreviations: "a. C.\nd. c.\n",
            sentence_openers: "el\n",
            ..Files::default()
        });
        assert_eq!(sentence_count(&tables, "En 44 a. C. Luego"), 2);
        assert_eq!(sentence_count(&tables, "En 44 A. C. Luego"), 2);
        assert_eq!(sentence_count(&tables, "En A. C. Luego"), 1);
        assert_eq!(sentence_count(&tables, "En 44 d. c. Luego"), 2);
        assert_eq!(sentence_count(&tables, "Es Carlos V. El rey"), 2);
        assert_eq!(sentence_count(&tables, "Es Carlos V. Rey"), 1);
    }

    #[test]
    fn multiword_tokens_are_data() {
        use crate::words::expand;
        let words = |list: &[&str]| Some(list.iter().map(|&word| word.to_owned()).collect());
        let tables = Tables::new(Files {
            multiword: "i'm i 'm\n",
            enclitics: "ся\n",
            enclitic_hosts: "-ть\n",
            ..Files::default()
        });
        assert_eq!(
            expand(&tables, "мыться", None, || None, || None),
            words(&["мыть", "ся"])
        );
        assert_eq!(
            expand(&tables, "I'm", Some("word"), || None, || None),
            words(&["I", "'m"])
        );
        assert_eq!(
            expand(&tables, "Мыться", Some("word"), || None, || None),
            words(&["Мыть", "ся"])
        );
        let tables = Tables::new(Files {
            conventions: "capital_after_word = whole\nenclitic_stem_letters = ы\n",
            enclitics: "ся\n",
            enclitic_hosts: "-ть\n!кать\n",
            multiword_exceptions: "et i'm\n",
            multiword: "i'm i 'm\n",
            ..Files::default()
        });
        assert_eq!(expand(&tables, "I'm", Some("word"), || None, || None), None);
        assert_eq!(expand(&tables, "I'm", Some(","), || None, || None), None);
        assert_eq!(
            expand(&tables, "I'm", Some("«"), || None, || None),
            words(&["I", "'m"])
        );
        assert_eq!(expand(&tables, "i'm", Some("ET"), || None, || None), None);
        assert_eq!(
            expand(&tables, "мыться", None, || None, || None),
            words(&["мыть", "ся"])
        );
        assert_eq!(expand(&tables, "мыкаться", None, || None, || None), None);
        assert_eq!(expand(&tables, "мчаться", None, || None, || None), None);
    }

    #[test]
    #[should_panic(expected = "unknown convention")]
    fn unknown_convention() {
        language("hyphen = whole");
    }

    #[test]
    #[should_panic(expected = "wrong value")]
    fn wrong_value() {
        language("hyphens = sometimes");
    }

    #[test]
    #[should_panic(expected = "no `=`")]
    fn no_value() {
        language("hyphens");
    }

    #[test]
    fn languages_read() {
        for &language in Language::ALL {
            tables(language);
        }
    }
}
