use estimate_ledger::{ledger, money};
use serde_json::json;

#[test]
fn ledger_boundaries() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(money::text(&money::parse("-0e-999999")?), "0");
    assert!(money::parse("1e15").is_err());
    assert!(money::parse("１２").is_err());
    assert_eq!(
        ledger::validate_snapshot(&json!({})).err().map(|e| e.code),
        Some("INVALID")
    );
    Ok(())
}
