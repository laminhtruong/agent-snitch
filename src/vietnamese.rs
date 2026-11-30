//! Vietnamese text to phonemes for the Piper Vietnamese voices.
//!
//! Those voices were trained on espeak-ng's "vi" phonemes, and sherpa-onnx 2 no longer
//! runs espeak-ng, so the voice has to be handed phonemes. Vietnamese spelling is regular
//! enough for a table: onset + rhyme + tone, with the rhymes taken from espeak-ng's own
//! output (`vietnamese/tables.rs`). Words that are not Vietnamese are respelled the way
//! Vietnamese speakers say them, or spelled out, so the voice only ever hears sounds it
//! was trained on.

mod tables;

use tables::{RHYMES, UNSTRESSED};

/// Phonemes of `text`, one string per phrase, in piper-phonemize's layout: words
/// separated by spaces, the punctuation that ends the phrase kept. Phrases end at
/// sentence ends and at commas, so the voice can pause at both.
pub fn phonemize(text: &str) -> Vec<String> {
    let mut sentences: Vec<String> = Vec::new();
    let mut sentence = String::new();
    let mut word = String::new();
    let chars: Vec<char> = text.chars().collect();
    let flush_word = |word: &mut String, sentence: &mut String| {
        if word.is_empty() {
            return;
        }
        let phonemes = word_phonemes(word);
        word.clear();
        if phonemes.is_empty() {
            return;
        }
        if !sentence.is_empty() && !sentence.ends_with(' ') {
            sentence.push(' ');
        }
        sentence.push_str(&phonemes);
    };
    for (index, &c) in chars.iter().enumerate() {
        if c.is_alphanumeric() || is_combining(c) {
            word.push(c);
            continue;
        }
        // A dot inside a word (3.5, a.b) is not the end of a sentence.
        let inside = index > 0
            && chars[index - 1].is_alphanumeric()
            && chars.get(index + 1).is_some_and(|n| n.is_alphanumeric());
        flush_word(&mut word, &mut sentence);
        let mark = match c {
            '.' | '…' if !inside => Some('.'),
            '!' | '?' => Some(c),
            ',' | ';' | ':' => Some(c),
            _ => None,
        };
        let Some(mark) = mark else { continue };
        let trimmed = sentence.trim_end().len();
        sentence.truncate(trimmed);
        if sentence.is_empty() {
            // No doubled punctuation ("!!", "?!"); a sentence end wins over a comma.
            if let Some(last) = sentences.last_mut()
                && matches!(mark, '.' | '!' | '?')
                && last.ends_with([',', ';', ':'])
            {
                last.pop();
                last.push(mark);
            }
            continue;
        }
        sentence.push(mark);
        sentences.push(std::mem::take(&mut sentence));
    }
    flush_word(&mut word, &mut sentence);
    let rest = sentence.trim_end();
    if !rest.is_empty() {
        sentences.push(rest.to_owned());
    }
    sentences
}

