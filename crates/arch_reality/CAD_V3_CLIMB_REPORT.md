# ArchOS CAD v3 실전 기하 엔진·터처 벤치마크 보고서 (`arch_reality`)

- **브랜치 / 대상**: `climb/astra-cad-v3` (`crates/arch_reality/`)
- **불변 조건**: `unsafe_code = "forbid"`, `unwrap_used`/`expect_used`/`panic` = `"deny"`, 외부 크레이트 0건 추가, 제로 네트워크(`NET_HITS = 0`), 기존 25개 `arch_reality` 단위 테스트(원시 곡선·`transform` 차단 포함) 100% 무손실 유지.

## 1. 2단계 CAD 보안·기하 파이프라인 구조

1. **Stage-1 CAD 선형화 전처리기 (`crates/arch_reality/src/cad_normalize.rs`, `curves.rs`, `path.rs`)**
   - 공개 API: `CAD_NORMALIZE_FORMAT` (`"archos-cad-normalize-1"`), `CadNormalizeOptions`, `CadNormalizeReport`, `normalize_cad_svg_to_linear`, `ingest_cad_blueprint_svg`.
   - **계층적 Affine `transform` 평탄화**: `<g>` 중첩 및 요소별 `translate`·`scale`·`rotate(deg[, cx, cy])`·`matrix(a,b,c,d,e,f)`를 최상위 루트 `viewBox` 좌표로 합성·변환(0/90/180/270° 정확 삼각값 적용, `|det| < 1e-9` 특이행렬·비유한값·범위 초과 좌표 fail-closed 차단) 후 `transform` 속성 완전 제거.
   - **유계 곡선·호·원 선형화**: SVG 1.1 Appendix F.6.5–F.6.6 타원호(`A`/`a`, `2·asin(norm)` 상쇄 방지 중심각), 2차(`Q`/`q`/`T`/`t`), 3차(`C`/`c`/`S`/`s`) 베지에 곡선과 `<circle>`(변환 후 최대 특이값 반지름·`max_chord_error` 연동 동적 다각형 분할, 최소 16각형)을 루트 좌표 기준 `max_chord_error`·`max_curve_segments_per_cmd`·`max_total_output_vertices` 예산 안에서 사전 검사 후 다각형 선분으로 변환. 실제 곡선 근사가 발생한 닫힌 실 경계(원형 실 포함)가 수락되면 `curved_room_boundary_detected = true` 및 `CURVED_BOUNDARY_APPROXIMATED` 경고를 정직하게 기록.
   - **Stage-1 동일 XSS 보안 경계**: `MAX_SVG_BYTES`·`MAX_SVG_ELEMENTS`·`MAX_SVG_DEPTH`·`<!DOCTYPE>`·`<script>`·`<foreignObject>`·`on*`·`javascript:`·`url(...)`·중복 속성·미등록 엔티티·루트 외부 엔티티(`<svg></svg>&#32;`)를 원문 단계에서 즉시 차단.
2. **Stage-2 실전 한국어 CAD 노이즈 필터 (`crates/arch_reality/src/svg_ingest.rs`)**
   - 원시 `parse_and_sanitize_blueprint_svg`는 미평탄화 `C`/`Q`/`A` 곡선과 `transform`을 계속 fail-closed 거부(기존 25개 테스트 전원 통과).
   - 닫힌 열거형 `data-cad-role`(`room`, `wall`, `hatch`, `dimension`, `grid`, `furniture`, `column`, `door_swing`, `opening_tag`, `title`) 허용 목록 추가.
   - **미라벨 실전 CAD 휴리스틱 방어**:
     - 세장 벽체 스트립(종횡비·두께 문턱) 비실(Non-room) 제외(`data-room-id` 또는 `data-cad-role="room"` 명시 실·복도는 보호).
     - 이중벽 외곽 구조 껍질(중첩 외벽·내벽 포함 모든 비포함 실 쌍 검사 + 단일 실 동심원 외벽 `>=65%` 면적비 억제) 자동 억제 → 면적 이중 계상 0건.
     - 실 내부 소형 가구·기둥 박스 억제(AABB 사전 필터 + 실제 다각형 `point_in_or_on_polygon` 포함 판정으로 오목 L/U자 빈 공간 인접 실 오삭제 방지).
     - `<tspan>` 역할(`data-cad-role`)·명시 좌표(`x`/`y`) 라벨 추출 연동, 45° 콘크리트 벽체 해칭(`hatch`)·도어 스윙(`door_swing`) 대각선을 구조선 수(`structural_line_count`)와 분리해 직교성·과다 선분 페널티(`orthogonality_score`) 왜곡 방지.
     - 치수 숫자(`3,600`, `12,400`), 레벨 표기(`GL+0.00`, `FL+3,200`), 그리드 버블(`X1`/`Y2`)이 창호 기호(`opening_tag_counts`)로 오탐되지 않도록 차단.
