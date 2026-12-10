//! 파이썬 정규식으로 적힌 작은 꼴들을 손으로 견주는 도구.
//!
//! 참조 코드의 정규식은 모두 ASCII 숫자·영문 대문자와 몇 개의 한글·기호만 다룬다.
//! `\d`·`\w` 같은 유니코드 분류에 기대지 않으므로, 꼴마다 왼쪽에서 한 번 훑는 함수로 옮겨도
//! 결과가 같다(되돌아가서 다시 맞출 여지가 없는 꼴들이다 — 그렇지 않은 곳은 주석으로 적었다).

/// 왼쪽에서부터 먹어 가는 글 커서.
#[derive(Clone, Copy)]
pub(crate) struct Scan<'a> {
    rest: &'a str,
}

impl<'a> Scan<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self { rest: text }
    }

    /// 남은 글.
    pub(crate) fn rest(&self) -> &'a str {
        self.rest
    }

    /// 다 먹었는가.
    pub(crate) fn done(&self) -> bool {
        self.rest.is_empty()
    }

    /// 다음 글자.
    pub(crate) fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    /// `literal`로 시작하면 먹는다.
    pub(crate) fn eat(&mut self, literal: &str) -> bool {
        match self.rest.strip_prefix(literal) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    /// 다음 글자가 조건에 맞으면 먹고 돌려준다.
    pub(crate) fn eat_if(&mut self, accept: impl Fn(char) -> bool) -> Option<char> {
        let c = self.peek().filter(|c| accept(*c))?;
        self.rest = &self.rest[c.len_utf8()..];
        Some(c)
    }

    /// 조건에 맞는 글자를 `max`개까지 먹고 그 부분을 돌려준다(없으면 빈 글).
    pub(crate) fn take(&mut self, accept: impl Fn(char) -> bool, max: usize) -> &'a str {
        let mut end = 0;
        for (count, (index, c)) in self.rest.char_indices().enumerate() {
            if count >= max || !accept(c) {
                break;
            }
            end = index + c.len_utf8();
        }
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        taken
    }

    /// ASCII 숫자를 하나 이상 먹는다.
    pub(crate) fn digits(&mut self) -> Option<&'a str> {
        let taken = self.take(|c| c.is_ascii_digit(), usize::MAX);
        if taken.is_empty() { None } else { Some(taken) }
    }
}

/// `[0-9]{min,max}` 전체 일치.
pub(crate) fn all_digits(text: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
}

/// `[1-9][0-9]{0,6}`을 먹는다.
pub(crate) fn row_number(scan: &mut Scan<'_>) -> Option<u32> {
    let first = scan.eat_if(|c| matches!(c, '1'..='9'))?;
    let more = scan.take(|c| c.is_ascii_digit(), 6);
    let mut value = first.to_digit(10)?;
    for c in more.chars() {
        value = value * 10 + c.to_digit(10)?;
    }
    Some(value)
}

/// `[A-Z]{1,3}`을 먹는다.
pub(crate) fn column_letters<'a>(scan: &mut Scan<'a>) -> Option<&'a str> {
    let taken = scan.take(|c| c.is_ascii_uppercase(), 3);
    if taken.is_empty() { None } else { Some(taken) }
}

/// 품목 코드 꼴 `[A-Za-z0-9._:/-]{1,64}` 전체 일치.
pub(crate) fn is_code(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'/' | b'-'))
}

/// 글로 적힌 숫자 꼴 `[+-]?(?:[0-9]{1,3}(?:,[0-9]{3})+|[0-9]+)(?:\.[0-9]+)?` 전체 일치.
pub(crate) fn is_number_text(text: &str) -> bool {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    if fraction.is_some_and(|f| !all_digits(f, 1, usize::MAX)) {
        return false;
    }
    if all_digits(whole, 1, usize::MAX) {
        return true;
    }
    let mut groups = whole.split(',');
    let first_ok = groups.next().is_some_and(|g| all_digits(g, 1, 3));
    let mut count = 0;
    let rest_ok = groups.all(|g| {
        count += 1;
        all_digits(g, 3, 3)
    });
    first_ok && rest_ok && count >= 1
}

/// 정규 10진 글 꼴 `-?(?:0|[1-9][0-9]*)(?:\.[0-9]*[1-9])?` 전체 일치.
pub(crate) fn is_canonical_number(text: &str) -> bool {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    let whole_ok = whole == "0" || (all_digits(whole, 1, usize::MAX) && !whole.starts_with('0'));
    let fraction_ok = fraction.is_none_or(|f| all_digits(f, 1, usize::MAX) && !f.ends_with('0'));
    whole_ok && fraction_ok
}

/// `[1-9][0-9]*` 전체 일치.
pub(crate) fn is_positive_integer(text: &str) -> bool {
    all_digits(text, 1, usize::MAX) && !text.starts_with('0')
}

/// 소문자 16진수 `[0-9a-f]{count}` 전체 일치.
pub(crate) fn is_lower_hex(text: &str, count: usize) -> bool {
    text.len() == count
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 파이썬 `[\x00-\x09\x0b-\x1f\x7f\ud800-\udfff]`에 드는 글자인가.
/// (러스트 글에는 짝 없는 서러게이트가 들어올 수 없어 뒤 범위는 볼 것이 없다.)
pub(crate) fn is_control(c: char) -> bool {
    matches!(c, '\u{00}'..='\u{09}' | '\u{0b}'..='\u{1f}' | '\u{7f}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_text_shapes() {
        for text in [
            "0",
            "12",
            "+12",
            "-12.5",
            "1,234",
            "12,345,678.90",
            "1234567",
            "007",
            "1,234.5",
        ] {
            assert!(is_number_text(text), "{text}");
        }
        for text in [
            "", "+", ".5", "5.", "1,23", "1234,567", ",123", "1,234,", "1.2.3", "1 234", "1e5",
            "--1", "１２", "1,2345",
        ] {
            assert!(!is_number_text(text), "{text}");
        }
    }

    #[test]
    fn canonical_number_shapes() {
        for text in ["0", "-0", "12", "-12.5", "0.05", "100", "1.000001"] {
            assert!(is_canonical_number(text), "{text}");
        }
        for text in [
            "", "-", "01", "1.", "1.50", ".5", "+1", "1e5", "1.2.3", "0.0", "00",
        ] {
            assert!(!is_canonical_number(text), "{text}");
        }
    }

    #[test]
    fn small_shapes() {
        assert!(is_code("A-1.b_2:/"));
        assert!(!is_code(""));
        assert!(!is_code("가"));
        assert!(!is_code(&"a".repeat(65)));
        assert!(is_positive_integer("10"));
        assert!(!is_positive_integer("010"));
        assert!(is_lower_hex(&"a".repeat(64), 64));
        assert!(!is_lower_hex(&"A".repeat(64), 64));
        let mut scan = Scan::new("AB12:C3");
        assert_eq!(column_letters(&mut scan), Some("AB"));
        assert_eq!(row_number(&mut scan), Some(12));
        assert!(scan.eat(":"));
        assert_eq!(column_letters(&mut scan), Some("C"));
        assert_eq!(row_number(&mut scan), Some(3));
        assert!(scan.done());
        let mut scan = Scan::new("ABCD1");
        assert_eq!(column_letters(&mut scan), Some("ABC"));
        assert_eq!(row_number(&mut scan), None);
        let mut scan = Scan::new("12345678");
        assert_eq!(row_number(&mut scan), Some(1_234_567));
        assert_eq!(scan.rest(), "8");
    }
}