fn is_combining(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

/// One word: Vietnamese syllable, respelled foreign word, number, or spelled out.
fn word_phonemes(word: &str) -> String {
    let mut parts = Vec::new();
    for piece in pieces(word) {
        let lower = piece.to_lowercase();
        if let Some(phonemes) = syllable(&lower) {
            parts.push(phonemes);
        } else if let Some(phonemes) = respelled(&lower) {
            parts.push(phonemes);
        } else if lower.chars().all(|c| c.is_ascii_digit()) {
            parts.push(number(&lower));
        } else if let Some(phonemes) = syllables_run(&lower) {
            parts.push(phonemes);
        } else {
            parts.push(spell(&lower));
        }
    }
    parts.join(" ")
}

/// Split `useAuthStore2` into `use`, `Auth`, `Store`, `2`.
fn pieces(word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut previous: Option<char> = None;
    for c in word.chars() {
        let split = match previous {
            None => true,
            Some(p) => {
                p.is_ascii_digit() != c.is_ascii_digit()
                    || (p.is_lowercase() && c.is_uppercase() && c.is_ascii())
            }
        };
        if split && !is_combining(c) {
            out.push(String::new());
        }
        out.last_mut().unwrap().push(c);
        previous = Some(c);
    }
    out
}

const BASES: &str = "aăâeêioôơuưy";
const TONED: [&str; 5] = [
    "àằầèềìòồờùừỳ",
    "áắấéếíóốớúứý",
    "ảẳẩẻểỉỏổởủửỷ",
    "ãẵẫẽễĩõỗỡũữỹ",
    "ạặậẹệịọộợụựỵ",
];

/// The word without its tone mark, and the tone: 0 ngang, 1 huyền, 2 sắc, 3 hỏi,
/// 4 ngã, 5 nặng. Takes precomposed or decomposed text, already lowercase.
fn split_tone(word: &str) -> Option<(String, usize)> {
    let mut base = String::new();
    let mut tone = 0;
    for c in word.chars() {
        if let Some(t) = TONED.iter().position(|set| set.contains(c)) {
            let index = TONED[t].chars().position(|x| x == c)?;
            base.push(BASES.chars().nth(index)?);
            tone = t + 1;
            continue;
        }
        let combined_tone = match c {
            '\u{300}' => Some(1),
            '\u{301}' => Some(2),
            '\u{309}' => Some(3),
            '\u{303}' => Some(4),
            '\u{323}' => Some(5),
            _ => None,
        };
        if let Some(t) = combined_tone {
            tone = t;
            continue;
        }
        let modified = match (base.chars().last(), c) {
            (Some('a'), '\u{306}') => Some('ă'),
            (Some('a'), '\u{302}') => Some('â'),
            (Some('e'), '\u{302}') => Some('ê'),
            (Some('o'), '\u{302}') => Some('ô'),
            (Some('o'), '\u{31b}') => Some('ơ'),
            (Some('u'), '\u{31b}') => Some('ư'),
            _ => None,
        };
        if let Some(m) = modified {
            base.pop();
            base.push(m);
            continue;
        }
        if is_combining(c) {
            return None;
        }
        base.push(c);
    }
    Some((base, tone))
}

const ONSETS: [(&str, &str); 27] = [
    ("ngh", "ŋ"),
    ("ng", "ŋ"),
    ("nh", "ɲ"),
    ("ch", "tʃ"),
    ("gh", "ɣ"),
    ("gi", "z"),
    ("kh", "x"),
    ("ph", "f"),
    ("qu", "kw"),
    ("th", "t"),
    ("tr", "tʃ"),
    ("b", "b"),
    ("c", "k"),
    ("d", "z"),
    ("đ", "ɗ"),
    ("g", "ɣ"),
    ("h", "h"),
    ("k", "k"),
    ("l", "l"),
    ("m", "m"),
    ("n", "n"),
    ("p", "p"),
    ("r", "z"),
    ("s", "s"),
    ("t", "t̪"),
    ("v", "v"),
    ("x", "s"),
];

/// One Vietnamese syllable (lowercase), or `None` when it is not one.
fn syllable(word: &str) -> Option<String> {
    let (base, tone) = split_tone(word)?;
    let (onset, rest) = ONSETS
        .iter()
        .find_map(|(spelling, ipa)| base.strip_prefix(spelling).map(|rest| (*ipa, rest)))
        .unwrap_or(("", base.as_str()));
    let has_vowel = |s: &str| s.chars().any(|c| BASES.contains(c));
    let (onset, rhyme) = match onset {
        // gì, gìn: the i is both the onset's and the rhyme's. giết, giếng: gi + iê…
        // (elsewhere giê… is gi + ê…, as espeak-ng reads it).
        "z" if base.starts_with("gi")
            && (!has_vowel(rest) || rest.starts_with("êt") || rest == "êng") =>
        {
            (onset, format!("i{rest}"))
        }
        // quốc: c + uôc.
        "kw" if rest.starts_with('ô') => ("k", format!("u{rest}")),
        // yêu, quyền: the y is the i of iê.
        _ if rest.starts_with("yê") => (onset, format!("i{}", &rest[1..])),
        _ => (onset, rest.to_owned()),
    };
    let index = RHYMES
        .binary_search_by(|(r, _)| (*r).cmp(rhyme.as_str()))
        .ok()?;
    let tones = &RHYMES[index].1;
    // Stop endings only take sắc or nặng; read a borrowed "tet" as "tét".
    let phonemes = match tones[tone] {
        "" => tones[2],
        found => found,
    };
    let stressed = !UNSTRESSED
        .iter()
        .any(|w| split_tone(w).is_some_and(|(b, t)| b == base && t == tone));
    let phonemes = if stressed {
        phonemes.to_owned()
    } else {
        phonemes.replace('ˈ', "ˌ")
    };
    Some(format!("{onset}{phonemes}"))
}

/// A run of Vietnamese syllables written together, like "tacke" from a file name.
fn syllables_run(word: &str) -> Option<String> {
    let chars: Vec<char> = word.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = (start + 1..=chars.len().min(start + 7))
            .rev()
            .find(|&end| syllable(&chars[start..end].iter().collect::<String>()).is_some())?;
        out.push(syllable(&chars[start..end].iter().collect::<String>())?);
        start = end;
    }
    // Two or more pieces, each a real syllable; a lone failure is spelled instead.
    (out.len() > 1 && chars.len() >= 5).then(|| out.join(" "))
}

