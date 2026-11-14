//! One-byte character tables for the text mode (CP866, CP1251, plain ASCII)
//! and transliteration of the characters a table lacks: Uzbek Қ Ғ Ҳ become
//! К Г Х, the Uzbek ʻ and ʼ become ', «» become ", and in ASCII mode
//! Cyrillic is written with Uzbek Latin letters.

use crate::profile::CodeTable;

/// CP866 (DOS Cyrillic) bytes 0x80..=0xFF.
const CP866: [char; 128] = [
    'А', 'Б', 'В', 'Г', 'Д', 'Е', 'Ж', 'З', 'И', 'Й', 'К', 'Л', 'М', 'Н', 'О', 'П', // 80
    'Р', 'С', 'Т', 'У', 'Ф', 'Х', 'Ц', 'Ч', 'Ш', 'Щ', 'Ъ', 'Ы', 'Ь', 'Э', 'Ю', 'Я', // 90
    'а', 'б', 'в', 'г', 'д', 'е', 'ж', 'з', 'и', 'й', 'к', 'л', 'м', 'н', 'о', 'п', // A0
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', // B0
    '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', // C0
    '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀', // D0
    'р', 'с', 'т', 'у', 'ф', 'х', 'ц', 'ч', 'ш', 'щ', 'ъ', 'ы', 'ь', 'э', 'ю', 'я', // E0
    'Ё', 'ё', 'Є', 'є', 'Ї', 'ї', 'Ў', 'ў', '°', '∙', '·', '√', '№', '¤', '■', '\u{A0}', // F0
];

/// Marks the one unassigned byte of CP1251 (0x98).
const UNASSIGNED: char = '\u{FFFF}';

/// CP1251 (Windows Cyrillic) bytes 0x80..=0xFF.
const CP1251: [char; 128] = [
    'Ђ', 'Ѓ', '‚', 'ѓ', '„', '…', '†', '‡', '€', '‰', 'Љ', '‹', 'Њ', 'Ќ', 'Ћ', 'Џ', // 80
    'ђ', '‘', '’', '“', '”', '•', '–', '—', UNASSIGNED, '™', 'љ', '›', 'њ', 'ќ', 'ћ', 'џ', // 90
    '\u{A0}', 'Ў', 'ў', 'Ј', '¤', 'Ґ', '¦', '§', 'Ё', '©', 'Є', '«', '¬', '\u{AD}', '®', 'Ї', // A0
    '°', '±', 'І', 'і', 'ґ', 'µ', '¶', '·', 'ё', '№', 'є', '»', 'ј', 'Ѕ', 'ѕ', 'ї', // B0
    'А', 'Б', 'В', 'Г', 'Д', 'Е', 'Ж', 'З', 'И', 'Й', 'К', 'Л', 'М', 'Н', 'О', 'П', // C0
    'Р', 'С', 'Т', 'У', 'Ф', 'Х', 'Ц', 'Ч', 'Ш', 'Щ', 'Ъ', 'Ы', 'Ь', 'Э', 'Ю', 'Я', // D0
    'а', 'б', 'в', 'г', 'д', 'е', 'ж', 'з', 'и', 'й', 'к', 'л', 'м', 'н', 'о', 'п', // E0
    'р', 'с', 'т', 'у', 'ф', 'х', 'ц', 'ч', 'ш', 'щ', 'ъ', 'ы', 'ь', 'э', 'ю', 'я', // F0
];

/// The byte for `c` in `table`, if the table has it. ASCII is the same in
/// every table.
pub fn byte_for(table: CodeTable, c: char) -> Option<u8> {
    if c.is_ascii() {
        return Some(c as u8);
    }
    let high = match table {
        CodeTable::Cp866 => &CP866,
        CodeTable::Cp1251 => &CP1251,
        CodeTable::Ascii => return None,
    };
    high.iter().position(|&h| h == c && h != UNASSIGNED).map(|i| 0x80 + i as u8)
}

/// Rewrites `text` so that every character exists in `table` and prints as
/// exactly one column. Missing characters are transliterated; line breaks
/// and no-break spaces are kept for the line breaker; other control
/// characters are dropped and tabs become spaces.
pub fn transliterate(table: CodeTable, text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\n' | '\u{A0}' => out.push(c),
            '\t' => out.push(' '),
            '\u{2007}' | '\u{202F}' => out.push('\u{A0}'),
            c if c.is_control() || matches!(c, '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{FE00}'..='\u{FE0F}') => {}
            c if byte_for(table, c).is_some() => out.push(c),
            c => {
                // All-capital words keep digraphs in capitals: ШАШЛИК → SHASHLIK.
                let neighbour_upper = |j: Option<usize>| j.and_then(|j| chars.get(j)).is_some_and(|n| n.is_uppercase());
                let shout = c.is_uppercase() && (neighbour_upper(i.checked_sub(1)) || neighbour_upper(Some(i + 1)));
                let replacement = substitute(table, c);
                if shout {
                    out.extend(replacement.chars().flat_map(char::to_uppercase));
                } else {
                    out.push_str(replacement);
                }
            }
        }
    }
    out
}

