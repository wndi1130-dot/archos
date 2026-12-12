import test from "node:test";
import assert from "node:assert/strict";
import "../crates/arch_web/assets/review-core.js";
import "../crates/arch_web/assets/report.js";
import { makeHwpx } from "../site/hwpx.mjs";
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
function members(bytes){
  const v=new DataView(bytes.buffer);
  const out=new Map(), decode=b=>new TextDecoder().decode(b);
  let p=0;
  while(v.getUint32(p,true)===0x04034b50){
    assert.equal(v.getUint16(p+8,true),0);
    const size=v.getUint32(p+18,true),nl=v.getUint16(p+26,true),el=v.getUint16(p+28,true);
    const name=decode(bytes.slice(p+30,p+30+nl)),start=p+30+nl+el;
    out.set(name,decode(bytes.slice(start,start+size)));
    p=start+size;
  }
  assert.equal(v.getUint32(p,true),0x02014b50);
  return out;
}
test("한글 요약은 실제 발주처 투영만 사용하고 스타일과 구역을 포함함",()=>{
  const r=fixture();r.groups[0].note="도장 & 벽체 <조정>했습니다.";
  const result=makeHwpx(r),m=members(result);
  assert.equal(m.get("mimetype"),"application/hwp+zip");
  assert.match(m.get("Contents/content.hpf"),/Contents\/header.xml/);
  assert.match(m.get("Contents/header.xml"),/hh:charPr/);
  assert.match(m.get("Contents/header.xml"),/charProperties itemCnt="16"/);
  assert.match(m.get("Contents/header.xml"),/charPr id="8" height="2400"/);
  const xml=m.get("Contents/section0.xml");
  assert.match(xml,/hp:secPr/);assert.match(xml,/도장 &amp; 벽체 &lt;조정&gt;함/);
  assert.match(xml,/220,000원/);assert.match(xml,/-440,000원/);
  assert.doesNotMatch([...m.values()].join(""),/비공개|개인경로|lastsaveby/);
});
test("품목 합계가 다르면 파일을 만들지 않음",()=>{
  const r=fixture();r.diff.summary.delta_total="1";
  assert.throws(()=>makeHwpx(r),/일치하지/);
});
