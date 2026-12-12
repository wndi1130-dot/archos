(() => {
  "use strict";
  // The browser sums decimal strings from the verified Rust diff without conversion to Number.
  function money(values) {
    let units = 0n, scale = 0;
    for (const value of values) {
      if (typeof value !== "string" || !/^-?\d+(\.\d+)?$/.test(value)) throw Error("금액 형식을 확인하세요.");
      const decimals = value.split(".")[1]?.length || 0;
      if (decimals > scale) {
        units *= 10n ** BigInt(decimals - scale);
        scale = decimals;
      }
      units += BigInt(value.replace(".", "")) * 10n ** BigInt(scale - decimals);
    }
    if (!scale) return String(units);
    const digits = String(units < 0n ? -units : units).padStart(scale + 1, "0");
    const fraction = digits.slice(-scale).replace(/0+$/, "");
    return (units < 0n ? "-" : "") + digits.slice(0, -scale) + (fraction ? "." + fraction : "");
  }
  function fmt(value) {
    value=money([value]);
    const [num, fraction] = value.split(".");
    return (num.startsWith("-") || value === "0" ? "" : "+") +
      BigInt(num).toLocaleString("ko-KR").replace(/^0$/, num === "-0" ? "-0" : "0") +
      (fraction ? "." + fraction : "") + "원";
  }
  const visibleRows = diff => diff.rows.filter(r => r.status !== "SAME" || r.needs_human);
  function validAmounts(diff) {
    try {
      return Array.isArray(diff.rows) && diff.rows.every(r => {
        for(const key of ["before_qty","after_qty","before_unit_price","after_unit_price"]) {
          if(r[key]!=null)money([r[key]]);
        }
        return (r.status!=="SAME" || money([r.delta_amount])==="0") &&
          money([r.before_amount,r.delta_amount])===money([r.after_amount]);
      });
    }catch{return false;}
  }
  const amount = (rev, group) => money(group.items.map(i => rev.rows[i].delta_amount));
  function totals(rev) {
    const all = rev.rows.map(row => row.delta_amount);
    const sum = confirmed => money(rev.groups.filter(g => g.confirmed === confirmed).map(g => amount(rev, g)));
    return { plus: money(all.filter(a => !a.startsWith("-"))), minus: money(all.filter(a => a.startsWith("-"))),
      net: money(all), checked: sum(true), pending: sum(false), pendingCount: rev.groups.filter(g => !g.confirmed).length };
  }
  function checkGroups(rev) {
    const ids = new Set(rev.groups.map(g => g.id));
    const indexes = rev.groups.flatMap(g => g.items);
    return ids.size === rev.groups.length && rev.groups.every(g => g.items.length && g.depends.every(id => ids.has(id))) &&
      indexes.length === rev.rows.length && new Set(indexes).size === indexes.length &&
      indexes.every(i => Number.isInteger(i) && i >= 0 && i < rev.rows.length);
  }
  function invalidate(rev, id, why = "근거 변경") {
    const affected = new Set([id]);
    const children = new Map();
    for (const g of rev.groups) for (const parent of g.depends) {
      if (!children.has(parent)) children.set(parent, []);
      children.get(parent).push(g.id);
    }
    for (const parent of affected) for (const child of children.get(parent) || []) affected.add(child);
    for (const g of rev.groups) if (affected.has(g.id)) {
      if (g.confirmed) g.recheck = g.id === id ? why : "관련 공종 변경";
      g.confirmed = false;
    }
  }
  function fresh(row, i) {
    return {id: crypto.randomUUID(), items:[i], title:row.name, page:1, box:null, note:"", memo:"",
      confirmed:false, depends:[], featured:false, recheck:""};
  }
  function markUnsaved(rev){delete rev.saved;}
  async function tryDrawing(view,file,prepared,next,previousFile,previous,current){
    try{
      view.release();view.select(next);
      await view.attach(file,prepared);
      if(!current())return false;
      if(!view.ok)throw Error("선택한 도면 쪽을 렌더링하지 못했습니다.");
      return true;
    }catch(error){
      if(!current())return false;
      view.release();view.select(previous);
      if(previousFile)await view.attach(previousFile);
      throw error;
    }
  }
  function unsavedCopy(rev) {
    const copy=structuredClone(rev);
    copy.id=crypto.randomUUID();
    markUnsaved(copy);
    return copy;
  }
  function nextEdition(diff, prev, sample, requested=false) {
    const rows = visibleRows(diff);
    const rev = {id:crypto.randomUUID(), project:diff.project, sample, rows, diff, pdfId:"", pdfName:"",
      basis:"금액 기준 미확인", excluded:"", groups:[], meetings:[], number:1};
    const base=diff.before_source?.sha256;
    const sameSource=/^[a-f0-9]{64}$/i.test(base||"") &&
      [prev?.diff.before_source?.sha256,prev?.diff.after_source?.sha256].includes(base);
    const carry = prev && prev.sample === sample && prev.project === diff.project &&
      (sample || (requested && sameSource));
    rev.series=carry ? prev.series || prev.id : rev.id;
    const used = new Set();
    if (carry) {
      Object.assign(rev, {basis:prev.basis, excluded:prev.excluded, pdfId:prev.pdfId, pdfName:prev.pdfName, number:prev.number+1});
      const index = list => {
        const map = new Map();
        list.forEach((r,i) => map.set(r.line_key, map.has(r.line_key) ? -1 : i));
        return map;
      };
      const old = index(prev.rows), current = index(rows), changed = [];
      const sheetsMatch = diff.before_sheet === prev.diff.before_sheet && diff.after_sheet === prev.diff.after_sheet;
      for (const prior of prev.groups) {
        const g = structuredClone(prior);
        let same = sheetsMatch && base===prev.diff.before_source.sha256;
        g.items = [];
        for (const j of prior.items) {
          const row = prev.rows[j], i = current.get(row.line_key);
          if (i === undefined || i < 0 || old.get(row.line_key) !== j) { same=false; continue; }
          used.add(i);
          g.items.push(i);
          if (JSON.stringify(row) !== JSON.stringify(rows[i])) same = false;
        }
        if (g.items.length) rev.groups.push(g);
        if (!same) changed.push(prior.id);
      }
      for (const id of changed) invalidate(rev,id,"내역 또는 대응 관계 변경");
      const remaining = new Set(rev.groups.map(g=>g.id));
      for (const g of rev.groups) g.depends = g.depends.filter(id => remaining.has(id));
    }
    rows.forEach((row,i) => { if (!used.has(i)) rev.groups.push(fresh(row,i)); });
    rev.groups.sort((a,b) => a.items[0]-b.items[0]);
    if (!carry) rev.groups.slice(0,2).forEach(g=>g.featured=true);
    return rev;
  }
  function suggest(row) {
    const prompts=[];
    if (row.needs_human) prompts.push("원문 산식·항목 대응을 대조하세요.");
    if (/벽|칸막이|도장/.test(row.name)) prompts.push("높이와 개구부 공제 기준을 확인하세요.");
    if (/문|창호/.test(row.name)) prompts.push("창호 일람표와 규격을 대조하세요.");
    if (/전기|조명/.test(row.name)) prompts.push("전기 평면도와 회로 수를 확인하세요.");
    return prompts.join(" ") || "변경 위치와 수량 산출 근거를 확인하세요.";
  }
  function changeKind(r) {
    if(r.status==="ADDED")return "신규";
    if(r.status==="REMOVED")return "삭제";
    if(r.before_unit&&r.before_unit!==r.unit)return "단위 변경";
    const different=(a,b)=>a!=null&&b!=null&&money([a])!==money([b]);
    const qty=different(r.before_qty,r.after_qty), price=different(r.before_unit_price,r.after_unit_price);
    if(qty&&price)return "수량·단가 변동";
    if(price)return "단가 변동";
    if(qty)return "수량 변동";
    return "산출 근거 확인";
  }
  function factDraft(rows) {
    const facts=rows.map(r=>{
      const kind=changeKind(r);
      const details=kind.includes("수량")||kind==="단위 변경"
        ?" ("+r.before_qty+(r.before_unit||r.unit)+" → "+r.after_qty+r.unit+")":"";
      return r.name+" "+kind+details+" · "+fmt(r.delta_amount);
    }).join("\n");
    return facts.length<=300?facts:rows.length+"개 품목 변경 · "+fmt(money(rows.map(r=>r.delta_amount)));
  }
  globalThis.ArchReview = { money, fmt, amount, totals, visibleRows, validAmounts, nextEdition, fresh, invalidate, checkGroups, suggest, unsavedCopy, changeKind, factDraft, tryDrawing, markUnsaved };
})();
