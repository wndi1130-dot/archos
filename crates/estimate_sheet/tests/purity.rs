//! 이 부품이 순수 계산만 한다는 것을 소스에서 확인한다.
//!
//! 파이썬 시험 `Module.test_imports_are_allowlisted`(표준 라이브러리 몇 개만 가져온다)와
//! `Module.test_no_float_files_or_eval`(실수·파일·eval을 쓰지 않는다)을 옮긴 것이다.

// 시험 도우미 함수는 실패를 panic으로 알린다(clippy의 시험 예외가 `#[test]` 함수 밖 도우미에는 닿지 않는다).
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;

/// 라이브러리 코드에 나오면 안 되는 낱말: 실수형, 파일·네트워크·프로세스·환경·시계·스레드, `unsafe`, 찍기.
const FORBIDDEN: [&str; 16] = [
    "f32",
    "f64",
    "std::fs",
    "std::net",
    "std::process",
    "std::env",
    "std::time",
    "std::thread",
    "std::io",
    "unsafe",
    "SystemTime",
    "Instant",
    "File::",
    "println!",
    "eprintln!",
    "dbg!",
];

fn sources() -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    for entry in
        std::fs::read_dir(&folder).unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
    {
        let path = entry.expect("directory entry").path();
        if path.extension().is_some_and(|ext| ext == "rs") {
            let name = path
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned();
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            files.push((name, text));
        }
    }
    assert!(
        files.len() >= 9,
        "소스 파일을 찾지 못했다: {}개",
        files.len()
    );
    files
}

/// 파일 끝의 시험 모듈(`#[cfg(test)]` 바로 다음 줄이 `mod tests {`)만 잘라 낸 라이브러리 부분.
/// 파일 가운데의 `#[cfg(test)] mod 이름;` 선언은 한 줄짜리라 그대로 두어도 된다.
fn library_part(text: &str) -> &str {
    text.split("#[cfg(test)]\nmod tests {")
        .next()
        .unwrap_or(text)
}

/// 주석과 글 리터럴을 뺀 코드만 남긴다(금지어가 설명 글에 나오는 것은 괜찮다).
fn code_only(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let line = line.split("//").next().unwrap_or("");
        let mut in_string = false;
        let mut escaped = false;
        for c in line.chars() {
            match (in_string, escaped, c) {
                (true, true, _) => escaped = false,
                (true, false, '\\') => escaped = true,
                (true, false, '"') => in_string = false,
                (true, false, _) => {}
                (false, _, '"') => in_string = true,
                (false, _, _) => out.push(c),
            }
        }
        out.push('\n');
    }
    out
}

/// 코드에 나온 금지어들(낱말 경계를 본다: `f64x`나 `my_unsafe`는 금지어가 아니다).
fn forbidden_words(source: &str) -> Vec<&'static str> {
    let code = code_only(library_part(source));
    let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '_');
    FORBIDDEN
        .into_iter()
        .filter(|word| {
            code.match_indices(word).any(|(at, _)| {
                let before = code[..at].chars().next_back();
                let after = code[at + word.len()..].chars().next();
                boundary(before) && (boundary(after) || word.ends_with(':') || word.ends_with('!'))
            })
        })
        .collect()
}

/// 금지어 찾기 자체가 제대로 걸러 내는지 본다(찾는 쪽이 눈감으면 아래 시험이 늘 통과한다).
#[test]
fn the_scanner_finds_what_it_should() {
    assert_eq!(forbidden_words("fn f() -> f64 { 1.0 }"), ["f64"]);
    assert_eq!(
        forbidden_words("use std::fs;\nfn f() { println!(\"x\"); }"),
        ["std::fs", "println!"]
    );
    assert_eq!(
        forbidden_words("fn f() { let t = Instant::now(); }"),
        ["Instant"]
    );
    assert_eq!(forbidden_words("fn f() { unsafe { g() } }"), ["unsafe"]);
    // 가운데의 시험 모듈 선언 뒤에 오는 코드도 본다
    let middle =
        "mod a;\n#[cfg(test)]\nmod contract_tests;\nmod b;\nfn f() { std::env::var(\"X\"); }\n";
    assert_eq!(forbidden_words(middle), ["std::env"]);
    // 주석·글 리터럴·다른 낱말의 일부·파일 끝 시험 모듈은 금지어가 아니다
    assert!(forbidden_words("// uses f64 and std::fs\nfn f() {}").is_empty());
    assert!(forbidden_words("fn f() -> &'static str { \"f64 unsafe\" }").is_empty());
    assert!(forbidden_words("fn f64x() {}\nfn my_unsafe() {}\nstruct Instantly;").is_empty());
    let tail =
        "fn f() {}\n\n#[cfg(test)]\nmod tests {\n    use std::fs;\n    fn g() -> f64 { 0.0 }\n}\n";
    assert!(forbidden_words(tail).is_empty());
}

/// 의존 크레이트는 허용 목록 안에 있다.
#[test]
fn dependencies_are_allowlisted() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let text = std::fs::read_to_string(manifest).expect("Cargo.toml");
    let section = text.split("[dependencies]").nth(1).expect("[dependencies]");
    let section = section.split("\n[").next().unwrap_or("");
    let names: Vec<&str> = section
        .lines()
        .filter_map(|line| line.split('=').next())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    let allowed = ["pydecimal", "pytext", "serde", "serde_json", "sha2"];
    for name in &names {
        assert!(
            allowed.contains(name),
            "허용 목록에 없는 의존 크레이트: {name}"
        );
    }
    assert!(!names.is_empty());
}

/// 실수형, 파일·네트워크·프로세스·환경·시계, `unsafe`를 쓰지 않는다.
#[test]
fn no_floats_files_clocks_or_unsafe() {
    for (name, text) in sources() {
        let found = forbidden_words(&text);
        assert!(found.is_empty(), "{name}에 금지어가 있다: {found:?}");
    }
}