/// Turns text into printer bytes for `table`, transliterating what the
/// table lacks. No-break spaces print as plain spaces.
pub fn encode(table: CodeTable, text: &str) -> Vec<u8> {
    encode_prepared(table, &transliterate(table, text))
}

/// Encodes text that already went through [`transliterate`].
pub(crate) fn encode_prepared(table: CodeTable, text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match c {
            '\u{A0}' => b' ',
            '\n' => b'\n',
            c => byte_for(table, c).unwrap_or(b'?'),
        })
        .collect()
}

/// A replacement made only of characters `table` has.
fn substitute(table: CodeTable, c: char) -> &'static str {
    let cyrillic_tables = table != CodeTable::Ascii;
    if cyrillic_tables {
        // The Uzbek letters Russian tables lack, as their nearest Russian letters.
        match c {
            'Қ' => return "К",
            'қ' => return "к",
            'Ғ' => return "Г",
            'ғ' => return "г",
            'Ҳ' => return "Х",
            'ҳ' => return "х",
            'Ў' => return "У",
            'ў' => return "у",
            'Ґ' => return "Г",
            'ґ' => return "г",
            'І' => return "I",
            'і' => return "i",
            _ => {}
        }
    }
    if let Some(latin) = cyrillic_to_latin(c) {
        return latin;
    }
    match c {
        'ʻ' | 'ʼ' | '‘' | '’' | '‛' | '′' | '`' | '´' | '‚' => "'",
        '“' | '”' | '„' | '«' | '»' | '″' | '‹' | '›' => "\"",
        '—' | '–' | '‒' | '―' | '−' | '‐' | '‑' => "-",
        '…' => "...",
        '№' => "No",
        '•' | '∙' | '●' | '■' | '▪' => "*",
        '·' => "-",
        '×' => "x",
        '÷' => "/",
        '±' => "+-",
        '°' => "o",
        '½' => "1/2",
        '¼' => "1/4",
        '¾' => "3/4",
        '©' => "(c)",
        '®' => "(R)",
        '™' => "TM",
        '€' => "EUR",
        '₽' => "RUB",
        '$' => "$",
        '¤' => "",
        '│' | '║' | '┃' => "|",
        '─' | '═' | '━' => "-",
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' => "A",
        'ç' | 'ć' | 'č' => "c",
        'Ç' | 'Ć' | 'Č' => "C",
        'ď' | 'đ' => "d",
        'Ď' | 'Đ' => "D",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' | 'ə' => "e",
        'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ė' | 'Ę' | 'Ě' | 'Ə' => "E",
        'ğ' | 'ģ' => "g",
        'Ğ' | 'Ģ' => "G",
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' | 'į' => "i",
        'Ì' | 'Í' | 'Î' | 'Ï' | 'Ī' | 'İ' | 'Į' => "I",
        'ķ' => "k",
        'Ķ' => "K",
        'ł' | 'ļ' | 'ľ' => "l",
        'Ł' | 'Ļ' | 'Ľ' => "L",
        'ñ' | 'ń' | 'ň' | 'ņ' => "n",
        'Ñ' | 'Ń' | 'Ň' | 'Ņ' => "N",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o",
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ő' => "O",
        'ř' => "r",
        'Ř' => "R",
        'ś' | 'ş' | 'š' | 'ș' => "s",
        'Ś' | 'Ş' | 'Š' | 'Ș' => "S",
        'ß' => "ss",
        'ţ' | 'ť' | 'ț' => "t",
        'Ţ' | 'Ť' | 'Ț' => "T",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => "u",
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ū' | 'Ů' | 'Ű' | 'Ų' => "U",
        'ý' | 'ÿ' => "y",
        'Ý' | 'Ÿ' => "Y",
        'ź' | 'ż' | 'ž' => "z",
        'Ź' | 'Ż' | 'Ž' => "Z",
        'æ' => "ae",
        'Æ' => "AE",
        'œ' => "oe",
        'Œ' => "OE",
        _ => "?",
    }
}

