use serde_json::json;
use xlsx_read::read_xlsx;

#[test]
fn input_limits_precede_format_detection() {
    let ole = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
    assert_eq!(read_xlsx(&ole, None).unwrap_err().code, "UNSUPPORTED");
    assert_eq!(
        read_xlsx(&ole, Some(&json!({"max_bytes": 7})))
            .unwrap_err()
            .code,
        "LIMIT"
    );
    assert_eq!(
        read_xlsx(&ole, Some(&json!({"max_bytes": true})))
            .unwrap_err()
            .code,
        "INVALID"
    );
    assert_eq!(read_xlsx(b"", None).unwrap_err().code, "INVALID");
}
