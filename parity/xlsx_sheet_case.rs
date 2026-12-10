use serde_json::Value;
pub fn interpret(data: &[u8], limits: &Value, sheet: &Value) -> Result<String, String> {
    match xlsx_sheet::parse_xlsx_sheet(data, Some(limits), sheet, &Value::Null, &Value::Null) {
        Ok(parsed) => serde_json::to_string(&parsed).map_err(|e| e.to_string()),
        Err(e) => Ok(crate::xlsx_case::error(e.code(), e.to_string())),
    }
}
