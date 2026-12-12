(() => {
  "use strict";
  const { money, fmt, amount, totals, checkGroups } = ArchReview;
  const esc = value => String(value ?? "").replace(/[&<>"']/g, c =>
    ({"&":"&amp;", "<":"&lt;", ">":"&gt;", '"':"&quot;", "'":"&#39;"})[c]);
  const unsigned = value => fmt(money([value])).replace(/^\+/, "");
  const two = n => String(n).padStart(2,"0");
  // Only change recognised sentence endings. Retain the original note in the review.
  const endings = new Map([
    ["늘었습니다","늘어남"],["줄었습니다","줄어듦"],["늘어났습니다","늘어남"],
    ["늘어납니다","늘어남"],["줄어듭니다","줄어듦"],["줄어들었습니다","줄어듦"],
    ["했습니다","함"],["하였습니다","함"],["합니다","함"],["됩니다","됨"],
    ["되었습니다","됨"],["됐습니다","됨"],["있습니다","있음"],["없습니다","없음"],
    ["입니다","임"],["바뀌었습니다","바뀜"],["낮아졌습니다","낮아짐"],["높아졌습니다","높아짐"],
    ["생겼습니다","생김"],["필요합니다","필요함"],["해야 합니다","해야 함"]
  ]);
  const endingPattern = new RegExp("("+[...endings.keys()].sort((a,b)=>b.length-a.length).join("|")+")(?=[.。]?(?:\\s|$))","g");
  function reportText(value) {
    return value.replace(endingPattern,match=>endings.get(match));
  }

  // Only fields approved for the recipient enter this projection. Do not pass a
  // workbook, local filename, internal meeting or an unapproved note to the template.
  function project(rev) {
    if (!checkGroups(rev)) throw Error("누락되거나 중복된 품목을 확인하세요.");
    const total = totals(rev);
    const s = rev.diff.summary;
    if (money([s.delta_total]) !== total.net ||
        money([total.checked, total.pending]) !== total.net ||
        money([s.before_total, total.net]) !== money([s.after_total])) {
      throw Error("내역서의 변경 전후 합계와 증감액이 일치하지 않습니다.");
    }
    const entries=rev.groups.filter(g=>g.featured).sort((a,b)=>Number(b.confirmed)-Number(a.confirmed));
    if(!Number.isSafeInteger(rev.number)||rev.number<1||!Number.isSafeInteger(s.source_health_error_count??0)||
        (s.source_health_error_count??0)<0)throw Error("판 번호와 원본 검산 결과를 확인하세요.");
    if (!entries.length || entries.length>3) throw Error("핵심 항목을 1~3건 선택하세요.");
    const rest=rev.groups.filter(g=>!g.featured);
    const others=rest.flatMap(g=>g.items.map(i=>rev.rows[i].delta_amount));
    const errorCount=s.source_health_error_count||0;
    const partial=total.pendingCount||rev.basis==="금액 기준 미확인"||!rev.excluded||errorCount;
    return {
      project:rev.project, edition:rev.number, sample:rev.sample, purpose:partial?"협의용":"검토용",
      count:rev.groups.length, basis:rev.basis, excluded:rev.excluded, errorCount, total,
      before:unsigned(s.before_total),after:unsigned(s.after_total),
      other:{count:rest.length,net:money(others),plus:money(others.filter(x=>!x.startsWith("-"))),
        minus:money(others.filter(x=>x.startsWith("-")))},
      entries:entries.map(g=>{
        if(g.confirmed && (!g.box || !g.note.trim() || !rev.pdfId)) throw Error("확인한 항목의 도면과 사유를 다시 지정하세요.");
        if(g.box&&(!Number.isSafeInteger(g.page)||g.page<1))throw Error("도면 쪽 번호를 확인하세요.");
        const costs=key=>money(g.items.map(i=>rev.rows[i][key]));
        const before=costs("before_amount"), after=costs("after_amount");
        if(money([before,amount(rev,g)])!==after)throw Error("선택한 공종의 당초·변경 금액이 맞지 않습니다.");
        return {title:g.title, page:g.page, box:g.box, confirmed:g.confirmed,before,after,
          note:g.confirmed?reportText(g.note.trim()):"", delta:fmt(amount(rev,g)),
          rows:g.items.map(i=>{
            const r=rev.rows[i];
            return {name:r.name, kind:ArchReview.changeKind(r), before:r.before_qty==null?"–":r.before_qty+(r.before_unit||r.unit),
              after:r.after_qty==null?"–":r.after_qty+r.unit, delta:fmt(r.delta_amount)};
          })};
      })
    };
  }
  function overview(model) {
    const {total:t,count}=model;
    const checked=count-t.pendingCount;
    return '<section class="br-overview" aria-label="금액 요약">'+
      '<div class="br-total"><span>공사비 증감</span><strong>'+fmt(t.net)+'</strong>'+
      '<div>증액 '+fmt(t.plus)+'<i></i>감액 '+fmt(t.minus)+'</div></div>'+
      '<div class="br-progress"><div><b>전체 '+count+'건</b><span>검토 현황 · 건수 기준</span></div>'+
      '<div class="br-track" aria-hidden="true"><i style="width:'+checked/count*100+'%"></i></div>'+
      '<div><span class="br-checked">확인 완료　'+checked+'건</span><strong>'+fmt(t.checked)+'</strong></div>'+
      '<div><span class="br-pending">확인 중　'+t.pendingCount+'건</span><strong>'+fmt(t.pending)+'</strong></div></div></section>';
  }
  function comparison(entry) {
    const values=[entry.before,entry.after];
    // Only bar lengths use approximate numbers. Labels retain the original decimal precision.
    const max=Math.max(...values.map(Number));
    if(!Number.isFinite(max)||max<=0||values.some(x=>x.startsWith("-")))return "";
    return '<div class="br-comparison"><b>해당 변경 건의 공사비</b>'+values.map((value,i)=>
      '<div><span>'+(i?"변경":"당초")+'</span><strong>'+unsigned(value)+'</strong></div>'+
      '<div class="br-cost-bar" aria-hidden="true"><i style="width:'+Number(value)/max*100+'%"></i></div>'
    ).join("")+'</div>';
  }
  function item(entry,image,i,single) {
    const source=image?'<figure><div class="br-crop"><img alt="선택한 변경 위치" src="'+image+'"></div>'+
      '<figcaption>도면 '+entry.page+'쪽　/　선택 영역</figcaption></figure>':"";
    const rows=entry.rows.map(r=>'<tr><th scope="row">'+esc(r.name)+(r.kind==="수량 변동"?"":'<small>'+esc(r.kind)+'</small>')+'</th><td>'+esc(r.before)+'</td><td>'+
      esc(r.after)+'</td><td>'+r.delta+'</td></tr>').join("");
    const status=entry.confirmed?"확인 완료":"확인 중";
    const pending=image?"변경 사유 확인 중":"도면 위치와 변경 사유 확인 중";
    return '<article data-brief-item class="'+(image?"br-illustrated":"br-text")+'">'+source+
      '<div class="br-detail"><div class="br-title"><span>'+two(i+1)+'</span><h3>'+esc(entry.title)+'</h3><strong>'+entry.delta+'</strong></div>'+
      '<div class="br-reason"><b class="'+(entry.confirmed?"br-checked":"br-pending")+'">'+status+'</b>'+
      '<span>'+esc(entry.confirmed?entry.note:pending)+'</span></div>'+
      (single&&!image?comparison(entry):"")+
      '<table><thead><tr><th scope="col">공종·품목</th><th scope="col">당초</th><th scope="col">변경</th>'+
      '<th scope="col">증감액</th></tr></thead><tbody>'+rows+'</tbody></table></div></article>';
  }
  function page(model,images) {
    const {entries,other,project,edition,sample}=model;
    const identity=sample?"3층 회의실 설계변경":"설계변경 설명서";
    const issue=model.errorCount?"원본 내역서 산식 오류 "+model.errorCount+"건 발견. 금액 재확인 필요":"";
    const rest=other.count?'<div class="br-other"><b>그 외 변경 '+other.count+'건</b><span>증액 '+fmt(other.plus)+'　·　감액 '+fmt(other.minus)+'</span><strong>'+fmt(other.net)+'</strong></div>':"";
    return '<div id="rv-sheet" data-count="'+entries.length+'" data-ready="false">'+
      '<header class="br-mast"><b>ArchOS</b><span>설계변경 설명서</span><em>'+(sample?"예시　·　":"")+model.purpose+'</em><strong>제'+edition+'판</strong></header>'+
      '<div class="br-intro"><h1>'+identity+'</h1><div class="br-project">'+esc(project)+'</div></div>'+
      '<div class="br-scope"><span>'+esc(model.basis)+'</span><b>당초 '+model.before+'</b><span aria-hidden="true">→</span><b>변경 '+model.after+'</b></div>'+
      overview(model)+
      '<div class="br-section"><h2>주요 변경 내역</h2><span>전체 '+model.count+'건 중 '+entries.length+'건</span></div>'+
      '<div class="br-entries">'+entries.map((e,i)=>item(e,images[i],i,entries.length===1)).join("")+'</div>'+
      '<div class="br-end">'+rest+'<div class="br-disclosure"><div><b>별도 검토 범위</b><span>'+
      esc(model.excluded?reportText(model.excluded):"미포함 공종 확인 필요")+'</span></div>'+
      (issue?'<div><b>금액 확인</b><span>'+issue+'</span></div>':"")+'</div></div>'+
      '<footer><span>내역서 비교용 자료로, 공식 승인이나 계약 변경을 대신하지 않음</span><b>01 / 01</b></footer></div>';
  }
  function fit(sheet) {
    const over=el=>el.scrollWidth>el.clientWidth+1||el.scrollHeight>el.clientHeight+1;
    for(const density of ["regular","compact","dense"]){
      sheet.dataset.density=density;
      if(!over(sheet)&&![...sheet.querySelectorAll("table, td, th, .br-crop, .br-detail, .br-total, .br-progress")].some(over))return true;
    }
    return false;
  }
  async function preview(rev,crop,body,active) {
    const model=project(rev),images=[];
    for(const entry of model.entries){
      if(!active())return;
      const image=entry.box?await crop(entry):"";
      if(!active())return;
      if(entry.box&&!image)throw Error("지정된 도면을 모두 연 뒤 다시 시도하세요.");
      images.push(image);
    }
    body.innerHTML='<div class="br-tools"><span id="rv-print-hint" role="status">한 장에 맞는지 확인 중…</span>'+
      '<button id="br-scale" type="button">원래 크기</button><button id="rv-print" class="btn btn-primary" disabled>인쇄 · PDF 저장</button></div>'+
      '<div class="br-view"><div class="br-frame">'+page(model,images)+'</div></div>';
    const sheet=body.querySelector("#rv-sheet"), hint=body.querySelector("#rv-print-hint");
    const office=document.getElementById("office")?.value.trim();
    if(office)sheet.querySelector(".br-mast b").textContent=office;
    const colors={navy:"#00306b",pine:"#145344",plum:"#552e58"};
    const tone=document.getElementById("tone")?.value;
    if(Object.hasOwn(colors,tone))sheet.style.setProperty("--navy",colors[tone]);
    const print=body.querySelector("#rv-print"), scale=body.querySelector("#br-scale");
    const view=body.querySelector(".br-view"), frame=body.querySelector(".br-frame");
    const assets=[...sheet.querySelectorAll("img")].map(img=>img.decode());
    for(const w of [400,700])assets.push(document.fonts.load(w+' 12pt ArchBrief',"변경").then(fonts=>{
      if(!fonts.length)throw Error("보고서 글꼴을 불러오지 못했습니다.");
    }));
    await ArchDrawing.deadline(Promise.all(assets),20000);
    if(!active())return;
    const ok=fit(sheet);
    sheet.dataset.ready=String(ok);
    print.disabled=!ok;
    hint.textContent=ok?"A4 한 장　·　내부 메모와 미확인 설명은 제외됩니다.":
      "한 장을 넘었습니다. 핵심 항목 수를 줄이거나 긴 설명을 다듬어 주세요.";
    print.onclick=()=>{if(active()&&ok)window.print();};
    let original=false;
    function resize() {
      const k=Math.min(1,view.clientWidth/sheet.offsetWidth);
      scale.hidden=k>=1;
      const ratio=original?1:k;
      frame.style.width=sheet.offsetWidth*ratio+"px";
      frame.style.height=sheet.offsetHeight*ratio+"px";
      sheet.style.transform="scale("+ratio+")";
      scale.textContent=original?"폭 맞춤":"원래 크기";
    }
    scale.onclick=()=>{original=!original;resize();};
    const watcher=new ResizeObserver(resize);
    watcher.observe(view);
    body.closest("dialog").addEventListener("close",()=>watcher.disconnect(),{once:true});
    resize();
  }
  globalThis.ArchBrief={preview,project,reportText};
})();
