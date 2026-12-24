//! The text encodings dictionaries are written in (`SET` in the `.aff`
//! file). Most are UTF-8 today; older ones use one byte a letter.

const ISO8859_2: &str = "\
     \u{a0}Ą˘Ł¤ĽŚ§¨ŠŞŤŹ\u{ad}ŽŻ°ą˛ł´ľśˇ¸šşťź˝žż\
     ŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢß\
     ŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙";
const ISO8859_5: &str = "\
     \u{a0}ЁЂЃЄЅІЇЈЉЊЋЌ\u{ad}ЎЏАБВГДЕЖЗИЙКЛМНОП\
     РСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмноп\
     рстуфхцчшщъыьэюя№ёђѓєѕіїјљњћќ§ўџ";
const ISO8859_15: &str = "\
     \u{a0}¡¢£€¥Š§š©ª«¬\u{ad}®¯°±²³Žµ¶·ž¹º»ŒœŸ¿\
     ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖ×ØÙÚÛÜÝÞß\
     àáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿ";
const KOI8_R: &str = "\
     ─│┌┐└┘├┤┬┴┼▀▄█▌▐░▒▓⌠■∙√≈≤≥\u{a0}⌡°²·÷\
     ═║╒ё╓╔╕╖╗╘╙╚╛╜╝╞╟╠╡Ё╢╣╤╥╦╧╨╩╪╫╬©\
     юабцдефгхийклмнопярстужвьызшэщчъ\
     ЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ";
const KOI8_U: &str = "\
     ─│┌┐└┘├┤┬┴┼▀▄█▌▐░▒▓⌠■∙√≈≤≥\u{a0}⌡°²·÷\
     ═║╒ёє╔ії╗╘╙╚╛ґ╝╞╟╠╡ЁЄ╣ІЇ╦╧╨╩╪Ґ╬©\
     юабцдефгхийклмнопярстужвьызшэщчъ\
     ЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ";
const CP1251: &str = "\
     ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—\u{fffd}™љ›њќћџ\
     \u{a0}ЎўЈ¤Ґ¦§Ё©Є«¬\u{ad}®Ї°±Ііґµ¶·ё№є»јЅѕї\
     АБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ\
     абвгдежзийклмнопрстуфхцчшщъыьэюя";
const CP1252: &str = "\
     €\u{fffd}‚ƒ„…†‡ˆ‰Š‹Œ\u{fffd}Ž\u{fffd}\u{fffd}‘’“”•–—˜™š›œ\u{fffd}žŸ\
     \u{a0}¡¢£¤¥¦§¨©ª«¬\u{ad}®¯°±²³´µ¶·¸¹º»¼½¾¿\
     ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖ×ØÙÚÛÜÝÞß\
     àáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿ";

/// The upper letters of a one-byte encoding; the lower half is ASCII in all.
/// `None` for an encoding that is not known here.
fn upper_half(name: &str) -> Option<&'static str> {
    let name: String = name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase();
    Some(match name.as_str() {
        // Its upper half is the start of Unicode itself.
        "ISO88591" => "",
        "ISO88592" => ISO8859_2,
        "ISO88595" => ISO8859_5,
        "ISO885915" => ISO8859_15,
        "KOI8R" => KOI8_R,
        "KOI8U" => KOI8_U,
        "MICROSOFTCP1251" | "CP1251" | "WINDOWS1251" => CP1251,
        "MICROSOFTCP1252" | "CP1252" | "WINDOWS1252" => CP1252,
        _ => return None,
    })
}

/// The `SET` of an `.aff` file. Without one Hunspell takes ISO8859-1.
pub(crate) fn declared(aff: &[u8]) -> String {
    let aff = aff.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(aff);
    let set = aff.split(|byte| *byte == b'\n').find_map(|line| line.strip_prefix(b"SET").filter(|rest| rest.starts_with(b" ") || rest.starts_with(b"\t")));
    set.map_or_else(|| "ISO8859-1".to_owned(), |rest| String::from_utf8_lossy(rest).trim().to_owned())
}

pub(crate) fn is_utf8(name: &str) -> bool {
    name.eq_ignore_ascii_case("UTF-8") || name.eq_ignore_ascii_case("UTF8")
}

/// Whether files in this encoding can be read.
pub(crate) fn is_known(name: &str) -> bool {
    is_utf8(name) || upper_half(name).is_some()
}

/// The text of a file in this encoding.
pub(crate) fn decode(bytes: Vec<u8>, name: &str) -> Result<String, String> {
    if is_utf8(name) {
        // A few dictionaries have a stray byte in a comment or one word;
        // that word is then never matched, which is no reason to go without.
        return Ok(String::from_utf8(bytes).unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()));
    }
    let upper = upper_half(name).ok_or_else(|| format!("Its text encoding, {name}, is not supported."))?;
    let upper: Vec<char> = upper.chars().collect();
    let first = 256 - upper.len();
    Ok(bytes.into_iter().map(|byte| usize::from(byte).checked_sub(first).map_or(char::from(byte), |at| upper[at])).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8], name: &str) -> String {
        decode(bytes.to_vec(), name).expect(name)
    }

    #[test]
    fn every_table_ends_at_the_last_byte() {
        for (name, length) in [("ISO8859-2", 96), ("ISO8859-5", 96), ("ISO8859-15", 96), ("KOI8-R", 128), ("KOI8-U", 128), ("microsoft-cp1251", 128), ("cp1252", 128)] {
            assert_eq!(upper_half(name).map(|table| table.chars().count()), Some(length), "{name}");
        }
    }

    #[test]
    fn one_byte_encodings_are_read() {
        assert_eq!(read(b"citt\xE0", "ISO8859-1"), "città");
        assert_eq!(read(b"\xA4 c\xBDur", "ISO8859-15"), "€ cœur");
        assert_eq!(read(b"\xA3\xF3d\xBC", "ISO8859-2"), "Łódź");
        assert_eq!(read(b"\xDF\xE0\xD8\xD2\xD5\xE2 \xF1", "ISO8859-5"), "привет ё");
        assert_eq!(read(b"\xD0\xD2\xC9\xD7\xC5\xD4 \xA3", "KOI8-R"), "привет ё");
        assert_eq!(read(b"\xA7\xB7\xAD", "KOI8-U"), "їЇґ");
        assert_eq!(read(b"\xEF\xF0\xE8\xE2\xE5\xF2 \xB8", "microsoft-cp1251"), "привет ё");
        assert_eq!(read(b"it\x92s", "windows-1252"), "it\u{2019}s");
    }

    #[test]
    fn the_declaration_is_found() {
        assert_eq!(declared(b"# SET no\r\nSET UTF-8\r\nTRY abc"), "UTF-8");
        assert_eq!(declared(b"\xEF\xBB\xBFSET\tKOI8-R\n"), "KOI8-R");
        assert_eq!(declared(b"SETTING x\nTRY abc\n"), "ISO8859-1");
        assert!(is_known("utf-8") && is_known("ISO8859-1") && !is_known("ISCII-DEVANAGARI"));
        assert!(decode(vec![1], "TIS620-2533").unwrap_err().contains("TIS620-2533"));
    }
}
