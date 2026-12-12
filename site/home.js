const scenes=[
  ["2,582만 원 → 2,894만 원","직접공사비가 총 312만 원 늘었습니다."],
  ["칸막이 66만 원 + 도장 36만 원","길이 4m × 높이 3m인 벽체 12㎡, 양면 도장 24㎡를 확인했습니다."],
  ["방화문 30만 원 + 천장재 180만 원","아직 확인 중인 두 건입니다. 협의용 설명서에 따로 표시합니다."]
];
const steps=document.querySelectorAll("[data-step]");
steps.forEach((button,n)=>button.addEventListener("click",()=>{
  steps.forEach(b=>b.setAttribute("aria-pressed",String(b===button)));
  document.querySelector(".detail strong").textContent=scenes[n][0];
  document.querySelector(".detail p").textContent=scenes[n][1];
}));
const dialog=document.querySelector("dialog"), video=dialog.querySelector("video");
document.querySelector(".watch").addEventListener("click",e=>{
  if(!dialog.showModal || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey)return;
  e.preventDefault();dialog.showModal();video.play().catch(()=>video.focus());
});
dialog.addEventListener("close",()=>video.pause());
dialog.addEventListener("click",e=>{if(e.target===dialog)dialog.close()});
