#[path = "../../../parity/quote_case.rs"]
mod quote_case;
#[test]
fn quote_golden() -> Result<(), String> {
    let path = std::env::var_os("QUOTE_TEST_CORPUS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/quote.jsonl")
        });
    let (total, different, examples) = quote_case::replay(&path)?;
    assert!(total > 0);
    assert_eq!(different, 0, "{}", examples.join("\n"));
    Ok(())
}
