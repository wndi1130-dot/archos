export function headerLocation(rows){
  if(!Array.isArray(rows)||rows.length!==2||!rows.every(n=>Number.isSafeInteger(n)&&n>0)||rows[1]<rows[0])return "위치 미확인";
  return rows[0]===rows[1]?rows[0]+"행":rows[0]+"~"+rows[1]+"행";
}

export function overlay(oldPage,newPage) {
  if(oldPage.length!==newPage.length || !oldPage.length || oldPage.length%4)throw Error("두 도면 크기가 다릅니다.");
  const out=new Uint8ClampedArray(oldPage.length);let added=0,removed=0;
  for(let i=0;i<oldPage.length;i+=4){
    const a=oldPage[i]*.299+oldPage[i+1]*.587+oldPage[i+2]*.114;
    const b=newPage[i]*.299+newPage[i+1]*.587+newPage[i+2]*.114;
    if(a-b>50){out[i]=212;out[i+1]=43;out[i+2]=38;added++;}
    else if(b-a>50){out[i]=35;out[i+1]=89;out[i+2]=205;removed++;}
    else out[i]=out[i+1]=out[i+2]=135+.47*b;
    out[i+3]=255;
  }
  return {data:out,added,removed};
}

// Inspect explicit STEP quantities only. Never infer units or sum unlike objects.
export function quantities(text){
  if(!/^\s*ISO-10303-21;/i.test(text)||!text.includes("FILE_SCHEMA")||!text.includes("END-ISO-10303-21;"))
    throw Error("완전한 IFC STEP 형식을 선택하세요.");
  const re=/#(\d+)\s*=\s*IFCQUANTITY(LENGTH|AREA|VOLUME|COUNT)\s*\(\s*'((?:''|[^'])*)'\s*,\s*(?:\$|'(?:''|[^'])*')\s*,\s*(\$|#\d+)\s*,\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:E[+-]?\d+)?)\s*[,)]/gi;
  const values=[];
  const types={AREA:"면적",LENGTH:"길이",VOLUME:"부피",COUNT:"개수"};
  const source=text.replace(/\/\*[\s\S]*?\*\//g,"");
  for(const m of source.matchAll(re)){
    values.push("#"+m[1]+" · "+types[m[2].toUpperCase()]+" · "+m[3].replaceAll("''","'")+"  "+m[5]+"  ("+(m[4]==="$"?"프로젝트 단위":m[4])+")");
    if(values.length===100)break;
  }
  return values;
}
export function handoff(rev) {
  const {amount,fmt}=globalThis.ArchReview;
  const cell=v=>{
    let s=String(v??"").replace(/[\r\n\t]/g," ");
    if(/^[\s\uFEFF]*[=+@\-]/u.test(s))s="'"+s;
    return '"'+s.replaceAll('"','""')+'"';
  };
  const rows=[["프로젝트","판","설계 변경","증감","근거","검토 상태","회의 결과","담당·참석","후속 조치"]];
  for(const g of rev.groups){
    const old=rev.meetings.filter(x=>x.id===g.id).at(-1);
    const m=old && old.title===g.title && old.basis===rev.basis &&
      old.pdf===rev.pdfId && old.page===g.page && old.total===fmt(amount(rev,g)) &&
      JSON.stringify(old.items)===JSON.stringify(g.items) && JSON.stringify(old.box)===JSON.stringify(g.box)
      ? old : null;
    rows.push([rev.project,rev.number,g.title,fmt(amount(rev,g)),g.box?g.page+"쪽":"미지정",g.confirmed?"확인":"확인 중",m?.state,m?.author,m?.note]);
  }
  return "\uFEFF"+rows.map(row=>row.map(cell).join(",")).join("\r\n");
}
export function timeline(revisions,query){
  const q=query.trim().toLowerCase();
  const result=[];
  for(const r of [...revisions].sort((a,b)=>String(b?.saved).localeCompare(String(a?.saved)))){
    try{
      if(!globalThis.ArchReview.checkGroups(r)||!globalThis.ArchReview.validAmounts(r))continue;
      const meta=r.project+" · "+r.number+"판 · "+globalThis.ArchReview.fmt(globalThis.ArchReview.totals(r).net);
      const meetings=r.meetings.map(m=>m.time+" "+m.title+" · "+m.state+" · "+m.note);
      const titles=r.groups.map(g=>g.title).join(", ");
      const record=[meta,titles,...meetings].join("\n");
      if(record.toLowerCase().includes(q))result.push(record);
    }catch{continue;}
  }
  return result.slice(0,40);
}
