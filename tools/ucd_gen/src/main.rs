//! 유니코드 문자 데이터베이스(UCD) 파일 셋에서 `pytext`가 쓰는 표를 만든다.
//!
//! 쓰는 법: `ucd_gen <UCD 폴더> <유니코드 판> <나갈 tables.rs>`
//! UCD 폴더에는 `UnicodeData.txt`, `CaseFolding.txt`, `SpecialCasing.txt`가 있어야 한다
//! (예: <https://www.unicode.org/Public/15.1.0/ucd/>).
//!
//! 표를 뽑는 규칙은 CPython `Tools/unicode/makeunicodedata.py`와 같다. 만든 표가 실제
//! 파이썬과 같은지는 동등성 틀(`parity text`)이 모든 코드 포인트를 견주어 확인한다.

#[path = "../../../parity/atomic_file.rs"]
mod atomic_file;

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        eprintln!("쓰는 법: ucd_gen <UCD 폴더> <유니코드 판> <나갈 tables.rs>");
        return ExitCode::from(2);
    }
    match run(Path::new(&args[1]), &args[2], Path::new(&args[3])) {
        Ok(summary) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("ucd_gen 실패: {message}");
            ExitCode::FAILURE
        }
    }
}

struct Source {
    name: &'static str,
    text: String,
    sha256: String,
}

fn read_source(dir: &Path, name: &'static str) -> Result<Source, String> {
    let path = dir.join(name);
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sha256 = hex(&Sha256::digest(&bytes));
    let text = String::from_utf8(bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Source { name, text, sha256 })
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // write!는 String에 쓸 때 실패하지 않는다.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn run(dir: &Path, version: &str, out: &Path) -> Result<String, String> {
    let unicode_data = read_source(dir, "UnicodeData.txt")?;
    let case_folding = read_source(dir, "CaseFolding.txt")?;
    let special_casing = read_source(dir, "SpecialCasing.txt")?;

    let records = parse_unicode_data(&unicode_data.text)?;
    let whitespace = whitespace(&records);
    let decimal_zero = decimal_runs(&records)?;
    let casefold = parse_case_folding(&case_folding.text)?;
    let upper = upper_table(&records, &special_casing.text)?;

    let mut text = String::new();
    let _ = writeln!(
        text,
        "// @generated — 손으로 고치지 않는다. `tools/ucd_gen`이 만든다."
    );
    let _ = writeln!(
        text,
        "// 유니코드 {version}, 출처 https://www.unicode.org/Public/{version}/ucd/"
    );
    for source in [&unicode_data, &case_folding, &special_casing] {
        let _ = writeln!(text, "//   {} sha256 {}", source.name, source.sha256);
    }
    let _ = writeln!(text);
    let _ = writeln!(text, "/// 이 표를 만든 유니코드 판.");
    let _ = writeln!(text, "pub const UNICODE_VERSION: &str = \"{version}\";");
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "/// 파이썬 `str.isspace()`가 참인 코드 포인트(양방향 분류 WS·B·S 또는 범주 Zs)."
    );
    write_scalars(&mut text, "WHITESPACE", &whitespace);
    let _ = writeln!(
        text,
        "/// 10진 숫자 0의 코드 포인트. 바로 뒤 아홉 자가 차례로 1~9다."
    );
    write_scalars(&mut text, "DECIMAL_ZERO", &decimal_zero);
    let _ = writeln!(
        text,
        "/// 파이썬 `str.casefold()`의 글자별 접기(CaseFolding.txt의 C·F 줄). 빈 자리는 0."
    );
    write_mappings(&mut text, "CASEFOLD", &casefold)?;
    let _ = writeln!(
        text,
        "/// 파이썬 `str.upper()`의 글자별 대문자(SpecialCasing.txt 무조건 줄, 없으면 단순 대응). 빈 자리는 0."
    );
    write_mappings(&mut text, "UPPER", &upper)?;

    // 임시 파일에 다 쓴 뒤 이름을 바꾼다(쓰다가 끊겨도 반쯤 쓴 표가 제 이름으로 남지 않는다).
    atomic_file::replace(out, text.as_bytes()).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(format!(
        "공백 {}자, 숫자 묶음 {}개, 접기 {}줄, 대문자 {}줄 → {}",
        whitespace.len(),
        decimal_zero.len(),
        casefold.len(),
        upper.len(),
        out.display()
    ))
}

struct Record {
    code: u32,
    category: String,
    bidi: String,
    decimal: Option<u32>,
    upper: Option<u32>,
}

fn parse_hex(field: &str) -> Result<u32, String> {
    u32::from_str_radix(field.trim(), 16).map_err(|e| format!("16진수가 아님 {field:?}: {e}"))
}