3. **고난도 터처 생성기 (`crates/arch_reality/src/bin/arch_svg_synth.rs`, `arch_svg_synth/torture.rs`)**
   - `--difficulty standard|torture` 추가(기본 `standard`는 기존과 바이트 단위 100% 동일).
   - `torture` 모드는 이중벽 외곽 + L/U자 실 + 45° 벽체 해칭 + 치수선/치수값 + 그리드 축선/버블 + 기둥/가구 + 다각형 도어 스윙 + 창호 기호 + 90° 회전 + 스캔 열화를 PNG(정수 Bresenham 래스터)와 정답 SVG에 동일 좌표로 쌍 생성.

## 2. COS 교차 검수 봉합 (GPT-6.2 Sol · xhigh, Job `e1540956`)

- **CAD-01 (P1)**: 타원호 중심각 계산을 `atan2` 대신 `2 * asin(norm.clamp(0, 1))` + `large`/`sweep` 부호 분기로 교체하여 거의 360° 대호(`1e-16` 근접 끝점) 부동소수점 상쇄 소실 차단.
- **CAD-02 (P1)**: `<circle>` 분할 정점 수를 변환 후 타원 최대 특이값 반지름과 `max_chord_error` 기준으로 동적 산출(최소 16, 예산 사전 검사)하고 `curved_contours`에 등록하여 원형 실의 `curved_room_boundary_detected` 정확 보고.
- **CAD-03 (P1)**: `accepts_room`의 `explicit` 판정에 `role == Some("room")`을 통합하여 명시적 복도(`160×15`) 종횡비 오삭제 차단.
- **CAD-04 (P1)**: `structural_rooms`에서 첫 후보 고정 비교 대신 내부 후보 전쌍 비포함 검사 + 단일 실 동심 이중벽(`>=65%` 면적비) 억제 추가.
- **CAD-05 (P1)**: `RoomCandidate::polygon_norm` + `point_in_or_on_polygon` 실제 다각형 포함 판정을 도입하여 L자 오목 포켓 바깥 욕실 오삭제 차단.
- **CAD-06 (P1)**: `parse_linear_path_d`의 `M`/`m` 명령마다 `total_raw_edges` 전역 상한 사전 검사를 적용해 200만 회 bare `M0 0` 서브패스 할당 폭탄 차단.
- **CAD-07 (P1)**: `<text>` 내부 `<tspan>`의 `data-cad-role`(주석 격리)과 명시 `x`/`y` 좌표를 라벨 추출에 반영.
- **CAD-08 (P2)**: `Bezier::flatten`·`Arc::flatten`이 실제 곡선 근사 발생 여부(`bool`)를 반환하도록 분리하여 반지름 0 퇴화 호(`A0 40`)가 곡선 경계 경고를 오발하지 않도록 수정.
- **CAD-09 (P2)**: 루트 `<svg>` 외부에서는 엔티티 디코딩 전에 원시 XML 공백만 허용해 `<svg></svg>&#32;` 차단.
- **CAD-10 (P2)**: `ParsedBlueprintSvg::structural_line_count`(하위 호환 `skip_serializing_if`) 도입으로 `score_svg_candidate` 벽체 과다 선분 페널티가 `hatch` 등 주석 선분과 분리되도록 수정.
- **CAD-11 (P2)**: `CAD-01`~`CAD-10` 단독 회귀 테스트 10건 + 훼손 후보 RLVR 감점 테스트 + Stage-1 회전·호 통합 검증 추가.

## 3. 실측 검증 결과

실행 명령(`CARGO_TARGET_DIR=D:\archos_target`):
- `cargo fmt --all -- --check` → **PASS (`exit 0`)**
- `cargo clippy -p arch_reality --all-targets --jobs 2 -- -D warnings` → **PASS (0 경고)**
- `cargo test -p arch_reality --jobs 2 -- --nocapture` → **56 / 56 PASS** (`0 failed`)
  - 기존 단위 테스트: **25 / 25 PASS** (`0.03s`, `zz_capture_pre_path_baseline` 바이트 불변)
  - 신규 `tests/cad_v3_torture.rs`: **31 / 31 PASS** (`3.51s`, 기본 21 + COS 회귀/통합 10)
- **`val_v3_torture` 30장 결정론 벤치마크 실측**:
  - `clean = 30/30`, `rooms = 120`, `false_rooms = 0`, `tags = 120`, `false_tags = 0`
  - `min_rlvr = 1.000`, `mean_rlvr = 1.000`
  - `byte_identical = 61/61` (`manifest_sha256 = e4ed1c436081ec456cd59bf8e5526b3d5e58c87c63641955606b7d19c6a7e088`)
