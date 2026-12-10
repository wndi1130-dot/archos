//! 같은 배분 규칙으로 두 장부를 채우고 비교한다. 보류된 쪽의 근거도 반환한다.
use crate::cost_common::optional;
use crate::{
    Result, V, cost_compare, cost_fill, cost_statement as statement, label, ledger, require,
    rule_pack,
};
use serde_json::json;
pub fn pair(args: &V) -> Result<V> {
    let name = label(&args["label"], 1, 200, true, false)?;
    let template = statement::validate_template(&args["template"])?;
    let plan = cost_fill::validate_plan(&args["plan"])?;
    let before_frame = statement::validate_sheet(&args["before_frame"])?;
    let before = ledger::validate_snapshot(&args["before_snapshot"])?;
    let after_frame = statement::validate_sheet(&args["after_frame"])?;
    let after = ledger::validate_snapshot(&args["after_snapshot"])?;
    let pack = optional(&args["pack"], rule_pack::validate_pack)?;
    require(
        pack.is_null() || !before_frame["context"].is_null() && !after_frame["context"].is_null(),
        "regulation checks require work context",
    )?;
    require(
        before["project"] == after["project"],
        "snapshots belong to different projects",
    )?;
    let old = cost_fill::fill(&template, &before_frame, &before, &plan)?;
    let new = cost_fill::fill(&template, &after_frame, &after, &plan)?;
    let mut findings = Vec::new();
    if after["parent"] != ledger::record_id(&before)? {
        findings.push(json!({"kind":"NOT_DIRECT_CHILD","side":"AFTER","detail":after["parent"]}));
    }
    let blocked = old["blocked"] == true || new["blocked"] == true;
    for (side, fill) in [("BEFORE", &old), ("AFTER", &new)] {
        if fill["blocked"] == true {
            findings.push(json!({"kind":"BLOCKED","side":side,"detail":null}));
        }
    }
    let comparison = if blocked {
        V::Null
    } else {
        cost_compare::compare(
            &template,
            &old["sheet"],
            &new["sheet"],
            &args["label"],
            &pack,
        )?
    };
    Ok(json!({
        "format": "parts-cost-pair-1",
        "label": name,
        "template_id": statement::record_id(&template)?,
        "plan_id": cost_fill::plan_id(&plan)?,
        "pack_id": optional(&pack,|p|Ok(rule_pack::pack_id(p)?.into()))?,
        "before_fill": old,
        "after_fill": new,
        "findings": findings,
        "blocked": blocked,
        "comparison": comparison
    }))
}
