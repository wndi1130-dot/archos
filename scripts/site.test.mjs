import assert from "node:assert/strict";
import test from "node:test";
import {readFile} from "node:fs/promises";
import "../crates/arch_web/assets/review-core.js";
import {overlay,quantities,handoff,timeline} from "../site/analysis.mjs";
const {nextEdition}=ArchReview;
test("머리글이 한 줄일 때 중복 표기를 없애고 추적할 수 없을 때 명시함",async()=>{
  const {headerLocation}=await import("../site/analysis.mjs");
  assert.equal(headerLocation([1,1]),"1행");
  assert.equal(headerLocation([3,4]),"3~4행");
  assert.equal(headerLocation(null),"위치 미확인");
});

test("PDF 두 판의 추가·삭제 및 크기 불일치를 구분함",()=>{
  const page=colors=>Uint8ClampedArray.from(colors.flatMap(v=>[v,v,v,255]));
  const d=overlay(page([255,0,0]),page([0,255,0]));
  assert.deepEqual([d.added,d.removed],[1,1]);assert.ok(d.data[0]>d.data[2]);assert.ok(d.data[4]<d.data[6]);
  assert.throws(()=>overlay(page([1]),page([1,1])));
});
test("IFC 명시 수량만 추출하고 단위 참조와 소수 문자열을 보존함",()=>{
  const sample="ISO-10303-21;HEADER;FILE_SCHEMA(('IFC4'));ENDSEC;DATA;#12=IFCQUANTITYAREA('NetArea',$,#55,12.300,$);/* #11=IFCQUANTITYCOUNT('skip',$,$,2.0); */ENDSEC;END-ISO-10303-21;";
  assert.deepEqual(quantities(sample),["#12 · 면적 · NetArea  12.300  (#55)"]);
  assert.throws(()=>quantities("not IFC"));
});
test("인계 CSV는 수식과 줄바꿈을 비활성화하고 내부 메모를 제외함",()=>{
  const rev=nextEdition({project:" =test",rows:[{status:"ADDED",name:"@bad",before_amount:"0",after_amount:"20",delta_amount:"20"}]},null,false);
  rev.meetings.push({id:rev.groups[0].id,title:"@bad",basis:rev.basis,pdf:"",page:1,box:null,total:"+20원",items:[0],author:"+bad",note:"안내\n다음",time:"오늘",state:"보류"});
  rev.groups[0].memo="외부비공개";
  const csv=handoff(rev);
  assert.match(csv,/' =test/);assert.match(csv,/'@bad/);assert.match(csv,/'\+bad/);
  assert.doesNotMatch(csv,/외부비공개/);assert.equal(csv.split("\n").length,2);
  assert.equal(timeline([{},rev],"보류").length,1);assert.equal(timeline([rev],"무관").length,0);
});
test("홈페이지 로컬 경로와 웹 검토 모듈의 연결을 확인함",async()=>{
  const html=await readFile("site/index.html","utf8");
  assert.match(html,/review\.html\?sample=1/);assert.match(html,/application\/ld\+json/);
  const review=await readFile("site/review.html","utf8");
  assert.match(review,/connect-src 'self'/);assert.doesNotMatch(review,/archos-session|https?:\/\/[^"]+\.js"/);
});
test("품목 묶음과 금액이 바뀌면 과거의 동의를 새 인계표에 싣지 않음",()=>{
  const r=nextEdition({project:"P",rows:["100","900"].map((delta_amount,i)=>({name:"항목"+i,status:"ADDED",delta_amount}))},null,false);
  const g=r.groups[0];
  r.meetings.push({id:g.id,title:g.title,items:[0],page:g.page,box:g.box,pdf:r.pdfId,total:"+100원",basis:r.basis,state:"동의"});
  assert.match(handoff(r),/동의/);
  g.items.push(1);r.groups.pop();
  assert.doesNotMatch(handoff(r),/동의/);
});
test("도면 첫 렌더 실패와 교체 중단에서 기존 도면을 복구하고, 성공 후에만 교체함",async()=>{
  const seq=[];
  const view={release(){},select(g){seq.push(g);},async attach(file){this.ok=file!=="bad";}};
  await assert.rejects(ArchReview.tryDrawing(view,"bad",{},2,"old",1,()=>true));
  assert.deepEqual(seq,[2,1]);
  assert.equal(await ArchReview.tryDrawing(view,"new",{},3,"old",1,()=>false),false);
  assert.equal(await ArchReview.tryDrawing(view,"new",{},3,"old",1,()=>true),true);
});
test("저장소를 비우면 현재 검토 판의 저장 시각도 지워짐",()=>{
  const r={saved:"2026-12-12",pdfId:"plan"};
  ArchReview.markUnsaved(r);
  assert.deepEqual(r,{pdfId:"plan"});
});
test("WASM 빌드와 일치 확인이 만든 사람 PC의 드라이브 경로에 기대지 않음",async()=>{
  for(const f of ["scripts/build_wasm.ps1","scripts/verify_wasm_parity.mjs","crates/arch_wasm_boq/examples/native_parity_dump.rs"]){
    assert.doesNotMatch(await readFile(f,"utf8"),/["'][A-Za-z]:[\\/]/,f);
  }
});
