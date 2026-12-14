//! Multiword tokens: the words of a token that holds several, from the lists of a language

use std::borrow::Cow;

use unicode_normalization::UnicodeNormalization;

use crate::lang::Tables;
use crate::sentences::is_opening;
use crate::tokens::{is_alpha, last_base};

/// Whether a language has tokens of several words
pub(crate) fn has_multiword(tables: &Tables) -> bool {
    !tables.multiword.is_empty() || !tables.enclitics.is_empty() || !tables.clitics.is_empty()
}

/// Most tokens end with other letters than what holds several words: neither a key nor a lookup
#[inline]
pub(crate) fn may_hold_several(tables: &Tables, token: &str) -> bool {
    ends_right(&tables.multiword_ends, token)
}

/// The words of a token that holds several, in the case of the token; `previous` and `earlier` are the two tokens before
/// it in its sentence. Most tokens hold one word and a lowercase one is its own key, so it runs without a copy for every
/// token
pub(crate) fn expand<'a>(
    tables: &Tables,
    token: &str,
    previous: Option<&'a str>,
    earlier: impl Fn() -> Option<&'a str>,
    next: impl FnOnce() -> Option<&'a str>,
) -> Option<Vec<String>> {
    let upper = token.starts_with(char::is_uppercase);
    if !upper && !token.starts_with(char::is_lowercase) {
        return None;
    }
    let capitals = upper && !token.contains(char::is_lowercase);
    let after_word = upper
        && tables.conventions.capital_after_word_whole
        && previous
            .is_some_and(|previous| previous == "," || previous.contains(char::is_alphanumeric));
    if !capitals && after_word {
        return None;
    }
    // So is one in quotes or brackets inside a sentence before another capital letter: «Vino "Al Gore"», «(Del Bosque)»
    if !capitals
        && upper
        && tables.conventions.capital_after_word_whole
        && previous.is_some_and(is_opening)
        && earlier().is_some_and(|word| word == "," || word.contains(char::is_alphanumeric))
        && next().is_some_and(|word| word.starts_with(char::is_uppercase))
    {
        return None;
    }
    let key = key(tables, token);
    let words = if let Some(entry) = tables.multiword.get(key.as_ref()) {
        if entry.may_be_name && after_word {
            return None;
        }
        if let Some(words) = tables.multiword_exceptions.get(key.as_ref()) {
            // A period may follow the word before: «et. al.»
            let word = if previous == Some(".") {
                earlier()
            } else {
                previous
            };
            if word.is_some_and(|word| words.contains(&tables.key(word))) {
                return None;
            }
        }
        entry.words.clone()
    } else if !tables.clitics.is_empty() {
        return clitic_words(tables, token);
    } else {
        enclitic_words(tables, &key)?
    };
    Some(
        words
            .into_iter()
            .enumerate()
            .map(|(index, word)| cased(word, index, upper, capitals))
            .collect(),
    )
}

/// Whether the last two bytes of a word may be those of the table; bytes above ASCII may fold to anything
#[inline]
fn ends_right(table: &[u32; 256], word: &str) -> bool {
    let bytes = word.as_bytes();
    let Some((&last, rest)) = bytes.split_last() else {
        return false;
    };
    let before = rest.last().copied().unwrap_or(0);
    if last >= 0x80 || before >= 0x80 {
        return true;
    }
    table[usize::from(last.to_ascii_lowercase())] >> (before.to_ascii_lowercase() & 31) & 1 == 1
}

/// The key of a token in the lists: the token itself if it is lowercase letters of Latin-1, which are in NFC
fn key<'a>(tables: &Tables, token: &'a str) -> Cow<'a, str> {
    if tables.conventions.folds_nothing()
        && token
            .chars()
            .all(|c| c.is_ascii_lowercase() || matches!(c, '\u{df}'..='\u{ff}') && c != '\u{f7}')
    {
        Cow::Borrowed(token)
    } else {
        Cow::Owned(tables.key(token))
    }
}

/// A word in the case of its token: capitals in all the words, a first capital letter in the first
fn cased(word: String, index: usize, upper: bool, capitals: bool) -> String {
    if capitals {
        return word.to_uppercase();
    }
    if !upper || index > 0 {
        return word;
    }
    let mut letters = word.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => word,
    }
}