fn parse_unicode_data(text: &str) -> Result<Vec<Record>, String> {
    let mut records = Vec::new();
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split(';').collect();
        if fields.len() != 15 {
            return Err(format!("UnicodeData 줄의 칸 수가 15가 아님: {line:?}"));
        }
        let decimal = if fields[6].is_empty() {
            None
        } else {
            Some(
                fields[6]
                    .parse::<u32>()
                    .map_err(|e| format!("10진 값 {:?}: {e}", fields[6]))?,
            )
        };
        let upper = if fields[12].is_empty() {
            None
        } else {
            Some(parse_hex(fields[12])?)
        };
        records.push(Record {
            code: parse_hex(fields[0])?,
            category: fields[2].to_owned(),
            bidi: fields[4].to_owned(),
            decimal,
            upper,
        });
    }
    Ok(records)
}

fn whitespace(records: &[Record]) -> Vec<u32> {
    records
        .iter()
        .filter(|r| r.category == "Zs" || matches!(r.bidi.as_str(), "WS" | "B" | "S"))
        .map(|r| r.code)
        .collect()
}

/// 10진 숫자는 모두 0~9가 이어진 열 자 묶음이어야 한다. 아니면 표 꼴을 바꿔야 하므로 실패한다.
fn decimal_runs(records: &[Record]) -> Result<Vec<u32>, String> {
    let digits: BTreeMap<u32, u32> = records
        .iter()
        .filter_map(|r| r.decimal.map(|d| (r.code, d)))
        .collect();
    let mut zeros = Vec::new();
    for (&code, &value) in &digits {
        if value == 0 {
            for step in 1..10 {
                if digits.get(&(code + step)) != Some(&step) {
                    return Err(format!(
                        "U+{code:04X}에서 시작하는 숫자 묶음이 0~9로 이어지지 않음"
                    ));
                }
            }
            zeros.push(code);
        } else if code.checked_sub(value).and_then(|start| digits.get(&start)) != Some(&0) {
            return Err(format!(
                "U+{code:04X} 숫자가 0에서 시작하는 묶음에 들지 않음"
            ));
        }
    }
    Ok(zeros)
}

fn data_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(|line| line.split('#').next().unwrap_or(""))
        .filter(|line| !line.trim().is_empty())
}

fn parse_sequence(field: &str) -> Result<Vec<u32>, String> {
    field.split_whitespace().map(parse_hex).collect()
}

fn parse_case_folding(text: &str) -> Result<BTreeMap<u32, Vec<u32>>, String> {
    let mut table = BTreeMap::new();
    for line in data_lines(text) {
        let fields: Vec<&str> = line.split("; ").collect();
        if fields.len() < 3 {
            return Err(format!("CaseFolding 줄을 읽을 수 없음: {line:?}"));
        }
        if matches!(fields[1], "C" | "F") {
            let code = parse_hex(fields[0])?;
            let mapping = parse_sequence(fields[2].trim_end_matches(';'))?;
            if mapping != [code] {
                table.insert(code, mapping);
            }
        }
    }
    Ok(table)
}

fn upper_table(
    records: &[Record],
    special_casing: &str,
) -> Result<BTreeMap<u32, Vec<u32>>, String> {
    let mut table: BTreeMap<u32, Vec<u32>> = records
        .iter()
        .filter_map(|r| r.upper.map(|u| (r.code, vec![u])))
        .collect();
    for line in data_lines(special_casing) {
        let fields: Vec<&str> = line.split("; ").collect();
        if fields.len() < 5 {
            return Err(format!("SpecialCasing 줄을 읽을 수 없음: {line:?}"));
        }
        // 조건(언어·문맥)이 붙은 줄은 파이썬처럼 건너뛴다.
        if !fields[4].trim().is_empty() {
            continue;
        }
        let code = parse_hex(fields[0])?;
        let upper = parse_sequence(fields[3])?;
        if upper == [code] {
            table.remove(&code);
        } else {
            table.insert(code, upper);
        }
    }
    Ok(table)
}

fn write_scalars(text: &mut String, name: &str, values: &[u32]) {
    let _ = writeln!(text, "pub static {name}: &[u32] = &[");
    for chunk in values.chunks(8) {
        let line: Vec<String> = chunk.iter().map(|v| format!("0x{v:04X}")).collect();
        let _ = writeln!(text, "    {},", line.join(", "));
    }
    let _ = writeln!(text, "];");
    let _ = writeln!(text);
}

