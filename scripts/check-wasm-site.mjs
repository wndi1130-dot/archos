// Exercise the exact WebAssembly and example files about to be published.
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {initSync,diff_xlsx_revisions_json as diff,export_change_xlsx_bytes as exportXlsx,
        inspect_xlsx_health_json as inspect} from "../dist/pages/archos_boq.js";
import "../crates/arch_web/assets/review-core.js";

const asset=name=>readFile(new URL("../dist/pages/"+name,import.meta.url));
initSync({module:await asset("archos_boq_bg.wasm")});
const a=await asset("before.xlsx"),b=await asset("after.xlsx");
const args=(x,y)=>[x,"당초.xlsx",y,"변경.xlsx","한글 검토"];
const compare=(x,y)=>JSON.parse(diff(...args(x,y)));
const r=compare(a,b);
assert.equal(r.summary.delta_total,"3120000");
assert.equal(ArchReview.validAmounts(r),true);
assert.equal(compare(b,a).summary.delta_total,"-3120000");
assert.equal(compare(b,b).summary.delta_total,"0");
assert.equal(compare(new Uint8Array([0,1]),b).ok,false);
assert.equal(JSON.parse(inspect(b,"변경.xlsx")).summary.declared_total,"28940000");
const changes=exportXlsx(...args(a,b));
assert.equal(changes[0],80);assert.equal(changes[1],75);
const rev=ArchReview.nextEdition(r,null,true);
for(const g of rev.groups)g.confirmed=/칸막이|도장/.test(g.title);
assert.equal(ArchReview.totals(rev).checked,"1020000");
assert.equal(ArchReview.totals(rev).pending,"2100000");
const links=await asset("index.html");
for(const item of ["review.html?sample=1","ArchOS-Setup-x64.exe","ArchOS-Portable-x64.zip"])assert.ok(links.includes(item));
console.log("브라우저 배포본 정상 · 증감/역비교/동일판/오류/검산/엑셀 출력/확인 금액/링크");
