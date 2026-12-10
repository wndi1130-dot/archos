//! 두 쪽 결과를 바이트로 견주고 다른 곳을 사람이 볼 수 있게 추린다.

use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;

#[path = "../../../parity/atomic_file.rs"]
mod atomic_file;

/// 골든 파일에 무엇을 실을지.
#[derive(Clone, Copy, Debug)]
pub enum Golden {
    /// 앞에서부터 이만큼의 건을 입력과 함께 싣는다(파일 하나로 다시 돌릴 수 있다).
    WithInputs(usize),
    /// 모든 건의 파이썬 결과만 `{"id":차례,"expect":결과}`로 싣는다(입력은 `rust/parity/cases/`에 있다).
    ExpectOnly,
}

impl Golden {
    /// 한 건의 골든 줄을 더한다. `with_inputs`는 입력까지 담은 줄을 만든다.
    pub fn push(
        self,
        golden: &mut String,
        index: usize,
        expected: &str,
        with_inputs: impl FnOnce() -> String,
    ) {
        let line = match self {
            Golden::WithInputs(limit) if index < limit => with_inputs(),
            Golden::WithInputs(_) => return,
            Golden::ExpectOnly => format!("{{\"id\":{index},\"expect\":{expected}}}"),
        };
        golden.push_str(&line);
        golden.push('\n');
    }
}

/// 견준 건수와 다른 건의 보기.
#[derive(Debug, Default)]
pub struct Tally {
    /// 견준 건수.
    pub total: usize,
    /// 바이트까지 같은 건수.
    pub same: usize,
    /// 다른 건의 설명(앞에서 몇 건만).
    pub examples: Vec<String>,
}

/// 다른 건의 보기를 몇 건까지 남길지.
const MAX_EXAMPLES: usize = 12;

impl Tally {
    /// 다른 건수.
    #[must_use]
    pub fn different(&self) -> usize {
        self.total - self.same
    }

    /// 한 건을 견주어 적는다. `label`은 다를 때 보기에 붙는 이름이다.
    pub fn check(&mut self, label: impl FnOnce() -> String, python: &str, rust: &str) {
        self.total += 1;
        if python == rust {
            self.same += 1;
        } else if self.examples.len() < MAX_EXAMPLES {
            self.examples
                .push(format!("{}: {}", label(), first_difference(python, rust)));
        }
    }
}

fn window(text: &str, at: usize) -> String {
    let mut start = at.saturating_sub(60);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (at + 60).min(text.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    text[start..end].to_owned()
}

/// 처음 달라지는 자리와 그 둘레 글.
#[must_use]
pub fn first_difference(python: &str, rust: &str) -> String {
    let at = python
        .bytes()
        .zip(rust.bytes())
        .position(|(a, b)| a != b)
        .unwrap_or(python.len().min(rust.len()));
    format!(
        "{at}번째 바이트부터 다름 (길이 파이썬 {}, Rust {})\n      파이썬: …{}…\n      Rust  : …{}…",
        python.len(),
        rust.len(),
        window(python, at),
        window(rust, at)
    )
}

#[derive(Deserialize)]
struct OutLine<'a> {
    id: u64,
    #[serde(borrow)]
    out: &'a RawValue,
}

/// 파이썬 쪽 `eval`이 쓴 `{"id":…,"out":…}` 줄들을 읽어 id → 결과 글(쓴 그대로)로 돌려준다.
///
/// # Errors
/// 파일을 읽지 못하거나 줄의 꼴이 틀리면 까닭을 돌려준다.
pub fn read_outputs(path: &Path) -> Result<HashMap<u64, String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut outputs = HashMap::new();
    for (number, line) in text.lines().enumerate() {
        let parsed: OutLine<'_> = serde_json::from_str(line)
            .map_err(|e| format!("{} {}번째 줄: {e}", path.display(), number + 1))?;
        outputs.insert(parsed.id, parsed.out.get().to_owned());
    }
    Ok(outputs)
}

