// Check the actual publish directory, including links in the non-JavaScript HTML.
import {readFile,stat} from "node:fs/promises";
import assert from "node:assert/strict";
import {base} from "./discovery.mjs";

const root=new URL("../dist/pages/",import.meta.url);
const read=path=>readFile(new URL(path,root),"utf8");
const routes=new Set([...((await read("sitemap.xml")).matchAll(/<loc>([^<]+)<\/loc>/g))].map(m=>m[1]));
const visited=new Set(),queue=[base],checked=new Set();
async function check(source,href,follow=false){
  const url=new URL(href,source);
  assert.equal(url.protocol,"https:",href);
  if(url.origin!==new URL(base).origin)return;
  assert.ok(url.href.startsWith(base),href);
  const id=url.hash.slice(1);
  url.search="";url.hash="";
  const key=url.href.slice(base.length)+(url.pathname.endsWith("/")?"index.html":"");
  if(!checked.has(key)){
    const file=await stat(new URL(key,root));
    assert.ok(file.isFile()&&file.size>0,key);checked.add(key);
  }
  if(key.endsWith(".html")){
    assert.ok(routes.has(url.href),"Unlisted page "+url.href);
    if(follow&&!visited.has(url.href))queue.push(url.href);
    if(id)assert.ok((await read(key)).includes('id="'+id+'"'),href);
  }
}
while(queue.length){
  const address=queue.shift();
  if(visited.has(address))continue;
  visited.add(address);
  const html=await read(address.slice(base.length)+(address.endsWith("/")?"index.html":""));
  assert.ok(html.includes('rel="canonical" href="'+address+'"'),address);
  assert.ok(!/<!--(?:product-data|guide-links|panel|dialog)-->/.test(html),address);
  for(const [,tag,href] of html.matchAll(/<(a|link|img|video|script)\b[^>]*?\s(?:href|src)="([^"]+)"/g)){
    await check(address,href,tag==="a");
  }
}
assert.deepEqual(visited,routes);
for(const name of ["llms.txt","llms-full.txt"]){
  for(const [,href] of (await read(name)).matchAll(/\]\(([^)]+)\)/g))await check(base,href);
}
console.log("사이트맵 "+routes.size+"개 모두 첫 화면에서 접근 가능, 내부 파일 "+checked.size+"개 존재 확인");
