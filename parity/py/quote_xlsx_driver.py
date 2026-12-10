# rust-exception: existing XLSX·견적 기준 패키지로 독립 연결 시험을 만든다.
"""합성 XLSX 두 판의 실제 바이트를 양쪽 구현에 그대로 전달한다."""
from decimal import Decimal
import json
from pathlib import Path
import sys
from xml.sax.saxutils import escape

repo=Path(sys.argv[1])
sys.path[:0]=[str(repo / name) for name in ("parts_estimate_20261015","parts_estimate_sheet_20261015","parts_reader_xlsx_20261015","parts_reader_xlsx_20261015/tests")]
import test_xlsx_read as fixture
import cost_fill
import cost_pair
import cost_statement as stmt
import estimate_change
import estimate_ledger as ledger
import estimate_money
import estimate_sheet
import xlsx_read

def workbook(rows):
    def cell(v):
        return ('<c t="inlineStr"><is><t>'+escape(v)+'</t></is></c>' if isinstance(v,str)
                else f'<c><v>{v}</v></c>')
    head=["품명","규격","단위","수량","재료비단가","노무비단가","경비단가","합계금액"]
    xml="".join("<row>"+"".join(cell(v) for v in row)+"</row>" for row in [head,*rows])
    return fixture.pack(fixture.parts(fixture.S("내역",xml)))

def run():
    policy=estimate_money.make_policy("HALF_UP","1","SUM_OF_COMPONENTS")
    frame=stmt.make_sheet(label="공사",sections=[stmt.make_section("A",label="본관")],rates={})
    template=stmt.make_template(label="직접비",rows=[stmt.make_row("COST",label="직접비",kind="INPUT")])
    plan=cost_fill.make_plan(label="전체",rules=[cost_fill.make_rule("ALL",section_id="A",routes={k:"COST" for k in estimate_money.COMPONENTS})])
    before=workbook([["바닥","표준","m",2,30,10,1,82],["벽","표준","m",1,10,4,0,14]])
    after=workbook([["바닥","표준","m",3,30,10,1,123],["천장","표준","m",1,20,4,0,24]])
    options=dict(project="P",policy=policy,template=template,plan=plan,label="두 판 비교",pack=None)
    def revision(data,side,name,parent=None):
        spec=dict(file_name=name+".xlsx",label=name,sheet="내역",frame=frame)
        options[side]=spec
        report=xlsx_read.read_xlsx(data)
        parsed=estimate_sheet.parse_sheet(report,spec["sheet"])
        def total(k):
            v=parsed["totals"][k]
            return None if v is None else Decimal(v)
        source=ledger.make_import_source("P",file_sha256=report["sha256"],file_name=spec["file_name"],
            source_format="XLSX",byte_size=len(data),producer=report["producer"],formula_cache=report["formula_cache"],
            declared_total=total("declared_total"),recomputed_total=total("recomputed_total"),findings=report["findings"])
        iid=ledger.record_id(source)
        rows=estimate_sheet.ledger_lines(parsed,import_source=iid)
        snap=ledger.make_snapshot("P","ORIGINAL" if parent is None else "CHANGE",label=name,parent=parent,policy=policy,lines=rows,import_source=iid)
        return dict(import_=source,parsed=parsed,snapshot=snap)
    def renamed(r):
        return {"import":r["import_"],"parsed":r["parsed"],"snapshot":r["snapshot"]}
    b=renamed(revision(before,"before","당초"))
    a=renamed(revision(after,"after","변경",ledger.record_id(b["snapshot"])))
    changes=estimate_change.change_table(b["snapshot"],a["snapshot"])
    cost=cost_pair.pair(template,plan,before_frame=frame,after_frame=frame,before_snapshot=b["snapshot"],after_snapshot=a["snapshot"],label=options["label"])
    assert not cost["blocked"] and cost["comparison"]["rows"][0]["total_delta"]=="51"
    result=dict(before=b,after=a,changes=changes,cost=cost)
    case=json.dumps(dict(before=before.hex(),after=after.hex(),options=options,ok=result),ensure_ascii=False,separators=(",",":"))
    if len(sys.argv)>2:
        Path(sys.argv[2]).write_text(case+"\n",encoding="utf-8",newline="\n")
    else:
        print(case)
run()