/// 줄들을 파일에 쓴다(줄 끝은 LF).
///
/// # Errors
/// 파일을 쓰지 못하면 까닭을 돌려준다.
pub fn write_lines<'a>(
    path: &Path,
    lines: impl IntoIterator<Item = &'a str>,
) -> Result<(), String> {
    let mut text = String::new();
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// 손으로 더한 입력 폴더의 `*.jsonl` 파일들(이름 차례)에서 빈 줄이 아닌 줄을 JSON 값으로 읽는다.
/// 폴더가 없으면 빈 목록이다.
///
/// # Errors
/// 폴더나 파일을 읽지 못하거나(없는 폴더는 빼고) 줄이 JSON이 아니면 까닭을 돌려준다.
pub fn read_case_values(folder: &Path) -> Result<Vec<Value>, String> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", folder.display())),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|e| format!("{}: {e}", folder.display()))?
            .path();
        if path.extension().is_some_and(|ext| ext == "jsonl") {
            paths.push(path);
        }
    }
    paths.sort();
    let mut values = Vec::new();
    for path in paths {
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        for (number, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let value = serde_json::from_str(line)
                .map_err(|e| format!("{} {}번째 줄: {e}", path.display(), number + 1))?;
            values.push(value);
        }
    }
    Ok(values)
}

