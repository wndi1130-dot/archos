// Exercise the same A4 compositor as the workbench, with local synthetic data only.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";
const {chromium}=createRequire(import.meta.url)(process.env.PLAYWRIGHT_PATH || "playwright");
const url=new URL(process.argv[2]), out=process.argv[3];
assert.equal(url.hostname,"127.0.0.1");
await mkdir(out,{recursive:true});
const browser=await chromium.launch({channel:"chrome"});
try{
  const errors=[];
  const page=await browser.newPage({viewport:{width:1440,height:930}});
  page.setDefaultTimeout(14000);
  page.on("pageerror",e=>errors.push(e.message));
  await page.route("**/*",r=>{
    if(r.request().url().startsWith(url.origin+"/"))return r.continue();
    errors.push("외부 요청");return r.abort();
  });
  await page.goto(url.href);
  const click=id=>page.click("#rv-"+id);
  const select=async i=>{
    await page.locator(".rv-row").nth(i).click();
    await page.waitForSelector("#rv-mark:enabled");
  };
  async function verify(name,count,drawings,total) {
    await page.waitForSelector("#rv-print:enabled");
    const state=await page.evaluate(()=>{
      const sheet=document.querySelector("#rv-sheet");
      const view=document.querySelector(".br-view");
      return {items:sheet.querySelectorAll("article").length,images:sheet.querySelectorAll("figure img").length,
        density:sheet.dataset.density, overflow:view.scrollWidth-view.clientWidth, scale:sheet.getBoundingClientRect().width/sheet.offsetWidth};
    });
    assert.equal(state.items,count);assert.equal(state.images,drawings);
    assert.ok(state.overflow<=1,JSON.stringify(state));
    if(state.scale<.9){
      await page.click("#br-scale");
      assert.ok(await page.evaluate(()=>document.querySelector(".br-view").scrollWidth>700));
      await page.click("#br-scale");
    }
    const bytes=await page.pdf({path:path.join(out,name+".pdf"),preferCSSPageSize:true,printBackground:true});
    const result=await page.evaluate(async data=>{
      const lib=await import("/assets/review/pdf.min.mjs");
      const task=lib.getDocument({data:Uint8Array.from(atob(data),c=>c.charCodeAt(0))});
      try{
        const doc=await task.promise, first=await doc.getPage(1);
        const area=first.getViewport({scale:1}),canvas=document.createElement("canvas");
        canvas.width=Math.ceil(area.width);canvas.height=Math.ceil(area.height);
        await first.render({canvasContext:canvas.getContext("2d"),viewport:area}).promise;
        return {pages:doc.numPages,width:area.width,height:area.height,image:canvas.toDataURL(),
          text:(await first.getTextContent()).items.map(x=>x.str).join("").replace(/\s/g,"")};
      }finally{await task.destroy();}
    },bytes.toString("base64"));
    assert.equal(result.pages,1);
    assert.ok(Math.abs(result.width-595)<2&&Math.abs(result.height-842)<2);
    assert.ok(result.text.includes(total)&&result.text.includes("01/01"),result.text);
    assert.doesNotMatch(result.text,/비공개|미확인초안/);
    await writeFile(path.join(out,name+".png"),Buffer.from(result.image.split(",")[1],"base64"));
    console.log("통과",name,state.density,"A4 한 쪽",state.items,"건",state.images,"도면");
    await click("close");
    await page.waitForSelector("#rv-sheet",{state:"detached"});
  }
  await page.click("#btn-diff-demo");
  await page.waitForSelector("#rv-mark:enabled");
  await page.fill("#rv-note","회의실 두 곳을 분리하면서 칸막이를 12㎡ 추가했습니다.");
  await click("confirm");
  await select(0);await page.uncheck("#rv-star");await click("preview");
  await verify("one",1,1,"3,120,000");
  await page.check("#rv-star");await select(2);await page.check("#rv-star");
  await page.setViewportSize({width:390,height:844});await click("preview");
  await verify("three",3,3,"3,120,000");
  await page.setViewportSize({width:1366,height:900});
  async function fixture(excess){
    await page.evaluate(async excess=>{
      const rows=[{status:"CHANGED",name:"외부 데크",unit:"㎡",before_qty:"75",after_qty:"50",delta_amount:"-5000000",before_amount:"15000000",after_amount:"10000000"}];
      const model=ArchReview.nextEdition({rows,project:"교육연구시설 외부공간 정비",summary:{
        before_total:"95000000",after_total:"90000000",delta_total:"-5000000",source_health_error_count:1
      }},null,false);
      model.groups[0].note="미확인 초안";
      model.excluded=excess?"제외 범위가 길어지는 사례입니다. ".repeat(250):"조경 공사 별도";
      const d=document.getElementById("rv-dialog");
      d.classList.add("wide");d.showModal();
      await ArchBrief.preview(model,async()=>"",document.getElementById("rv-body"),()=>d.open);
    },excess);
  }
  await fixture(false);
  assert.match(await page.innerText(".br-comparison"),/15,000,000원/);
  assert.match(await page.innerText("#rv-sheet"),/산식 오류 1건/);
  await verify("deduction",1,0,"-5,000,000");
  await fixture(true);
  assert.ok(await page.isDisabled("#rv-print"));
  assert.match(await page.innerText("#rv-print-hint"),/한 장을 넘었/);
  await page.emulateMedia({media:"print"});
  assert.ok(await page.isHidden("#rv-sheet"));
  assert.deepEqual(errors,[]);
  console.log("통과 · 초과 분량 인쇄 차단, 외부 요청 0건");
}finally{await browser.close();}
