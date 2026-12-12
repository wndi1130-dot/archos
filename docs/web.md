# ArchOS 웹 검토 도구

[샘플 열기](https://wndi1130-dot.github.io/archos/review.html?sample=1) · [내 파일로 시작](https://wndi1130-dot.github.io/archos/review.html) · [Windows 시험판](https://github.com/wndi1130-dot/archos/releases/tag/v0.1.0-preview.2)

## 첫 검토

1. **샘플로 바로 시작**을 누르면 3층 회의실 예제의 내역서 두 개를 브라우저에서 비교합니다. 4개 항목의 증액 312만 원은 처음에는 모두 미확인입니다.
2. 칸막이벽을 선택해 평면도의 표시를 보세요. **묶음 편집**에서 도장을 추가하면 두 항목의 합이 102만 원이 됩니다.
3. **근거로 초안 작성**을 눌러 수량과 단가의 변동을 확인하고, 이유를 직접 보완한 뒤 **근거 확인**을 누릅니다. 자동으로 작성한 사실 문구도 설계자의 확인이 필요합니다.
4. **설명서 미리보기**에서 확인 102만 원과 확인 중 210만 원을 대조하세요. 확인하지 않은 사유와 내부 메모는 출력하지 않습니다. 인쇄에서 PDF로 저장할 수 있습니다.

[영상 속 글레스너 하우스](demo/README.md)는 다른 도면의 예제입니다. 두 예제 모두 동일한 가상 증감 내역을 씁니다.

## 실제 자료

- 당초와 변경 내역서는 각각 16MB 이하인 XLSX입니다. 자동으로 읽은 시트·머리글 행, 오류·경고 수, 금액이 다른 원본 행과 재계산 결과는 하단 **원본 검산**에서 확인합니다. 인식 결과가 다르면 제출 전에 원본을 대조하세요.
- PDF를 열고 쪽을 고른 뒤 **영역 표시**로 근거를 지정하세요. 형식이 다른 엑셀, 글자가 이미지인 PDF의 검색, 암호화 파일 등은 제한될 수 있습니다.
- **이 판 저장**으로 도면과 판을 보관합니다. **내역서 교체**에서 같은 공사의 다음 판 연결을 선택하면 같은 프로젝트와 기준 파일을 확인합니다. 기준과 내역, 도면이 바뀐 경우 다시 검토합니다.
- 팀에 공유할 자료에는 내부 메모와 참석자 정보가 포함되지 않았는지 먼저 확인하세요. 문제 신고는 실제 도면이나 계약 단가 없이 가상 자료로 재현해 주세요.

## 검토 도구 메뉴

| 기능 | 쓰는 법과 범위 |
| --- | --- |
| 사무소 양식 | 이번 창에서 PDF 머리말의 사무소 이름과 남색·녹색·자주색 중 하나를 지정합니다. |
| HWPX | 발주처용 요약을 편집할 수 있습니다. 금액과 확인 문구를 담으며 도면이 포함된 A4 원본은 PDF를 사용하세요. 공개 예제는 한글 2022로 열어 확인했습니다. |
| 변경 이력·회의 | 저장된 판을 프로젝트명, 변경 이름, 회의 문구로 검색합니다. 개별 변경 건에 회의 결정과 다음 조치를 기록합니다. |
| 담당자 인계 | 현재 항목별 검토 상태와 마지막 회의의 참석자 및 후속 조치를 내부 공유용 CSV에 담습니다. 실시간 공동 편집이나 전자결재는 지원하지 않습니다. |
| PDF 두 판 비교 | 각각 64MB 이하인 PDF 두 개의 같은 쪽을 같은 출력 크기로 정렬해 추가·삭제 선 후보를 표시합니다. 원점·축척·방향이 다르면 결과를 신뢰할 수 없습니다. 공사비에는 자동 반영하지 않습니다. |
| IFC 물량 | 16MB 이하 STEP의 명시적인 길이·면적·부피·개수 값을 최대 100개까지 봅니다. 형상에서 물량을 계산하거나 단위를 변환하지 않습니다. |
| 자동 저장 | 실제 프로젝트에서만 이번 창의 자동 저장을 켤 수 있습니다. 변경 후 6초가 지난 뒤 저장합니다. 종료 전 저장 상태를 확인하세요. |

## 개인정보와 보관

웹 검토 화면은 외부 AI를 사용하지 않습니다. 계산과 파일 처리는 브라우저 안에서 이뤄집니다. 저장 기록은 클라우드에 동기화되지 않으며 같은 브라우저의 같은 출처에 남습니다. 같은 계정의 다른 GitHub Pages 프로젝트가 저장 공간을 공유할 수 있어 기밀 자료에는 로컬 실행을 권장합니다. 공용 기기에서 원본을 열지 마세요. 저장 기록 관리는 **검토 도구 → 이 브라우저의 저장 기록 관리**에 있습니다. 다른 창에서 열린 작업이나 다운로드한 파일은 별도로 관리하세요.

## 개발자용 빌드

Node.js 22 이상, Rust, wasm32-unknown-unknown 대상 및 Cargo.lock과 맞는 wasm-bindgen-cli가 필요합니다.

```sh
cargo build --locked --target wasm32-unknown-unknown --release -p arch_wasm_boq --features wasm
wasm-bindgen --target web --out-dir dist/wasm --out-name archos_boq target/wasm32-unknown-unknown/release/arch_wasm_boq.wasm
node scripts/build-site.mjs
node --test scripts/*.test.mjs
node scripts/check-wasm-site.mjs
node scripts/check-site-links.mjs
```

빌드 출력은 `dist/pages`입니다. CARGO_TARGET_DIR를 바꿨다면 위 wasm-bindgen 입력 경로도 맞추세요. ES 모듈과 WebAssembly를 지원하는 정적 서버로 여세요. GitHub Actions의 [배포 절차](../.github/workflows/pages.yml)는 소스부터 계산 모듈을 빌드합니다.

HWPX의 스타일과 구역 기본 정의는 [python-hwpx](https://github.com/airmang/python-hwpx) 2.24.0의 빈 Skeleton.hwpx에서 가져왔습니다. 개인 메타데이터와 기본 미리보기 이미지를 제외하고 문단을 새로 생성합니다. [저작권 고지](../site/HWPX-NOTICE.txt) 및 [Apache 2.0](../LICENSE-APACHE)을 따릅니다.

## 검색과 문서 제공

[한국어](https://wndi1130-dot.github.io/archos/guide/)와 [영어](https://wndi1130-dot.github.io/archos/en/) 가이드는 자바스크립트를 실행하지 않아도 읽을 수 있는 HTML입니다. 작업별 내용은 [topics.mjs](../site/topics.mjs)에서 관리합니다. 빌드할 때 [문서 생성기](../scripts/discovery.mjs)가 언어별 페이지, 제품 정보, [문서 목록](https://wndi1130-dot.github.io/archos/llms.txt), [통합 원문](https://wndi1130-dot.github.io/archos/llms-full.txt)과 [사이트맵](https://wndi1130-dot.github.io/archos/sitemap.xml)을 함께 만듭니다.

사이트맵에는 대표 주소만 넣습니다. 샘플 실행 주소의 쿼리 문자열은 링크에만 씁니다. 프로젝트의 `/archos/robots.txt`는 사이트 주소 안내용이며 호스트 루트의 크롤링 정책을 설정하지 않습니다. 배포 전 검사는 문서 연결과 내용 일치를 확인합니다. 검색 서비스의 색인과 노출은 별도로 확인해야 합니다.

홈페이지에 접근할 수 없는 환경에서는 저장소의 [문서 목록](../llms.txt)과 [전체 안내](../llms-full.txt)를 직접 읽을 수 있습니다. 안내 내용이나 배포판 주소를 변경한 뒤에는 `node scripts/discovery.mjs --sync`로 두 파일을 갱신하세요. 웹 빌드 결과와 저장소 원문이 다르면 문서 시험이 실패합니다.
