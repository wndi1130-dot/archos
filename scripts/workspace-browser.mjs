// Runs against a local ArchOS server with isolated browser storage. No live model calls.
import { createRequire } from "node:module";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import assert from "node:assert/strict";
import test from "node:test";
const {chromium}=createRequire(import.meta.url)(process.env.PLAYWRIGHT_PATH || "playwright");
const url = new URL(process.argv[2]), out=process.argv[3];
assert.equal(url.hostname,"127.0.0.1");
await mkdir(out,{recursive:true});
const browser=await chromium.launch({channel:"chrome"});
const errors=[];
async function pageFor(t) {
  const p=await browser.newPage({viewport:{width:1440,height:920}});
  t.after(()=>p.close());
  p.setDefaultTimeout(5000);
  p.on("pageerror",e=>errors.push(e.message));
  await p.route("**/*",route=>{
    const u=new URL(route.request().url());
    if(u.origin!==url.origin || u.pathname.endsWith("/runs/start")){
      errors.push(u.pathname);
      return route.abort();
    }
    return route.continue();
  });
  await p.goto(url.href);
  return p;
}
const ready=p=>p.waitForSelector("#rv-mark:enabled");
const saved=p=>p.waitForFunction(()=>document.querySelector("#rv-save").textContent==="저장됨");
async function sample(p) {
  await p.click("#btn-diff-demo");
  await ready(p);
  await p.click("#rv-draft");
}
try{
  await test("저장 후 편집한 앞 판과 회의 기록을 다음 판과 함께 보관",async t=>{
    const p=await pageFor(t);
    await sample(p);
    await p.click("#rv-save");await saved(p);
    await p.click("#rv-confirm");
    await p.click("#rv-details");
    await p.selectOption("#rv-decision","보류");
    await p.fill("#rv-who","가상 검토자");await p.fill("#rv-minute","옛 판 회의");
    await p.click("#rv-record");await p.click("#rv-files");await p.click("#btn-diff-demo");await ready(p);
    assert.match(await p.innerText("#rv-save"),/함께 저장/);
    await p.click("#rv-save");await saved(p);await p.reload();
    await p.click("#rv-history");await p.waitForSelector("[data-open]");
    assert.equal(await p.locator("[data-open]").count(),3);
    await p.locator("[data-open]").nth(1).click();await ready(p);
    await p.click("#rv-details");assert.match(await p.innerText("#rv-body"),/옛 판 회의/);
  });
  await test("필터 뒤에 숨은 항목을 편집하지 않는다",async t=>{
    const p=await pageFor(t);await sample(p);
    await p.check("#rv-pending");await p.click("#rv-confirm");
    assert.equal(await p.locator(".rv-row:visible[aria-pressed=true]").count(),1);
    await p.fill("#rv-search","결과없음123");
    assert.equal(await p.isVisible("#rv-note"),false);
    await p.fill("#rv-search","방화문");
    assert.match(await p.innerText("#rv-name"),/방화문/);
  });
  await test("검색 중 사유 이름 변경 및 분리 후 보이는 행과 근거가 일치한다",async t=>{
    const p=await pageFor(t);await sample(p);
    const rename=async title=>{
      await p.click("#rv-group");await p.fill("#rv-title",title);await p.click("#rv-apply");
    };
    const check=async()=>{
      const selected=p.locator(".rv-row:visible[aria-pressed=true]");
      assert.equal(await selected.count(),1);
      assert.equal(await selected.locator("b").innerText(),await p.innerText("#rv-name"));
    };
    await rename("방화문 연동");await p.fill("#rv-search","방화문");await rename("칸막이 변경");
    await check();
    await p.fill("#rv-search","");await p.locator(".rv-row").filter({hasText:"칸막이 변경"}).click();
    await p.click("#rv-group");await p.fill("#rv-title","방화문 연동");
    await p.locator("#rv-body label").filter({hasText:"친환경 수성도장"}).first().click();
    await p.click("#rv-apply");await p.fill("#rv-search","방화문");
    await p.click("#rv-group");await p.click("#rv-split");await check();
  });
  await test("읽는 중인 도면은 확인할 수 없고 실패하면 원래 도면으로 복귀",async t=>{
    const p=await pageFor(t);await sample(p);
    await p.evaluate(()=>{
      const original=File.prototype.arrayBuffer;
      File.prototype.arrayBuffer=function(){
        return this.name==="지연.pdf"?new Promise(resolve=>{window.finishRead=()=>resolve(new ArrayBuffer(5));}):original.call(this);
      };
    });
    const previous=await p.innerText("#rv-source");
    await p.setInputFiles("#rv-upload",{name:"지연.pdf",mimeType:"application/pdf",buffer:Buffer.from("dummy")});
    await p.waitForFunction(()=>typeof window.finishRead==="function");
    assert.ok(await p.isDisabled("#rv-confirm"));
    assert.ok(await p.isDisabled("#rv-save"));
    await p.evaluate(()=>window.finishRead());
    await p.waitForSelector("#rv-confirm:enabled");
    assert.equal(await p.innerText("#rv-source"),previous);
    assert.equal(await p.innerText("#rv-confirm"),"근거 확인");
  });
  await test("처리 전 예시와 선택 사진 구분 · 예시 메모는 전송하지 않음",async t=>{
    const p=await pageFor(t);await p.click('[data-tab="reality"]');
    assert.equal(await p.inputValue("#input-reality-memo"),"");
    assert.match(await p.innerText("#photo-status"),/예시/);
    const buf=await p.screenshot({clip:{x:12,y:12,width:80,height:80}});
    await p.setInputFiles("#input-reality-photo",{name:"현장.png",mimeType:"image/png",buffer:buf});
    await p.waitForSelector("#btn-run-reality:enabled");
    assert.match(await p.innerText("#photo-status"),/선택 사진 · 처리 전/);
    const [request]=await Promise.all([p.waitForRequest("**/api/v1/reality/commit"),p.click("#btn-run-reality")]);
    assert.equal(request.postDataJSON().use_demo,false);
    assert.doesNotMatch(request.postDataJSON().memo,/12㎡|12m²|실측|칸막이/);
    await p.waitForSelector("#reality-result");
    assert.match(await p.innerText("#photo-status"),/선택 사진 · 처리 완료/);
    await p.fill("#input-reality-memo","새로운 내용");
    assert.equal(await p.isVisible("#reality-result"),false);
    await p.fill("#input-reality-memo","");
    await p.setInputFiles("#input-reality-photo",[]);
    const [cleared]=await Promise.all([p.waitForRequest("**/api/v1/reality/commit"),p.click("#btn-run-reality")]);
    const input=cleared.postDataJSON();
    assert.equal(input.use_demo,true);
    assert.equal(input.photo_b64,null);
    assert.equal(input.photo_name,null);
    assert.match(input.memo,/예시 사진/);
    await p.waitForSelector("#reality-result");
    assert.match(await p.innerText("#photo-status"),/예시 사진 · 처리 완료/);
    await p.evaluate(()=>{File.prototype.arrayBuffer=async()=>{throw Error("읽기 실패 시험");};});
    await p.setInputFiles("#input-reality-photo",{name:"읽기실패.png",mimeType:"image/png",buffer:buf});
    await p.waitForFunction(()=>document.querySelector("#photo-status").textContent.includes("실패"));
    let requests=0;
    p.on("request",req=>{if(req.url().endsWith("/reality/commit"))requests++;});
    await p.click("#btn-run-reality");
    await p.waitForFunction(()=>document.querySelector("#global-toast").textContent.includes("다시 선택"));
    assert.equal(requests,0);
  });
  await test("PDF에서 추출한 엑셀을 검산하고 비교에 재사용",async t=>{
    const p=await pageFor(t);await p.click('[data-tab="pdf"]');
    await p.click("#btn-pdf-demo-roundtrip");await p.click("#pdf-to-health");
    await p.waitForSelector("#health-to-diff");
    const actual=await p.innerText("#health-current");
    await p.click("#health-to-diff");
    assert.equal(await p.isVisible("#rv-start"),true);
    const name=await p.innerText("#before-file-name");
    assert.ok(name.endsWith(".xlsx")&&actual.includes(name));
    assert.equal(await p.locator("#input-diff-after").evaluate(el=>el.files.length),0);
  });
  await test("AI 외부 선택 후 취소하면 질문이 남고 요청이 없다",async t=>{
    const p=await pageFor(t);await p.click('[data-tab="acp"]');
    await p.selectOption("#sel-chat-adapter","CLAUDE_CODE");
    await p.fill("#input-chat-prompt","가상 질문");
    const confirmation=new Promise(resolve=>p.once("dialog",async d=>{await d.dismiss();resolve(d.message());}));
    await p.click("#btn-chat-send");
    assert.match(await confirmation,/가상 질문/);
    assert.equal(await p.inputValue("#input-chat-prompt"),"가상 질문");
  });
  await test("실패한 교체 파일에 이전 검산 결과가 남지 않는다",async t=>{
    const p=await pageFor(t);await p.click('[data-tab="health"]');
    await p.click("#btn-health-demo");await p.waitForSelector("#health-meta:not(:empty)");
    await p.setInputFiles("#input-health-file",{name:"실패.xlsx",mimeType:"application/octet-stream",buffer:Buffer.from("not xlsx")});
    await p.waitForFunction(()=>document.getElementById("global-toast").textContent.includes("오류"));
    assert.equal(await p.isVisible("#health-result"),false);
    await p.click('[data-tab="firewall"]');
    assert.doesNotMatch(await p.innerText("#panel-firewall"),/실패.xlsx/);
  });
  await test("견적 파일 개수 오류와 가림 설정 변경 시 지난 판 숨김",async t=>{
    const p=await pageFor(t);await p.click('[data-tab="quotes"]');
    await p.click("#btn-quotes-demo");await p.waitForSelector("#quotes-result");
    await p.setInputFiles("#input-quotes-files",{name:"한개.xlsx",mimeType:"application/octet-stream",buffer:Buffer.from("x")});
    assert.equal(await p.isVisible("#quotes-result"),false);
    await p.click('[data-tab="firewall"]');await p.click("#btn-run-firewall");await p.waitForSelector("#firewall-result");
    await p.selectOption("#sel-price-mode","SCALED");
    assert.equal(await p.isVisible("#firewall-result"),false);
  });
  await test("화면별 키보드 이동 · 3개 크기 · 넘침 확인",async t=>{
    const p=await pageFor(t);
    await p.focus('[data-tab="diff"]');await p.keyboard.press("ArrowDown");
    assert.equal(await p.isVisible("#panel-health"),true);
    for(const width of [1440,1024,390]) {
      await p.setViewportSize({width,height:900});
      for(const name of ["health","quotes","pdf","reality","firewall","acp","diff"]){
        if(width<=1024)await p.click("#btn-sidebar-toggle");
        await p.click('[data-tab="'+name+'"]');
        await p.waitForSelector("#panel-"+name+".active");
        await p.evaluate(()=>Promise.all(document.getAnimations().filter(a=>a.effect.getTiming().iterations!==Infinity).map(a=>a.finished.catch(()=>{}))));
        const overflow=await p.locator(".panel.active").evaluate(e=>e.scrollWidth-e.clientWidth);
        assert.ok(overflow<=1,name+" "+width+"px 넘침 "+overflow);
        if(width!==1024)await p.screenshot({path:join(out,name+"-"+width+".png"),fullPage:true});
      }
    }
  });
  await test("오류 및 외부 요청 없음",()=>assert.deepEqual(errors,[]));
} finally {await browser.close();}
