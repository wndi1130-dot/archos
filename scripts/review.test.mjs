import test from "node:test";
import assert from "node:assert/strict";
import "../crates/arch_web/assets/review-core.js";
const { totals, nextEdition, checkGroups, invalidate, money, suggest, visibleRows } = globalThis.ArchReview;
test("상쇄되는 SAME 오류와 항목별 금액 불일치를 거부함",()=>{
 const row={status:"SAME",before_amount:"100",after_amount:"100",delta_amount:"0"};
 assert.equal(ArchReview.validAmounts({rows:[row]}),true);
 assert.equal(ArchReview.validAmounts({rows:[{...row,after_amount:"101",delta_amount:"1"},{...row,after_amount:"99",delta_amount:"-1"}]}),false);
 assert.equal(ArchReview.validAmounts({rows:[{...row,status:"CHANGED",delta_amount:"1"}]}),false);
 assert.equal(ArchReview.validAmounts({rows:[{...row,before_qty:10}]}),false);
 assert.equal(ArchReview.fmt("-0"),"0원");assert.equal(ArchReview.fmt("0.00"),"0원");
});
const row = (name, amount, idx) => ({name, line_key:name, status:"CHANGED", unit:"㎡", before_row:idx, after_row:idx,
  delta_amount:amount, before_qty:"80", after_qty:"92", path:[], reason_tags:[]});
const diff = {project:"P1", before_source:{sha256:"1".repeat(64)},after_source:{sha256:"2".repeat(64)}, before_sheet:"A", after_sheet:"B", rows:[row("칸막이벽","660000",1),row("수성도장","360000",2),row("마감","-800000",3)]};
function ready(){
  const x=nextEdition(diff,null,false);
  for(const g of x.groups) Object.assign(g,{confirmed:true,note:"확인",box:[0,0,.5,.5],page:1});
  x.pdfId="doc1";
  return x;
}
test("정확한 부호별 합계와 미확인 금액 분리",()=>{
 const r=ready(); r.groups[2].confirmed=false;
 assert.deepEqual(totals(r),{plus:"1020000",minus:"-800000",net:"220000",checked:"1020000",pending:"-800000",pendingCount:1});
 assert.equal(money(["1000000000000000000000.011","-0.009","-1"]), "999999999999999999999.002");
 assert.throws(()=>money(["?"]));
});
test("연관 공종을 포함해 확인 해제, 순환도 종료",()=>{
 const r=ready(); r.groups[1].depends=[r.groups[0].id];r.groups[0].depends=[r.groups[1].id];
 invalidate(r,r.groups[0].id);
 assert.deepEqual(r.groups.map(g=>g.confirmed),[false,false,true]);
});
test("판 변경 시 근거 변경, 중복 대응, 다른 프로젝트, 샘플을 분리",()=>{
 const r=ready();r.groups[1].depends=[r.groups[0].id];
 const d=structuredClone(diff);d.rows[0].after_qty="99";
 assert.deepEqual(nextEdition(d,r,false,true).groups.map(g=>g.confirmed),[false,false,true]);
 assert.ok(nextEdition(diff,r,false,true).groups.every(g=>g.confirmed));
 assert.ok(nextEdition(diff,r,true).groups.every(g=>!g.confirmed));
 assert.ok(nextEdition({...diff,project:"다른 현장"},r,false).groups.every(g=>!g.confirmed));
 const duplicate=nextEdition({...diff,rows:[...diff.rows,diff.rows[0]]},r,false,true);
 assert.equal(duplicate.groups.filter(g=>g.confirmed).length,1);
 assert.ok(r.groups.every(g=>g.confirmed));
});
test("공사 ID만 같은 경우와 다른 파일은 기존 도면·설명과 분리",()=>{
 const r=ready();const next={...diff,before_source:{sha256:"3".repeat(64)}};
 for(const v of [nextEdition(diff,r,false),nextEdition(next,r,false,true),nextEdition({...diff,before_source:{}},r,false,true)]){
   assert.equal(v.pdfId,"");assert.ok(v.groups.every(g=>!g.confirmed&&!g.note&&!g.box));
 }
 const linked=nextEdition({...diff,before_source:diff.after_source},r,false,true);
 assert.ok(linked.groups.every(g=>!g.confirmed&&g.recheck));
 assert.equal(linked.pdfId,"doc1");assert.equal(linked.number,2);
});
test("저장 후 고친 임시 판에는 저장 시각이 남지 않는다",()=>{
 const r=ready();r.saved="2026-12-12";r.meetings.push({note:"검토"});
 const copy=ArchReview.unsavedCopy(r);
 assert.equal(copy.saved,undefined);assert.notEqual(copy.id,r.id);
 assert.equal(copy.meetings[0].note,"검토");assert.equal(r.saved,"2026-12-12");
});
test("누락·중복 방지와 확인 전 설명",()=>{
 const r=ready();assert.ok(checkGroups(r));r.groups[0].items.push(1);assert.ok(!checkGroups(r));
 assert.match(suggest(diff.rows[0]),/높이/);assert.equal(visibleRows({...diff,rows:[{status:"SAME",needs_human:false}]}).length,0);
});
