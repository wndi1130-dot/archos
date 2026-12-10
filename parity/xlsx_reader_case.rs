use serde_json::Value;

pub fn reader(data: &[u8], limits: &Value) -> String {
    match xlsx_read::read_xlsx(data, Some(limits)) {
        Ok(value) => value.to_string(),
        Err(e) => crate::xlsx_case::error(e.code, e.to_string()),
    }
}
