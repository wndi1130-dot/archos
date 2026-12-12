// Public copy shared by the web guides, llms.txt and the downloadable text reference.
export const locales = {
  ko: {
    path: "guide/", name: "건축 설계변경 실무 가이드",
    title: "엑셀 내역서 비교부터 설계변경 설명서까지",
    description: "ArchOS는 건축사사무소와 건설 현장의 설계·적산·공무 담당자를 위한 무료 오픈소스 프로그램입니다. 엑셀 내역서 두 판을 대조하고 PDF 도면에서 근거를 골라 발주처용 자료를 만듭니다.",
    usage: "웹 작업대는 한국어로 제공되며 설치와 회원가입 없이 사용할 수 있습니다. 계산에는 자바스크립트와 WebAssembly가 필요합니다.",
    privacy: "웹에서는 XLSX와 도면을 브라우저에서 처리합니다. 저장을 선택하면 같은 출처의 다른 GitHub Pages 사이트와 브라우저 저장 공간을 공유할 수 있습니다. 기밀 자료는 로컬 버전에서 검토하세요.",
    example: "샘플은 3층 회의실입니다. 영상과 결과 PDF는 글레스너 하우스 공개 실측도를 쓰며 두 예제의 공사비는 모두 가상입니다.",
    try: "샘플로 시작", start: "내 파일 열기", exampleLabel: "예제 자료", limits: "확인할 점", steps: "작업 순서",
    contents: "작업별 안내", data: "파일과 개인정보", related: "다음 작업", source: "소스 코드", windows: "Windows 시험판",
    note: "Windows 64비트 시험판은 설치형과 포터블 ZIP으로 제공하며 코드 서명이 없습니다. ArchOS의 코드는 MIT 또는 Apache 2.0 중 하나를 선택해 사용할 수 있습니다.",
    language: "English", back: "전체 가이드", alt: "변경 목록 옆에 평면도를 띄운 ArchOS 작업대"
  },
  en: {
    path: "en/", name: "Construction change review guide",
    title: "Compare bills of quantities and explain design changes",
    description: "ArchOS is a free, open-source tool for architects, estimators and quantity surveyors. Compare two Excel bills of quantities (BOQs), mark the supporting PDF drawing and prepare a one-page cost change report.",
    usage: "The workbench and reports are in Korean. The browser version requires JavaScript and WebAssembly. No account or installation is required.",
    privacy: "The web app processes spreadsheets and drawings in your browser. Saved records may share browser storage with other GitHub Pages projects on the same origin. Use the local version for confidential files.",
    example: "The interactive sample uses a third-floor meeting room. The video and sample PDF use a public drawing of Glessner House. Both examples use fictional costs.",
    try: "Try the sample", start: "Open your files", exampleLabel: "Example files", limits: "What to check", steps: "Steps",
    contents: "Browse by task", data: "Files and privacy", related: "Next step", source: "Source code", windows: "Windows preview",
    note: "The unsigned Windows x64 preview is available as an installer and a portable ZIP. The ArchOS source is available under MIT or Apache 2.0.",
    language: "한국어", back: "All guides", alt: "ArchOS showing cost changes beside a marked floor plan"
  }
};

export const resources = {
  sample: ["review.html?sample=1", "3층 회의실 샘플", "Interactive meeting room sample"],
  review: ["review.html", "내 엑셀 파일 비교하기", "Open the workbench"],
  before: ["before.xlsx", "당초 내역서 XLSX", "Original BOQ (XLSX)"],
  after: ["after.xlsx", "변경 내역서 XLSX", "Revised BOQ (XLSX)"],
  plan: ["A-101_Glessner.pdf", "글레스너 하우스 평면도 PDF", "Glessner House floor plan (PDF)"],
  report: ["ArchOS_Glessner.pdf", "발주처용 설계변경 설명서 PDF", "Example change report (PDF)"],
  video: ["ArchOS-60s.mp4", "1분 시연 영상", "One-minute demo"],
  provenance: ["https://github.com/wndi1130-dot/archos/tree/main/docs/demo", "도면 출처와 가상 내역", "Drawing credits and example data"]
};

