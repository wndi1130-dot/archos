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

export function makeHwpx(rev) {
  const m=globalThis.ArchBrief.project(rev), {fmt}=globalThis.ArchReview;
  const blocks=["설계변경 설명서    /    "+m.purpose+(m.sample?" · 예시":""),
    m.project+"   ·   제"+m.edition+"판   ·   "+m.basis,
    "당초 "+m.before+"   →   변경 "+m.after,
    "전체 증감 "+fmt(m.total.net)+"   /   확인 "+fmt(m.total.checked)+"   /   확인 중 "+fmt(m.total.pending)];
  if(m.errorCount)blocks.push("내역서 원본 오류 "+m.errorCount+"건 재검토 필요");
  if(m.excluded)blocks.push("별도 검토   "+m.excluded);
  for(const e of m.entries){
    blocks.push("■ "+e.title+"    "+e.delta+"    "+(e.confirmed?"확인":"확인 중"));
    if(e.confirmed)blocks.push("도면 "+e.page+"쪽    "+e.note);
  }
  if(m.other.count)blocks.push("그 외 "+m.other.count+"건    "+fmt(m.other.net));
  const lines=blocks.map(t=>t.replace(/[\u0000-\u001f\u007f]/g," "));
  const section=base["Contents/section0.xml"];
  const prefix=section.slice(0,section.indexOf("<hp:t/>"));
  if(!prefix.endsWith(">")||!prefix.includes("<hp:secPr"))throw Error("문서 기본 양식을 열지 못했습니다.");
  const paragraphs=lines.map((s,i)=>(i?'<hp:p id="'+i+'" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0">':prefix)
     +'<hp:t>'+escapeXml(s)+'</hp:t></hp:run></hp:p>').join("");
  return archive(Object.entries({...base,"Contents/section0.xml":paragraphs+"</hs:sec>","Preview/PrvText.txt":lines.join("\r\n")}));
}
