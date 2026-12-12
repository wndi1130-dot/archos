import init, {diff_xlsx_revisions_json, export_change_xlsx_bytes, inspect_xlsx_health_json} from "./archos_boq.js";

function checked(json){
  const data=JSON.parse(json);
  if(data.error || data.ok===false)throw Error(data.message||"엑셀 양식을 확인하세요.");
  return data;
}
async function bytes(file,sample,name){
  if(sample){
    const r=await fetch(new URL(name,import.meta.url),{signal:AbortSignal.timeout(15000)});
    if(!r.ok)throw Error("예제 내역서를 열 수 없습니다.");
    return new Uint8Array(await r.arrayBuffer());
  }
  if(!file || !/\.xlsx$/i.test(file.name)||!file.size||file.size>16*1024*1024)throw Error("각각 16MB 이하인 XLSX 두 개를 선택하세요.");
  return new Uint8Array(await file.arrayBuffer());
}
self.onmessage=async({data:{sample,files,project}})=>{
  try {
    await init();
    const a=await bytes(files[0],sample,"before.xlsx"),b=await bytes(files[1],sample,"after.xlsx");
    const args=[a,sample?"당초.xlsx":files[0].name,b,sample?"변경.xlsx":files[1].name,project];
    const diff=checked(diff_xlsx_revisions_json(...args));
    const health=[a,b].map((data,i)=>{
      const r=checked(inspect_xlsx_health_json(data,args[2*i+1]));
      return {sheet:r.selected_sheet,headers:r.header_rows,summary:r.summary,
        items:r.items.filter(x=>x.mismatch_delta!==null).slice(0,80),findings:r.findings.slice(0,80)};
    });
    const exportFile=export_change_xlsx_bytes(...args);
    self.postMessage({diff,health,exportFile},[exportFile.buffer]);
  } catch(e){ self.postMessage({error:String(e.message||e).slice(0,400)}); }
};