/// The word of a token and the clitic that joined its end, as written: «don't» is «do» and «n't», «It’s» is «It» and
/// «’s»; a word ends with a letter, so that «80's» stays whole
fn clitic_words(tables: &Tables, token: &str) -> Option<Vec<String>> {
    let start = tables
        .clitics
        .iter()
        .find_map(|clitic| clitic_start(token, clitic))?;
    let word = &token[..start];
    last_base(word)
        .is_some_and(is_alpha)
        .then(|| vec![word.to_owned(), token[start..].to_owned()])
}

/// Where a lowercase clitic starts at the end of a token in any case, a typographic apostrophe for a straight one
fn clitic_start(token: &str, clitic: &str) -> Option<usize> {
    let mut start = token.len();
    for expected in clitic.chars().rev() {
        let (at, found) = token[..start].char_indices().next_back()?;
        let same = if expected == '\'' {
            matches!(found, '\'' | '\u{2019}')
        } else {
            found.to_ascii_lowercase() == expected
        };
        if !same {
            return None;
        }
        start = at;
    }
    Some(start)
}

/// A verb and one or two pronouns that joined its end. The pronouns have no marks, so a final «é» is no «e» of «te»:
/// «desperté»; the verb loses the marks that it took for them
fn enclitic_words(tables: &Tables, key: &str) -> Option<Vec<String>> {
    if !ends_right(&tables.enclitic_ends, key) {
        return None;
    }
    let peel = |word: &str| -> Option<usize> {
        let found = tables
            .enclitics
            .iter()
            .find(|enclitic| word.ends_with(enclitic.as_str()))?;
        Some(word.len() - found.len())
    };
    let last = peel(key)?;
    let words = if let Some(verb) = host(tables, &key[..last]) {
        vec![verb.into_owned(), key[last..].to_owned()]
    } else {
        // Of two pronouns, some only come first: «dárselo», but «apártese» is «aparte» + «se»
        if tables
            .conventions
            .enclitic_first_only
            .iter()
            .any(|enclitic| *enclitic == key[last..])
        {
            return None;
        }
        let first = peel(&key[..last])?;
        let verb = host(tables, &key[..first])?;
        vec![
            verb.into_owned(),
            key[first..last].to_owned(),
            key[last..].to_owned(),
        ]
    };
    (!tables.enclitic_exceptions.contains(key) && key.chars().all(char::is_alphabetic))
        .then_some(words)
}

/// The verb before enclitics: as written if it ends with what keeps its marks, otherwise without the marks that it took
/// for them; a whole verb of the list or an ending after a stem letter
fn host<'a>(tables: &Tables, word: &'a str) -> Option<Cow<'a, str>> {
    let last = *word.as_bytes().last()?;
    // A byte above ASCII is a letter with a mark that the verb may lose
    if last < 0x80 && !tables.host_ends[usize::from(last)] {
        return None;
    }
    let after_stem = |verb: &str, ending: &String| {
        let letters = &tables.conventions.enclitic_stem_letters;
        verb.strip_suffix(ending.as_str())
            .is_some_and(|stem| letters.is_empty() || stem.contains(letters.as_slice()))
    };
    if tables.enclitic_verbs.contains(word)
        || tables
            .enclitic_marked_endings
            .iter()
            .any(|ending| after_stem(word, ending))
    {
        return Some(Cow::Borrowed(word));
    }
    let marks = &tables.conventions.enclitic_host_marks;
    let verb = if word.is_ascii() {
        Cow::Borrowed(word)
    } else {
        Cow::Owned(
            word.nfd()
                .filter(|character| !marks.contains(character))
                .nfc()
                .collect(),
        )
    };
    let refused = tables
        .enclitic_refused_endings
        .iter()
        .any(|ending| verb.ends_with(ending.as_str()));
    let takes = tables.enclitic_verbs.contains(verb.as_ref())
        || tables
            .enclitic_endings
            .iter()
            .any(|ending| after_stem(&verb, ending));
    (takes && !refused).then_some(verb)
}

#[cfg(all(test, feature = "es"))]
mod tests {
    use crate::{Column, Document, Segmenter, read_conllu};

    fn spanish(text: &str) -> Document {
        Segmenter::new("es").unwrap().segment(text)
    }

