(() => {
  "use strict";
  const {money,fmt,amount,totals,checkGroups,nextEdition,invalidate,fresh,suggest}=ArchReview;
  const $=name=>document.getElementById("rv-"+name);
  const by=id=>document.getElementById(id);
  const esc=v=>String(v??"").replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
  const source=(r,d)=>[r.before_row&&d.before_sheet+" "+r.before_row+"행",r.after_row&&d.after_sheet+" "+r.after_row+"행"].filter(Boolean).join(" → ");
  const lines=g=>g.items.map(i=>rev.rows[i]);
  const group=()=>rev?.groups.find(g=>g.id===selected);
  const sum=g=>amount(rev,g);
  const value=g=>fmt(sum(g));
  const status=g=>g.confirmed?"확인":g.recheck?"재확인":"미확인";
  const featured=()=>rev.groups.filter(g=>g.featured);
  const session=document.querySelector('meta[name="archos-session"]')?.content;
  const web=!session;
  const dbName=web?"archos-pages-review-v1":"archos-design-review";
  let rev=null, selected="", drawing, notify, clear, pdf=null, pending=null, dirty=false, token=0;
  let memory=[], activeAI=null, modal=0, dbPromise, saving=null;
  const db=()=>dbPromise ||= new Promise((resolve,reject)=>{
    const req=indexedDB.open(dbName,1);
    req.onupgradeneeded=()=>{for(const name of ["revisions","drawings"])req.result.createObjectStore(name);};
    req.onsuccess=()=>resolve(req.result);
    req.onerror=()=>reject(req.error);
    req.onblocked=()=>reject(Error("다른 창의 저장 작업을 확인하세요."));
  });
  async function transaction(stores,write,fn) {
    const data=await ArchDrawing.deadline(db(),6000);
    const tx=data.transaction(stores,write?"readwrite":"readonly");
    return new Promise((resolve,reject)=>{
      const timer=setTimeout(()=>{try{tx.abort();}catch{}},30000);
      tx.oncomplete=()=>{clearTimeout(timer);resolve(request?.result);};
      tx.onabort=()=>{clearTimeout(timer);reject(tx.error||Error("저장이 중단됐습니다."));};
      const request=fn(...stores.map(s=>tx.objectStore(s)));
    });
  }
  function snapshot() {
    if(!rev)return;
    if(dirty){
      const copy=ArchReview.unsavedCopy(rev);
      copy.series=rev.series||rev.id;
      const inFlight=saving?.target===rev&&saving.fingerprint===JSON.stringify(rev);
      memory.push({rev:copy,pdf,saveId:inFlight?saving.id:null});
    }
    pending={rev,pdf};
  }
  function updateSummary(){
    const t=totals(rev);
    $("stats").innerHTML=[["전체 증감",t.net],["증액",t.plus],["감액",t.minus],["확인한 금액",t.checked],["확인 중 "+t.pendingCount+"건",t.pending]]
      .map(([title,v])=>'<div><span>'+title+'</span><strong>'+fmt(v)+'</strong></div>').join("");
    $("count").textContent="변경 "+rev.groups.length+"건";
    $("caption").textContent=(rev.sample?"샘플　·　3층 회의실 설계변경":rev.project+"　·　"+rev.diff.before_source.file_name+" → "+rev.diff.after_source.file_name)+"　/　"+rev.number+"판";
    $("caption").title=$("caption").textContent;
    const prior=memory.filter(s=>s.rev.series===rev.series).length;
    $("save").textContent=saving?"저장 중…":dirty?(prior?"이전 "+prior+"판 함께 저장":"이 판 저장"):"저장됨";
    $("save").disabled=Boolean(saving)||!dirty||$("pick").disabled;
    if(web)window.dispatchEvent(new Event("archos:change"));
  }
  function filterList(){
    const q=$("search").value.trim().toLowerCase();
    let count=0;
    const buttons=$("list").querySelectorAll("button");
    rev.groups.forEach((g,i)=>{
      const hide=($("pending").checked&&g.confirmed)||![g.title,...lines(g).map(r=>r.name)].join(" ").toLowerCase().includes(q);
      buttons[i].hidden=hide;if(!hide)count++;
    });
    $("nothing").hidden=count>0;
    $("right").hidden=!count;
    $("group").disabled=!count;
    $("details").disabled=!count;
    if(!count){
      selected="";
      return;
    }
    const visible=[...buttons].filter(b=>!b.hidden);
    if(!visible.some(b=>rev.groups[b.dataset.idx].id===selected))choose(rev.groups[visible[0].dataset.idx]);
  }
  function list(){
    const scroll=$("list").scrollTop;
    $("list").innerHTML=rev.groups.map((g,i)=>'<button class="rv-row" aria-pressed="'+(selected===g.id)+'" data-idx="'+i+'"><span><b>'+
      esc(g.title)+'</b><em>'+value(g)+'</em></span><small><i class="'+(g.confirmed?"ok":"")+'">'+status(g)+'</i>'+
      (g.featured?"　◆ 핵심":"")+'　·　'+(g.box?g.page+"쪽":"근거 미지정")+(g.items.length>1?"　·　"+g.items.length+"개 품목":"")+
      '</small></button>').join("")+'<p class="rv-fine" id="rv-nothing">표시할 항목이 없습니다.</p>';
    filterList();$("list").scrollTop=scroll;
  }
  function changed(){
    dirty=true;updateSummary();list();ready();
  }
  function ready(){
    const g=group();if(!g||!drawing)return;
    const exact=drawing.matches(g);
    const wording=ArchBrief.reportText(g.note.trim());
    $("wording").hidden=wording===g.note.trim();
    $("wording").textContent=$("wording").hidden?"":"설명서 문구　"+wording;
    if(!drawing.marking)$("source").textContent=[rev.pdfName,drawing.label,g.box?"지정 "+g.page+"쪽":"영역 미지정"].filter(Boolean).join("　·　");
    $("confirm").disabled=$("pick").disabled||(!g.confirmed&&(!exact||!g.note.trim()));
    $("confirm").textContent=g.confirmed?"확인 취소":"근거 확인";
    $("check-hint").textContent=g.confirmed?"확인 완료":!exact?(g.box?"지정 위치로 이동하세요":"도면 영역을 표시하세요"):!g.note.trim()?"이유를 작성하세요":g.recheck;
    $("note").readOnly=g.confirmed;$("draft").disabled=g.confirmed;$("ai").disabled=g.confirmed;
  }
  function choose(g,focus=false){
    if(!g)return;
    selected=g.id;
    const buttons=$("list").querySelectorAll("button");
    buttons.forEach(b=>b.setAttribute("aria-pressed",String(rev.groups[b.dataset.idx]===g)));
    if(focus)buttons[rev.groups.indexOf(g)]?.focus({preventScroll:false});
    $("name").textContent=g.title;
    $("items").innerHTML=lines(g).map(r=>'<div><span><strong>'+esc(r.name)+'</strong> '+esc(r.spec)+'<small>'+esc(source(r,rev.diff))+'</small></span><span>'+
      esc(r.before_qty??"–")+' → '+esc(r.after_qty??"–")+' '+esc(r.unit)+'<small>'+esc(r.reason_tags.join(" · "))+'</small></span><b>'+fmt(r.delta_amount)+'</b></div>').join("");
    $("gap").textContent=[...new Set(lines(g).map(suggest))].join(" ");
    $("memo").value=g.memo;
    $("memo-area").open=Boolean(g.memo);
    $("note").value=g.note;$("star").checked=g.featured;drawing.select(g);ready();
  }
  function lockDrawing(busy){
    $("pick").disabled=busy;
    $("pick").textContent=busy?"PDF 여는 중…":"PDF 열기";
    $("layout").inert=busy;
    $("layout").setAttribute("aria-busy",String(busy));
    for(const id of ["files","preview","history"])$(id).disabled=busy;
    $("save").disabled=busy||Boolean(saving)||!dirty;
    ready();
  }
  function reset(){
    token++;snapshot();rev=null;pdf=null;selected="";drawing.release();dirty=false;
    for(const k of ["files","desk","save","preview","legacy"])$(k).hidden=true;
    $("start").hidden=false;$("legacy").open=false;
    lockDrawing(false);
    $("link-label").hidden=!pending||pending.rev.sample;
    $("caption").textContent=pending&&!pending.rev.sample?"다음 판으로 연결하려면 이전 파일 중 하나를 당초 내역서로 선택하세요.":"두 내역서를 비교하세요.";
    if($("dialog").open)$("dialog").close();
  }
  function render(archive=false) {
    const g=rev.groups.find(g=>lines(g).some(r=>r.name.includes("칸막이")))||rev.groups[0];
    selected=g?.id||"";
    $("start").hidden=true;
    for(const k of ["files","desk","save","preview"])$(k).hidden=false;
    $("legacy").hidden=archive;$("search").value="";$("pending").checked=false;
    $("layout").hidden=!g;$("preview").disabled=!g;
    $("desk").querySelector(".rv-fine").textContent=g?
      "이 브라우저의 현재 주소에만 저장됩니다. 검토 기록은 공식 승인이나 인허가를 대신하지 않습니다.":"비교한 내역서에 변경 또는 확인할 항목이 없습니다.";
    updateSummary();list();choose(g);
    if(pdf&&g)void drawing.attach(pdf);
    if(archive)by("topbar-project-badge").textContent=rev.project;
  }
  async function upload(file,example=false){
    if(!rev||!file)return;
    const target=rev;
    if(file.size>128*1024*1024||!file.size){notify("비어 있지 않은 128 MB 이하 PDF를 선택하세요.");return;}
    const stamp=++token;
    lockDrawing(true);
    try{
      const bytes=await ArchDrawing.deadline(file.arrayBuffer(),20000);
      const key=Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",bytes)),x=>x.toString(16).padStart(2,"0")).join("");
      if(target!==rev||stamp!==token)return;
      if(!new TextDecoder().decode(bytes.slice(0,1024)).includes("%PDF-"))throw Error("PDF 형식을 확인하세요.");
      // Prepare a replacement before touching the current drawing, marks or confirmations.
      const prepared=await ArchDrawing.load(file);
      if(target!==rev||stamp!==token){await ArchDrawing.destroy(prepared);return;}
      if(prepared.numPages>1500){await ArchDrawing.destroy(prepared);throw Error("1,500쪽 이하로 나누어 주세요.");}
      if($("dialog").open)$("dialog").close();
      const replacing=Boolean(rev.pdfId && rev.pdfId!==key);
      const candidate=ArchReview.unsavedCopy(rev);
      if(replacing){
        candidate.number++;candidate.meetings=[];
        for(const g of candidate.groups){g.confirmed=false;g.recheck="도면 교체";g.box=null;g.page=1;}
      }
      candidate.pdfId=key;candidate.pdfName=example?"A-103 · 예시":file.name;
      if(example)for(const g of candidate.groups) {
        const name=lines(g)[0].name;
        g.box=name.includes("방화문")?[.323,.343,.14,.225]:name.includes("천장")?[.318,.192,.369,.268]:[.338,.14,.324,.39];
      }
      const next=candidate.groups.find(g=>g.id===selected);
      const current=()=>stamp===token&&target===rev;
      if(!await ArchReview.tryDrawing(drawing,file,prepared,next,pdf,group(),current)||!current())return;
      if(replacing)snapshot();
      rev=candidate;pdf=file;changed();
    }catch(e){if(stamp===token)notify("PDF를 열 수 없습니다. 기존 근거는 유지됩니다. "+e.message);}
    finally{if(stamp===token)lockDrawing(false);}
  }
  function open(diff,sample) {
    if(!ArchReview.validAmounts(diff))throw Error("원본의 품목별 금액과 증감액이 일치하지 않습니다.");
    lockDrawing(false);
    const old=pending;
    const requested=$("link").checked&&!sample;
    rev=nextEdition(diff,old?.rev,sample,requested);pdf=rev.pdfId?old?.pdf:null;pending=null;dirty=true;
    $("link").checked=false;$("link-label").hidden=sample;
    if(!checkGroups(rev)||totals(rev).net!==money([diff.summary.delta_total])){
      rev=null;throw Error("내역 합계가 일치하지 않아 검토를 열 수 없습니다.");
    }
    render();
    if(requested&&rev.number===1)$("caption").textContent="프로젝트나 당초 파일이 달라 이전 근거를 가져오지 않았습니다.　"+$("caption").textContent;
    if(sample&&!pdf){
      const target=rev;
      ArchDrawing.sample().then(file=>{if(rev===target&&!pdf)return upload(file,true);}).catch(e=>notify(e.message));
    }
  }
  function dialog(title,body,wide=false){
    modal++;
    $("dialog-title").textContent=title;$("body").innerHTML=body;
    $("dialog").classList.toggle("wide",wide);
    if(!$("dialog").open)$("dialog").showModal();
    return modal;
  }
  const close=()=>$("dialog").close();
  const on=(id,fn)=>$(id).onclick=fn;
  function finishGroupEdit(){
    close();
    changed();
    // Filtering may have selected a different row or hidden the whole editor.
    if(group())choose(group());
  }
  function editGroup(){
    const g=group(), others=rev.groups.filter(x=>x!==g);
    const related=others.filter(x=>x.box&&g.box&&x.page===g.page&&x.box.every((v,k)=>Math.abs(v-g.box[k])<.02));
    const label=x=>esc(x.title)+"　"+value(x);
    dialog("변경 사유로 묶기",'<label>변경 이름<input id="rv-title" maxlength="64" value="'+esc(g.title)+'"></label>'+
      '<p>한 사유로 합칠 품목을 고르세요. 대표 항목의 도면과 설명을 사용하며 다시 확인해야 합니다.</p>'+
      (related.length?'<p class="rv-advice">같은 도면 위치에서 찾은 후보　'+related.map(x=>esc(x.title)).join(", ")+'</p>':"")+
      '<div class="rv-options">'+others.map((x,i)=>'<label><input type="checkbox" name="merge" value="'+i+'"> '+label(x)+'</label>').join("")+'</div>'+
      '<details><summary>먼저 확인할 연관 공종</summary><p>이 공종이 바뀌면 현재 항목도 다시 확인합니다.</p>'+
      others.map((x,i)=>'<label><input type="checkbox" name="depends" value="'+i+'" '+(g.depends.includes(x.id)?"checked":"")+'> '+label(x)+'</label>').join("")+'</details>'+
      '<div class="rv-actions">'+(g.items.length>1?'<button id="rv-split">품목별 분리</button>':"")+'<button class="btn btn-primary" id="rv-apply">적용</button></div>');
    if($("split"))on("split",()=>{
      invalidate(rev,g.id);
      const split=g.items.map(i=>({...fresh(rev.rows[i],i),page:g.page,box:g.box,depends:[...g.depends]}));
      split[0].id=g.id;split[0].featured=g.featured;
      for(const x of others)if(x.depends.includes(g.id))x.depends.push(...split.slice(1).map(y=>y.id));
      rev.groups.splice(rev.groups.indexOf(g),1,...split);
      finishGroupEdit();
    });
    on("apply",()=>{
      const checked=name=>[...$("body").querySelectorAll('input[name="'+name+'"]:checked')].map(el=>others[Number(el.value)]);
      const merge=checked("merge"),ids=new Set(merge.map(x=>x.id));
      const title=$("title").value.trim();if(!title){$("title").focus();return;}
      invalidate(rev,g.id,"묶음 수정");
      g.title=title;
      g.memo=[g.memo,...merge.filter(x=>x.memo).map(x=>x.title+" · "+x.memo)].filter(Boolean).join("\n");
      g.depends=[...new Set([...checked("depends").map(x=>x.id),...merge.flatMap(x=>x.depends)])].filter(id=>!ids.has(id)&&id!==g.id);
      for(const x of merge){invalidate(rev,x.id);g.items.push(...x.items);}
      rev.groups=rev.groups.filter(x=>!ids.has(x.id));
      for(const x of rev.groups)x.depends=[...new Set(x.depends.map(id=>ids.has(id)?g.id:id))];
      finishGroupEdit();
    });
  }

  function details(){
    const bases=["금액 기준 미확인","직접공사비","제경비 포함 · 부가세 별도","부가세 포함 총액"];
    dialog("공사비 기준과 회의 기록",'<label>금액 기준<select id="rv-basis">'+bases.map(b=>'<option '+(b===rev.basis?"selected":"")+'>'+b+'</option>').join("")+
      '</select></label><label>미포함 공종 또는 별도 견적<input id="rv-excluded" maxlength="90" placeholder="예) 전기·소방은 별도 견적" value="'+esc(rev.excluded)+'"></label>'+
      '<p>미포함 비용은 0원으로 계산하지 않습니다. 금액 기준은 표기에만 사용합니다.</p><hr>'+
      '<h3>내부 회의 기록 · '+rev.number+'판</h3>'+rev.meetings.map(m=>'<p>'+esc(m.time+" · "+m.title+" · "+m.state+" · "+m.author+" · "+m.basis+" · "+m.total+" — "+m.note)+'</p>').join("")+
      '<label>선택한 변경 건<select id="rv-decision"><option value="">기록 추가 안 함</option><option>설명 완료</option><option>보류</option><option>조건부 동의</option><option>동의</option></select></label>'+
      '<label>참석자<input id="rv-who" maxlength="64"></label><label>결정 이유 또는 다음 조치<textarea id="rv-minute" maxlength="350"></textarea></label>'+
      '<button id="rv-record" class="btn btn-primary">적용</button>');
    on("record",()=>{
      const state=$("decision").value,author=$("who").value.trim(),note=$("minute").value.trim();
      if(state&&(!author||!note)){(!author?$("who"):$("minute")).focus();return;}
      rev.basis=$("basis").value;rev.excluded=$("excluded").value.trim();
      if(state)rev.meetings.push({state,author,note,time:new Date().toLocaleString("ko-KR"),title:group().title,
        basis:rev.basis,total:value(group()),id:group().id,pdf:rev.pdfId,page:group().page,box:group().box,
        items:[...group().items]});
      close();changed();
    });
  }
  async function save(){
    if(saving||!rev)return;
    const target=rev,copy=structuredClone(rev), file=pdf;
    const fingerprint=JSON.stringify(rev);
    copy.saved=new Date().toISOString();
    copy.id=crypto.randomUUID();
    if(!checkGroups(copy))throw Error("항목 묶음을 확인하세요.");
    const prior=memory.filter(s=>s.rev.series===rev.series);
    saving={id:copy.id,target,fingerprint};updateSummary();
    try {
      await transaction(["revisions","drawings"],true,(rs,ds)=>{
        for(const item of prior){
          const old=item.rev;
          if(item.pdf&&old.pdfId)ds.put(item.pdf,old.pdfId);
          rs.add({...old,saved:copy.saved},old.id);
        }
        if(file&&copy.pdfId)ds.put(file,copy.pdfId);
        return rs.add(copy,copy.id);
      });
      memory=memory.filter(s=>!prior.includes(s)&&s.saveId!==copy.id);
      if(target===rev) {
        dirty=fingerprint!==JSON.stringify(rev);
        if(!dirty){rev.id=copy.id;rev.saved=copy.saved;}
        updateSummary();notify("이 브라우저에 저장했습니다. ‘이전 판’에서 다시 열 수 있습니다.");
      }
      return true;
    }catch(e){notify("저장하지 못했습니다. 브라우저 저장 공간을 확인하세요.");return false;}
    finally{saving=null;if(rev)updateSummary();}
  }
  async function history(){
    const n=dialog("이전 판","<p>저장 기록을 여는 중…</p>");
    let saved=[],error="";
    try { saved=await transaction(["revisions"],false,rs=>rs.getAll()); }
    catch{error="저장소를 열 수 없어 현재 창의 기록만 표시합니다.";}
    if(n!==modal)return;
    const valid=saved.filter(r=>{
      try{return typeof r.saved==="string" && checkGroups(r) && ArchReview.validAmounts(r) &&
        r.diff.after_source.file_name && money([r.diff.summary.delta_total])===totals(r).net;}
      catch{return false;}
    });
    if(valid.length!==saved.length)error="손상된 저장 기록을 목록에서 제외했습니다.";
    const all=[...memory].reverse().concat(valid.sort((a,b)=>b.saved.localeCompare(a.saved)||b.number-a.number).map(r=>({rev:r})));
    $("body").innerHTML='<p>저장한 판을 열면 새 비교의 기준으로 사용할 수 있습니다. 원본 엑셀 내보내기는 파일을 다시 비교한 뒤 가능합니다.</p>'+
      (error?'<p>'+error+'</p>':"")+(all.length?"":"<p>저장된 판이 없습니다.</p>")+
      all.map(({rev:r,pdf:file},i)=>'<button class="rv-version" data-open="'+i+'">'+esc((r.sample?"샘플 · ":"")+r.project+" / "+r.number+"판　"+fmt(totals(r).net))+
      '<small>'+esc(r.saved&&!file?new Date(r.saved).toLocaleString("ko-KR"):"이 창에서만 보관")+" · "+esc(r.diff.after_source.file_name)+'</small></button>').join("");
    $("body").querySelectorAll("[data-open]").forEach(b=>b.onclick=async()=>{
      const entry=all[b.dataset.open], r=structuredClone(entry.rev);
      try{
        const file=entry.pdf||(r.pdfId?await transaction(["drawings"],false,ds=>ds.get(r.pdfId)):null);
        if(n!==modal)return;
        if(!checkGroups(r)||money([r.diff.summary.delta_total])!==totals(r).net||r.pdfId&&!file)throw Error("저장한 판을 검증할 수 없습니다.");
        clear();memory=memory.filter(x=>x!==entry);rev=r;rev.series ||= rev.id;pdf=file;pending=null;dirty=!r.saved;
        $("link").checked=false;$("link-label").hidden=r.sample;
        by("input-project-id").value=r.project;
        render(true);
      }catch(e){notify(e.message);close();}
    });
  }
  function draft(g){
    return ArchReview.factDraft(lines(g));
  }
  async function api(path,body,signal) {
    const res=await fetch("/api/v1/agent/runs/"+path,{method:"POST",headers:{"Content-Type":"application/json","X-ArchOS-Session":session},
      body:JSON.stringify(body),signal:signal?AbortSignal.any([signal,AbortSignal.timeout(12000)]):AbortSignal.timeout(12000)});
    const data=await res.json();if(!res.ok)throw Error(data.message||"AI 실행 실패");return data;
  }
  function stopAI(){
    const a=activeAI;activeAI=null;
    if(a){a.controller.abort();if(a.run)void api("cancel",{run_id:a.run}).catch(()=>{});}
  }
  function ai(){
    const g=group(), target=rev;
    const tags=["칸막이","도장","천장","방화문","창호","조명","소방","공조","철근","콘크리트","바닥","타일","전기","가구","배관"];
    // Only allow-listed descriptions are sent, even if an item contains arbitrary text.
    const nearby=rev.groups.filter(x=>x!==g&&x.page===g.page&&x.box&&g.box).slice(0,8);
    const masked=[g,...nearby].map((x,i)=>"항목"+(i+1)+" "+lines(x).map(r=>
      (tags.find(t=>r.name.includes(t))||"기타")+" "+ArchReview.changeKind(r)).join(", ")).join("\n");
    const prompt="건축 내역서 검토입니다. 첫 항목의 변경 사유를 확인하려면 설계자에게 무엇을 물어야 합니까? 한국어로 짧은 질문 하나만 쓰고, 이어서 함께 검토할 공종을 아래 목록에서 한 개만 추천하세요. 근거가 없으면 추천 없음으로 쓰세요. 수치나 변경 사유를 추측하지 마세요.\n"+masked;
    const n=dialog("근거 검토 제안",'<p>프로젝트에서 아래 공종과 변경 유형만 새 대화에 보냅니다. 이름·주소·금액·메모·파일은 제외합니다.</p>'+
      '<p>설계자용 대조표 · 전송 제외</p><ol>'+[g,...nearby].map(x=>'<li>'+esc(x.title)+'　'+esc(lines(x).map(r=>source(r,rev.diff)).join(", "))+'　'+(x.box?x.page+"쪽":"도면 미지정")+'</li>').join("")+'</ol>'+
      '<label>처리 위치<select id="rv-agent"><option value="OLLAMA_LOCAL">이 PC · Ollama</option><option value="CLAUDE_CODE">외부 · Claude Code</option><option value="CODEX_CLI">외부 · Codex CLI</option></select></label>'+
      '<label id="rv-model-label">설치한 로컬 모델<input id="rv-model" list="rv-models" placeholder="예) qwen2.5:1.5b" maxlength="80"><datalist id="rv-models"><option value="qwen2.5:1.5b"></option></datalist></label><pre>'+esc(prompt)+'</pre>'+
      '<button id="rv-send" class="btn btn-primary">로컬에서 제안 받기</button><p id="rv-reply" role="status"></p>'+
      '<div id="rv-ai-actions" hidden><p>내역서에서 확인한 초안 · AI 의견은 별도 검토</p><div id="rv-facts"></div><button id="rv-copy">검산값으로 초안 작성</button> <button id="rv-edit">묶음 직접 검토</button></div>');
    $("agent").onchange=()=>{
      const local=$("agent").value==="OLLAMA_LOCAL";
      $("model-label").hidden=!local;
      $("send").textContent=local?"로컬에서 제안 받기":"이 내용만 외부 전송 허용 · 1회 실행";
    };
    on("send",async()=>{
      if(activeAI)return;
      if($("agent").value==="OLLAMA_LOCAL"&&!$("model").value.trim()){
        $("reply").textContent="설치한 모델 이름을 입력하거나 ‘근거로 초안 작성’을 사용하세요.";$("model").focus();return;
      }
      const a={controller:new AbortController(),run:null};activeAI=a;
      const adapter=$("agent").value, model=$("model").value.trim();
      $("send").disabled=true;$("agent").disabled=true;$("reply").textContent="검토 중… 닫으면 요청을 취소합니다.";$("ai-actions").hidden=true;
      try {
        const started=await api("start",{adapter,prompt,review_only:true,price_mode:"STRICT",timeout_secs:90,...(adapter==="OLLAMA_LOCAL"&&model?{model}:{})});
        a.run=started.run_id;
        if(a!==activeAI){void api("cancel",{run_id:a.run}).catch(()=>{});return;}
        const deadline=Date.now()+95000;
        while(a===activeAI&&Date.now()<deadline) {
          const snap=await api("list",{},a.controller.signal);
          if(n!==modal||a!==activeAI||rev!==target||g!==group())return;
          const run=snap.runs.find(r=>r.run_id===a.run);
          if(!run||["CANCELLED","FAILED"].includes(run.state))throw Error("연결과 설치된 모델을 확인하세요.");
          if(run.state==="COMPLETED"){
            const reply=snap.threads.find(t=>t.thread_id===started.thread_id)?.turns.find(t=>t.run_id===a.run&&t.role==="assistant")?.text?.trim();
            if(!reply)throw Error("응답이 비어 있습니다.");
            $("reply").textContent="AI 검토 의견 · 발주처용 문서에서 제외\n"+reply;
            const facts=draft(g);
            $("facts").textContent=facts;$("ai-actions").hidden=false;
            on("copy",()=>{
              if(g.note.trim()&&g.note!==facts&&!confirm("기존 설명을 검산값으로 바꿀까요?"))return;
              g.note=facts;$("note").value=g.note;close();changed();
            });
            on("edit",()=>editGroup());
            activeAI=null;return;
          }
          await new Promise(resolve=>setTimeout(resolve,900));
        }
        throw Error("응답 시간이 지났습니다.");
      }catch(e){
        if(a===activeAI){$("reply").textContent=e.message+" 직접 작성하거나 근거로 초안을 만들 수 있습니다.";stopAI();}
      }finally{if(n===modal){$("send").disabled=false;$("agent").disabled=false;}}
    });
  }
  async function preview(){
    if(!featured().length){notify("설명서 핵심 항목을 1~3건 선택하세요.");return;}
    const target=rev, n=dialog("발주처용 설명서","<p>도면과 금액을 대조하는 중입니다…</p>",true);
    const active=()=>n===modal&&target===rev&&$("dialog").open;
    try {
      await ArchBrief.preview(target,drawing.crop,$("body"),active);
    } catch(e) {
      if(active())$("body").textContent="설명서를 만들지 못했습니다. "+e.message;
    }
  }

  function init({showToast,clearDiffState}){
    notify=showToast;clear=clearDiffState;
    drawing=ArchDrawing.create({notify,ready,change(box,page){
      const g=group();invalidate(rev,g.id);g.box=box;g.page=page;changed();
    }});
    void ArchDrawing.example().catch(()=>$("example-plan").hidden=true);
    const nav=document.querySelector('[data-tab="diff"]');
    if(nav){nav.dataset.title="설계변경 검토";nav.parentElement.insertBefore(nav,document.querySelector('[data-tab="health"]'));}
    $("dialog").addEventListener("close",()=>{modal++;stopAI();$("body").replaceChildren();});
    on("close",close);on("save",save);on("files",()=>{$("start").hidden=!$("start").hidden;});
    on("history",history);on("preview",preview);on("details",details);on("group",editGroup);
    on("pick",()=>$("upload").click());
    $("upload").onchange=e=>{void upload(e.target.files[0]);e.target.value="";};
    $("list").onclick=e=>{const b=e.target.closest("button");if(b)choose(rev.groups[b.dataset.idx]);};
    $("list").onkeydown=e=>{
      if(!["ArrowDown","ArrowUp"].includes(e.key))return;
      e.preventDefault();
      const options=[...$("list").querySelectorAll("button:not([hidden])")];
      const next=options[options.indexOf(e.target)+(e.key==="ArrowDown"?1:-1)];
      if(next)choose(rev.groups[next.dataset.idx],true);
    };
    $("pending").onchange=filterList;$("search").oninput=filterList;
    $("star").onchange=e=>{
      if(e.target.checked&&featured().length>=3){notify("핵심 항목은 세 건까지 선택할 수 있습니다.");e.target.checked=false;return;}
      group().featured=e.target.checked;changed();
    };
    $("note").oninput=()=>{group().note=$("note").value;dirty=true;updateSummary();ready();};
    $("memo").oninput=()=>{
      const g=group();
      if(g.confirmed)invalidate(rev,g.id,"내부 메모 변경");
      g.memo=$("memo").value;changed();
    };
    on("draft",()=>{
      const g=group(), text=draft(g);
      if(g.note.trim()&&!confirm("작성 중인 설명을 내역서의 수량과 금액으로 바꿀까요?"))return;
      g.note=text;$("note").value=text;changed();$("note").focus();
    });
    if(web)$("ai").hidden=true;
    else on("ai",ai);
    on("confirm",()=>{
      if($("pick").disabled)return;
      const g=group();
      if(g.confirmed)invalidate(rev,g.id,"확인 취소");
      else if(drawing.matches(g)&&g.note.trim()){g.confirmed=true;g.recheck="";}
      else return;
      changed();
    });
    window.addEventListener("beforeunload",e=>{if(dirty||memory.length||saving){e.preventDefault();e.returnValue=true;}});
    window.addEventListener("pagehide",e=>{stopAI();if(!e.persisted)drawing.release();});
  }
  window.reviewDesk={init,open,reset};
  if(web)Object.assign(window.reviewDesk,{
    current:()=>rev,
    busy:()=>saving!==null||$("pick").disabled,
    save,
    clearHistory:async()=>{
      if(saving)throw Error("저장이 끝나면 다시 시도하세요.");
      await transaction(["revisions","drawings"],true,(rs,ds)=>{rs.clear();ds.clear();});
      memory=[];pending=null;
      if(rev){ArchReview.markUnsaved(rev);dirty=true;updateSummary();}
    },
    savedReviews:()=>transaction(["revisions"],false,rs=>rs.getAll())
  });
})();