fn write_mappings(
    text: &mut String,
    name: &str,
    table: &BTreeMap<u32, Vec<u32>>,
) -> Result<(), String> {
    let _ = writeln!(text, "pub static {name}: &[(u32, [u32; 3])] = &[");
    for (code, mapping) in table {
        if mapping.is_empty() || mapping.len() > 3 {
            return Err(format!(
                "U+{code:04X}의 대응 길이 {}는 표에 담을 수 없음",
                mapping.len()
            ));
        }
        let mut padded = [0u32; 3];
        padded[..mapping.len()].copy_from_slice(mapping);
        let _ = writeln!(
            text,
            "    (0x{code:04X}, [0x{:04X}, 0x{:04X}, 0x{:04X}]),",
            padded[0], padded[1], padded[2]
        );
    }
    let _ = writeln!(text, "];");
    let _ = writeln!(text);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UnicodeData.txt의 줄 꼴(칸 15개): 코드;이름;범주;결합 등급;양방향;분해;10진;숫자;수;거울;옛 이름;주석;대문자;소문자;제목.
    fn record(code: &str, category: &str, bidi: &str, decimal: &str, upper: &str) -> String {
        format!("{code};NAME;{category};0;{bidi};;{decimal};;;N;;;{upper};;\n")
    }

    #[test]
    fn unicode_data_fields() {
        let text = record("0041", "Lu", "L", "", "") + &record("0061", "Ll", "L", "", "0041");
        let records = parse_unicode_data(&text).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!((records[1].code, records[1].upper), (0x61, Some(0x41)));
        assert_eq!(records[0].upper, None);
        assert!(parse_unicode_data("0041;too;few\n").is_err());
        assert!(parse_unicode_data(&record("XYZ", "Lu", "L", "", "")).is_err());
    }

    #[test]
    fn whitespace_is_bidi_ws_b_s_or_category_zs() {
        let text = record("0009", "Cc", "S", "", "")
            + &record("000A", "Cc", "B", "", "")
            + &record("0020", "Zs", "WS", "", "")
            + &record("00A0", "Zs", "CS", "", "")
            + &record("200B", "Cf", "BN", "", "")
            + &record("0041", "Lu", "L", "", "");
        let records = parse_unicode_data(&text).unwrap();
        assert_eq!(whitespace(&records), [0x09, 0x0A, 0x20, 0xA0]);
    }

    #[test]
    fn decimal_digits_must_come_in_runs_of_ten() {
        let run = |start: u32, count: u32| -> String {
            (0..count)
                .map(|value| {
                    record(
                        &format!("{:04X}", start + value),
                        "Nd",
                        "EN",
                        &value.to_string(),
                        "",
                    )
                })
                .collect()
        };
        let records = parse_unicode_data(&(run(0x30, 10) + &run(0x660, 10))).unwrap();
        assert_eq!(decimal_runs(&records).unwrap(), [0x30, 0x660]);
        // 0~9가 다 이어지지 않는 묶음은 표 꼴에 담을 수 없으므로 실패로 알린다
        let short = parse_unicode_data(&run(0x30, 9)).unwrap();
        assert!(decimal_runs(&short).is_err());
        // 0에서 시작하지 않는 숫자
        let stray = parse_unicode_data(&record("0005", "Nd", "EN", "7", "")).unwrap();
        assert!(decimal_runs(&stray).is_err());
    }

    #[test]
    fn case_folding_keeps_common_and_full_only() {
        let text = "# comment\n\
            0041; C; 0061; # LATIN CAPITAL LETTER A\n\
            00DF; F; 0073 0073; # LATIN SMALL LETTER SHARP S\n\
            1E9E; S; 00DF; # simple folding is skipped\n\
            0130; T; 0069; # Turkic folding is skipped\n\
            0061; C; 0061; # identity is dropped\n";
        let table = parse_case_folding(text).unwrap();
        let expected: BTreeMap<u32, Vec<u32>> = [(0x41, vec![0x61]), (0xDF, vec![0x73, 0x73])]
            .into_iter()
            .collect();
        assert_eq!(table, expected);
        assert!(parse_case_folding("0041; C\n").is_err());
    }

    #[test]
    fn upper_prefers_unconditional_special_casing() {
        let records = parse_unicode_data(
            &(record("0061", "Ll", "L", "", "0041")
                + &record("00DF", "Ll", "L", "", "")
                + &record("03C2", "Ll", "L", "", "03A3")),
        )
        .unwrap();
        let special = "00DF; 00DF; 0053 0073; 0053 0053; # sharp s\n\
            03A3; 03C2; 03A3; 03A3; Final_Sigma; # conditional lines are skipped\n\
            0061; 0061; 0041; 0061; # an entry that maps to itself removes the simple mapping\n";
        let table = upper_table(&records, special).unwrap();
        let expected: BTreeMap<u32, Vec<u32>> = [(0xDF, vec![0x53, 0x53]), (0x3C2, vec![0x3A3])]
            .into_iter()
            .collect();
        assert_eq!(table, expected);
    }

    #[test]
    fn mappings_longer_than_three_are_rejected() {
        let mut text = String::new();
        let table: BTreeMap<u32, Vec<u32>> = [(0x41, vec![1, 2, 3, 4])].into_iter().collect();
        assert!(write_mappings(&mut text, "X", &table).is_err());
        let table: BTreeMap<u32, Vec<u32>> = [(0x41, vec![0x61])].into_iter().collect();
        let mut text = String::new();
        write_mappings(&mut text, "X", &table).unwrap();
        assert!(text.contains("(0x0041, [0x0061, 0x0000, 0x0000]),"));
    }
}