fn say(respelling: &str) -> String {
    respelling
        .split_whitespace()
        .filter_map(syllable)
        .collect::<Vec<_>>()
        .join(" ")
}

fn respelled(word: &str) -> Option<String> {
    RESPELL
        .iter()
        .find(|(w, _)| *w == word)
        .map(|(_, respelling)| say(respelling))
}

fn number(digits: &str) -> String {
    match digits.parse::<u32>() {
        Ok(n) if n < 1000 && !(digits.starts_with('0') && digits.len() > 1) => {
            say(&crate::commentary::spoken_number(n, "vi"))
        }
        _ => digits
            .chars()
            .map(|d| {
                say(&crate::commentary::spoken_number(
                    d.to_digit(10).unwrap_or(0),
                    "vi",
                ))
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn spell(word: &str) -> String {
    word.chars()
        .filter_map(|c| {
            let name = LETTERS.iter().find(|(l, _)| *l == c).map(|(_, n)| say(n));
            name.or_else(|| syllable(&c.to_string()))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Letter names, the Vietnamese way.
const LETTERS: [(char, &str); 27] = [
    ('a', "a"),
    ('b', "bê"),
    ('c', "xê"),
    ('d', "đê"),
    ('đ', "đê"),
    ('e', "e"),
    ('f', "ép"),
    ('g', "giê"),
    ('h', "hát"),
    ('i', "i"),
    ('j', "gi"),
    ('k', "ca"),
    ('l', "e lờ"),
    ('m', "em mờ"),
    ('n', "en nờ"),
    ('o', "o"),
    ('p', "pê"),
    ('q', "cu"),
    ('r', "e rờ"),
    ('s', "ét"),
    ('t', "tê"),
    ('u', "u"),
    ('v', "vê"),
    ('w', "vê kép"),
    ('x', "ích"),
    ('y', "i"),
    ('z', "dét"),
];

/// Foreign words that turn up in reports (names, file names, tools), as Vietnamese
/// developers say them.
const RESPELL: &[(&str, &str)] = &[
    ("claude", "cờ lốt"),
    ("code", "cốt"),
    ("codex", "cô đéc"),
    ("gemini", "giem mi nai"),
    ("cursor", "cơ sơ"),
    ("agent", "ây giần"),
    ("agents", "ây giần"),
    ("gecko", "ghét cô"),
    ("snitch", "sờ nít"),
    ("main", "mên"),
    ("config", "con phích"),
    ("readme", "rít mi"),
    ("index", "in đéc"),
    ("test", "tét"),
    ("tests", "tét"),
    ("app", "áp"),
    ("api", "ây pi ai"),
    ("lib", "líp"),
    ("json", "giây sơn"),
    ("toml", "tom"),
    ("yaml", "giam mồ"),
    ("html", "hát tê em eo"),
    ("css", "xê ét ét"),
    ("py", "pai"),
    ("go", "gâu"),
    ("rust", "rớt"),
    ("python", "pai thon"),
    ("java", "gia va"),
    ("script", "sờ cờ ríp"),
    ("build", "biu"),
    ("cargo", "ca gô"),
    ("lock", "lóc"),
    ("file", "phai"),
    ("files", "phai"),
    ("folder", "phôn đơ"),
    ("server", "sơ vơ"),
    ("client", "cờ lai en"),
    ("user", "diu dơ"),
    ("users", "diu dơ"),
    ("auth", "o"),
    ("login", "lóc ghin"),
    ("model", "mô đồ"),
    ("models", "mô đồ"),
    ("data", "đây ta"),
    ("view", "viu"),
    ("page", "pếch"),
    ("home", "hôm"),
    ("style", "sờ tai"),
    ("styles", "sờ tai"),
    ("setup", "sét ắp"),
    ("setting", "sét tinh"),
    ("settings", "sét tinh"),
    ("voice", "voi"),
    ("overlay", "âu vơ lây"),
    ("locale", "lô can"),
    ("character", "ca rắc tơ"),
    ("commentary", "com men tơ ri"),
    ("announcer", "ơ nao xơ"),
    ("transcript", "tran sờ cờ ríp"),
    ("session", "sét sần"),
    ("sessions", "sét sần"),
    ("watcher", "quát chơ"),
    ("animator", "a ni mây tơ"),
    ("window", "uyn đâu"),
    ("windows", "uyn đâu"),
    ("git", "ghít"),
    ("github", "ghít háp"),
    ("docker", "đóc cơ"),
    ("node", "nốt"),
    ("npm", "en pi em"),
    ("package", "pác kịt"),
    ("license", "lai sần"),
    ("changelog", "chên lóc"),
    ("makefile", "mếch phai"),
    ("mod", "mót"),
    ("util", "iu tiu"),
    ("utils", "iu tiu"),
    ("helper", "hen pơ"),
    ("helpers", "hen pơ"),
    ("type", "tai"),
    ("types", "tai"),
    ("schema", "sờ ki ma"),
    ("route", "rao"),
    ("routes", "rao"),
    ("router", "rao tơ"),
    ("hook", "húc"),
    ("hooks", "húc"),
    ("store", "sờ to"),
    ("state", "sờ tết"),
    ("game", "ghêm"),
    ("level", "le vồ"),
    ("scene", "xin"),
    ("player", "pờ lây ơ"),
    ("engine", "en ghin"),
    ("shader", "sê đơ"),
    ("texture", "tét chơ"),
    ("sprite", "sờ pờ rai"),
    ("asset", "át sét"),
    ("assets", "át sét"),
    ("dist", "đít"),
    ("public", "páp lích"),
    ("static", "sờ ta tích"),
    ("image", "im mịt"),
    ("icon", "ai côn"),
    ("logo", "lô gô"),
    ("font", "phông"),
    ("button", "bát tần"),
    ("modal", "mô đồ"),
    ("form", "phom"),
    ("input", "in pút"),
    ("output", "ao pút"),
    ("error", "e rơ"),
    ("errors", "e rơ"),
    ("log", "lóc"),
    ("logs", "lóc"),
    ("debug", "đi bấc"),
    ("release", "ri lít"),
    ("version", "vơ sần"),
    ("update", "ắp đết"),
    ("fix", "phích"),
    ("feature", "phi chơ"),
    ("branch", "bờ ran"),
    ("commit", "com mít"),
    ("merge", "mơ"),
    ("push", "pút"),
    ("pull", "pun"),
    ("request", "ri quét"),
    ("review", "ri viu"),
    ("issue", "ít siu"),
    ("bug", "bắc"),
    ("prompt", "pờ rom"),
    ("chrome", "cờ rôm"),
    ("browser", "bờ rao dơ"),
    ("web", "quép"),
    ("website", "quép sai"),
    ("http", "hát tê tê pê"),
    ("https", "hát tê tê pê ét"),
    ("url", "iu a eo"),
    ("ui", "iu ai"),
    ("cli", "xi eo ai"),
    ("tool", "tun"),
    ("tools", "tun"),
    ("shell", "seo"),
    ("bash", "bát"),
    ("powershell", "pao ơ seo"),
    ("terminal", "tơ mi nồ"),
    ("command", "com men"),
    ("run", "rân"),
    ("start", "sờ tát"),
    ("stop", "sờ tốp"),
    ("deploy", "đi pờ lôi"),
    ("database", "đây ta bết"),
    ("sql", "ét kiu eo"),
    ("query", "quy ri"),
    ("cache", "két"),
    ("token", "tô cần"),
    ("tokens", "tô cần"),
    ("key", "ki"),
    ("keys", "ki"),
    ("env", "en vi"),
    ("xml", "ích em eo"),
    ("csv", "xê ét vê"),
    ("txt", "tê ích tê"),
    ("pdf", "pê đê ép"),
    ("png", "pi en gi"),
    ("jpg", "giây pi gi"),
    ("svg", "ét vê giê"),
    ("gif", "ghíp"),
    ("wav", "quáp"),
    ("onnx", "ô en en ích"),
    ("sherpa", "sẹc pa"),
    ("piper", "pai pơ"),
    ("supertonic", "su pơ tô ních"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_espeak_ng() {
        // Expected strings are espeak-ng 1.52's own output for the "vi" voice.
        let cases = [
            ("xin chào", "sˈin tʃˈaː2w"),
            ("ma mà má mả mã mạ", "mˈaː mˌaː2 mˈaːɜ mˈaː4 mˈaː5 mˈaː6"),
            ("nghiêng ngả", "ŋˈiɛŋ ŋˈaː4"),
            ("chuyện khuya", "tʃwˈiɛ6n xwˈiə"),
            ("quốc gia giữ gìn", "kˈuəɜc zˈaː zˈy5 zˈi2n"),
            ("trường hợp người ta", "tʃˈyə2ŋ hˈəː6p ŋˈyə2j t̪ˈaː"),
            ("khỏe khoẻ hoà hòa", "xwˈɛ4 xwˈɛ4 hwˈaː2 hwˈaː2"),
            ("qua quả quý", "kwˈaː kwˈaː4 kwˈiɜ"),
            ("thì là mà", "tˌi2 lˌaː2 mˌaː2"),
            ("được rồi", "ɗˌyə6c zˈo2j"),
            ("phở bò", "fˈəː4 bˈɔ2"),
            ("giết yêu", "zˈiɛɜt̪ ˈiɛw"),
            ("xin quyền", "sˈin kwˈiɛ2n"),
        ];
        for (text, want) in cases {
            assert_eq!(phonemize(text), [want], "{text}");
        }
    }

    #[test]
    fn decomposed_text_reads_the_same() {
        let decomposed = "Ta\u{306}\u{301}c Ke\u{300}";
        assert_eq!(phonemize(decomposed), phonemize("Tắc Kè"));
    }

    #[test]
    fn sentences_and_clauses_follow_piper() {
        assert_eq!(
            phonemize("Sếp ơi! Tay áo đã xắn, để xem sao!"),
            ["sˈeɜp ˈəːj!", "t̪ˈaj ˈaːɜw ɗˌaː5 sˈaɜn,", "ɗˌe4 sˈɛm sˈaːw!"]
        );
        assert_eq!(phonemize("Xong rồi, ."), ["sˈɔŋ zˈo2j."]);
        assert_eq!(phonemize("Xong rồi"), ["sˈɔŋ zˈo2j"]);
        assert!(phonemize("  ?! ").is_empty());
    }

    #[test]
    fn foreign_words_become_vietnamese_sounds() {
        assert_eq!(phonemize("Claude"), phonemize("cờ lốt"));
        assert_eq!(phonemize("main chấm rs"), phonemize("mên chấm e rờ ét"));
        assert_eq!(phonemize("useAuth"), phonemize("u ét e o"));
        assert_eq!(phonemize("level 12"), phonemize("le vồ mười hai"));
        let letters = LETTERS.iter().map(|(_, name)| ("", *name));
        for (word, respelling) in RESPELL.iter().copied().chain(letters) {
            for part in respelling.split_whitespace() {
                assert!(syllable(part).is_some(), "{word}: {part}");
            }
        }
    }

    #[test]
    fn every_rhyme_is_reachable() {
        for (rhyme, tones) in RHYMES {
            assert!(tones.iter().any(|t| !t.is_empty()), "{rhyme}");
        }
        assert!(RHYMES.windows(2).all(|w| w[0].0 < w[1].0), "sorted");
    }
}
