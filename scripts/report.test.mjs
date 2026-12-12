import assert from "node:assert/strict";
import test from "node:test";
import "../crates/arch_web/assets/review-core.js";
import "../crates/arch_web/assets/report.js";

const { project } = globalThis.ArchBrief;
test("발주처 문구만 명사형으로 표시하고 설계자의 원문을 보존한다",()=>{
  const x=fixture();
  const original="벽체가 12㎡ 늘었습니다. 출입문을 추가했습니다.\n면적이 줄었습니다.";
  x.groups[0].note=original;
  assert.equal(project(x).entries[0].note,"벽체가 12㎡ 늘어남. 출입문을 추가함.\n면적이 줄어듦.");
  assert.equal(x.groups[0].note,original);
  assert.equal(ArchBrief.reportText("‘확인했습니다’는 인용임. 단가 조정 필요"),"‘확인했습니다’는 인용임. 단가 조정 필요");
});
function fixture(){
  const rows=["660000","360000","-800000","0"].map((delta_amount,i)=>({
    name:"공종 "+(i+1),delta_amount,before_amount:"1000000",after_amount:String(1000000+Number(delta_amount)),before_qty:"12",after_qty:"14",unit:"㎡"
  }));
  return { project:"송정", number:2, sample:false, basis:"직접공사비",excluded:"소방 별도",
    pdfId:"local",pdfName:"개인경로-비공개.pdf",meetings:[{author:"참석자 비공개"}],
    diff:{summary:{delta_total:"220000",before_total:"1000000",after_total:"1220000",source_health_error_count:0}},
    rows,groups:rows.map((r,i)=>({
      title:r.name,id:String(i),items:[i],depends:[],confirmed:i===0,featured:i<2,
      note:i===0?"벽체 조정":"확인 전 비공개",memo:"내부 비공개",box:[0,0,.5,.5],page:1
    }))};
}

test("순액·증감·미확인·기타 금액과 건수를 별도로 대조한다",()=>{
  const m=project(fixture());
  assert.deepEqual(m.total,{plus:"1020000",minus:"-800000",net:"220000",checked:"660000",pending:"-440000",pendingCount:3});
  assert.deepEqual(m.other,{count:2,plus:"0",minus:"-800000",net:"-800000"});
  assert.equal(m.purpose,"협의용");
});
test("발주처용 데이터에 내부 정보와 미확인 설명이 들어가지 않는다",()=>{
  const view=project(fixture());
  assert.match(JSON.stringify(view),/벽체 조정/);
  assert.doesNotMatch(JSON.stringify(view),/비공개|참석자|내부/);
});
test("금액 불일치, 중복 또는 누락, 확인 근거 손실은 출력 전에 차단한다",()=>{
  for(const mutate of [
    x=>x.diff.summary.after_total="1220000.01",x=>x.diff.summary.delta_total="100",
    x=>x.groups[0].items.push(2),x=>x.groups.pop(),x=>x.groups[0].box=null,
    x=>x.groups[0].note=" ",x=>x.groups.forEach(g=>g.featured=true),x=>x.rows[0].after_amount="123",
    x=>x.groups[0].page=-1,x=>x.number="잘못된 판",x=>x.diff.summary.source_health_error_count=-1,
    x=>x.groups.forEach(g=>g.featured=false)
  ]){
    const x=fixture();mutate(x);assert.throws(()=>project(x));
  }
});
test("같은 수량과 다른 단가는 단가 변동만 초안에 넣는다",()=>{
  const door={name:"갑종 방화문",unit:"EA",before_qty:"6",after_qty:"6.00",
    before_unit_price:"250000",after_unit_price:"300000",delta_amount:"300000"};
  assert.equal(ArchReview.factDraft([door]),"갑종 방화문 단가 변동 · +300,000원");
  assert.equal(ArchReview.changeKind({...door,after_qty:"7"}),"수량·단가 변동");
  assert.equal(ArchReview.changeKind({...door,status:"REMOVED"}),"삭제");
  assert.equal(ArchReview.changeKind({...door,status:"ADDED"}),"신규");
});
test("확인이 끝나도 산식 오류·미정인 범위·미정인 기준이 남으면 협의용",()=>{
  const x=fixture();
  for(const g of x.groups){g.confirmed=true;g.note="근거 확인";}
  assert.equal(project(x).purpose,"검토용");
  for(const alter of [r=>r.excluded="",r=>r.basis="금액 기준 미확인",r=>r.diff.summary.source_health_error_count=1]){
    const y=structuredClone(x);alter(y);assert.equal(project(y).purpose,"협의용");
  }
});
