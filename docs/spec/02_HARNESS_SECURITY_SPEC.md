# Anti-T3-Code Zero-Telemetry 건설 전용 AI 하네스 보안 명세

- 버전: v1.0 (2026-11-29)
- 구현 크레이트: `arch_redact`(Wave 1 구현) · `arch_harness_cli`(Wave 2~3)
- 설계 배경: 2026-11 T3 Code 텔레메트리/외부 인증파일(`~/.codex/auth.json`, `~/.claude.json`) 무단 접근 사태의 구조적 반대 모델.

## 1. 이중 평면 구조 (ACP 제어 + MCP 도메인/제안)

1. **제어 평면 — ACP (Agent Client Protocol, JSON-RPC 2.0 over stdio)**:
   - 지원 대상: 공식 경로로 설치된 `OpenCode`, `Codex CLI`, `Claude Code`, `Gemini CLI`, 로컬 `Ollama` ACP 브리지.
   - 소비자 구독 ToS 준수: 비공식 토큰 스크래핑이나 인증 우회를 금지한다. 인증은 100% 사용자 CLI 내부가 소유한다.
   - 강제 핸드셰이크:
     - `initialize`: `fs.readTextFile = false`, `fs.writeTextFile = false`, `terminal = false` 선언.
     - `session/new`: `cwd`를 프로젝트 Vault가 아닌 빈 에페메랄 임시 폴더(`%TEMP%/arch-acp-<id>`)로 지정.
     - 에이전트→클라이언트 역방향 콜백(`fs/*`, `terminal/*`) 전원 `-32003 PermissionDenied` 거절.
2. **데이터·제안 평면 — MCP (Model Context Protocol)**:
   - **Read Tools (원본 바이트·로컬 경로 미노출, `arch_redact` 통과 IR만 반환)**:
     `inspect_estimate`, `compare_revisions`, `query_rule`, `query_rooms`, `get_pin_context`, `verify_evidence`.
   - **Staging Proposal Tool (원장 직접 쓰기 금지)**:
     `submit_change_proposal(ChangeProposalAst)` → Rust Compiler Gate가 ① 원본 해시/ID 실존(`ERR_PHANTOM_REF`), ② Exact Decimal 재계산, ③ 법규 팩 검증 후 진단 반환(최대 3회 자가수정).
   - **Fail-Closed 감사 로그**: 매 MCP 호출을 append-only `audit.jsonl`에 `fsync` 기록하며, 감사 쓰기 실패 시 데이터를 반환하지 않는다.

## 2. 구조적 프라이버시 보장 (5대 경계)

1. **외부 자격증명 비접근**: `~/.codex/*`, `~/.claude*`, `~/.gemini/*`, `~/.config/opencode/*`, OS 키체인, 브라우저 쿠키를 읽는 코드 0줄. 자식 프로세스 환경변수는 최소 Allowlist만 전달.
2. **컴파일 타임 Zero-Telemetry**: `deny.toml`의 `[bans]`에서 `sentry*`, `opentelemetry*`, `posthog*`, `segment*`, `axiom*`, `mixpanel*`, `amplitude*` 전면 금지. 핵심 커널 크레이트(`arch_schema`, `arch_boq`, `arch_redact`)는 네트워크/HTTP 크레이트 의존성 0개.
3. **2단계 OS 커널 격리**:
   - Tier 1(기본): 빈 스크래치 `cwd` + ACP 역콜백 차단 + MCP-only 플래그.
   - Tier 2(Strict Vault): Windows AppContainer/Restricted Token + Job Object(`KILL_ON_JOB_CLOSE`), macOS Seatbelt, Linux `landlock`으로 에이전트의 로컬 Vault 읽기 차단.
4. **`arch_redact` 프라이버시·인젝션 방화벽**:
   - 가역적 PII 토큰화: `[CLIENT_01]`, `[FIRM_01]`, `[SITE_ADDR_01]`, `[PHONE_01]`, `[EMAIL_01]`, `[BIZREG_01]`.
   - **Price Blind Mode**:
     - `StrictQuantityOnly`: 모든 단가·금액을 `[PRICE_REDACTED]`로 마스킹.
     - `ScaledRatioMode(alpha)`: 세션별 양수 승수 `alpha`($\in [0.37, 2.83]$)로 전 금액을 균일 스케일링해 비중·증감률만 추론 허용. 최종 금액은 역산하지 않고 Rust Kernel이 원본 Decimal로 전량 재계산.
   - **간접 프롬프트 인젝션 세정**: Unicode Bidi Override(`U+202A..202E`, `U+2066..2069`), Zero-Width(`U+200B..200F`), 제어문자 제거 + `SUSPICIOUS_HIDDEN_TEXT` 플래그 + 모든 문서 문자열 `trust: "untrusted_document_data"` 격리.
   - **익명화 버그 리포터**: 파싱 실패 시 회사명·현장명·단가를 로컬에서 치환한 최소 재현 JSON/XLSX만 생성, 사용자 평문 확인 후 동의 시에만 전송.
5. **사진 EXIF 말소**: 픽셀 디코딩 → 무메타 WebP 재인코딩으로 EXIF/GPS/IFD1 썸네일 0바이트.

## 3. 공개 검증 스위트 (Trust Center Pass/Fail Gate)

| 게이트 | 검증 방법 | Pass 조건 |
|---|---|---|
| G1 컴파일 텔레메트리 0 | `cargo deny --frozen check bans licenses` + `cargo tree` | 금지 크레이트 0건, 커널 네트워크 크레이트 0건 |
| G2 Honeypot Canary | 가짜 `~/.codex/auth.json`·`~/.claude.json`·`~/.gemini/oauth_creds.json` 배치 후 감시 | 우리 바이너리 `open() == 0`, 패킷/로그 카나리 0건 |
| G3 Zero-Egress | 격리 NetNS/Playwright 인터셉터 120초 유휴 + 로컬 워크플로우 | 비루프백 패킷 0건, 외부 DNS 0건 |
| G4 PII·인젝션 퍼징 | `arch_redact` 카나리 스위트(전화·이메일·사업자번호·회사명·단가·Bidi) | 평문 카나리 노출 0건, 로컬 복원 100% |
| G5 인젝션 Blast Radius | 감염된 모의 에이전트가 `fs/write`·환각 ID·조작 합계 제출 | 쓰기 거절 100%, 환각 ID 거절 100%, Journal 무단 쓰기 0건 |
| G6 Native↔WASM 비트 일치 | 동일 입력에서 `SHA-256(native) == SHA-256(wasm)` | 100% 일치 |
| G7 재현 가능 빌드 | `--locked` + `SOURCE_DATE_EPOCH` 이중 빌드 | 바이너리 SHA-256 완전 일치 |
