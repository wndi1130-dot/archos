//! 파이썬 `str`·`unicodedata`와 같은 결과를 내는 글 다루기 함수.
//!
//! 줄 키(`line_key`) 같은 데이터 계약이 정규화·대소문자 접기 결과의 해시에 기대므로,
//! 러스트 표준 라이브러리나 툴체인의 유니코드 판을 따라가지 않고 파이썬 3.13의
//! `unicodedata`와 같은 유니코드 15.1.0 표를 고정해 쓴다.
//!
//! * 공백·10진 숫자·대소문자 접기·대문자: `tables.rs`(도구 `ucd_gen`이 UCD 15.1.0에서 만듦).
//! * 정규화(NFC·NFKC): `unicode-normalization` 0.1.23(유니코드 15.1.0)에 판을 못 박음.
//!
//! 실제 파이썬과 같은지는 동등성 틀(`parity text`)이 모든 코드 포인트와 무작위 글로 확인한다.

// 만들어진 표는 도구가 쓴 그대로 둔다(다시 만들었을 때 바이트가 같아야 한다).
#[rustfmt::skip]
mod tables;

pub use tables::UNICODE_VERSION;
use unicode_normalization::UnicodeNormalization;

/// 파이썬 `str.isspace()`가 그 글자 하나에 참인가.
///
/// 러스트 `char::is_whitespace`와 다르다: 파이썬은 `\x1c`~`\x1f`도 공백으로 본다.
#[must_use]
pub fn is_space(c: char) -> bool {
    tables::WHITESPACE.binary_search(&u32::from(c)).is_ok()
}

/// 파이썬 `str.strip()`(인자 없음).
#[must_use]
pub fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// 파이썬 `str.split()`(인자 없음): 공백 덩어리로 나누고 빈 조각은 내지 않는다.
pub fn split(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_space).filter(|piece| !piece.is_empty())
}

/// 파이썬 `''.join(text.split())`: 공백을 모두 지운다.
#[must_use]
pub fn remove_spaces(text: &str) -> String {
    text.chars().filter(|c| !is_space(*c)).collect()
}

/// 파이썬 `' '.join(text.split())`: 공백 덩어리를 빈칸 하나로 줄이고 앞뒤 공백을 지운다.
#[must_use]
pub fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for piece in split(text) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(piece);
    }
    out
}

/// 파이썬 `Py_UNICODE_TODECIMAL`: 10진 숫자 글자의 값(0~9). 숫자가 아니면 `None`.
#[must_use]
pub fn decimal_digit(c: char) -> Option<u8> {
    let code = u32::from(c);
    let index = match tables::DECIMAL_ZERO.binary_search(&code) {
        Ok(index) => index,
        Err(0) => return None,
        Err(index) => index - 1,
    };
    let offset = code - tables::DECIMAL_ZERO[index];
    u8::try_from(offset).ok().filter(|value| *value <= 9)
}

fn mapped(table: &'static [(u32, [u32; 3])], c: char, out: &mut String) {
    match table.binary_search_by_key(&u32::from(c), |entry| entry.0) {
        Ok(index) => {
            for code in table[index].1 {
                // 표의 빈 자리(0)와, 있을 수 없지만 글자가 아닌 값은 건너뛴다.
                if code != 0
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                }
            }
        }
        Err(_) => out.push(c),
    }
}

/// 파이썬 `str.casefold()`.
#[must_use]
pub fn casefold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        mapped(tables::CASEFOLD, c, &mut out);
    }
    out
}

/// 파이썬 `str.upper()`.
#[must_use]
pub fn upper(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        mapped(tables::UPPER, c, &mut out);
    }
    out
}

/// 파이썬 `unicodedata.normalize('NFC', text)`.
#[must_use]
pub fn nfc(text: &str) -> String {
    text.nfc().collect()
}

/// 파이썬 `unicodedata.normalize('NFKC', text)`.
#[must_use]
pub fn nfkc(text: &str) -> String {
    text.nfkc().collect()
}

/// 파이썬 `len(text)`: 코드 포인트 수.
#[must_use]
pub fn char_len(text: &str) -> usize {
    text.chars().count()
}