    /// The tokens of several words with their words
    fn multiword(text: &str) -> Vec<(String, Vec<String>)> {
        let doc = spanish(text);
        (0..doc.tokens().len())
            .filter(|&token| doc.token_words(token).len() > 1)
            .map(|token| {
                (
                    doc.tokens()[token].slice(doc.text()).to_owned(),
                    doc.token_words(token)
                        .map(|word| doc.form(word).to_owned())
                        .collect(),
                )
            })
            .collect()
    }

    fn expanded(text: &str) -> Vec<Vec<String>> {
        multiword(text)
            .into_iter()
            .map(|(_, words)| words)
            .collect()
    }

    #[test]
    fn contractions() {
        assert_eq!(
            expanded("Vengo del mercado y voy al cine."),
            [["de", "el"], ["a", "el"]]
        );
        assert_eq!(expanded("Al llegar"), [["A", "el"]]);
        assert_eq!(expanded("Del mercado"), [["De", "el"]]);
        assert_eq!(expanded("DEL NORTE AL SUR"), [["DE", "EL"], ["A", "EL"]]);
    }

    #[test]
    fn names_stay_whole() {
        for text in [
            "Vino Al Gore.",
            "Lo dijo Del Bosque.",
            "Vinieron Clinton, Al Gore y Bush.",
            "Ana, Dale Reid y Duarte.",
            "NAPOLEÓN BONAPARTE Y JUAN CARLOS",
            "INCENDIO EN NOTRE DAME",
            "ROBERT DALE GANA EL TÍTULO",
            "FERIA DE PONTE VEDRA",
            "Bonaparte fue general.",
            "Ugarte declaró.",
            "Montecarlo es caro.",
            "LA MUERTE DE JUAN DUARTE",
        ] {
            assert_eq!(multiword(text), [], "{text}");
        }
        assert_eq!(expanded("« Al llegar"), [["A", "el"]]);
        assert_eq!(expanded("GANA AL RIVAL"), [["A", "EL"]]);
        assert_eq!(
            expanded("EL GOBIERNO QUIERE DARLE UN GIRO"),
            [["DAR", "LE"]]
        );
        assert_eq!(expanded("DAME EL PAN"), [["DA", "ME"]]);
        assert_eq!(expanded("Dijo: Al llegar"), [["A", "el"]]);
        assert_eq!(expanded("Fin. Del mercado"), [["De", "el"]]);
    }

    #[test]
    fn verbs_with_pronouns() {
        for (text, words) in [
            ("Quiero comprarlo", vec!["comprar", "lo"]),
            ("Voy a decírselo", vec!["decir", "se", "lo"]),
            ("Voy a decir\u{301}selo", vec!["decir", "se", "lo"]),
            ("Está diciéndole", vec!["diciendo", "le"]),
            ("Sigue dándonosla", vec!["dando", "nos", "la"]),
            ("Hay que verse", vec!["ver", "se"]),
            ("Va a irse", vec!["ir", "se"]),
            ("Hacerlo", vec!["Hacer", "lo"]),
            ("HACERLO", vec!["HACER", "LO"]),
            ("PIDEN DETENERLO", vec!["DETENER", "LO"]),
            ("Va a compr\u{ad}arlo", vec!["comprar", "lo"]),
            ("Quiere oírle", vec!["oír", "le"]),
            ("Quiere oírselo", vec!["oír", "se", "lo"]),
            ("Va a reírse", vec!["reír", "se"]),
            ("Va a sonreírte", vec!["sonreír", "te"]),
            ("Va a freírse", vec!["freír", "se"]),
            ("Va a desoírlo", vec!["desoír", "lo"]),
            ("Va a sofreírla", vec!["sofreír", "la"]),
            ("Va a reírselo", vec!["reír", "se", "lo"]),
            ("Está friéndolo", vec!["friendo", "lo"]),
        ] {
            assert_eq!(expanded(text), [words], "{text}");
        }
    }

    #[test]
    fn listed_forms() {
        for (text, words) in [
            ("Dámelo", vec!["Da", "me", "lo"]),
            ("Véase", vec!["Vea", "se"]),
            ("hazlo", vec!["haz", "lo"]),
        ] {
            assert_eq!(expanded(text), [words], "{text}");
        }
    }

