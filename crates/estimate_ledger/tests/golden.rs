#[path = "../../../parity/ledger_case.rs"]
mod ledger_case;

use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

#[derive(Deserialize)]
struct Call<'a> {
    op: &'a str,
    args: Value,
    #[serde(borrow)]
    expect: &'a RawValue,
}

#[test]
fn python_ledger_calls() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::var_os("LEDGER_TEST_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/ledger.jsonl")
        });
    let mut total = 0;
    let mut different = 0;
    for (i, line) in BufReader::new(File::open(path)?).lines().enumerate() {
        let line = line?;
        let r: Call<'_> = serde_json::from_str(&line)?;
        if r.op.starts_with("store.") {
            continue;
        }
        let actual = ledger_case::apply(r.op, &r.args).to_string();
        total += 1;
        if actual != r.expect.get() {
            different += 1;
            if different <= 12 {
                eprintln!(
                    "호출 {i} {}, 기대 {}, 실제 {}",
                    r.op,
                    r.expect.get().chars().take(200).collect::<String>(),
                    actual.chars().take(200).collect::<String>()
                );
            }
        }
    }
    assert!(total > 0);
    assert_eq!(different, 0, "순수 모듈 호출 {total}건");
    Ok(())
}
