use crate::{Options, Outcome, quote_case, xlsx_case};
use std::{fs, path::Path};
pub fn run(o: &Options) -> Result<Outcome, String> {
    let mut out = Outcome::new("quote");
    let corpus = o.work.join("quote.jsonl");
    let driver = o.script("quote_driver.py");
    let summary = o.python.summary(
        &driver,
        &[
            &o.repo,
            &corpus,
            Path::new("record"),
            Path::new(&o.seed.to_string()),
            Path::new(&o.count.to_string()),
        ],
        &o.work.join("quote-record"),
    )?;
    let (count, different, examples) = quote_case::replay(&corpus)?;
    out.line(format!(
        "기준 시험 {}건, 중복 제거 호출 {count}건, 차이 {different}건",
        summary["tests"]
    ));
    out.line(format!("원본 고유 호출 {}, 고정 시나리오 {}, 씨앗 입력 {}회에서 추가된 호출 {}, 성공 반환 {}, 거부 코드 {}", summary["recorded"],summary["scenario"],summary["generated"],summary["generated_unique"],summary["accepted"],summary["rejected"]));
    if summary["tests"] != 364
        || summary["generated"].as_u64() != Some(o.count as u64)
        || summary["failures"] != serde_json::json!([])
        || summary["errors"] != serde_json::json!([])
        || summary["cases"].as_u64() != Some(count as u64)
        || different != 0
    {
        out.fail(format!(
            "기준 시험 실패 {} 오류 {} / 재생 {}",
            summary["failures"],
            summary["errors"],
            examples.join(", ")
        ));
    }
    let fresh = o.work.join("quote-golden.jsonl");
    o.python.summary(
        &driver,
        &[&o.repo, &fresh, Path::new("golden"), Path::new("59")],
        &o.work.join("quote-fixed"),
    )?;
    out.golden(
        &o.golden("estimate_ledger", "quote.jsonl"),
        &fs::read_to_string(fresh).map_err(|e| e.to_string())?,
        o.update_golden && out.ok,
    )?;
    let case = o.python.summary(
        &o.script("quote_xlsx_driver.py"),
        &[&o.repo],
        &o.work.join("quote-xlsx"),
    )?;
    let b = xlsx_case::bytes(case["before"].as_str().ok_or("앞판 바이트 누락")?)?;
    let a = xlsx_case::bytes(case["after"].as_str().ok_or("뒷판 바이트 누락")?)?;
    let actual =
        xlsx_sheet::compare_xlsx_revisions(&b, &a, &case["options"]).map_err(|e| e.to_string())?;
    if serde_json::to_vec(&actual).map_err(|e| e.to_string())?
        != serde_json::to_vec(&case["ok"]).map_err(|e| e.to_string())?
    {
        out.fail("XLSX 두 판의 원본 행·변경표·원가 비교 결과 차이".into());
    } else {
        out.line("XLSX 두 판의 가져오기 기록, 장부 줄, 변경표, 원가 비교 일치".into());
    }
    out.golden(
        &o.golden("xlsx_sheet", "quote-xlsx.json"),
        &(case.to_string() + "\n"),
        o.update_golden && out.ok,
    )?;
    Ok(out)
}