    #[test]
    fn words_that_only_look_so() {
        for text in [
            "La parte fuerte de la muerte.",
            "Los gobiernos firman en firme.",
            "El título de la película.",
            "Me desperté y acerté.",
            "Carlos y Marla.",
            "El co-arte y 3-lo.",
            "Inserte la tarjeta.",
            "El injerte y el encarte.",
            "Vino el gendarme y no se alarme.",
            "Que converse con él.",
            "La esquirla entró.",
            "El contrafuerte cayó.",
            "Reconvierte y reinvierte.",
            "Subvierte el orden.",
            "Los postmodernos.",
            "El estraperlo.",
            "Duerme tranquilo con la mente despierte.",
        ] {
            assert_eq!(multiword(text), [], "{text}");
        }
    }

    #[test]
    fn tokens_that_stay_whole_after_a_word() {
        assert_eq!(multiword("Pérez et al. 2010"), []);
        assert_eq!(multiword("Pérez ET al 2010"), []);
        assert_eq!(multiword("Pérez et. al. 2010"), []);
        assert_eq!(multiword("Pérez et. al 2010"), []);
        assert_eq!(expanded("Pérez al mar"), [["a", "el"]]);
    }

    #[test]
    fn found_by_the_consumers() {
        // «se» comes first of two pronouns, and nouns of the exceptions stay whole
        for text in [
            "Apártese de ahí.",
            "La madreperla brilla.",
            "Una ensarte de perlas.",
        ] {
            assert_eq!(multiword(text), [], "{text}");
        }
        assert_eq!(expanded("Quiero dárselo."), [["dar", "se", "lo"]]);
        // A capital letter at the start of a line, as in verse, is no name after a word
        assert_eq!(
            expanded("que sea otro hombre\n  Del que ahora parece."),
            [["De", "el"]]
        );
        assert_eq!(multiword("San Clemente, anejo de Viana Del Prior."), []);
        // But a wrap at the width of the page keeps the word before it
        assert_eq!(
            multiword(
                "llegó a Madrid, Vicente\nDel Bosque, que era el\nentrenador y todos lo sabían."
            ),
            []
        );
    }

    #[test]
    fn found_by_the_qa() {
        for text in [
            "Reverte escribió.",
            "REVERTE ESCRIBIÓ",
            "Searle dijo.",
            "Malaparte dijo.",
            "El paquiderme y el adarme.",
            "Vino \"Al Gore\" ayer.",
            "Vino (Del Bosque) ayer.",
            "El diario \"Al Ahram\".",
            "Vino \"Dale Carnegie\" ayer.",
        ] {
            assert_eq!(multiword(text), [], "{text}");
        }
        assert_eq!(expanded("Dijo \"Al llegar, vio\""), [["A", "el"]]);
        assert_eq!(expanded("«Al Gore ganó»"), [["A", "el"]]);
        for (text, words) in [
            ("Cállate", vec!["Calla", "te"]),
            ("cuídate", vec!["cuida", "te"]),
            ("Notifíquese", vec!["Notifique", "se"]),
            ("sentémonos", vec!["sentemos", "nos"]),
            ("deciros", vec!["decir", "os"]),
        ] {
            assert_eq!(expanded(text), [words], "{text}");
        }
    }

    #[test]
    fn listed_tokens_stay_whole() {
        let segmenter = Segmenter::new("es").unwrap().with_tokens(["del"]).unwrap();
        assert_eq!(segmenter.segment("Vengo del mar y al mar").word_count(), 7);
    }

    #[test]
    fn surface_tokens_are_kept() {
        let segmenter = Segmenter::new("es").unwrap();
        let text = "Vengo del mar, voy al cine.";
        let doc = segmenter.segment(text);
        assert_eq!(doc.tokens(), segmenter.tokenize(text));
        assert_eq!((doc.tokens().len(), doc.word_count()), (8, 10));
        assert_eq!(doc.token_words(1), 1..3);
        assert_eq!(doc.word_token(2), 1);
        assert_eq!(doc.word_id(2), 3);
        assert_eq!(doc.sentence(0).words, 0..10);
        assert_eq!(doc.form(0), "Vengo");
        assert_eq!(doc.form(1), "de");
    }

