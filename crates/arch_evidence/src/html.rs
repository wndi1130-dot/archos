//! Offline, print-ready HTML; every dynamic value is emitted as text.
use crate::DerivationCheck;
use arch_schema::{EvidenceBundleV1, EvidenceVerificationReport};
use std::fmt::Write as _;

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Prevent literal URL schemes even in untrusted textual metadata.
            ':' => out.push_str("&#58;"),
            _ => out.push(c),
        }
    }
    out
}

fn field(html: &mut String, label: &str, value: &str) {
    let _ = write!(html, "<dt>{}</dt><dd>{}</dd>", escape(label), escape(value));
}

fn messages(html: &mut String, title: &str, values: &[String]) {
    if !values.is_empty() {
        let _ = write!(html, "<h3>{}</h3><ul>", escape(title));
        for value in values {
            let _ = write!(html, "<li>{}</li>", escape(value));
        }
        html.push_str("</ul>");
    }
}

/// HTML is a presentation of the sealed bundle, never a committed leaf.
#[must_use]
pub fn render_evidence_html(
    bundle: &EvidenceBundleV1,
    report: &EvidenceVerificationReport,
    checks: &[DerivationCheck],
) -> String {
    let mut html = String::from(
        r#"<!doctype html>
<html lang="ko"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>설계변경 증빙 기록</title><style>
*{box-sizing:border-box}body{font-family:system-ui,sans-serif;color:#18232d;background:#fff;margin:2rem auto;max-width:1050px;padding:0 1rem;line-height:1.55}
h1,h2,h3{line-height:1.3}h2{border-bottom:2px solid #34495e;padding-bottom:.35rem}
.banner{border:2px solid #34495e;padding:1rem;margin-bottom:1rem}.warning{border:3px solid #8a4d08;padding:1rem;font-weight:bold;background:#fff6e6}
dl{display:grid;grid-template-columns:12rem 1fr;gap:.3rem 1rem}dt{font-weight:bold}dd{margin:0;overflow-wrap:anywhere}
table{border-collapse:collapse;width:100%;font-size:.88rem;table-layout:fixed}th,td{border:1px solid #aeb7bf;padding:.45rem;text-align:left;vertical-align:top;overflow-wrap:anywhere}th{background:#eaf0f5}
pre{white-space:pre-wrap;overflow-wrap:anywhere;border:1px solid #aeb7bf;padding:.6rem;font-size:.8rem}code{overflow-wrap:anywhere}
@media print{@page{size:A4;margin:15mm}body{margin:0;padding:0;max-width:none;font-size:10pt}table{font-size:8pt}thead{display:table-header-group}tr,.banner,.warning{break-inside:avoid}h2,h3{break-after:avoid}pre{font-size:8pt}}
</style></head><body><header><h1>설계변경 증빙 기록</h1><div class="banner"><dl>"#,
    );
    field(&mut html, "bundle_digest", &bundle.bundle_digest);
    field(&mut html, "merkle_root", &bundle.header.merkle_root);
    field(&mut html, "assurance_level", &report.assurance_level);
    field(
        &mut html,
        "검증 결과",
        if report.valid { "유효" } else { "실패" },
    );
    html.push_str("</dl></div>");
    if report.assurance_level == "SELF_HASH_ONLY" {
        html.push_str("<p class=\"warning\">외부 대조(내용증명·발송 기록 등) 전 단계 — 자체 해시 일치만 확인됨</p>");
    }
    if !report.valid || report.leaves_bytes_missing > 0 || checks.iter().any(|c| !c.matches) {
        html.push_str("<p class=\"warning\">검증 실패 또는 미확인 자료가 있습니다. 아래 검증 결과를 확인하십시오.</p>");
    }
    html.push_str("</header><main><h2>기본 정보</h2><dl>");
    let h = &bundle.header;
    field(&mut html, "번들 ID", &h.bundle_id);
    field(&mut html, "프로젝트", &h.project);
    field(&mut html, "제목", &h.title);
    field(&mut html, "작성자", &h.actor);
    field(&mut html, "작성 시각", &h.created_at);
    field(&mut html, "분쟁 유형", &format!("{:?}", h.dispute_kinds));
    field(&mut html, "부모 번들", &h.parents.join(", "));
    field(&mut html, "고지", &h.official_notice);
    html.push_str("</dl><h2>증빙 목록</h2><table><thead><tr><th>리프 ID / 유형</th><th>파일명 / 생산자</th><th>SHA-256 / 크기</th><th>도출 원본</th></tr></thead><tbody>");
    for leaf in &bundle.leaves {
        let _ = write!(
            html,
            "<tr><td>{}<p>{}</p></td><td>{}<p>{}</p></td><td><code>{}</code><p>{} B</p></td><td>{}</td></tr>",
            escape(&leaf.leaf_id),
            escape(&format!("{:?}", leaf.kind)),
            escape(&leaf.file_name),
            escape(&leaf.producer),
            escape(&leaf.sha256),
            leaf.byte_size,
            escape(&leaf.derived_from.join(", "))
        );
    }
    html.push_str("</tbody></table><h2>검증 결과</h2><dl>");
    field(&mut html, "전체 리프", &report.leaves_total.to_string());
    field(
        &mut html,
        "바이트 확인",
        &report.leaves_bytes_verified.to_string(),
    );
    field(
        &mut html,
        "바이트 미확인",
        &report.leaves_bytes_missing.to_string(),
    );
    html.push_str("</dl>");
    messages(&mut html, "오류", &report.errors);
    messages(&mut html, "해시 대조", &report.checks);
    messages(
        &mut html,
        "외부 대조되지 않은 부모",
        &report.parents_unknown,
    );
    html.push_str("<h2>원본 재도출 검사</h2><p>규칙 보고서 및 감사 끝점은 제공된 기록의 해시만 검증하며, 독립적인 규칙 판정이나 감사 체인 전체 검증을 의미하지 않습니다.</p><table><thead><tr><th>리프</th><th>생산자</th><th>일치</th><th>상세</th></tr></thead><tbody>");
    for check in checks {
        let _ = write!(
            html,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            escape(&check.leaf_id),
            escape(&check.producer),
            if check.matches { "일치" } else { "불일치" },
            escape(&check.detail)
        );
    }
    html.push_str("</tbody></table><h2>규칙 참조</h2><table><thead><tr><th>규칙 팩</th><th>시행일 / 조항</th><th>판정 / 비고</th></tr></thead><tbody>");
    for rule in &h.rule_refs {
        let _ = write!(
            html,
            "<tr><td>{}</td><td>{}<p>{}</p></td><td>{}<p>{}</p></td></tr>",
            escape(&rule.pack_id),
            escape(&rule.effective_date),
            escape(&rule.clause_code),
            escape(&rule.verdict),
            escape(&rule.note)
        );
    }
    html.push_str("</tbody></table><h2>내장 증빙 원문</h2>");
    for leaf in &bundle.leaves {
        if let Some(value) = &leaf.inline_json {
            let _ = write!(
                html,
                "<section><h3>{}</h3><pre>{}</pre></section>",
                escape(&leaf.leaf_id),
                escape(&value.to_string())
            );
        }
    }
    html.push_str("</main></body></html>");
    html
}
