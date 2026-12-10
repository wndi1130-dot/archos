use crate::{
    Limits, Result,
    cells::{boolean, integer, rich},
    findings::{finding, summarize},
    invalid, limit,
    package::{Package, Rel, first, target},
    sheet::{self, Grid},
    unsupported,
    xml::{self, DOC, MAIN, MC, Node, Visit},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

fn checked(text: &str) -> Result<&str> {
    if text.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}') {
        Err(invalid(
            "글에 허용되지 않는 제어 문자 또는 대리 문자가 있습니다",
        ))
    } else {
        Ok(text)
    }
}
fn producer(pkg: &mut Package<'_>, rels: &[Rel]) -> Result<String> {
    let Some(i) = pkg.related("", first(rels, "extended-properties")) else {
        return Ok(String::new());
    };
    let root = xml::tree(&pkg.bytes(i)?, None, 1)?;
    let app = root
        .named(
            "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties",
            "Application",
        )
        .next();
    Ok(pytext::char_prefix(
        checked(app.map(|n| n.text.as_str()).unwrap_or_default())?,
        200,
    )
    .into())
}
fn shared(pkg: &mut Package<'_>, part: &str, rels: &[Rel], limits: &Limits) -> Result<Vec<String>> {
    let mut result = Vec::new();
    if let Some(rel) = first(rels, "sharedStrings") {
        let i = pkg.required(part, Some(rel))?;
        xml::walk(&pkg.bytes(i)?, Some((MAIN, "sst")), |event| {
            match event {
                Visit::Start([_], n) if n.is(MAIN, "si") => {
                    if result.len() as u64 >= limits.strings {
                        return Err(limit("공유 문자열 수 상한을 넘었습니다"));
                    }
                    return Ok(2);
                }
                Visit::End([_], n) if n.is(MAIN, "si") => result.push(rich(n, limits)?),
                _ => {}
            }
            Ok(0)
        })?;
    }
    Ok(result)
}
fn compatible<'a>(root: &'a Node, group: &'a str, tag: &'a str) -> impl Iterator<Item = &'a Node> {
    root.named(MAIN, group).flat_map(move |g| {
        g.children.iter().filter_map(move |n| {
            if n.is(MAIN, tag) {
                Some(n)
            } else if n.is(MC, "AlternateContent") {
                n.named(MC, "Fallback")
                    .chain(n.named(MC, "Choice"))
                    .flat_map(|alt| alt.named(MAIN, tag))
                    .next()
            } else {
                None
            }
        })
    })
}
fn formats(pkg: &mut Package<'_>, part: &str, rels: &[Rel]) -> Result<Vec<Value>> {
    let Some(rel) = first(rels, "styles") else {
        return Ok(Vec::new());
    };
    let i = pkg.required(part, Some(rel))?;
    let root = xml::tree(&pkg.bytes(i)?, Some((MAIN, "styleSheet")), 4)?;
    let index = |n: &Node| integer(Some(n.attr("numFmtId").unwrap_or("0")));
    let mut codes = HashMap::new();
    for n in compatible(&root, "numFmts", "numFmt") {
        codes.insert(index(n)?, n.attr("formatCode").unwrap_or_default());
    }
    compatible(&root, "cellXfs", "xf")
        .map(|n| {
            let id = index(n)?;
            Ok(json!({"num_fmt_id":id,"num_fmt_code":codes.get(&id)}))
        })
        .collect()
}
fn links(
    pkg: &mut Package<'_>,
    part: &str,
    rels: &[Rel],
    limits: &Limits,
    out: &mut Vec<Value>,
) -> Result<()> {
    let links = rels.iter().filter(|r| r.suffix() == Some("externalLink"));
    if links.clone().count() as u64 > limits.links {
        return Err(limit("외부 연결 수 상한을 넘었습니다"));
    }
    for r in links {
        let address = if r.external {
            r.target.clone()
        } else {
            pkg.rels(&target(part, &r.target), false)?
                .into_iter()
                .find(|r| r.external)
                .map(|r| r.target)
                .unwrap_or_default()
        };
        out.push(finding(
            "EXTERNAL_LINK",
            "",
            "",
            pytext::char_prefix(checked(&address)?, 500),
        ));
    }
    Ok(())
}
pub fn report(data: &[u8], limits: &Limits) -> Result<Value> {
    let mut pkg = Package::new(data, limits)?;
    pkg.find("[Content_Types].xml")
        .ok_or_else(|| invalid("내용 형식 부분이 없습니다"))?;
    let package_rels = pkg.rels("", true)?;
    let strict = || unsupported("Strict OOXML은 지원하지 않습니다");
    let office = first(&package_rels, "officeDocument").ok_or_else(|| {
        if package_rels.iter().any(|r| {
            r.kind == "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument"
        }) {
            strict()
        } else {
            invalid("통합문서 관계가 없습니다")
        }
    })?;
    if target("", &office.target)
        .to_ascii_lowercase()
        .ends_with(".bin")
    {
        return Err(unsupported("이진 통합문서는 지원하지 않습니다"));
    }
    let i = pkg.required("", Some(office))?;
    let part = pkg.name(i)?.to_owned();
    let root = xml::tree(&pkg.bytes(i)?, None, 2)?;
    if !root.is(MAIN, "workbook") {
        return Err(
            if root.ns == "http://purl.oclc.org/ooxml/spreadsheetml/main" {
                strict()
            } else {
                invalid("통합문서 뿌리 요소가 올바르지 않습니다")
            },
        );
    }
    let date1904 = boolean(root.child("workbookPr").and_then(|n| n.attr("date1904")))?;
    let recalc = boolean(root.child("calcPr").and_then(|n| n.attr("fullCalcOnLoad")))?;
    let nodes: Vec<_> = root
        .named(MAIN, "sheets")
        .flat_map(|n| n.named(MAIN, "sheet"))
        .collect();
    if nodes.len() as u64 > limits.sheets {
        return Err(limit("시트 수 상한을 넘었습니다"));
    }
    let rels = pkg.rels(&part, false)?;
    let by_id: HashMap<_, _> = rels.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut findings = Vec::new();
    if recalc {
        findings.push(finding("RECALC_ON_LOAD", "", "", ""));
    }
    links(&mut pkg, &part, &rels, limits, &mut findings)?;
    let strings = shared(&mut pkg, &part, &rels, limits)?;
    let formats = formats(&mut pkg, &part, &rels)?;
    let mut sheets = Vec::new();
    let mut names = HashSet::new();
    let (mut used, mut expanded_bytes, mut formulas, mut missing) = (0, 0, 0, 0);
    for node in nodes {
        let name = node.attr("name").unwrap_or_default();
        if !(1..=31).contains(&name.chars().count())
            || !names.insert(pytext::casefold(checked(name)?))
        {
            return Err(invalid("시트 이름의 길이 또는 중복이 올바르지 않습니다"));
        }
        let state = node.attr("state").unwrap_or("visible");
        if !matches!(state, "visible" | "hidden" | "veryHidden") {
            return Err(invalid("시트 상태가 올바르지 않습니다"));
        }
        let rel = node
            .attr_ns(DOC, "id")
            .and_then(|id| by_id.get(id).copied());
        let i = pkg.required(&part, rel)?;
        let kind = match rel.and_then(Rel::suffix) {
            Some("worksheet") => "WORKSHEET",
            Some("chartsheet") => "CHARTSHEET",
            _ => "OTHER",
        };
        let grid = if kind == "WORKSHEET" {
            sheet::read(
                &pkg.bytes(i)?,
                &strings,
                formats.len(),
                limits,
                &mut used,
                &mut expanded_bytes,
            )?
        } else {
            Grid::default()
        };
        let (f, m) = summarize(name, state, &grid, &mut findings);
        formulas += f;
        missing += m;
        let mut sheet = json!({"name":name,"state":state,"kind":kind,"part":pkg.name(i)?,"cells":null,"merged":grid.merged,"hidden_rows":grid.rows,"hidden_columns":grid.cols});
        sheet["cells"] = Value::Array(grid.cells);
        sheets.push(sheet);
    }
    let cache = if formulas == 0 {
        "NO_FORMULAS"
    } else if recalc {
        "RECALC_ON_LOAD"
    } else if missing > 0 {
        "SOME_MISSING"
    } else {
        "ALL_CACHED"
    };
    let digest: String = Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mut report = json!({
        "format":"parts-xlsx-read-1", "sha256":digest, "byte_size":data.len(),
        "producer":producer(&mut pkg,&package_rels)?, "date1904":date1904,
        "formula_cache":cache, "cell_formats":formats, "sheets":null, "findings":findings
    });
    report["sheets"] = Value::Array(sheets);
    Ok(report)
}