    #[test]
    fn conllu_with_ranges() {
        let text = "Vengo del mar. Al llegar, voy.";
        let doc = spanish(text);
        let conllu = doc.to_conllu();
        assert_eq!(
            conllu,
            "# newdoc\n# newpar\n# sent_id = 1\n# text = Vengo del mar.\n\
             1\tVengo\t_\t_\t_\t_\t_\t_\t_\t_\n\
             2-3\tdel\t_\t_\t_\t_\t_\t_\t_\t_\n\
             2\tde\t_\t_\t_\t_\t_\t_\t_\t_\n\
             3\tel\t_\t_\t_\t_\t_\t_\t_\t_\n\
             4\tmar\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n\
             5\t.\t_\t_\t_\t_\t_\t_\t_\t_\n\n\
             # sent_id = 2\n# text = Al llegar, voy.\n\
             1-2\tAl\t_\t_\t_\t_\t_\t_\t_\t_\n\
             1\tA\t_\t_\t_\t_\t_\t_\t_\t_\n\
             2\tel\t_\t_\t_\t_\t_\t_\t_\t_\n\
             3\tllegar\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n\
             4\t,\t_\t_\t_\t_\t_\t_\t_\t_\n\
             5\tvoy\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n\
             6\t.\t_\t_\t_\t_\t_\t_\t_\t_\n\n"
        );
        let read = read_conllu(&conllu).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].text(), text);
        assert_eq!(read[0].word_count(), doc.word_count());
        assert_eq!(read[0].tokens(), doc.tokens());
        assert_eq!(read[0].form(1), "de");
    }

    #[test]
    fn multiword_after_a_space_or_not() {
        let conllu = spanish("Vengo del, al").to_conllu();
        assert!(
            conllu.contains("2-3\tdel\t_\t_\t_\t_\t_\t_\t_\tSpaceAfter=No\n"),
            "{conllu}"
        );
    }

    #[test]
    fn columns_are_per_word() {
        let mut doc = spanish("Vengo del mar");
        let upos: Vec<Option<&str>> = vec![Some("VERB"), Some("ADP"), Some("DET"), Some("NOUN")];
        doc.set_columns([(Column::Upos, upos)], None::<Vec<Option<u32>>>)
            .unwrap();
        assert_eq!(doc.column(Column::Upos, 2), Some("DET"));
        let wrong: Vec<Option<&str>> = vec![Some("VERB"); 3];
        assert!(
            doc.set_columns([(Column::Upos, wrong)], None::<Vec<Option<u32>>>)
                .is_err()
        );
    }

    #[test]
    fn state_keeps_the_words() {
        let doc = spanish("Vengo del mar. Quiero decírselo.");
        let state = doc.to_state();
        assert_eq!(
            Document::from_state(doc.text().to_owned(), &state).unwrap(),
            doc
        );
    }

    #[cfg(feature = "ru")]
    #[test]
    fn languages_without_multiword_tokens() {
        let doc = Segmenter::new("ru").unwrap().segment("Del al comprarlo");
        assert_eq!(doc.word_count(), doc.tokens().len());
    }
}

#[cfg(all(test, feature = "en"))]
mod english {
    use crate::Segmenter;

    /// The tokens of several words with their words
    fn multiword(text: &str) -> Vec<(String, Vec<String>)> {
        let doc = Segmenter::new("en").unwrap().segment(text);
        (0..doc.tokens().len())
            .filter(|&token| doc.token_words(token).len() > 1)
            .map(|token| {
                (
                    doc.tokens()[token].slice(doc.text()).to_owned(),
                    doc.token_words(token)
                        .map(|word| doc.form(word).to_owned())
                        .collect(),
                )
            })
            .collect()
    }

    fn expanded(text: &str) -> Vec<Vec<String>> {
        multiword(text)
            .into_iter()
            .map(|(_, words)| words)
            .collect()
    }

    #[test]
    fn contractions() {
        assert_eq!(
            expanded("I don't know, it's what we're gonna do and they can't."),
            [
                vec!["do", "n't"],
                vec!["it", "'s"],
                vec!["we", "'re"],
                vec!["gon", "na"],
                vec!["ca", "n't"],
            ]
        );
        assert_eq!(
            expanded("I’m sure you’ll see. You cannot."),
            [vec!["I", "’m"], vec!["you", "’ll"], vec!["can", "not"]]
        );
    }

    #[test]
    fn possessives() {
        assert_eq!(
            expanded("John's car and the parents' house"),
            [vec!["John", "'s"], vec!["parents", "'"]]
        );
        // A number keeps its «'s» in one word, as do a word without a clitic and a possessive pronoun
        assert!(expanded("the 80's, its tail, Hi").is_empty());
        // The apostrophe of a year opens no quotation
        assert_eq!(
            expanded("In '72 or ’73 the veterans’ attack"),
            [vec!["veterans", "’"]]
        );
    }
}
