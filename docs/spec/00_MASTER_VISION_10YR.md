# ArchOS 10년 마스터 비전 및 실행 계획 (`Git for Construction`)

- 기준일: 2026-11-29
- 기준 저장소: 이 저장소 (기준 태그: `legacy-py-parity-baseline`)
- 상태: 확정 (Wave 1 착수)

## 1. 정체성과 영구 무료 헌장

**정체성**: 건축·건설 프로젝트에서 무엇이, 왜, 얼마나 바뀌었으며 누가 어떤 근거로 승인했는지를 추적·재계산·증명하는 개방형 결정론 커널 및 변경 증명 프로토콜(`Git for Construction`).

> **영구 무료 헌장 (Permanent Free Core Charter)**  
> 개인과 기업은 로컬에서 문서를 열고, 변환하고, 검산하고, 비교하고, 표준 계약규정을 적용하고, `.ccase` 증명을 생성·검증하고, 공식 경로로 자기 AI를 연결하는 권리를 영구 무료로 가진다.  
> 유료 서비스는 기존 로컬 권리를 제한하지 않으며 조직 운영 통제(다현장 관리·SSO·감사 대시보드·퇴사자 기록 보존·ERP/결재 연동·운영 SLA·공인 TSA/신원인증)에만 부과한다. 좌석당 과금을 금지한다.

## 2. 핵심 3대 축 (단일 객체 `ChangeCase` / `.ccase` 통합)

1. **`Change Compiler`**: 도면(DWG/DXF/PDF/IFC) ↔ 수량산출식 ↔ 계약 내역 줄 ↔ 국가별 법규 팩(`rule-pack-*`)을 의존성 그래프로 연결해 변경 영향을 결정론적 `Decimal` 산술로 재컴파일한다. 미확인·불확실 항목은 절대 자동 확정하지 않고 `NEEDS_HUMAN` 또는 `BLOCK`으로 표시한다.
2. **`Reality Commit`**: 현장 모바일 사진·음성·메모를 도면의 3중 앵커(`norm_xy` + `world_mm` + `semantic_anchor`)에 핀 고정하고, EXIF/GPS를 픽셀 재인코딩으로 물리 말소한 뒤 Zero-Knowledge E2EE(`#k=` 프래그먼트)로 즉시 공유해 `ChangeCase`로 승격한다.
3. **`Proof-Carrying Construction`**: 모든 검산·변경 판단을 buildingSMART BCF/IFC 호환 개방형 `.ccase` 증명으로 봉인한다. 감리·발주처가 설치·로그인·구독 없이 브라우저에서 독립 검증한다.

## 3. 아키텍처 불변원칙

1. **SSOT = Rust Kernel**: `unsafe_code = "forbid"`, 금액 부동소수점(`f32`/`f64`) 금지, Exact `Decimal`/`Rational` 산술.
2. **Python 바이트 동등성 단절**: `01b43cc`에서 `legacy-py-parity-baseline`으로 동결한다. 신규 기능은 강타입 Rust IR(`arch_schema`)과 도메인 불변조건(산술 보존·법규·기하 정확도)을 기준으로 검증한다.
3. **Dual-Target (`WASM` + `Native`)**: 동일 Rust 코어를 5분할 지연 로드 WASM(무설치·무업로드 웹앱)과 네이티브 CLI/데스크톱(Tauri v2, 대형 도면 및 BYOA 하네스)으로 동시 컴파일한다.
4. **Anti-T3-Code Zero-Telemetry**: 핵심 커널 크레이트의 네트워크·텔레메트리 의존성 0개(`deny.toml` 강제), 외부 AI 인증파일(`~/.codex/*`, `~/.claude*`, `~/.gemini/*`) 접근 0회(`Honeypot Canary Test` CI 강제).
5. **MPL-2.0 격리**: `acadrust`(DWG/DXF/HATCH) 및 `ifc-lite-core`(IFC)는 도메인 로직 0줄인 어댑터 크레이트(`arch_codec_cad`, `arch_codec_ifc`)에 격리한다.
6. **국가별 법규 팩 분리**: 코어는 국제 공용, 한국 국가/지방계약법·건축법 제119조는 플러그형 `rule-pack-kr-*`로 분리한다.

## 4. Wave 1 → Wave 2 → Wave 3 로드맵 및 통과 기준

### Wave 1 (4주): 무설치 바이럴 론칭 (기존 5턴 Rust 코어 최대 재사용)
- **범위**:
  1. `arch_schema` + `arch_boq` 강타입 코어 절개 (`01b43cc` `xlsx_read`/`estimate_sheet`/`estimate_ledger`/`xlsx_sheet` 래핑)
  2. **건설 내역서 건강검진기**: XLSX 자동 시트/헤더 탐지 → 수량×단가 오류, 소계 누락, 병합/숨김 경고, 선언합 vs 재계산합 차이 적발
  3. **당초·변경 내역서 Git Diff + 2줄 변경내역서 XLSX 출력**: 품목 재정렬/명칭변경 대응 + 증감 분해 + 실무 제출용 2줄 변경내역서 `.xlsx` 결정론 생성
  4. **협력업체 견적 정규화 (Bid Leveling)**: 다수 업체 견적 가로 비교 + 누락 공종(`PATH_GAP`) 경보
  5. **`arch_redact` 프라이버시 방화벽 + 로컬 익명화 버그 리포터**: PII 토큰화, `Price Blind Mode`, 인젝션 세정, 파싱 실패 시 로컬 익명화 재현본 생성
  6. **`.ccase` v1 증명 생성 및 오프라인 독립 검증기**
  7. **WASM 타깃(`arch_wasm_boq`) + 로컬 웹 UI(`arch_web`)** + 건설 특화 텍스트 PDF→Excel 위성 도구
- **통과 기준**: 실무자 테스트 30명+, 허가 문서 100건+, 필수 필드 파싱 95%+, 산술 회귀 100%, 미확인 값 오확정 0건, 자발적 공유 20건+, 파일럿 의향 3곳+.

### Wave 2 (2~6개월): 프로젝트 변경 장부 & `Reality Commit`
- `.ccase` v1 정식 공개 + 브라우저 독립 검증기 + 한국 계약규정 팩(`contract_adjust`·`contract_clock`·`rule_pack`)
- Stage 1 `Reality Commit` PWA: PDF 도면 뷰어 + 3중 앵커 수동 핀 + EXIF 말소 WebP + 카톡 인앱 탈출 + 공사사진대지 자동 생성 + E2EE(`#k=`) 공유 링크 + `ChangeCase` 승격
- `office2pdf`(Typst 지연 로드 WASM) Excel→PDF + QR 자동 각인
- 도메인 전용 MCP 도구 서버(v1) + `arch_redact` 방화벽 + 소규모 기업 3~5곳 관리형 파일럿

### Wave 3 (6~24개월): `Change Compiler` + Anti-T3-Code BYOA 하네스 + CAD/BIM
- `arch_harness_cli`(ACP + MCP + Tier 2 OS 커널 Vault 격리 + 공개 검증 스위트) + Tauri v2 데스크톱
- `acadrust`(DWG/DXF/HATCH) + `ifc-lite-core` + `planar_faces`/`arc_boundary`/2D 정합 + Rev A→B 핀 자동 재매핑
- Stage 2 지하 현장 동기화(`Loro CRDT` + `Iroh QUIC P2P`/블라인드 릴레이)
- 글로벌 규정 팩 및 기업 ERP/결재 검증 SDK
