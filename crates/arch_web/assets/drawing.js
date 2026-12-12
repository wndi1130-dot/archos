(() => {
  "use strict";
  const $ = id => document.getElementById("rv-"+id);
  const base=new URL(".",document.currentScript.src).href;
  const tasks=new WeakMap();
  const destroy=doc=>tasks.get(doc).destroy();
  async function load(blob) {
    const pdf = await import(base+"pdf.min.mjs");
    pdf.GlobalWorkerOptions.workerSrc = base+"pdf.worker.min.mjs";
    const task = pdf.getDocument({data:new Uint8Array(await blob.arrayBuffer()), cMapUrl:base+"cmaps/",
      cMapPacked:true, standardFontDataUrl:base+"standard_fonts/", isEvalSupported:false, useWasm:false,
      enableXfa:false, maxImageSize:32000000, stopAtErrors:true});
    try {
      const doc=await deadline(task.promise,30000);
      tasks.set(doc,task);
      return doc;
    }
    catch(e) { void task.destroy().catch(()=>{}); throw e; }
  }
  async function deadline(p,ms) {
    let timer;
    try { return await Promise.race([p,new Promise((_,reject)=>{
      timer=setTimeout(()=>reject(Error("도면 처리 시간 초과")),ms);
    })]); } finally { clearTimeout(timer); }
  }
  function viewport(page,width) {
    const v=page.getViewport({scale:1});
    if (!Number.isFinite(v.width+v.height) || Math.min(v.width,v.height)<=0) throw Error("잘못된 쪽 크기");
    return page.getViewport({scale:Math.min(width/v.width,4096/v.height,Math.sqrt(12000000/(v.width*v.height)))});
  }
  function canvasFor(page,width) {
    const canvas=document.createElement("canvas"), view=viewport(page,width);
    canvas.width=Math.ceil(view.width);canvas.height=Math.ceil(view.height);
    return [canvas,page.render({canvasContext:canvas.getContext("2d"),viewport:view})];
  }
  const sample=async()=> {
    const res=await fetch(base+"sample.pdf",{signal:AbortSignal.timeout(12000)});
    if (!res.ok) throw Error("예시 도면을 열 수 없습니다.");
    return res.blob();
  };
  async function example() {
    const doc=await load(await sample());
    try {
      const [c,render]=canvasFor(await doc.getPage(1),1300);
      await deadline(render.promise,15000);
      const target=$("example-plan");
      target.width=c.width; target.height=c.height;
      target.getContext("2d").drawImage(c,0,0);
    } finally { await destroy(doc); }
  }
  function position(el,box) {
    el.hidden=!box;
    if(!box)return;
    ["left","top","width","height"].forEach((key,i)=>el.style[key]=100*box[i]+"%");
  }
  function create({change, notify, ready}) {
    let doc=null, current=null, generation=0, serial=0, active=null, zoom=1, shown=null, attached=null;
    let phase="empty", first=null, pen=false, search=[], indexed=0, selected=1;
    const paper=$("paper"), stage=$("stage"), rect=$("box"), picker=$("page");
    function toggle(on) {
      pen=on; first=null; paper.classList.toggle("drawing",pen);
      $("mark").setAttribute("aria-pressed",String(pen));
      $("mark").textContent=pen?"취소":"영역 표시";
      position(rect,shown===current?.page?current?.box:null);
      if (on) $("source").textContent="도면에서 대각선 양 끝을 클릭하거나 드래그하세요.";
      ready();
    }
    function status(message) {
      $("empty").textContent=message;
      $("empty").hidden=!message;
      paper.hidden=Boolean(message);
      $("pages").hidden=!doc;
      $("mark").disabled=phase!=="ready";
      $("locate").disabled=!current?.box || phase!=="ready";
      ready();
    }
    function stop() {
      serial++;active?.cancel();active=null;attached=null;shown=null;phase="empty";toggle(false);
    }
    function release() {
      generation++;stop();if(doc)void destroy(doc).catch(()=>{});
      doc=null;search=[];indexed=0;$("find").value="";picker.replaceChildren();
      $("canvas").width=1;status("PDF 도면을 열고 변경된 위치를 표시하세요.");
    }
    function options() {
      const query=$("find").value.toLowerCase().trim().split(/\s+/);
      const fragment=document.createDocumentFragment();
      let count=0;
      for(let i=0;i<search.length;i++){
        const text=(i+1+"쪽 "+(search[i]||"")).toLowerCase();
        if(!query.every(q=>text.includes(q)||text.replace(/\s/g,"").includes(q)))continue;
        const option=new Option((i+1)+"쪽"+(search[i]?" · "+search[i].slice(0,15):""),String(i+1));
        fragment.append(option);count++;
      }
      picker.replaceChildren(fragment);
      if(!count)picker.add(new Option(indexed<search.length?"검색 중…":"일치하는 쪽 없음",""));
      picker.value=String(selected);
      if(picker.selectedIndex<0){
        picker.add(new Option(count?count+"개 후보 · 선택":"검색 결과 없음",""),0);picker.selectedIndex=0;
      }
    }
    async function index(pdf,token) {
      for(let i=0;i<pdf.numPages && generation===token;i++) {
        try {
          const content=await deadline(pdf.getPage(i+1).then(p=>p.getTextContent()),12000);
          if(token!==generation)return;
          const words=content.items.map(item=>item.str||"").join(" ").replace(/\s+/g," ").trim();
          const title=words.match(/[A-Z]{1,3}-\d{2,5}[^]{0,14}/i)?.[0]||"";
          search[i]=(title+" "+words).trim().slice(0,40000);
        } catch { if(token!==generation)return;search[i]=""; }
        indexed=i+1;
        if(indexed<=3||indexed%10===0||indexed===pdf.numPages)options();
      }
      if (token===generation)ready();
    }
    function locate() {
      if(!current?.box || shown!==current.page)return;
      const a=rect.getBoundingClientRect(), b=stage.getBoundingClientRect();
      const delta=(x,y,min,max)=>x<min?x-min:y>max?y-max:0;
      const left=delta(a.left,a.right,b.left,b.right),top=delta(a.top,a.bottom,b.top,b.bottom);
      if(left||top)stage.scrollBy({left,top,behavior:matchMedia("(prefers-reduced-motion: reduce)").matches?"instant":"smooth"});
      rect.getAnimations().forEach(a=>a.cancel());
      if(!matchMedia("(prefers-reduced-motion: reduce)").matches)
        rect.animate([{backgroundColor:"rgba(244,149,17,.52)"},{backgroundColor:"rgba(244,149,17,.10)"}],{duration:420});
    }
    async function display(page,center=true) {
      if(!doc||!current)return;
      const ticket=++serial;
      selected=page; options();active?.cancel();active=null;
      attached=null;phase="rendering";toggle(false);
      if(page!==shown){
        shown=null;status("도면을 여는 중…");
        try {
          const source=await deadline(doc.getPage(page),12000);
          if(ticket!==serial)return;
          const [canvas,render]=canvasFor(source,2800);active=render;
          await deadline(render.promise,30000);
          if(ticket!==serial)return;
          active=null;canvas.id="rv-canvas";canvas.setAttribute("aria-label",page+"쪽 도면");$("canvas").replaceWith(canvas);shown=page;
        } catch(e) {
          if(ticket!==serial)return;
          active?.cancel();active=null;phase="error";status("쪽을 읽지 못했습니다. 다른 쪽을 선택하세요.");return;
        }
      }
      paper.style.width=zoom*100+"%";
      attached=current.id;phase="ready";status("");
      position(rect,current.page===shown?current.box:null);
      if(center)locate();
    }
    async function attach(blob,prepared=null) {
      release();
      const token=generation;phase="loading";status("PDF 도면을 여는 중…");
      try {
        const pdf=prepared||await load(blob);
        if(token!==generation){await destroy(pdf);return;}
        if(pdf.numPages>1500){await destroy(pdf);throw Error("1,500쪽 이하로 나누어 주세요.");}
        doc=pdf;search=new Array(doc.numPages).fill("");
        void index(doc,token);
        await display(Math.min(current?.page||1,doc.numPages));
      } catch(e) {
        if(token!==generation)return;
        phase="error";status("PDF를 열 수 없습니다. 암호나 파일 형식을 확인하세요. "+e.message);
      }
    }
    function point(e) {
      const r=paper.getBoundingClientRect(),clip=x=>Math.min(1,Math.max(0,x));
      return [clip((e.clientX-r.left)/r.width),clip((e.clientY-r.top)/r.height)];
    }
    const bounds=([x,y],[a,b])=>[Math.min(x,a),Math.min(y,b),Math.abs(x-a),Math.abs(y-b)];
    paper.onpointerdown=e=>{
      if(!pen||!e.isPrimary||e.button!==0)return;
      paper.setPointerCapture(e.pointerId);
      if(!first)first=point(e);
    };
    paper.onpointermove=e=>{if(first&&pen&&e.isPrimary)position(rect,bounds(first,point(e)));};
    paper.onpointercancel=()=>toggle(false);
    paper.onpointerup=e=>{
      if(!pen||!first||!e.isPrimary||phase!=="ready"||attached!==current.id)return;
      const box=bounds(first,point(e));
      if(box[2]<.004||box[3]<.004)return;
      change(box,shown);toggle(false);status("");locate();
    };
    $("mark").onclick=()=>{toggle(!pen);if(pen)stage.focus({preventScroll:true});};
    $("find").oninput=options;
    $("find").onkeydown=e=>{if(e.key==="Enter"){const n=Number([...picker.options].find(o=>o.value)?.value);if(n)void display(n);}};
    picker.onchange=()=>{if(picker.value)void display(Number(picker.value));};
    $("locate").onclick=()=>{ $("find").value="";void display(current.page); };
    function resize(k) {
      zoom=Math.min(4,Math.max(1,k));paper.style.width=zoom*100+"%";
      $("zoom").textContent=Math.round(100*zoom)+"%";locate();
    }
    $("more").onclick=()=>resize(zoom+.25);$("less").onclick=()=>resize(zoom-.25);$("zoom").onclick=()=>resize(1);
    stage.onkeydown=e=>{
      if(e.key==="Escape")toggle(false);
      if(!pen||!["ArrowLeft","ArrowRight","ArrowUp","ArrowDown","Enter"].includes(e.key))return;
      e.preventDefault();
      const box=rect.hidden?[.35,.35,.3,.3]:["left","top","width","height"].map(k=>parseFloat(rect.style[k])/100);
      if(e.key==="Enter"){change(box,shown);toggle(false);status("");return;}
      const axis=Number(["ArrowUp","ArrowDown"].includes(e.key)),i=axis+(e.shiftKey?2:0);
      box[i]=Math.max(e.shiftKey?.02:0,Math.min(1-box[(i+2)%4],box[i]+(["ArrowDown","ArrowRight"].includes(e.key)?.01:-.01)));
      position(rect,box);
    };
    async function crop(group) {
      if(!doc||!group.box)return "";
      const page=await deadline(doc.getPage(group.page),12000);
      const [c,render]=canvasFor(page,2200);
      try { await deadline(render.promise,20000); } catch(e) {render.cancel();throw e;}
      const [x,y,w,h]=group.box;
      const out=document.createElement("canvas");out.width=Math.max(1,Math.round(w*c.width));out.height=Math.max(1,Math.round(h*c.height));
      out.getContext("2d").drawImage(c,x*c.width,y*c.height,w*c.width,h*c.height,0,0,out.width,out.height);
      return out.toDataURL();
    }
    return {release,attach,crop,select(g){current=g;$("find").value="";if(doc)void display(g.page);else ready();},
      matches:g=>phase==="ready"&&!pen&&attached===g?.id&&shown===g?.page&&Boolean(g?.box),
      get label(){return phase==="ready"&&!pen?shown+"쪽 · "+(search[shown-1]?.slice(0,15)||"문자 정보 없음"):"";},
      get marking(){return pen;}, get ok(){return phase==="ready";}};
  }
  window.ArchDrawing={create,example,sample,deadline,load,destroy};
})();