/// Cyrillic in Uzbek Latin spelling (only reached for tables without
/// Cyrillic, or for letters a Cyrillic table lacks).
fn cyrillic_to_latin(c: char) -> Option<&'static str> {
    Some(match c {
        'А' => "A",
        'а' => "a",
        'Б' => "B",
        'б' => "b",
        'В' => "V",
        'в' => "v",
        'Г' => "G",
        'г' => "g",
        'Д' => "D",
        'д' => "d",
        'Е' => "E",
        'е' => "e",
        'Ё' => "Yo",
        'ё' => "yo",
        'Ж' => "J",
        'ж' => "j",
        'З' => "Z",
        'з' => "z",
        'И' => "I",
        'и' => "i",
        'Й' => "Y",
        'й' => "y",
        'К' => "K",
        'к' => "k",
        'Л' => "L",
        'л' => "l",
        'М' => "M",
        'м' => "m",
        'Н' => "N",
        'н' => "n",
        'О' => "O",
        'о' => "o",
        'П' => "P",
        'п' => "p",
        'Р' => "R",
        'р' => "r",
        'С' => "S",
        'с' => "s",
        'Т' => "T",
        'т' => "t",
        'У' => "U",
        'у' => "u",
        'Ф' => "F",
        'ф' => "f",
        'Х' => "X",
        'х' => "x",
        'Ц' => "Ts",
        'ц' => "ts",
        'Ч' => "Ch",
        'ч' => "ch",
        'Ш' => "Sh",
        'ш' => "sh",
        'Щ' => "Sh",
        'щ' => "sh",
        'Ъ' | 'ъ' => "'",
        'Ы' => "I",
        'ы' => "i",
        'Ь' | 'ь' => "",
        'Э' => "E",
        'э' => "e",
        'Ю' => "Yu",
        'ю' => "yu",
        'Я' => "Ya",
        'я' => "ya",
        'Ў' => "O'",
        'ў' => "o'",
        'Қ' => "Q",
        'қ' => "q",
        'Ғ' => "G'",
        'ғ' => "g'",
        'Ҳ' => "H",
        'ҳ' => "h",
        'Є' => "Ye",
        'є' => "ye",
        'І' => "I",
        'і' => "i",
        'Ї' => "Yi",
        'ї' => "yi",
        'Ґ' => "G",
        'ґ' => "g",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cp866_known_bytes() {
        assert_eq!(encode(CodeTable::Cp866, "Привет"), vec![0x8F, 0xE0, 0xA8, 0xA2, 0xA5, 0xE2]);
        assert_eq!(encode(CodeTable::Cp866, "АЯаяпрЁёЎў№"), vec![0x80, 0x9F, 0xA0, 0xEF, 0xAF, 0xE0, 0xF0, 0xF1, 0xF6, 0xF7, 0xFC]);
        assert_eq!(encode(CodeTable::Cp866, "─═█"), vec![0xC4, 0xCD, 0xDB]);
    }

    #[test]
    fn cp1251_known_bytes() {
        assert_eq!(encode(CodeTable::Cp1251, "Привет"), vec![0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2]);
        assert_eq!(encode(CodeTable::Cp1251, "АЯаяЁёЎў№«»—"), vec![0xC0, 0xDF, 0xE0, 0xFF, 0xA8, 0xB8, 0xA1, 0xA2, 0xB9, 0xAB, 0xBB, 0x97]);
        // The unassigned byte is never produced.
        assert_eq!(byte_for(CodeTable::Cp1251, UNASSIGNED), None);
    }

    #[test]
    fn tables_are_one_to_one() {
        for table in [&CP866, &CP1251] {
            for (i, a) in table.iter().enumerate() {
                for b in &table[i + 1..] {
                    assert!(a != b || *a == UNASSIGNED, "{a} appears twice");
                }
            }
        }
    }

    #[test]
    fn uzbek_letters_fall_back() {
        assert_eq!(transliterate(CodeTable::Cp866, "Қовурилган гўшт, ҳалол"), "Ковурилган гўшт, халол");
        assert_eq!(transliterate(CodeTable::Cp866, "Ғ ғ Ҳ"), "Г г Х");
        assert_eq!(transliterate(CodeTable::Cp1251, "Oʻzbekcha gʼ «Lavash» №5"), "O'zbekcha g' «Lavash» №5");
        assert_eq!(transliterate(CodeTable::Cp866, "«Lavash» — 5…"), "\"Lavash\" - 5...");
        assert_eq!(transliterate(CodeTable::Cp866, "‘’"), "''");
    }

    #[test]
    fn ascii_writes_uzbek_latin() {
        assert_eq!(transliterate(CodeTable::Ascii, "Спасибо за покупку!"), "Spasibo za pokupku!");
        assert_eq!(transliterate(CodeTable::Ascii, "Қовурилган гўшт, ҳалол"), "Qovurilgan go'sht, halol");
        assert_eq!(transliterate(CodeTable::Ascii, "Шашлик ШАШЛИК Щи"), "Shashlik SHASHLIK Shi");
        assert_eq!(transliterate(CodeTable::Ascii, "№ 42 — Oʻzbekcha"), "No 42 - O'zbekcha");
        assert_eq!(transliterate(CodeTable::Ascii, "Ёлка, объём"), "Yolka, ob'yom");
        assert!(encode(CodeTable::Ascii, "Привет, мир").iter().all(u8::is_ascii));
    }

    #[test]
    fn spaces_and_controls() {
        assert_eq!(transliterate(CodeTable::Cp866, "125\u{A0}000\u{202F}x\ty\u{7}"), "125\u{A0}000\u{A0}x y");
        assert_eq!(encode(CodeTable::Cp866, "1\u{A0}000"), b"1 000".to_vec());
        assert_eq!(encode(CodeTable::Cp866, "日本"), b"??".to_vec());
    }
}
