// Browser bundle. Copy only public, explicitly enumerated assets.
import { readFile, writeFile, cp, mkdir } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
const root=fileURLToPath(new URL("../",import.meta.url));
const target=join(root,"dist","pages"), source=join(root,"crates/arch_web/assets");
const wasm=resolve(process.env.ARCHOS_WASM_DIR||join(root,"dist/wasm"));
const read=p=>readFile(p,"utf8");
const copy=(p,d)=>cp(p,join(target,d),{recursive:true});
await mkdir(join(target,"assets"),{recursive:true});
for(const name of ["index.html","home.js","home.css","book.svg","plan.svg","paper.svg","desk.css","desk.mjs","analysis.mjs","calc.mjs","hwpx.mjs","hwpx-base.mjs"]){
  await copy(join(root,"site",name),name);
}
for(const name of ["archos_boq_bg.wasm","archos_boq.js"])await copy(join(wasm,name),name);
for(const name of ["ArchOS-60s.mp4","cover.jpg","before.xlsx","after.xlsx","ArchOS_Glessner.pdf"])await copy(join(root,"docs/demo",name),name);
await copy(join(root,"docs/showcase/review.jpg"),"review.jpg");
await copy(join(source,"icon.svg"),"icon.svg");
for(const name of ["app.css","review.css","review.js","drawing.js","report.js","report.css","review-core.js","sample.pdf"])await copy(join(source,name),"assets/"+name);
await copy(join(source,"pdfjs"),"assets");
for(const [n,t] of [["Bold","bold"],["Regular","regular"]])await copy(join(source,"report-fonts/Pretendard-"+n+".ttf"),"assets/report-"+t+".ttf");
await copy(join(source,"report-fonts/Pretendard-LICENSE.txt"),"assets/Pretendard-LICENSE.txt");
const art=await read(join(root,"docs/showcase/archos.svg"));
const cut=art.match(/<g stroke-linejoin="round">\s*(<polygon points="1014,[\s\S]+?)<path d="M740,74/);
assert(cut,"Update the illustration bounds before publishing a new banner");
const room='<svg xmlns="http://www.w3.org/2000/svg" viewBox="730 20 660 400" stroke-linejoin="round" font-family="Arial,sans-serif">'+cut[1]+'</svg>';
await writeFile(join(target,"room.svg"),room);
const original=await read(join(source,"index.html"));
const panel=original.slice(original.indexOf('<section id="panel-diff"'),original.indexOf('<details id="rv-legacy"'))
  .replace('class="panel" role="tabpanel"','class="panel active"')
  .replace(/<!-- 3-Step[\s\S]*?<\/ol>/,"")
  .replace('id="rv-ai"','id="rv-ai" hidden')
  .replace('id="rv-start">','id="rv-start">\n<p class="privacy">엑셀과 PDF는 이 브라우저에서만 처리합니다. 공용 PC에서는 저장하지 마세요. <a href="./#questions">저장 안내</a></p>');
assert(panel.includes("rv-desk")&&panel.includes("rv-start")&&!panel.includes('diff-result'));
const dialog=original.match(/<dialog id="rv-dialog"[\s\S]*?<\/dialog>/)[0];
const desk=(await read(join(root,"site/review.html"))).replace("<!--panel-->",()=>panel).replace("<!--dialog-->",()=>dialog);
assert(!desk.includes("__ARCHOS_SESSION__"));
await writeFile(join(target,"review.html"),desk);
const html=await read(join(target,"index.html"));
const description=html.match(/<meta name="description" content="([^"]+)"/)[1];
const url=html.match(/<link rel="canonical" href="([^"]+)"/)[1];
const title=html.match(/<title>([^<]+)<\/title>/)[1];
await writeFile(join(target,"llms.txt"),"# "+title+"\n\n> "+description+"\n\n## ArchOS\n\n- [설계변경 검토]("+url+"review.html)\n- [설계변경 설명서]("+url+"ArchOS_Glessner.pdf)\n- [GitHub](https://github.com/wndi1130-dot/archos)\n");
await writeFile(join(target,"robots.txt"),"User-agent: *\nAllow: /\n");
await writeFile(join(target,".nojekyll"),"");
await copy(join(root,"site/HWPX-NOTICE.txt"),"HWPX-NOTICE.txt");
await copy(join(root,"LICENSE-APACHE"),"LICENSE-APACHE");
console.log("ArchOS",target);
