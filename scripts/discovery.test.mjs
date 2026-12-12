import test from "node:test";
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {base,discoveryFiles} from "./discovery.mjs";
import {topics} from "../site/topics.mjs";

const home=await readFile(new URL("../site/index.html",import.meta.url),"utf8");
const files=discoveryFiles(home);
test("GitHub에서 읽는 두 안내 파일은 사이트와 같은 원문임",async()=>{
  for(const name of ["llms.txt","llms-full.txt"]){
    const copy=await readFile(new URL("../"+name,import.meta.url),"utf8");
    assert.equal(copy.replaceAll("\r\n","\n"),files.get(name),
      "안내 내용을 수정한 뒤 node scripts/discovery.mjs --sync 를 실행하세요.");
  }
});
const guides=["guide","en"];
const routes=[...files.get("sitemap.xml").matchAll(/<loc>([^<]+)<\/loc>/g)].map(m=>m[1]);
const page=address=>files.get(address.slice(base.length)+(address.endsWith("/")?"index.html":""));
const graph=html=>JSON.parse(html.match(/<script type="application\/ld\+json">([^<]*)<\/script>/)[1]);
const text=html=>html.split("<body").at(-1).replace(/<script\b[^>]*>[\s\S]*?<\/script>/g,"").replace(/<[^>]*>/g," ").replace(/\s+/g," ").toLowerCase();

test("사이트맵 주소는 중복·쿼리 없이 공개 정본을 가리킴",()=>{
  assert.equal(routes.length,2+2*(topics.length+1));
  assert.equal(new Set(routes).size,routes.length);
  for(const link of routes){
    assert.ok(link.startsWith(base)&&!/[?#]/.test(link),link);
    if(link!==base+"review.html")assert.ok(page(link).includes('rel="canonical" href="'+link+'"'),link);
  }
  assert.match(files.get("robots.txt"),/Sitemap: https:\/\/wndi1130-dot.github.io\/archos\/sitemap.xml/);
  assert.throws(()=>discoveryFiles(home.replace("<!--guide-links-->","")));
  assert.throws(()=>discoveryFiles(home.replace("<!--product-data-->","")));
});

test("한국어와 영어의 같은 작업을 연결하며 주제별 문서가 고유함",()=>{
  const titles=new Set();
  for(const section of guides){
    const hub=page(base+section+"/");
    for(const t of topics){
      const link=base+section+"/"+t.slug+"/";
      const entry=page(link),data=graph(entry);
      assert.equal(data.url,link);
      assert.equal(data["@type"],"TechArticle");
      assert.ok(text(entry).includes(data.headline.toLowerCase()));
      assert.ok(text(entry).includes(data.description.toLowerCase()));
      assert.ok(!titles.has(data.headline));titles.add(data.headline);
      for(const [lang,path] of [["ko","guide"],["en","en"]]){
        assert.ok(entry.includes('hreflang="'+lang+'" href="'+base+path+'/'+t.slug+'/"'));
      }
      assert.ok(hub.includes('href="../'+section+'/'+t.slug+'/"'));
      assert.ok(files.get("llms.txt").includes("]("+link+")"));
      assert.ok(files.get("llms-full.txt").includes(data.description));
    }
  }
});

test("검색 문구 24개의 주요 단어가 해당 안내 본문에 보임",()=>{
  // Content coverage, not a ranking simulation. No metadata, scripts or search calls.
  const queries={
    "boq-comparison":[["당초 변경 내역서 비교","공사비 증감 대비표"],["excel bills of quantities","construction cost estimates"]],
    "cost-audit":[["견적 검산","엑셀 수량 단가 오류"],["audit construction estimate","BOQ unit prices"]],
    "pdf-overlay":[["신구 도면 비교","PDF 도면 겹쳐 보기"],["PDF drawing revisions","overlay floor plans"]],
    "change-report":[["설계변경 사유서 작성","한글 HWPX 요약"],["one-page design change report","editable HWPX"]],
    "ifc-quantities":[["BIM IFC 물량","면적 부피 단위"],["IFC quantity","BIM model units"]],
    "revision-history":[["설계변경 이력","회의 기록 인계표"],["track estimate revisions","meeting decisions CSV"]]
  };
  assert.deepEqual(Object.keys(queries).sort(),topics.map(t=>t.slug).sort());
  for(const [slug,pairs] of Object.entries(queries)){
    for(const [i,terms] of pairs.entries()){
      const body=text(page(base+guides[i]+"/"+slug+"/").match(/<article>([\s\S]*?)<\/article>/)[1]);
      for(const query of terms)for(const term of query.toLowerCase().split(" ")){
        assert.ok(body.includes(term),slug+" / "+query+" / "+term);
      }
    }
  }
});

test("원문과 기계용 문서의 배포 정보·제한·예제가 일치함",()=>{
  const data=JSON.parse(files.get("archos.json"));
  const html=files.get("index.html");
  assert.deepEqual(graph(html),data);
  const app=data["@graph"].find(e=>e["@type"]==="WebApplication");
  assert.equal(app.url,base+"review.html");assert.ok(app.isAccessibleForFree);
  for(const f of app.featureList)assert.ok(text(html).includes(f.toLowerCase()));
  const full=files.get("llms-full.txt");
  for(const t of topics)for(const l of ["ko","en"]){
    assert.ok(full.includes(t[l].caution));assert.ok(full.includes(t[l].fact));
  }
  assert.ok(files.get("llms.txt").includes(base+"review.html?sample=1"));
  assert.ok(files.get("llms.txt").includes(data["@graph"].find(e=>e.downloadUrl).downloadUrl));
});
