import {base} from "./hwpx-base.mjs";
const encoder = new TextEncoder();
const escapeXml = value => String(value).replace(/[&<>"']/g, ch => ({ "&":"&amp;", "<":"&lt;", ">":"&gt;", '"':"&quot;", "'":"&apos;" })[ch]);
const crcTable = Uint32Array.from({length:256}, (_, n) => { let c=n; for(let i=0;i<8;i++) c=c&1 ? 0xedb88320^(c>>>1) : c>>>1; return c>>>0; });
const crc32 = bytes => { let c=0xffffffff; for(const b of bytes) c=crcTable[(c^b)&255]^(c>>>8); return (c^0xffffffff)>>>0; };
const u16=n=>[n&255,n>>>8&255], u32=n=>[n&255,n>>>8&255,n>>>16&255,n>>>24&255];
function archive(files) {
  const local=[], central=[]; let offset=0;
  for(const [name,text] of files) {
    const n=encoder.encode(name), d=encoder.encode(text), crc=crc32(d);
    const header=[...u32(0x04034b50),...u16(20),...u16(0x800),...u16(0),...u16(0),...u16(0),...u32(crc),...u32(d.length),...u32(d.length),...u16(n.length),...u16(0),...n];
    local.push(...header); for(const byte of d)local.push(byte);
    central.push(...u32(0x02014b50),...u16(20),...u16(20),...u16(0x800),...u16(0),...u16(0),...u16(0),...u32(crc),...u32(d.length),...u32(d.length),...u16(n.length),...u16(0),...u16(0),...u16(0),...u16(0),...u32(0),...u32(offset),...n);
    offset+=header.length+d.length;
  }
  const cd=central.flat();
  return new Uint8Array([...local,...cd,...u32(0x06054b50),...u16(0),...u16(0),...u16(files.length),...u16(files.length),...u32(cd.length),...u32(offset),...u16(0)]);
}

// Seven built-in character styles precede the ArchOS styles in the blank document.
function styledHeader(){
  const header=base["Contents/header.xml"];
  const face=header.match(/<hh:charPr id="5"[^>]*>[\s\S]*?<\/hh:charPr>/)?.[0];
  if(!face||!header.includes('<hh:charProperties itemCnt="7">'))throw Error("한글 문서의 서식을 확인하세요.");
  const styles=[
    [1000,"#00306B",true], [2400,"#142C48",true], [1100,"#324762",false],
    [1900,"#00306B",true], [1350,"#173D68",true], [1000,"#52647B",false],
    [1100,"#166052",true], [1100,"#84541C",true], [520,"#FFFFFF",false]
  ];
  const extra=styles.map(([size,color,bold],k)=>{
    let s=face.replace('id="5"','id="'+(k+7)+'"').replace('height="1600"','height="'+size+'"')
      .replace('textColor="#2E74B5"','textColor="'+color+'"').replace("<hh:bold/>","");
    if(bold)s=s.replace("<hh:underline ",'<hh:bold/><hh:underline ');
    return s;
  });
  return header.replace('charProperties itemCnt="7"','charProperties itemCnt="'+(7+styles.length)+'"')
    .replace("</hh:charProperties>",extra.join("")+"</hh:charProperties>");
}
export function makeHwpx(rev) {
  const m=globalThis.ArchBrief.project(rev), {fmt}=globalThis.ArchReview;
  const gap=[15," "];
  const blocks=[
    [7,"ArchOS      /      "+m.purpose+(m.sample?" · 예시":"")+"      /      제"+m.edition+"판"], gap,
    [8,"설계변경 설명서"],[9,m.project+"    ·    "+m.basis],gap,gap,
    [7,"공사비 증감"],[10,fmt(m.total.net)],
    [9,"당초 "+m.before+"    →    변경 "+m.after],gap,
    [13,"확인 완료      "+fmt(m.total.checked)],
    [14,"확인 중         "+fmt(m.total.pending)+"    ·    "+m.total.pendingCount+"건"]];
  if(m.errorCount)blocks.push([14,"원본 오류 "+m.errorCount+"건 재검토 필요"]);
  if(m.excluded)blocks.push([12,"별도 검토    "+m.excluded]);
  blocks.push(gap,gap,[7,"주요 변경 내역      /      전체 "+m.count+"건"],gap);
  for(const [i,e] of m.entries.entries()){
    blocks.push([11,"0"+(i+1)+"    "+e.title+"      "+e.delta]);
    if(e.confirmed)blocks.push([13,"확인 완료    ·    도면 "+e.page+"쪽"],[9,e.note]);
    else blocks.push([14,"확인 중"]);
    blocks.push(gap);
  }
  if(m.other.count)blocks.push([9,"그 외 "+m.other.count+"건      "+fmt(m.other.net)]);
  blocks.push(gap,[12,"도면 발췌는 A4 설명서에 수록함. 확인 중인 항목의 사유는 제외함."]);
  const lines=blocks.map(([,t])=>t.replace(/[\u0000-\u001f\u007f]/g," "));
  const section=base["Contents/section0.xml"];
  const prefix=section.slice(0,section.indexOf("<hp:t/>"));
  if(!prefix.endsWith(">")||!prefix.includes("<hp:secPr"))throw Error("문서 기본 양식을 열지 못했습니다.");
  const paragraphs=lines.map((s,i)=>(i?'<hp:p id="'+i+'" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="'+blocks[i][0]+'">':prefix.replace(/charPrIDRef="0">$/,'charPrIDRef="7">'))
     +'<hp:t>'+escapeXml(s)+'</hp:t></hp:run></hp:p>').join("");
  return archive(Object.entries({...base,"Contents/header.xml":styledHeader(),"Contents/section0.xml":paragraphs+"</hs:sec>","Preview/PrvText.txt":lines.join("\r\n")}));
}
