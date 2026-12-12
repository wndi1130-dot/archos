// A single set of verified task descriptions drives the human and machine-readable guides.
import {locales, resources, topics} from "../site/topics.mjs";
import {readFile, writeFile} from "node:fs/promises";
import {pathToFileURL} from "node:url";

export const base="https://wndi1130-dot.github.io/archos/";
const repo="https://github.com/wndi1130-dot/archos";
const absolute=path=>new URL(path,base).href;
const esc=text=>String(text).replaceAll("&","&amp;").replaceAll("<","&lt;").replaceAll(">","&gt;").replaceAll('"',"&quot;");
const encode=value=>JSON.stringify(value).replaceAll("<","\\u003c");
const langKeys=Object.keys(locales);
const pathOf=(lang,topic)=>locales[lang].path+(topic?topic.slug+"/":"");
const pageUrl=(lang,topic)=>absolute(pathOf(lang,topic));
const resourceLabel=(lang,key)=>resources[key][lang==="ko"?1:2];
const resourceLink=(key,prefix)=>resources[key][0].startsWith("https://")?resources[key][0]:prefix+resources[key][0];

function productGraph(windows){
  return {"@context":"https://schema.org","@graph":[
    {"@type":"WebSite","@id":base+"#site",name:"ArchOS",url:base,inLanguage:["ko","en"],
     mainEntity:{"@id":base+"#app"}},
    {"@type":"WebApplication","@id":base+"#app",name:"ArchOS",applicationCategory:"BusinessApplication",
     url:absolute("review.html"),sameAs:repo,isAccessibleForFree:true,inLanguage:"ko",
     screenshot:absolute("review.jpg"),image:absolute("icon.svg"),license:repo+"#license",
     softwareHelp:langKeys.map(lang=>pageUrl(lang)),featureList:topics.map(t=>t.ko.label),
     operatingSystem:"Web",browserRequirements:"JavaScript, WebAssembly"},
    {"@type":"SoftwareSourceCode","@id":base+"#source",name:"ArchOS",codeRepository:repo,
     programmingLanguage:["Rust","JavaScript"],license:repo+"#license",targetProduct:{"@id":base+"#app"}},
    {"@type":"SoftwareApplication","@id":base+"#windows-app",name:"ArchOS",operatingSystem:"Windows 64비트",
     applicationCategory:"BusinessApplication",url:base+"#windows",downloadUrl:windows,isAccessibleForFree:true}
  ]};
}

function guideLinks(lang,prefix){
  return topics.map((topic,i)=>`<a href="${prefix}${pathOf(lang,topic)}"><span>0${i+1}</span>${esc(topic[lang].label)}<b aria-hidden="true">↗</b></a>`).join("\n");
}

function guidePage(lang,topic,windows){
  const d=locales[lang],other=lang==="ko"?"en":"ko",page=topic?.[lang];
  const prefix=topic?"../../":"../",path=pageUrl(lang,topic);
  const title=page?.title||d.title,description=page?.summary||d.description;
  const next=topic&&topics.find(t=>t.slug===topic.next);
  const document={"@context":"https://schema.org","@type":topic?"TechArticle":"CollectionPage",
    name:title,description,inLanguage:lang,url:path,about:{"@type":"WebApplication",name:"ArchOS",url:absolute("review.html")}};
  if(page)document.headline=title;
  else document.hasPart=topics.map(t=>({"@type":"TechArticle",url:pageUrl(lang,t),name:t[lang].title}));
  const files=topic?.files||Object.keys(resources);
  const index=pathOf(lang);
  const assets=files.map(k=>`<a href="${resourceLink(k,prefix)}">${esc(resourceLabel(lang,k))} ↗</a>`).join("\n");
  return `<!doctype html>
<html lang="${lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>${esc(title)} | ArchOS</title>
<meta name="description" content="${esc(description)}">
<link rel="canonical" href="${path}">
${langKeys.map(l=>`<link rel="alternate" hreflang="${l}" href="${pageUrl(l,topic)}">`).join("\n")}
<link rel="alternate" hreflang="x-default" href="${pageUrl("en",topic)}">
<link rel="describedby" type="text/markdown" href="${prefix}llms.txt">
<link rel="sitemap" type="application/xml" href="${prefix}sitemap.xml">
<link rel="icon" href="${prefix}icon.svg">
<meta property="og:title" content="${esc(title)} | ArchOS">
<meta property="og:type" content="${topic?"article":"website"}">
<meta property="og:description" content="${esc(description)}">
<meta property="og:url" content="${path}">
<meta property="og:image" content="${absolute("review.jpg")}">
<meta name="twitter:card" content="summary_large_image">
<link rel="stylesheet" href="${prefix}home.css">
<link rel="stylesheet" href="${prefix}guide.css">
<script type="application/ld+json">${encode(document)}</script>
</head>
<body class="guide">
<header class="wrap nav">
  <a class="logo" href="${prefix}"><img src="${prefix}icon.svg" alt="" width="36" height="36">Arch<span>OS</span></a>
  <div class="languages"><a href="${prefix}${pathOf(other,topic)}" lang="${other}" hreflang="${other}">${d.language}</a><a class="nav-start" href="${prefix}review.html?sample=1">${d.try} ↗</a></div>
</header>
<main class="wrap">
  <div class="guide-grid">
    <article>
      <a class="marker" href="${prefix}${index}">${page?"← "+d.back:d.name}</a>
      <h1>${esc(title)}</h1>
      <p class="lead">${esc(description)}</p>
      ${page?`<h2>${d.steps}</h2><ol>${page.steps.map(s=>`<li>${esc(s)}</li>`).join("\n")}</ol>
      <section class="worked"><h2>${esc(page.fact)}</h2><p>${esc(page.result)}</p></section>
      <h2>${d.limits}</h2><p>${esc(page.caution)}</p>`:
      `<p>${esc(d.usage)}</p><h2>${d.contents}</h2><div class="guide-links">${guideLinks(lang,prefix)}</div>
      <h2 id="privacy">${d.data}</h2><p>${esc(d.privacy)}</p><p>${esc(d.note)}</p>`}
      <div class="actions"><a class="primary" href="${prefix}review.html?sample=1">${d.try} ↗</a><a class="secondary" href="${prefix}review.html">${d.start} →</a></div>
    </article>
    <aside>
      <a href="${prefix}review.jpg"><img src="${prefix}review.jpg" alt="${d.alt}" width="1265" height="712"></a>
      <h2>${d.exampleLabel}</h2><p>${esc(d.example)}</p>
      <div class="downloads-list">${assets}</div>
      ${page?`<p>${esc(d.usage)}</p><a href="${prefix}${index}#privacy">${d.data} →</a>`:""}
    </aside>
  </div>
  ${next?`<section class="guide-next"><p>${d.related}</p><a href="${prefix}${pathOf(lang,next)}">${esc(next[lang].title)} →</a></section>`:""}
</main>
<footer class="wrap"><a href="${prefix}">ArchOS</a><a href="${repo}">${d.source}</a><a href="${windows}">${d.windows}</a>
<a href="${prefix}llms.txt">llms.txt</a><a href="${prefix}sitemap.xml">Sitemap</a></footer>
</body></html>
`;
}

