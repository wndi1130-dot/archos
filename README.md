<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/brand/hero-dark.svg">
  <img src=".github/brand/hero-light.svg" alt="ArchOS. 두 내역서를 비교하고 바뀐 곳을 도면에 표시함. 변경 전 칸막이벽 자리는 점선으로 흐리게 두고, 옮긴 칸막이벽 하나만 호박색으로 겹쳐 그린 평면도." width="100%">
</picture>

# ArchOS

[![자동 검사 결과](https://github.com/wndi1130-dot/archos/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/wndi1130-dot/archos/actions/workflows/ci.yml)

설계변경으로 공사비가 바뀌면 설계자는 당초 내역서와 변경 내역서를 나란히 놓고, 금액이 왜 달라졌는지 도면에서 찾아 발주처에 설명해야 함. 이 일을 덜어 보려고 만든 무료 건축 설계변경 도구임. 엑셀 내역서 두 개를 비교하면서 합계를 다시 계산해 보고, 늘거나 줄어든 항목을 PDF 도면의 그 자리에 표시한 다음 협의용 A4 설명서 한 장으로 묶어 줌.

[홈페이지](https://wndi1130-dot.github.io/archos/) · [웹 체험](https://wndi1130-dot.github.io/archos/review.html?sample=1) · [Windows 시험판](https://github.com/wndi1130-dot/archos/releases/tag/v0.1.0-preview.2) · [1분 시연](https://x.com/rnlwpql1234/status/2131689656492405018) · [결과 PDF](docs/demo/ArchOS_Glessner.pdf) · [English](README.en.md)

[![ArchOS의 3층 회의실 샘플. 왼쪽에서 증감 항목을 고르면 오른쪽 평면도에 그 자리가 표시됨.](docs/showcase/review.jpg)](docs/showcase/review.jpg)

## 예제: 공사비가 312만 원 늘었을 때

시연 영상에서는 시카고 글레스너 하우스의 공개 실측도에 가상의 공사 내역을 붙였음. 직접공사비가 2,582만 원에서 2,894만 원으로 늘어난 경우인데, 이 중 얼마를 도면으로 설명할 수 있는지 따져 봤음.

[![글레스너 하우스 설계변경 검토 60초 시연 영상 열기](docs/demo/cover.jpg)](https://raw.githubusercontent.com/wndi1130-dot/archos/main/docs/demo/ArchOS-60s.mp4)

| 변경 사유 | 증감액 | 도면과 맞춰 본 결과 |
| :--- | ---: | :--- |
| 1층 공간 분할 | +102만 원 | 확인 · 길이 4m, 높이 3m 칸막이 12㎡에 양면 도장 24㎡ |
| 갑종 방화문 | +30만 원 | 확인 중 · 수량은 6개 그대로이고 단가만 달라짐 |
| 흡음 천장재 설치 | +180만 원 | 확인 중 · 설명서에서는 ‘그 외 변경’에 들어감 |
| **전체** | **+312만 원** | **확인 102만 원 · 확인 중 210만 원** |

발주처에 건넬 협의용 설명서에는 확인한 변경 사유와 도면을 싣고, 아직 확인 중인 금액은 따로 표시함. 칸막이와 도장처럼 같은 변경에서 나온 비용은 한 건으로 묶어서 보여 줌.

[도면 예제 따라 하기](docs/demo/README.md) · [당초 엑셀](docs/demo/before.xlsx) · [변경 엑셀](docs/demo/after.xlsx) · [1층 평면도](docs/demo/A-101_Glessner.pdf) · [완성된 한 장](docs/demo/ArchOS_Glessner.pdf) · [영상 내려받기](https://raw.githubusercontent.com/wndi1130-dot/archos/main/docs/demo/ArchOS-60s.mp4)

<a id="start"></a>

## 내 PC에서 샘플 여는 법

설치 없이 보려면 [웹 샘플](https://wndi1130-dot.github.io/archos/review.html?sample=1)을 열거나 [Windows 64비트 시험판](https://github.com/wndi1130-dot/archos/releases/tag/v0.1.0-preview.2)을 받으면 됨. 시험판에는 코드 서명이 없음.

소스에서 직접 돌리려면 [Git](https://git-scm.com/downloads)과 [Rust](https://rustup.rs/) 1.89 이상이 있어야 하고, 아래 세 줄이면 시작할 수 있음.

```sh
git clone https://github.com/wndi1130-dot/archos.git
cd archos
cargo run --release -p arch_web -- --port 8770
```

[로컬 작업대](http://127.0.0.1:8770/)를 열고 **설계변경 검토** → **샘플로 검토해 보기**를 누르면 위 화면의 3층 회의실 예제가 열림. 따로 준비할 파일도 AI 계정도 필요 없음. 화면을 보면서 한 단계씩 따라 하고 싶으면 [3층 회의실 웹 샘플 사용법](https://blog.naver.com/anso0928/224513780926)을 보면 됨.

## 검토 순서

```mermaid
flowchart LR
  A[당초 엑셀] --> C[비교와 검산]
  B[변경 엑셀] --> C
  C --> D[증감 항목]
  D --> E[PDF 도면에 영역 표시]
  E --> F[설계자가 근거 확인]
  F --> G[A4 설명서 PDF · HWPX]
```

| 작업 | 하는 일 |
| --- | --- |
| 내역서 검산 | 고정밀 10진수로 합계를 다시 계산해서 원본과 다른 칸을 찾아냄 |
| 갑지와 을지 대조 | 여러 시트에 나뉜 공종별 합계가 공사원가계산서까지 제대로 이어지는지 봄 |
| 변경 내역서 작성 | 두 판에서 달라진 곳을 찾아 엑셀로 내보냄 |
| 도면 근거 정리 | PDF에서 영역을 잡고 공종을 사유별로 묶음. 중요한 1~3건을 고르면 나머지 건수와 금액도 같은 장에 남음 |
| 평면도 읽기 | CAD에서 뽑은 SVG를 정리하고 실 면적을 계산함 |

작업마다 쓰는 법은 [사용 가이드 모음](docs/guides.md)에 모아 뒀음.

## 도면과 단가를 저장하는 곳

웹 버전은 Rust로 짠 계산 모듈을 WebAssembly로 돌리고, 엑셀과 PDF를 서버에 올리지 않음. 저장을 누르면 브라우저 저장 공간에 남는데, GitHub Pages에서 같은 출처를 쓰는 다른 사이트와 이 공간을 같이 쓰게 될 수 있음. 그래서 기밀 자료는 로컬에서 돌리는 쪽을 권함. 저장 기록은 웹 작업대의 **검토 도구**에서 지울 수 있음.

로컬 서버는 `127.0.0.1`에서만 열림. 도면과 검토 기록은 지금 쓰는 브라우저에 저장하고, 외부 CDN이나 웹 글꼴은 불러오지 않음.

변경 사유는 직접 써도 되고 로컬 Ollama로 초안을 받아도 됨. 외부 모델을 고르면 민감한 정보를 가린 질문을 먼저 보여 주고, 한 건씩 허락해야 보냄.

## 아직 못 하는 것

> **개발 초기 단계임.** 발주처에 넘기기 전에 설계자가 원본 내역, 도면 범위, 설명 문구를 직접 확인해야 함. 정식 도면 반영과 인허가 판단은 따로 거쳐야 함.

- 모양이 다른 엑셀이나 암호 걸린 파일은 제대로 못 읽을 수 있고, 글자가 이미지로 들어간 PDF는 검색이 안 될 수 있음.
- PDF 두 판을 겹쳐 볼 때 원점·축척·방향이 다르면 결과를 믿기 어려움. 겹쳐 본 결과를 공사비에 자동으로 넣지도 않음.
- IFC 물량은 파일에 적힌 값만 보여 줌. 형상에서 물량을 계산하거나 단위를 바꾸지는 않음.
- 실시간 공동 편집과 전자결재는 없음.
- 화면과 예제 설명서는 한국어뿐임.

파일 크기 한도와 메뉴별 범위는 [웹 기능과 제한 사항](docs/web.md)에 적어 뒀음.

## 더 보기

- [웹 기능과 제한 사항](docs/web.md) (웹 검토 도구 메뉴, 저장 기록, 사이트 빌드)
- [글레스너 하우스 예제](docs/demo/README.md) (따라 하기, 도면·음원 출처)
- [사용 가이드 모음](docs/guides.md) (작업별 안내, AI용 문서 목록)
- [개발과 기여](docs/development.md) (오류 제보, 검사 명령, WebAssembly 빌드, 소스 둘러보기)
- [설계 문서](docs/spec)

<a id="license"></a>

## 라이선스

[MIT](LICENSE-MIT)와 [Apache 2.0](LICENSE-APACHE) 중 하나를 골라 쓰면 됨.

같이 들어 있는 [PDF.js](crates/arch_web/assets/pdfjs/LICENSE), [문자 맵](crates/arch_web/assets/pdfjs/cmaps/LICENSE), [표준 글꼴](crates/arch_web/assets/pdfjs/standard_fonts), [Pretendard](crates/arch_web/assets/report-fonts/Pretendard-LICENSE.txt)는 각자의 배포 조건을 따름. [시연 도면과 음원 출처](docs/demo/README.md)와 [로고 안내](docs/demo/brand/brand-board.png)도 따로 적어 뒀음.

<sub>[귀제비](https://wndi1130-dot.github.io/)가 만들었음</sub>