/// 파일을 통째로 바꿔 쓴다: 같은 폴더의 임시 파일에 다 쓴 뒤 이름을 바꾼다. 쓰다가 끊겨도
/// 반쯤 쓴 파일이 제 이름으로 남지 않는다.
fn write_atomically(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    atomic_file::replace(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// 골든 파일(저장소에 올려 둔 파이썬 결과)을 지금 파이썬 결과와 맞춘다.
///
/// 바이트까지 같으면 `Ok(true)`. 다르거나 없으면 `update`일 때 새로 쓰고 `Ok(true)`,
/// 아니면 손대지 않고 `Ok(false)`.
///
/// # Errors
/// 있는 파일을 읽지 못하거나(권한, 글이 아님) 쓰지 못하면 까닭을 돌려준다.
pub fn sync_golden(path: &Path, fresh: &str, update: bool) -> Result<bool, String> {
    let current = match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if current.as_deref() == Some(fresh) {
        return Ok(true);
    }
    if !update {
        return Ok(false);
    }
    write_atomically(path, fresh)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn tally_counts_and_keeps_examples() {
        let mut tally = Tally::default();
        tally.check(|| "a".into(), "{\"x\":1}", "{\"x\":1}");
        tally.check(|| "b".into(), "{\"x\":1}", "{\"x\":2}");
        assert_eq!((tally.total, tally.same, tally.different()), (2, 1, 1));
        assert!(tally.examples[0].starts_with("b: 5번째 바이트부터 다름"));
    }

    #[test]
    fn difference_window_respects_char_boundaries() {
        let python = format!("{}가나다", "x".repeat(59));
        let rust = format!("{}가나라", "x".repeat(59));
        let text = first_difference(&python, &rust);
        assert!(text.contains("가나다"));
        assert!(text.contains("가나라"));
        assert!(first_difference("abc", "abcd").starts_with("3번째"));
    }

    /// 시험 실행마다 새로 만드는 빈 폴더(이름에 한글과 빈칸을 넣어 경로 처리도 본다).
    /// 지우지 않고 남긴다 — 작은 파일 몇 개이고, 임시 폴더째 치우면 된다.
    fn scratch(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder = crate::default_work()
            .join("unit test 단위 시험")
            .join(format!("{name}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn golden_same_different_missing_and_update() {
        let folder = scratch("golden");
        let path = folder.join("deep").join("golden.jsonl");
        // 없는 골든: 갱신하지 않으면 다름으로 알리고 만들지 않는다
        assert_eq!(sync_golden(&path, "하나\n", false), Ok(false));
        assert!(!path.exists());
        // 갱신하면 폴더까지 만들어 쓴다
        assert_eq!(sync_golden(&path, "하나\n", true), Ok(true));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "하나\n");
        // 같으면 같다
        assert_eq!(sync_golden(&path, "하나\n", false), Ok(true));
        // 다르면 갱신하지 않을 때 손대지 않는다
        assert_eq!(sync_golden(&path, "둘\n", false), Ok(false));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "하나\n");
        // 갱신하면 바꿔 쓰고 임시 파일을 남기지 않는다
        assert_eq!(sync_golden(&path, "둘\n", true), Ok(true));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "둘\n");
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(leftovers, ["golden.jsonl"]);
    }

    #[test]
    fn concurrent_golden_updates_publish_whole_files() {
        let folder = scratch("concurrent");
        let path = folder.join("golden.jsonl");
        let left = "a".repeat(65_536);
        let right = "b".repeat(65_536);
        std::thread::scope(|scope| {
            let first = scope.spawn(|| sync_golden(&path, &left, true));
            assert_eq!(sync_golden(&path, &right, true), Ok(true));
            assert_eq!(first.join().unwrap(), Ok(true));
        });
        let result = std::fs::read_to_string(&path).unwrap();
        assert!(result == left || result == right);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn golden_that_cannot_be_read_is_an_error_not_a_difference() {
        let folder = scratch("golden-unreadable");
        // 글이 아닌 바이트가 든 파일
        let binary = folder.join("binary.jsonl");
        std::fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
        assert!(sync_golden(&binary, "x\n", true).is_err());
        assert_eq!(std::fs::read(&binary).unwrap(), [0xff, 0xfe, 0x00]);
        // 파일 자리에 폴더가 있을 때
        let directory = folder.join("directory.jsonl");
        std::fs::create_dir_all(&directory).unwrap();
        assert!(sync_golden(&directory, "x\n", true).is_err());
    }

    #[test]
    fn outputs_are_read_as_written() {
        let folder = scratch("outputs");
        let path = folder.join("out.jsonl");
        std::fs::write(
            &path,
            "{\"id\":0,\"out\":{\"b\":1, \"a\":[1.0,\"가\"]}}\n{\"id\":7,\"out\":\"x\"}\n",
        )
        .unwrap();
        let outputs = read_outputs(&path).unwrap();
        assert_eq!(outputs.len(), 2);
        // 키 차례·빈칸·숫자 표기를 쓴 그대로 지킨다
        assert_eq!(outputs[&0], "{\"b\":1, \"a\":[1.0,\"가\"]}");
        assert_eq!(outputs[&7], "\"x\"");
        std::fs::write(&path, "{\"id\":0,\"out\":1}\nnot json\n").unwrap();
        assert!(read_outputs(&path).unwrap_err().contains("2번째 줄"));
        assert!(read_outputs(&folder.join("missing.jsonl")).is_err());
    }

    #[test]
    fn case_files_are_read_in_name_order_and_bad_lines_are_reported() {
        let folder = scratch("cases");
        assert_eq!(read_case_values(&folder.join("없는 폴더")), Ok(Vec::new()));
        std::fs::write(folder.join("b.jsonl"), "{\"n\":2}\n\n  \n{\"n\":3}\n").unwrap();
        std::fs::write(folder.join("a.jsonl"), "{\"n\":1}\n").unwrap();
        std::fs::write(folder.join("notes.md"), "not a case file").unwrap();
        let numbers: Vec<u64> = read_case_values(&folder)
            .unwrap()
            .iter()
            .filter_map(|value| value["n"].as_u64())
            .collect();
        assert_eq!(numbers, [1, 2, 3]);
        std::fs::write(folder.join("c.jsonl"), "{\"n\":4}\n{broken\n").unwrap();
        let error = read_case_values(&folder).unwrap_err();
        assert!(
            error.contains("c.jsonl") && error.contains("2번째 줄"),
            "{error}"
        );
        // 폴더 자리에 파일이 있으면 「없음」이 아니라 오류다
        assert!(read_case_values(&folder.join("a.jsonl")).is_err());
    }
}
