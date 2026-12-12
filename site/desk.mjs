import {makeHwpx} from "./hwpx.mjs";
import {quantities,overlay,handoff,timeline,headerLocation} from "./analysis.mjs";
const $=id=>document.getElementById(id);
const desk=window.reviewDesk, drawing=window.ArchDrawing;
const tool=$("extras"), status=$("tools-status");
let active=null, messageTimer, autoTimer, lastExport, ledger=[], dialogVersion=0;
function showToast(message){
  clearTimeout(messageTimer);
  $("message").textContent=message;
  $("message").hidden=false;
  messageTimer=setTimeout(()=>$("message").hidden=true,6000);
  if(tool.open)status.textContent=message;
}
function download(name,data,type){
  const a=document.createElement("a");
  a.href=URL.createObjectURL(new Blob([data],{type}));
  a.download=name;
  a.click();
  setTimeout(()=>URL.revokeObjectURL(a.href),30000);
}
function clear(){
  lastExport=null;
  $("health").textContent="";
  desk.reset();
}
desk.init({showToast,clearDiffState:clear});
function healthSummary(results){
  return results.map((r,n)=>{
    const problems=r.items.map(item=>item.row+"행 · "+item.name+" · 원본 "+item.declared_total+" / 재계산 "+item.recomputed_total);
    const warnings=r.findings.map(x=>[x.row?x.row+"행":"",x.cell,x.message||x.code].filter(Boolean).join(" "));
    return [(n?"변경":"당초")+" · "+(r.sheet||"시트명 미확인")+" · 머리글 "+headerLocation(r.headers),
      r.summary.item_count+"개 품목 · 오류 "+r.summary.error_count+"개 · 경고 "+r.summary.warning_count+"개",
      ...problems,...warnings].join("\n");
  }).join("\n\n");
}
function finish(){
  if(!active)return;
  active.worker.terminate();
  clearTimeout(active.timer);active=null;
  $("loading").hidden=true;
  $("panel-diff").inert=false;$("tools-open").disabled=false;
}
function compare(sample){
  if(active||desk.busy())return;
  const files=["before","after"].map(n=>$("input-diff-"+n).files[0]);
  const project=sample?"3층 회의실 설계변경":$("input-project-id").value.trim();
  if(!sample&&(!project||files.some(f=>!f)))return showToast("프로젝트명과 당초·변경 XLSX 두 파일을 확인하세요.");
  try{
    const worker=new Worker(new URL("./calc.mjs",import.meta.url),{type:"module"});
    active={worker,timer:setTimeout(()=>{finish();showToast("비교 시간이 초과됐습니다. 내역서를 나눠 다시 시도하세요.");},60000)};
    $("loading").hidden=false;
    $("panel-diff").inert=true;$("tools-open").disabled=true;
    worker.onerror=()=>{if(active?.worker===worker){finish();showToast("계산 모듈을 열 수 없습니다. 최신 브라우저에서 다시 시도하세요.");}};
    worker.onmessage=({data})=>{
      if(active?.worker!==worker)return;
      finish();
      if(data.error)return showToast(data.error);
      try{
        const health=healthSummary(data.health);
        if(!ArchReview.validAmounts(data.diff))throw Error("금액 검증 실패. 기존 검토를 유지합니다.");
        if(desk.current())clear();
        desk.open(data.diff,sample);
        lastExport=data.exportFile;
        $("topbar-project-badge").textContent=project;
        $("health").textContent=health;
        if(data.diff.summary.source_health_error_count)showToast("원본의 계산 오류를 먼저 검토하세요. 아래 원본 검산을 펼쳐 주세요.");
      }catch(e){showToast(e.message);}
    };
    worker.postMessage({sample,files:sample?[]:files,project});
  }catch(e){finish();showToast(e.message);}
}
$("cancel").onclick=()=>{finish();showToast("비교를 취소했습니다.");};
$("btn-run-diff").onclick=()=>compare(false);
$("btn-diff-demo").onclick=()=>compare(true);
for(const id of ["before","after"])$("input-diff-"+id).onchange=e=>$(id+"-file-name").textContent=e.target.files[0]?.name||"파일을 선택하세요";
$("download-xlsx").onclick=()=>{if(lastExport)download("ArchOS-변경내역.xlsx",lastExport,"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");};
$("hide-tools").onclick=()=>tool.close();
tool.onclose=()=>{dialogVersion++;ledger=[];$("ledger").replaceChildren();};
function list(){
  const lines=timeline(ledger,$("lookup").value);
  $("ledger").replaceChildren(...(lines.length?lines:["조건에 맞는 검토 기록이 없습니다."]).map(s=>{
    const p=document.createElement("p");p.textContent=s;return p;
  }));
}
$("lookup").oninput=list;
$("tools-open").onclick=async()=>{
  if(active||desk.busy())return showToast("현재 작업이 끝난 후 열어 주세요.");
  const version=++dialogVersion;
  status.textContent="";
  $("review-extras").hidden=!desk.current();
  tool.showModal();
  if(!desk.current())return;
  const current=desk.current();
  ledger=[current];list();
  try{
    const records=await desk.savedReviews();
    if(version!==dialogVersion)return;
    ledger.push(...records.filter(r=>r.id!==current.id));list();
  }catch{if(version===dialogVersion)status.textContent="저장 기록을 읽지 못해 현재 판만 표시합니다.";}
};
$("print-sheet").onclick=()=>{tool.close();$("rv-preview").click();};
$("meeting").onclick=()=>{tool.close();$("rv-details").click();};
$("hwpx").onclick=()=>{
  try {download("ArchOS-설계변경요약.hwpx",makeHwpx(desk.current()),"application/hwp+zip");}
  catch(e){status.textContent=e.message;}
};
$("handoff").onclick=()=>download("ArchOS-내부인계.csv",handoff(desk.current()),"text/csv;charset=utf-8");
function schedule(){
  clearTimeout(autoTimer);
  if(!$("auto-save").checked||!desk.current()||desk.current().sample||$("rv-save").disabled)return;
  const r=desk.current();
  autoTimer=setTimeout(async()=>{
    if(!active&&desk.current()===r&&!desk.busy()&&!$("rv-save").disabled){
      if(!await desk.save()){
        $("auto-save").checked=false;
        clearTimeout(autoTimer);
        $("save-state").textContent="자동 저장이 중단됐습니다. 저장 공간을 확인하세요.";
      }
    }
  },6000);
}
$("auto-save").onchange=()=>{
  $("save-state").textContent=$("auto-save").checked?"실제 프로젝트의 변경을 6초 뒤에 저장합니다. 샘플은 제외됩니다.":"자동 저장이 꺼졌습니다.";
  schedule();
};
window.addEventListener("archos:change",schedule);
$("erase").onclick=async()=>{
  if(!confirm("이 브라우저에 저장한 모든 ArchOS 검토 판과 도면, 미저장 이전 판도 지울까요? 현재 검토 판만 창에 남습니다."))return;
  $("auto-save").checked=false;schedule();
  try{
    await desk.clearHistory();
    ledger=desk.current()?[desk.current()]:[];list();
    $("save-state").textContent="저장 기록을 지우고 자동 저장을 껐습니다. 현재 창의 작업은 남아 있습니다.";
  }catch(e){status.textContent="지우지 못했습니다. "+e.message;}
};
$("ifc").onchange=async e=>{
  const f=e.target.files[0],out=$("ifc-output");
  out.textContent="";
  if(!f)return;
  try{
    if(f.size>16*1024*1024)throw Error("16MB 이하 파일을 선택하세요.");
    const text=await drawing.deadline(f.text(),15000);
    if($("ifc").files[0]!==f)return;
    const values=quantities(text);
    out.textContent=values.length?"명시된 수량 · 최대 100개\n"+values.join("\n"):"지원하는 명시 수량을 찾지 못했습니다.";
  }catch(err){out.textContent=err.message;}
};
async function raster(file,n){
  if(!file?.size||file.size>64*1024*1024)throw Error("각각 64MB 이하 PDF 두 개를 선택하세요.");
  const pdf=await drawing.load(file);
  try{
    if(!Number.isInteger(n)||n<1||n>Math.min(1500,pdf.numPages))throw Error("양쪽 도면에 있는 쪽 번호를 선택하세요.");
    const page=await drawing.deadline(pdf.getPage(n),10000),original=page.getViewport({scale:1});
    const viewport=page.getViewport({scale:1800/Math.max(original.width,original.height)});
    const c=document.createElement("canvas");
    c.width=Math.ceil(viewport.width);c.height=Math.ceil(viewport.height);
    const ctx=c.getContext("2d");
    await drawing.deadline(page.render({canvasContext:ctx,viewport}).promise,20000);
    return {w:original.width,h:original.height,img:ctx.getImageData(0,0,c.width,c.height)};
  }finally{await drawing.deadline(drawing.destroy(pdf),5000);}
}
const resetOverlay=()=>{$("compared").hidden=true;$("overlay-message").textContent="";};
const controls=["old-plan","new-plan","plan-page","overlay"].map($);
for(const input of controls.slice(0,3))input.onchange=resetOverlay;
$("overlay").onclick=async()=>{
  resetOverlay();controls.forEach(el=>el.disabled=true);
  const message=$("overlay-message"),version=dialogVersion;
  message.textContent="도면 대조 중…";
  try{
    const n=Number($("plan-page").value);
    const a=await raster($("old-plan").files[0],n);
    if(version!==dialogVersion)return;
    const b=await raster($("new-plan").files[0],n);
    if(version!==dialogVersion)return;
    if(Math.abs(a.w-b.w)>.5||Math.abs(a.h-b.h)>.5||a.img.width!==b.img.width||a.img.height!==b.img.height)
      throw Error("도면 크기나 방향이 다릅니다. 같은 출력 설정으로 준비하세요.");
    const result=overlay(a.img.data,b.img.data),c=$("compared");
    c.width=b.img.width;c.height=b.img.height;
    c.getContext("2d").putImageData(new ImageData(result.data,c.width,c.height),0,0);
    c.hidden=false;message.textContent=result.added+result.removed?"빨강은 추가, 파랑은 삭제 후보입니다. 변경 근거는 직접 표시하세요.":"표시할 차이가 없습니다.";
  }catch(e){message.textContent=e.message;}
  finally{controls.forEach(el=>el.disabled=false);if(version!==dialogVersion)resetOverlay();}
};
window.addEventListener("pagehide",()=>{finish();clearTimeout(autoTimer);clearTimeout(messageTimer);});
if(new URL(location.href).searchParams.get("sample")==="1")compare(true);
