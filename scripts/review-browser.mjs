// Run against the local arch_web service. Use Playwright from the existing browser test setup.
import { createRequire } from "node:module";
import assert from "node:assert/strict";
import path from "node:path";
import { mkdir, readFile } from "node:fs/promises";
const {chromium}=createRequire(import.meta.url)(process.env.PLAYWRIGHT_PATH || "playwright");
const url=new URL(process.argv[2]);
assert.equal(url.hostname,"127.0.0.1");
const out=process.argv[3];
await mkdir(out,{recursive:true});
const browser=await chromium.launch({channel:"chrome"});
try {
 const page=await browser.newPage({viewport:{width:1440,height:960}});
 const failures=[], external=[];
 page.setDefaultTimeout(10000);
 page.on("pageerror",err=>failures.push(err.message));
 page.on("dialog",d=>d.accept());
 await page.route("**/*",r=>{
   if(r.request().url().startsWith(url.origin+"/"))return r.continue();
   external.push(r.request().url());return r.abort();
 });
 const snap=async name=>{
   await page.evaluate(()=>Promise.all(document.getAnimations().filter(a=>a.effect.getTiming().iterations!==Infinity).map(a=>a.finished.catch(()=>{}))));
   await page.screenshot({path:path.join(out,name+".png"),fullPage:true});
 };
 const click=id=>page.locator("#rv-"+id).click();
 const text=id=>page.locator("#rv-"+id).innerText();
 const waitDrawing=()=>page.waitForSelector("#rv-mark:enabled");
 await page.goto(url.href);
 await page.waitForFunction(()=>document.querySelector("#rv-example-plan").width>500);
 assert.equal(await page.locator("#rv-example-plan").isVisible(),true);
 await snap("start");
 await page.click("#btn-diff-demo");
 await waitDrawing();
 await page.waitForFunction(()=>document.querySelector("#rv-page").textContent.includes("A-104"));
 assert.match(await text("stats"),/3,120,000/);
 await page.mouse.move(5,5);
 await page.waitForSelector("#global-toast.hidden",{state:"attached"});
 await snap("workspace");
 await page.fill("#rv-find","4층 회의실");
 await page.press("#rv-find","Enter");
 await page.waitForFunction(()=>document.querySelector("#rv-source").textContent.includes("4층"));
 await click("draft");
 assert.ok(await page.isDisabled("#rv-confirm"));
 await click("locate");await waitDrawing();
 const mismatches=await page.evaluate(()=>{
   const rows=document.querySelectorAll(".rv-row"), pages=document.querySelector("#rv-page");
   let stale=0;
   for(let i=0;i<100;i++){
     pages.value="2";pages.dispatchEvent(new Event("change"));
     if(!document.querySelector("#rv-confirm").disabled)stale++;
     rows[i%rows.length].click();
   }
   rows[1].click();
   return stale;
 });
 assert.equal(mismatches,0);
 await waitDrawing();
 await click("confirm");
 assert.match(await text("stats"),/2,460,000/);
 await click("group");
 await page.locator("#rv-body label").filter({hasText:"친환경 수성도장"}).first().click();
 await page.fill("#rv-title","회의실 분할");
 await click("apply");
 assert.equal(await page.locator(".rv-row").count(),3);
 assert.match(await text("list"),/1,020,000/);
 await page.click("#rv-memo-area summary");
 await page.fill("#rv-memo","비공개 회의 기록");
 await click("ai");
 await click("send");
 assert.match(await text("reply"),/모델 이름/);
 await page.selectOption("#rv-agent","CLAUDE_CODE");
 const masked=await page.locator("#rv-body pre").innerText();
 assert.doesNotMatch(masked,/테헤란|1,020,000|65형|한빛|회의실|\.xlsx/);
 assert.match(await text("send"),/외부 전송 허용/);
 const sent=[];
 await page.route("**/api/v1/agent/runs/*",route=>{
   const method=route.request().url().split("/").pop();
   if(method==="start"){
     sent.push(route.request().postDataJSON());
     return route.fulfill({json:{run_id:"review-test",thread_id:"isolated"}});
   }
   if(method==="list")return route.fulfill({json:{runs:[{run_id:"review-test",state:"COMPLETED"}],threads:[{thread_id:"isolated",turns:[{run_id:"review-test",role:"assistant",text:"칸막이 수량 변경\n높이 근거 필요"}]}]}});
   return route.fulfill({json:{}});
 });
 assert.equal(sent.length,0);await click("send");await page.waitForSelector("#rv-copy");
 assert.equal(sent.length,1);assert.equal(sent[0].prompt,masked);
 assert.doesNotMatch(JSON.stringify(sent),/비공개|xlsx|도면자료|한빛|회의실 분할|PRJ-LOCAL/);
 await click("copy");
 assert.equal(sent[0].review_only,true);
 assert.match(await page.inputValue("#rv-note"),/80㎡ → 92㎡/);
 assert.match(await page.inputValue("#rv-note"),/660,000원/);
 assert.doesNotMatch(await page.inputValue("#rv-note"),/높이 근거 필요/);
 assert.match(await text("confirm"),/근거 확인/);
 await page.unroute("**/api/v1/agent/runs/*");
 await click("ai");
 await click("close");
 await page.fill("#rv-note","회의실을 두 공간으로 나눠 칸막이 면적이 12㎡ 늘었습니다. 양쪽 벽면을 칠하는 면적도 24㎡ 늘었습니다.");
 assert.match(await text("wording"),/12㎡ 늘어남/);
 await click("confirm");
 await click("details");await page.selectOption("#rv-basis","직접공사비");
 await page.fill("#rv-excluded","전기·소방·냉난방 별도 견적");
 await page.selectOption("#rv-decision","보류");await page.fill("#rv-who","설계 담당");await page.fill("#rv-minute","별도 견적 요청");
 await click("record");await click("save");await page.waitForFunction(()=>document.querySelector("#rv-save").textContent==="저장됨");
 await page.reload();await click("history");await page.locator("[data-open]").first().click();await waitDrawing();
 assert.equal(await page.locator(".rv-row").count(),3);
 await click("details");assert.match(await text("body"),/별도 견적 요청/);await click("close");
 await click("preview");await page.waitForSelector("#rv-print:enabled");
 assert.equal(await page.locator("#rv-sheet [data-brief-item]").count(),2);
 assert.match(await text("sheet"),/25,820,000/);
 assert.match(await text("sheet"),/28,940,000/);
 assert.match(await text("sheet"),/전기·소방·냉난방/);
 assert.match(await text("sheet"),/단가 변동/);
 assert.doesNotMatch(await text("sheet"),/습니다|합니다|입니다/);
 assert.match(await text("sheet"),/24㎡ 늘어남/);
 assert.equal(await page.locator("#rv-sheet figure img").count(),2);
 assert.equal(await page.locator("#rv-sheet table").count()>=1,true);
 assert.equal(await page.evaluate(()=>document.fonts.check('700 16px ArchBrief')),true);
 assert.match(await text("sheet"),/협의용/);assert.match(await text("sheet"),/두 공간/);assert.match(await text("sheet"),/2,100,000/);
 assert.doesNotMatch(await text("sheet"),/설계 담당|비공개 회의 기록/);
 await page.pdf({path:path.join(out,"brief.pdf"),preferCSSPageSize:true,printBackground:true});
 const result=await page.evaluate(async()=>{
   const lib=await import("/assets/review/pdf.min.mjs");
   const task=lib.getDocument({data:new Uint8Array(await (await fetch("/assets/review/sample.pdf")).arrayBuffer())});
   try{return (await task.promise).numPages;}finally{await task.destroy();}
 });
 assert.equal(result,2);
 const brief=await readFile(path.join(out,"brief.pdf"));
 const report=await page.evaluate(async bytes=>{
   const lib=await import("/assets/review/pdf.min.mjs");
   const task=lib.getDocument({data:Uint8Array.from(atob(bytes),c=>c.charCodeAt(0))});
   try{
     const doc=await task.promise, p=await doc.getPage(1);
     const canvas=document.createElement("canvas"),viewport=p.getViewport({scale:1.35});
     canvas.width=viewport.width;canvas.height=viewport.height;
     await p.render({canvasContext:canvas.getContext("2d"),viewport}).promise;
     return {pages:doc.numPages,image:canvas.toDataURL(),text:(await p.getTextContent()).items.map(x=>x.str).join("")};
   }finally{await task.destroy();}
 },brief.toString("base64"));
 assert.equal(report.pages,1);assert.match(report.text,/3,120,000/);
 const {writeFile}=await import("node:fs/promises");
 await writeFile(path.join(out,"brief.png"),Buffer.from(report.image.split(",")[1],"base64"));
 await click("close");await page.setViewportSize({width:390,height:844});
 await page.emulateMedia({reducedMotion:"reduce"});
 assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
 await snap("mobile-review");
 await page.setViewportSize({width:1280,height:860});
 await page.setInputFiles("#rv-upload",path.join(out,"brief.pdf"));
 await page.waitForFunction(()=>document.querySelector("#rv-source").textContent.includes("brief.pdf"));
 await waitDrawing();assert.match(await text("stats"),/확인 중 3건/);
 await click("mark");
 const rect=await page.locator("#rv-paper").boundingBox();
 await page.mouse.move(rect.x+60,rect.y+60);await page.mouse.down();await page.mouse.move(rect.x+215,rect.y+175);await page.mouse.up();
 assert.equal(await page.isEnabled("#rv-confirm"),true);
 await click("confirm");
 await click("files");await page.click("#btn-diff-demo");await waitDrawing();
 assert.match(await text("stats"),/확인 중 2건/);
 await page.setInputFiles("#rv-upload",{name:"오류.pdf",mimeType:"application/pdf",buffer:Buffer.from("%PDF-1.7 broken")});
 await page.waitForFunction(()=>document.querySelector("#global-toast").textContent.includes("열 수 없습니다"));
 assert.match(await text("stats"),/확인 중 2건/);
 assert.match(await text("source"),/brief.pdf/);
 await click("history");await page.locator("[data-open]").last().click();await waitDrawing();
 assert.match(await text("list"),/회의실 분할/);
 await page.click('[data-tab="health"]');await page.click("#btn-health-demo");await page.waitForSelector("#health-meta:not(:empty)");
 assert.deepEqual(failures,[]);assert.deepEqual(external,[]);
 console.log("통과 · 샘플 비교, PDF 검색·표시·교체·오류, 검토 잠금, 사유 묶음, AI 전송 미리보기, 회의 기록, 복원, A4 한 쪽, 모바일, 판 승계, 기존 검산, 외부 요청 0건");
}finally{await browser.close();}
