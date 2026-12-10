# `.ccase` v1 — 개방형 건설 변경 증명 프로토콜 (CCP) 명세

- 형식 식별자: `archos-ccase-1`
- 상태: Draft v1.0 (2026-11-29)
- 정본 스키마: `docs/spec/ccase_v1.schema.json`
- 호환 목표: buildingSMART BCF 2.1/3.0 이슈/위치 개념 및 IFC GUID 참조를 수용하면서, Excel 계약 내역·정밀 금액 증감·버전 명시 법규 근거·독립 검증 가능한 해시/서명 사슬로 확장한다.

## 1. 설계 원칙

1. **도구 독립 검증 (Zero Vendor Lock-in)**: ArchOS 앱·계정·구독 없이 표준 JSON + SHA-256(+ 선택 Ed25519)만으로 누구나 무결성과 재계산 일치를 검증한다.
2. **정직한 증명 범위**:
   - SHA-256 `case_digest`는 "기록 이후 1비트라도 변경되면 드러난다"를 증명한다.
   - Ed25519 `signatures`는 "해당 공개키 주체가 이 다이제스트에 서명했다"를 증명한다.
   - 제3자 공인 타임스탬프(RFC 3161 TSA) 필드가 없는 한 `created_at`은 "작성자가 주장한 시각"이며 법적 확정 시각이 아니다.
   - `official_notice`는 항상 `"공식 인허가·계약 확정이 아닌 보조 검증 기록"`임을 명시한다.
3. **정규화 규칙 (Canonicalization)**:
   - 모든 `Decimal` 숫자는 부동소수점 오차 방지를 위해 **정규 십진 문자열**(예: `"10200000"`, `"-3.50"`)로 직렬화한다.
   - `case_digest`는 `case_digest`와 `signatures` 필드를 제외한 본문 객체를 **재귀적 키 사전순(UTF-8 코드포인트 순) 정렬 + 공백 없는 UTF-8 JSON**으로 직렬화한 바이트의 소문자 16진 SHA-256(64자)이다.

## 2. 최상위 구조

| 필드 | 타입 | 필수 | 설명 |
|---|---|---|---|
| `format` | string | 예 | 고정값 `"archos-ccase-1"` |
| `case_id` | string | 예 | 불변 식별자 (ULID 또는 `CC-...`, 1~64자 ASCII) |
| `project` | string | 예 | 프로젝트 식별자 (외부 공유 시 가명 허용) |
| `title` | string | 예 | 변경 건 요약 제목 (NFC, 제어문자 금지) |
| `created_at` | string | 예 | RFC 3339 UTC/오프셋 타임스탬프 |
| `actor` | string | 예 | 작성 주체 식별자 |
| `official_notice` | string | 예 | 공식 문서 아님 고지 고정 문구 |
| `previous_hash` | string \| null | 예 | 이전 `ChangeCase`의 `case_digest` (최초 건은 `null`) |
| `sources` | SourceRef[] | 예 | 당초/변경/사진/도면 원본 파일 메타(`role`, `file_name`, `sha256`, `byte_size`, `media_type`) |
| `boq_diff` | BoqDiffSummary \| null | 아니오 | 당초↔변경 내역 총액·증감 분해·행별 변경 요약 및 원본 셀 참조 |
| `rule_refs` | RuleRef[] | 예 | 적용 법규·규정 팩 ID·시행일·조항 코드·판정(`PASS`/`WARN`/`BLOCK`/`NEEDS_HUMAN`) |
| `pins` | SpatialPinV1[] | 예 | 현장 사진·도면 3중 앵커 핀 목록 (사진은 평문 BLAKE3/SHA-256 해시만 기록) |
| `review_state` | string | 예 | `OPEN` \| `SELECTED` \| `REJECTED` \| `WITHDRAWN` |
| `decision` | DecisionRecord \| null | 아니오 | 검토자 결정(`action`, `actor`, `decided_at`, `reason`) |
| `case_digest` | string | 예 | 본문(digest·signatures 제외) 정규 JSON의 SHA-256 |
| `signatures` | SignatureEntry[] | 예 | 선택적 Ed25519 서명 배열(`key_id`, `algorithm`, `signer`, `signed_at`, `signature_hex`) |

## 3. 3중 앵커 현장 핀 스키마 (`SpatialPinV1`)

도면 리비전 교체(Rev A → Rev B) 시 여백·축척 이동에도 핀이 유실되지 않도록 세 좌표계를 동시 기록한다:
- `norm_xy`: `[u, v]` (0.0~1.0 정규화 시트 좌표)
- `world_mm`: `[x_mm, y_mm]` (도면 실측 밀리미터 좌표, 미확인 시 `null`)
- `semantic_anchor`: `{ room_id, room_rel_uv, nearest_entity_handle, grid_ref, ifc_guid, bcf_viewpoint_guid }`
- `photos`: `[{ name, media_type, byte_size, sha256, exif_stripped: true }]` (EXIF/GPS 말소 필수)
- `remap_state`: `ANCHORED_EXACT` \| `REMAPPED_AUTO` \| `ORPHANED_NEEDS_REANCHOR`

## 4. 독립 검증 규칙 (`verify_ccase_v1`)

1. JSON 파싱 시 중복 키·`NaN`·`Infinity` 거부.
2. `format == "archos-ccase-1"` 및 필수 키·해시 형식(소문자 64-hex) 검증.
3. `boq_diff` 존재 시 `before_total + delta_total == after_total` Exact Decimal 보존 법칙 재검증.
4. `case_digest`를 본문 정규 JSON에서 재계산해 기록된 `case_digest`와 상수시간 비교(불일치 시 `DIGEST_MISMATCH`).
5. `previous_hash` 체인 검증(복수 케이스 입력 시 연쇄 해시 끊김 탐지).
6. 서명 존재 시 등록된 공개키로 Ed25519 검증(미등록 키는 `UNTRUSTED_KEY`로 명시, 자동 신뢰 금지).