function manifest(windows,full){
  const intro=`# ArchOS — 건축 설계변경 검토 / Construction change review

> ${locales.ko.description} ${locales.en.description}

${locales.ko.usage}
${locales.en.usage}

## Official links

- [ArchOS](${base})
- [GitHub](${repo}): MIT OR Apache-2.0
- [GitHub documentation](${repo}/blob/main/docs/web.md): web features, browser storage and limitations
- [English README](${repo}/blob/main/README.en.md): setup and examples
- [Windows x64](${windows}): unsigned preview, installer and portable ZIP
- [Structured data](${absolute("archos.json")}): Schema.org JSON-LD
- [Sitemap](${absolute("sitemap.xml")})
${full?"":`- [Full bilingual guide](${absolute("llms-full.txt")})\n`}`;
  const sections=langKeys.map(lang=>{
    const d=locales[lang];
    const links=[`- [${d.name}](${pageUrl(lang)})`];
    for(const t of topics){
      const p=t[lang];
      links.push(full?
        `\n### [${p.title}](${pageUrl(lang,t)})\n\n${p.summary}\n\n${p.steps.map((s,i)=>`${i+1}. ${s}`).join("\n")}\n\n${p.fact}\n\n${p.result}\n\n${p.caution}\n`:
        `- [${p.title}](${pageUrl(lang,t)}): ${p.summary}`);
    }
    return `## ${d.name}\n\n${links.join("\n")}\n\n${d.privacy}\n\n${d.example}`;
  });
  const files=Object.keys(resources).map(k=>`- [${resourceLabel("ko",k)} / ${resourceLabel("en",k)}](${resourceLink(k,base)})`);
  return [intro.trim(),...sections,"## Sample files and workbench\n\n"+files.join("\n")].join("\n\n")+"\n";
}

export function discoveryFiles(home){
  const release=home.match(/href="(https:\/\/github\.com\/wndi1130-dot\/archos\/releases\/tag\/[^"]+)"/)?.[1];
  const markers=["<!--guide-links-->","<!--product-data-->"];
  if(!release||!home.includes('rel="canonical" href="'+base+'"')||markers.some(s=>home.split(s).length!==2)){
    throw Error("홈페이지 주소, 배포판, 작업별 링크와 구조화 데이터 위치를 확인하세요.");
  }
  const product=productGraph(release);
  const result=new Map([
    ["index.html",home.replace("<!--guide-links-->",()=>guideLinks("ko","./")).replace("<!--product-data-->",()=>encode(product))],
    ["llms.txt",manifest(release,false)],["llms-full.txt",manifest(release,true)],
    ["archos.json",JSON.stringify(product,null,2)+"\n"]
  ]);
  const urls=[base,absolute("review.html")];
  for(const lang of langKeys){
    for(const topic of [null,...topics]){
      result.set(pathOf(lang,topic)+"index.html",guidePage(lang,topic,release));
      urls.push(pageUrl(lang,topic));
    }
  }
  result.set("sitemap.xml",`<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${urls.map(url=>"  <url><loc>"+esc(url)+"</loc></url>").join("\n")}
</urlset>
`);
  result.set("robots.txt","User-agent: *\nAllow: /\nSitemap: "+absolute("sitemap.xml")+"\n");
  return result;
}

// Explicit maintainer action only. Normal imports and builds never edit tracked files.
if(process.argv[1] && pathToFileURL(process.argv[1]).href===import.meta.url && process.argv[2]==="--sync"){
  const home=await readFile(new URL("../site/index.html",import.meta.url),"utf8");
  const bundle=discoveryFiles(home);
  for(const name of ["llms.txt","llms-full.txt"]){
    await writeFile(new URL("../"+name,import.meta.url),bundle.get(name));
  }
}