export const topics = [
  {
    slug:"boq-comparison", files:["before","after"], next:"cost-audit",
    ko:{
      label:"엑셀 내역서 비교", title:"당초·변경 내역서 비교와 공사비 증감 대비표 만들기",
      summary:"엑셀 공사내역서 두 개를 비교하면 수량 변경, 단가 변경, 추가·삭제 품목을 찾을 수 있습니다. ArchOS에서 공사비 증감 비교표를 확인하고 변경내역서를 XLSX로 내려받으세요.",
      steps:[
        "‘내 파일 열기’에서 당초 내역서를 A에, 변경 내역서를 B에 넣습니다. 각각 16MB 이하의 XLSX 파일을 준비하세요.",
        "프로젝트 이름을 적고 ‘두 내역서 비교하기’를 누릅니다. 왼쪽 변경 목록에서 품목을 고르면 수량과 원본 시트의 행 번호가 표시됩니다.",
        "하단 ‘원본 검산 · 변경내역 엑셀’을 펼쳐 오류를 확인하고 ‘변경내역 엑셀 저장’을 누릅니다."
      ],
      fact:"25,820,000원 → 28,940,000원",
      result:"가상 예제의 총증액은 312만 원입니다. 수량이 바뀐 칸막이·도장 102만 원, 단가가 오른 방화문 30만 원, 새로 추가한 천장재 180만 원의 합입니다.",
      caution:"금액의 부호는 변경 금액에서 당초 금액을 뺀 결과입니다. 예상과 반대라면 두 파일의 순서와 증액·감액을 각각 확인하세요."
    },
    en:{
      label:"Excel BOQ comparison", title:"Compare original and revised Excel bills of quantities",
      summary:"ArchOS compares two construction cost estimates in XLSX format. See how changed quantities, unit prices, additions and deletions affect the total, then export a change schedule.",
      steps:[
        "Choose the original bill of quantities in slot A and the revised BOQ in slot B. Use XLSX files up to 16 MB each.",
        "Name the project and select 두 내역서 비교하기. Choose an item to inspect its quantities and source rows.",
        "Expand 원본 검산 · 변경내역 엑셀, check the warnings and select 변경내역 엑셀 저장 to export an Excel workbook."
      ],
      fact:"₩25,820,000 → ₩28,940,000",
      result:"The fictional increase of ₩3,120,000 consists of ₩1,020,000 in changed quantities, ₩300,000 in higher unit prices and ₩1,800,000 for a new ceiling item.",
      caution:"The change equals the revised cost minus the original cost. If the sign looks wrong, check the file order and review increases and decreases separately."
    }
  },
  {
    slug:"cost-audit", files:["before","after"], next:"change-report",
    ko:{
      label:"견적서 검산", title:"공사비 내역서 검산과 수량·단가 오류 확인",
      summary:"건축 적산이나 견적서 검토 중 합계가 다르면 ArchOS에서 내역서의 원본 금액과 재계산 금액을 비교하세요. 시트와 머리글 위치를 확인하면 어떤 행을 다시 봐야 하는지 알 수 있습니다.",
      steps:[
        "당초·변경 XLSX를 비교한 뒤 ‘원본 검산 · 변경내역 엑셀’을 펼칩니다. 파일별로 인식한 시트명, 머리글 행과 품목 수를 원본에 맞춰 봅니다.",
        "오류·경고 수를 확인합니다. 금액이 다른 행은 원본 엑셀에서 해당 품명과 규격을 찾고 수량, 단가, 반올림 기준을 살펴봅니다.",
        "원본 파일을 수정했다면 새 판으로 다시 비교하세요. 변경이 필요한 행을 고치기 전에 이전 판과 원본을 보관하세요."
      ],
      fact:"6개 × 50,000원 = 300,000원",
      result:"예제의 방화문은 수량이 6개로 같습니다. 단가가 47만 원에서 52만 원으로 올라 총액이 30만 원 늘었습니다. 산식이 맞아도 단가 인상 사유는 별도 확인이 필요합니다.",
      caution:"엑셀 양식에 따라 시트나 머리글을 인식하지 못할 수 있습니다. 경고가 없어도 계약 범위와 누락 품목을 확인하고 공식 견적은 담당자가 검토하세요."
    },
    en:{
      label:"Estimate checks", title:"Audit construction estimate totals and unit prices",
      summary:"Check an Excel BOQ for differences between declared and recalculated amounts. ArchOS identifies the selected sheet, header rows and line items that need another look.",
      steps:[
        "Compare the two XLSX files. Open 원본 검산 · 변경내역 엑셀 and match the sheet name, header and item count to the original workbook.",
        "Review errors and warnings. Look up each affected row and check its specification, quantity, unit price and rounding convention.",
        "Keep the original workbook. After any correction, run a new comparison and check that the change is explained."
      ],
      fact:"6 × ₩50,000 = ₩300,000",
      result:"The example retains six fire doors. A rise from ₩470,000 to ₩520,000 per door explains the arithmetic. The designer still needs to confirm the reason for the higher rate.",
      caution:"Unusual layouts can prevent sheet and header recognition. A clean calculation alone does not confirm scope, completeness or approval."
    }
  },
  {
    slug:"pdf-overlay", files:["plan","video"], next:"change-report",
    ko:{
      label:"PDF 도면 신구 비교", title:"설계변경 전후 PDF 도면 겹쳐 보기",
      summary:"CAD에서 출력한 신구 도면을 비교할 때 ArchOS의 PDF 겹쳐 보기로 추가·삭제된 선 후보를 찾을 수 있습니다. 도면 차이 비교와 비용 근거 지정은 별도 단계입니다.",
      steps:[
        "당초·변경 도면을 같은 축척, 용지 크기, 방향과 출력 원점으로 준비합니다. 샘플 도면으로 연습할 때는 같은 PDF를 두 번 열어 기준선을 확인하세요.",
        "샘플 또는 비교한 내역서를 열고 ‘검토 도구 → PDF 두 판 비교’에서 각각 64MB 이하인 두 PDF를 선택합니다.",
        "같은 도면이 있는 쪽 번호를 넣고 ‘겹쳐 보기’를 누릅니다. 표시할 위치를 찾았다면 검토 화면으로 돌아가 해당 품목에서 ‘PDF 열기 → 영역 표시’로 두 꼭짓점을 지정합니다."
      ],
      fact:"빨강은 추가 후보, 파랑은 삭제 후보",
      result:"동일한 평면도를 두 칸에 넣으면 ‘표시할 차이가 없습니다’가 나옵니다. 도면 전체 윤곽에 색이 겹치면 먼저 원점과 출력 배율을 확인하세요.",
      caution:"이 기능은 두 페이지를 이미지로 비교하는 실험 기능입니다. DWG 원본을 직접 대조하거나 발견한 선을 물량과 공사비로 자동 변환하지 않습니다."
    },
    en:{
      label:"PDF drawing overlay", title:"Overlay two PDF drawing revisions and locate changes",
      summary:"Compare architectural floor plans exported from CAD. ArchOS highlights possible additions and removals so you can mark evidence for a cost change.",
      steps:[
        "Export both drawings at the same scale, page size, orientation and origin. Use the same PDF in both slots to test alignment.",
        "Open a sample or a BOQ comparison. Under 검토 도구 → PDF 두 판 비교, select two PDFs of up to 64 MB each.",
        "Choose the matching page number and press 겹쳐 보기. Back in the cost review, choose a line item, open its PDF and use 영역 표시 to mark two opposite corners."
      ],
      fact:"Red for additions, blue for removals",
      result:"Two identical plans should show no difference. If the outlines of every wall appear twice, check the plot origin and scale before interpreting the result.",
      caution:"This experimental overlay compares rendered pages. It cannot read native DWG revisions or automatically turn line changes into a quantity takeoff."
    }
  },
  {
    slug:"change-report", files:["report","plan","video"], next:"revision-history",
    ko:{
      label:"설계변경 사유서", title:"설계변경 사유와 공사비 증감액을 A4 한 장에 정리하기",
      summary:"발주처에 제출할 설계변경 사유서를 준비할 때 ArchOS에서 도면 일부와 공종별 증감 내역을 한 장에 정리할 수 있습니다. 인쇄용 PDF와 한글에서 편집할 HWPX 요약의 용도가 다릅니다.",
      steps:[
        "3층 회의실 샘플을 열고 경량스터드 칸막이벽을 선택합니다. ‘묶음 편집’에서 친환경 수성도장을 추가해 ‘회의실 분할’로 묶습니다.",
        "표시한 도면과 수량을 대조합니다. ‘근거로 초안 작성’을 눌러 문장을 다듬고, 근거가 맞을 때만 ‘근거 확인’을 누릅니다.",
        "핵심 변경 1~3건을 고른 뒤 ‘설명서 미리보기 → 인쇄 · PDF 저장’으로 도면을 포함해 출력합니다. 편집용 본문은 ‘검토 도구 → 한글 요약 저장’에서 받습니다."
      ],
      fact:"확인 102만 원 · 확인 중 210만 원",
      result:"4m × 3m 칸막이 12㎡와 양면 도장 24㎡의 추가 비용은 66만 원과 36만 원입니다. 나머지 방화문과 천장재는 협의용 문서의 확인 중 금액으로 남습니다.",
      caution:"발주처용 문서에서 내부 메모와 미확인 설명은 제외합니다. HWPX는 텍스트 요약입니다. 공식 변경 승인이나 인허가에 필요한 양식과 절차는 별도로 확인하세요."
    },
    en:{
      label:"Client change report", title:"Prepare a one-page design change report for a client",
      summary:"Combine the drawing detail, reasons for the change and cost breakdown in an A4 PDF. ArchOS also exports an editable Korean HWPX text summary.",
      steps:[
        "Open the meeting room sample and select the partition. Use 묶음 편집 to group the partition with the paint item under one reason.",
        "Check the marked region and quantities. Review the draft wording and press 근거 확인 only when the evidence supports it.",
        "Select one to three highlights. Use 설명서 미리보기 → 인쇄 · PDF 저장 for the illustrated brief or 검토 도구 → 한글 요약 저장 for editable text."
      ],
      fact:"₩1,020,000 verified · ₩2,100,000 pending",
      result:"A 4 m by 3 m partition adds 12 m² of wall and 24 m² of paint across two faces. The wall and paint add ₩660,000 and ₩360,000. Doors and ceiling costs remain under review.",
      caution:"Internal notes and unconfirmed explanations stay out of the brief. HWPX contains text only. The brief supports discussion and does not grant formal change order approval."
    }
  },
  {
    slug:"ifc-quantities", files:["sample"], next:"cost-audit",
    ko:{
      label:"IFC 물량 확인", title:"BIM 모델의 IFC 물량과 단위 확인하기",
      summary:"IFC 파일에 기록된 길이, 면적, 부피, 개수를 ArchOS에서 찾아 내역서의 수량과 대조할 수 있습니다. BIM 물량 산출표를 검토할 때 단위와 값의 출처부터 확인하세요.",
      steps:[
        "‘검토 도구 → IFC 물량 확인’에서 16MB 이하의 IFC STEP 파일을 선택합니다. 예제 내역서에는 IFC 모델이 포함되지 않으므로 별도의 파일이 필요합니다.",
        "수량 이름과 참조 번호를 보고 같은 부재의 값인지 확인합니다. 단위 참조가 있으면 원본 모델의 단위 정의와 대조합니다.",
        "예를 들어 NetArea와 Length를 구분하고, 단면과 양면 중 어떤 면적을 견적에 반영할지 결정합니다."
      ],
      fact:"벽 한 면 12㎡ · 양면 도장 24㎡",
      result:"벽 면적 12㎡를 양면 마감에 그대로 적용하면 반대편 도장 물량이 빠집니다. 내역서와 모델이 같은 면을 집계하는지 확인하세요.",
      caution:"실험 기능으로 파일에 명시된 수량을 최대 100개까지 읽습니다. 3D 형상에서 물량을 새로 산출하거나 단위를 변환하지 않습니다. 값이 없다고 수량이 0인 것은 아닙니다."
    },
    en:{
      label:"IFC quantities", title:"Inspect quantity values in an IFC building model",
      summary:"Check explicit BIM quantity records against a cost estimate. ArchOS reads supported length, area, volume and count entries in IFC STEP files.",
      steps:[
        "Open 검토 도구 → IFC 물량 확인 and choose an IFC STEP file up to 16 MB. Bring your own file. The sample does not include an IFC model.",
        "Read the quantity name and reference number. Check the model definition for project units or an explicit unit reference.",
        "Match the quantity to the measured work. Distinguish length from net area and one wall face from two finished faces."
      ],
      fact:"12 m² of wall · 24 m² of paint",
      result:"In the partition example the single face measures 12 m². Applying this value to both painted faces without adjusting for scope would miss half the paint.",
      caution:"This experimental reader lists up to 100 explicit quantities. It does not calculate geometry or convert units. Missing records do not imply a zero quantity."
    }
  },
  {
    slug:"revision-history", files:["review","before","after"], next:"boq-comparison",
    ko:{
      label:"판 관리와 인계", title:"설계변경 이력과 회의 기록을 저장하고 인계하기",
      summary:"ArchOS에서 내역서 판과 도면 근거, 회의 결정을 함께 보관하고 인계표를 CSV로 내려받을 수 있습니다. 이전 판의 확인 상태가 언제 달라지는지도 확인하세요.",
      steps:[
        "‘이 판 저장’을 누릅니다. 실제 프로젝트에서는 ‘검토 도구’에서 이번 창의 자동 저장을 켜면 변경 후 6초 뒤 저장됩니다. 종료 전에 ‘저장됨’을 확인하세요.",
        "‘이전 판’에서 저장 기록을 열거나 ‘내역서 교체’에서 같은 공사의 다음 판을 연결합니다. 기준 파일이나 도면, 항목이 달라지면 다시 검토합니다.",
        "‘공사비 기준 · 회의 기록’에서 선택한 변경 건의 결정과 다음 조치를 남깁니다. ‘검토 도구’에서 품목명과 회의 문구를 검색하고 내부 인계표를 받습니다."
      ],
      fact:"항목을 합치면 기존 동의도 재검토",
      result:"칸막이 66만 원에만 동의한 뒤 도장까지 합치면 총액은 102만 원입니다. 이전의 동의를 합산 금액에 대한 결정으로 넘기지 않습니다.",
      caution:"CSV에는 참석자 이름과 내부 회의 내용이 포함될 수 있습니다. 발주처에는 별도의 설명서를 사용하세요. 실시간 공동 편집과 기기 간 자동 동기화는 지원하지 않습니다."
    },
    en:{
      label:"Revision history", title:"Track estimate revisions and hand over meeting decisions",
      summary:"Keep drawing references and decisions with a cost revision in ArchOS. Export a CSV handover for an internal review team.",
      steps:[
        "Save the current revision with 이 판 저장. For your own projects you can enable autosave for the current tab. Wait for the saved indicator before closing.",
        "Reopen a saved revision with 이전 판 or link new files for the same project. Review changed drawings, baselines and items again.",
        "Record the decision and next action for the selected change. Search saved revisions and download the internal CSV from 검토 도구."
      ],
      fact:"A decision belongs to its original scope",
      result:"An agreement on the ₩660,000 partition cannot be reused as approval for a combined ₩1,020,000 partition and paint change.",
      caution:"The CSV may include participant names and internal notes. Use the client brief for external sharing. Live co-editing and automatic cross-device sync are unavailable."
    }
  }
];
