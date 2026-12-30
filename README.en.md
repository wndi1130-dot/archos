<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/brand/hero-dark.svg">
  <img src=".github/brand/hero-light.svg" alt="ArchOS banner. The Korean tagline reads: compare two cost estimates and mark what changed on the plan. Below it, a floor plan where the old partition position is a faint dashed outline and only the moved partition is drawn in amber." width="100%">
</picture>

# ArchOS

[![CI status](https://github.com/wndi1130-dot/archos/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/wndi1130-dot/archos/actions/workflows/ci.yml)

When a design change moves the construction cost, the architect has to line up the original and revised bills of quantities and then show the client, on the drawings, why each number changed. I built ArchOS to take most of that work off the desk. It compares two Excel estimates and recalculates their totals, marks each change on the PDF plan, and puts the result on a single A4 brief you can bring to the meeting. It's a free, open-source Rust workbench that runs on your own computer. The interface and example reports are in Korean.

[English guide](https://wndi1130-dot.github.io/archos/en/) · [Browser sample](https://wndi1130-dot.github.io/archos/review.html?sample=1) · [Windows preview](https://github.com/wndi1130-dot/archos/releases/tag/v0.1.0-preview.2) · [60-second demo](https://x.com/rnlwpql1234/status/2131689656492405018) · [Sample PDF](docs/demo/ArchOS_Glessner.pdf) · [한국어](README.md)

[![The built-in third-floor meeting room example. Pick a cost change on the left and its location lights up on the floor plan on the right.](docs/showcase/review.jpg)](docs/showcase/review.jpg)

## Example: a ₩3,120,000 increase

For the demo I took a public measured drawing of Chicago's Glessner House and attached **fictional** construction costs to it. Direct construction cost goes from ₩25,820,000 to ₩28,940,000, and the question is how much of that increase the drawings can actually explain.

[![Open the 60-second demo video of the Glessner House review](docs/demo/cover.jpg)](https://raw.githubusercontent.com/wndi1130-dot/archos/main/docs/demo/ArchOS-60s.mp4)

| Reason for change | Increase | Checked against the plan |
| :--- | ---: | :--- |
| Divide a first-floor room | ₩1,020,000 | Verified. A partition 4 m long and 3 m high adds 12 m² of wall and 24 m² of paint on both faces. |
| Class A fire doors | ₩300,000 | Pending. Still six doors; only the unit price changed. |
| Acoustic ceiling | ₩1,800,000 | Pending. Listed under "other changes" in the brief. |
| **Total** | **₩3,120,000** | **₩1,020,000 verified, ₩2,100,000 pending** |

The [one-page brief](docs/demo/ArchOS_Glessner.pdf) for the client carries the verified reasons with their drawings and lists the pending amount separately. The partition and its paint come from the same change, so they show up as one item.

[Walkthrough and credits (Korean)](docs/demo/README.md) · [Original XLSX](docs/demo/before.xlsx) · [Revised XLSX](docs/demo/after.xlsx) · [Floor plan](docs/demo/A-101_Glessner.pdf) · [Download the video](https://raw.githubusercontent.com/wndi1130-dot/archos/main/docs/demo/ArchOS-60s.mp4)

<a id="quick-start"></a>

## Quick start

You can try it without installing anything: [open the browser sample](https://wndi1130-dot.github.io/archos/review.html?sample=1) or download the [Windows x64 preview](https://github.com/wndi1130-dot/archos/releases/tag/v0.1.0-preview.2). The preview isn't code-signed.

To run from source you need [Git](https://git-scm.com/downloads) and [Rust 1.89 or later](https://rustup.rs/). Then:

```sh
git clone https://github.com/wndi1130-dot/archos.git
cd archos
cargo run --release -p arch_web -- --port 8770
```

Open the [local workbench](http://127.0.0.1:8770/) and click **설계변경 검토** (design change review), then **샘플로 검토해 보기** (try the sample). The meeting room example from the screenshot above opens with its own data, so you don't need any files or an AI account. There's also a [step-by-step walkthrough with screenshots](https://blog.naver.com/anso0928/224513780926), written in Korean.

## How a review works

```mermaid
flowchart LR
  A[Original XLSX] --> C[Compare and recheck]
  B[Revised XLSX] --> C
  C --> D[Changed items]
  D --> E[Mark areas on the PDF plan]
  E --> F[Designer confirms the evidence]
  F --> G[A4 brief as PDF or HWPX]
```

| Task | What ArchOS does |
| --- | --- |
| Recheck an estimate | Recalculates the totals in high-precision decimal and flags cells that don't match the original. |
| Trace summary sheets | Follows the trade subtotals across sheets and checks that they add up correctly into the cost summary. |
| Build a change schedule | Finds what differs between two revisions and exports it to Excel. |
| Collect drawing evidence | You select areas on the PDF and group trades by reason. Pick the one to three changes that matter most, and the brief still keeps the count and total of the rest. |
| Read floor plans | Cleans up SVG plans exported from CAD and calculates room areas. |

The English guides cover [Excel BOQ comparison](https://wndi1130-dot.github.io/archos/en/boq-comparison/), [estimate checks](https://wndi1130-dot.github.io/archos/en/cost-audit/), [PDF drawing overlays](https://wndi1130-dot.github.io/archos/en/pdf-overlay/), [IFC quantities](https://wndi1130-dot.github.io/archos/en/ifc-quantities/), [client briefs](https://wndi1130-dot.github.io/archos/en/change-report/) and [revision history](https://wndi1130-dot.github.io/archos/en/revision-history/).

## Where your drawings and prices are stored

The web version runs the Rust calculation code as WebAssembly in your browser and never uploads your Excel or PDF files. When you save, the data goes into browser storage, and other GitHub Pages sites on the same origin may be able to share that storage. For confidential projects I'd run it locally. You can clear saved history from **검토 도구** (review tools) in the web workbench.

The local server only listens on `127.0.0.1`. Drawings and review history stay in the browser you're using, and the app doesn't load anything from an external CDN or web font service.

You can write the reasons for each change yourself or get a draft from a local Ollama model. If you pick an external model instead, ArchOS shows you the question with sensitive details masked, and nothing is sent until you approve that request.

## What it can't do yet

> **ArchOS is at an early stage.** Before anything goes to the client, the designer should check the source estimates, the marked drawing areas and the wording. Formal drawing updates and permit decisions need their own separate review.

- Spreadsheets laid out differently and encrypted files may not be read correctly, and text search may not work on PDFs where the text is an image.
- Overlaying two PDF revisions gives unreliable results when the origin, scale or orientation differ. The overlay never changes the cost totals.
- IFC quantities are shown exactly as written in the file. ArchOS doesn't compute quantities from geometry or convert units.
- There's no real-time co-editing or electronic approval.
- The interface and example reports are Korean only.

File size limits and what each menu covers are listed in [Web features and limits](docs/web.md) (Korean).

## More

- [Web features and limits](docs/web.md) (Korean): web review menus, saved history, site build
- [Glessner House example](docs/demo/README.md) (Korean): walkthrough, drawing and audio credits
- [Development and contributing](docs/development.md) (Korean): issue reports, check commands, WebAssembly build, source map
- [Design notes](docs/spec)
- [Documentation index](llms.txt) · [Full bilingual text](llms-full.txt) · [Schema.org JSON-LD](https://wndi1130-dot.github.io/archos/archos.json)

To report a bug or ask for a feature, [open an issue](https://github.com/wndi1130-dot/archos/issues) with the steps you took, what you expected and what happened. Please use made-up examples rather than real project drawings or contract prices. CI runs the [Rust checks](.github/workflows/ci.yml), and there are [browser tests](scripts/review.test.mjs), [report tests](scripts/report.test.mjs) and a [WebAssembly build script](scripts/build_wasm.ps1).

<a id="license"></a>

## License

Use it under either [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), whichever you prefer. The bundled [PDF.js](crates/arch_web/assets/pdfjs/LICENSE), [character maps](crates/arch_web/assets/pdfjs/cmaps/LICENSE), [standard fonts](crates/arch_web/assets/pdfjs/standard_fonts) and [Pretendard](crates/arch_web/assets/report-fonts/Pretendard-LICENSE.txt) keep their own terms. Credits for the demo drawing and audio are in the [example notes](docs/demo/README.md), and the [logo notes](docs/demo/brand/brand-board.png) cover the brand.

<sub>Made by [Gwijebi](https://wndi1130-dot.github.io/).</sub>