/// 파이썬 `text[:count]`: 앞에서 코드 포인트 `count`개.
#[must_use]
pub fn char_prefix(text: &str, count: usize) -> &str {
    match text.char_indices().nth(count) {
        Some((index, _)) => &text[..index],
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_set_matches_python_isspace() {
        // 파이썬 3.13: [c for c in range(0x110000) if chr(c).isspace()]
        let expected: [u32; 29] = [
            0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x1C, 0x1D, 0x1E, 0x1F, 0x20, 0x85, 0xA0, 0x1680, 0x2000,
            0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200A, 0x2028,
            0x2029, 0x202F, 0x205F, 0x3000,
        ];
        assert_eq!(tables::WHITESPACE, expected);
        assert!(is_space('\u{1f}'));
        assert!(!'\u{1f}'.is_whitespace());
        assert!(!is_space('\u{200b}'));
    }

    #[test]
    fn strip_and_split_follow_python_whitespace() {
        assert_eq!(strip("\u{1c} 가 나\u{3000}\n"), "가 나");
        assert_eq!(strip(""), "");
        assert_eq!(strip(" \t"), "");
        assert_eq!(
            split(" a\u{a0}b \u{1f}c ").collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!(remove_spaces(" 재 료\u{2003}비 "), "재료비");
        assert_eq!(collapse_spaces("  품명 \n 및\t규격 "), "품명 및 규격");
        assert_eq!(collapse_spaces(" \u{85} "), "");
    }

    #[test]
    fn decimal_digits_cover_other_scripts() {
        assert_eq!(decimal_digit('0'), Some(0));
        assert_eq!(decimal_digit('9'), Some(9));
        assert_eq!(decimal_digit('/'), None);
        assert_eq!(decimal_digit(':'), None);
        assert_eq!(decimal_digit('\u{0663}'), Some(3)); // 아랍-인도 숫자 3
        assert_eq!(decimal_digit('\u{ff17}'), Some(7)); // 전각 7
        assert_eq!(decimal_digit('\u{1d7ff}'), Some(9)); // 수학 고정폭 9
        assert_eq!(decimal_digit('\u{00b2}'), None); // 위 첨자 2는 10진 숫자가 아니다
        assert_eq!(decimal_digit('\u{2460}'), None); // ①
        assert_eq!(decimal_digit('\0'), None);
    }

    #[test]
    fn casefold_uses_full_folding() {
        assert_eq!(casefold("Straße"), "strasse");
        assert_eq!(casefold("LS"), "ls");
        assert_eq!(casefold("İ"), "i\u{307}");
        assert_eq!(casefold("ﬁ"), "fi");
        assert_eq!(casefold("Σς"), "σσ");
        assert_eq!(casefold("가나"), "가나");
        // 체로키 대문자는 그대로, 소문자가 대문자로 접힌다.
        assert_eq!(casefold("\u{13a0}\u{ab70}"), "\u{13a0}\u{13a0}");
    }

    #[test]
    fn upper_uses_full_mapping() {
        assert_eq!(upper("p.s. ß"), "P.S. SS");
        assert_eq!(upper("ŉ"), "\u{2bc}N");
        assert_eq!(upper("ǰ"), "J\u{30c}");
        assert_eq!(upper("ı"), "I");
        assert_eq!(upper("잠정금액"), "잠정금액");
        // 유니코드 16에서 대문자가 생긴 글자는 15.1 표에서는 그대로다.
        assert_eq!(upper("\u{19b}"), "\u{19b}");
    }

    #[test]
    fn normalization_forms() {
        assert_eq!(nfc("\u{1100}\u{1161}"), "가");
        assert_eq!(nfkc("（주）１２３㎡"), "(주)123m2");
        assert_eq!(nfkc("ﬁ"), "fi");
        assert_eq!(nfc("ﬁ"), "ﬁ");
    }

    #[test]
    fn code_point_length_and_prefix() {
        assert_eq!(char_len("가나다"), 3);
        assert_eq!(char_prefix("가나다", 2), "가나");
        assert_eq!(char_prefix("가나다", 5), "가나다");
        assert_eq!(char_prefix("", 0), "");
    }
}
