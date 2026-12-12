<p align="center">
  <img src="docs/showcase/archos.svg" width="100%" alt="ArchOS — From cost spreadsheets and PDF drawings to one A4 sheet">
</p>

<h1 align="center">Explain a design change on one page</h1>

<p align="center">Compare two bills of quantities, mark the relevant part of a plan, and show the client what changed and how much it costs.<br>
<strong>ArchOS</strong> is an open-source Rust workbench that runs on your computer. The interface and example reports are in Korean.</p>

<p align="center">
  <a href="https://github.com/wndi1130-dot/archos/actions/workflows/ci.yml"><img src="https://github.com/wndi1130-dot/archos/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-1.89%2B-bdaeff?style=flat" alt="Rust 1.89 or later"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-ffd494?style=flat" alt="MIT or Apache 2.0"></a>
</p>

<p align="center">
  <strong><a href="https://wndi1130-dot.github.io/archos/en/">English guide</a></strong> · <a href="https://x.com/rnlwpql1234/status/2131689656492405018">60-second demo</a> · <a href="#quick-start">Quick start</a> · <a href="docs/demo/ArchOS_Glessner.pdf">Sample PDF</a> · <a href="README.md">한국어</a>
</p>

[![The built-in meeting room example, with cost changes on the left and a marked floor plan on the right](docs/showcase/review.jpg)](docs/showcase/review.jpg)

## Quick start

[Open the browser sample](https://wndi1130-dot.github.io/archos/review.html?sample=1) or [download the unsigned Windows x64 preview](https://github.com/wndi1130-dot/archos/releases/tag/v0.1.0-preview.2). Files are processed in your browser. GitHub Pages sites on the same origin may share browser storage. For confidential work, run the local app below.

Install [Git](https://git-scm.com/downloads) and [Rust 1.89 or later](https://rustup.rs/), then run the following commands.

```sh
git clone https://github.com/wndi1130-dot/archos.git
cd archos
cargo run --release -p arch_web -- --port 8770
```

Open the [local workbench](http://127.0.0.1:8770/), select **설계변경 검토** (design change review), then **샘플로 검토해 보기** (try the sample). The third-floor meeting room example shown above includes its own data. You can complete the review without an AI account.

## A worked example

The [demo video](https://raw.githubusercontent.com/wndi1130-dot/archos/main/docs/demo/ArchOS-60s.mp4) pairs a public measured drawing of Chicago’s Glessner House with **fictional** construction costs. The original and revised estimates differ by ₩3,120,000. How much of that increase can the designer explain?

| Change | Cost increase | Review |
| --- | ---: | --- |
| Divide a room | ₩1,020,000 | Verified. A 4 m × 3 m partition adds 12 m² of wall and 24 m² of paint across both faces. |
| Fire doors | ₩300,000 | Pending. Six doors in both estimates, with a change in unit price. |
| Acoustic ceiling | ₩1,800,000 | Pending. Included under other changes. |

The [one-page brief](docs/demo/ArchOS_Glessner.pdf) groups the wall and paint under one reason and separates the verified ₩1,020,000 from the ₩2,100,000 still under review.

[Original XLSX](docs/demo/before.xlsx) · [Revised XLSX](docs/demo/after.xlsx) · [Floor plan](docs/demo/A-101_Glessner.pdf) · [Walkthrough and credits in Korean](docs/demo/README.md)

## What else can I check?

Browse the guides for [Excel BOQ comparison](https://wndi1130-dot.github.io/archos/en/boq-comparison/), [estimate checks](https://wndi1130-dot.github.io/archos/en/cost-audit/), [PDF drawing overlays](https://wndi1130-dot.github.io/archos/en/pdf-overlay/), [IFC quantities](https://wndi1130-dot.github.io/archos/en/ifc-quantities/), [client briefs](https://wndi1130-dot.github.io/archos/en/change-report/) and [revision history](https://wndi1130-dot.github.io/archos/en/revision-history/).

[Documentation index](https://wndi1130-dot.github.io/archos/llms.txt) · [Full text](https://wndi1130-dot.github.io/archos/llms-full.txt) · [Schema.org JSON-LD](https://wndi1130-dot.github.io/archos/archos.json)

- Recalculate totals with decimal arithmetic and trace discrepancies across cost sheets.
- Compare revisions and export an Excel change schedule.
- Select evidence on a PDF plan and feature up to three changes on the brief, retaining the count and total for the rest.
- Read CAD-exported SVG plans and calculate room areas.

## Data and privacy

The local server binds to `127.0.0.1`. Drawings and review history stay in the current browser. The app bundles its fonts and PDF viewer locally. Write explanations yourself or draft them with local Ollama. Sending a prompt to an external model requires reviewing the redacted text and approving each request.

> ArchOS is experimental. Check the source files, drawing references and wording before sharing a report. Formal drawing updates and regulatory decisions require professional review.

## Contributing

[Report a problem or suggest a feature](https://github.com/wndi1130-dot/archos/issues) with steps, expected behavior and actual results. Use synthetic examples to protect project details and contract prices.

See the [Rust checks](.github/workflows/ci.yml), [browser tests](scripts/review.test.mjs), [report tests](scripts/report.test.mjs), [WebAssembly build script](scripts/build_wasm.ps1) and [design notes](docs/spec).

## License

Choose [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE). Bundled [PDF.js](crates/arch_web/assets/pdfjs/LICENSE), [character maps](crates/arch_web/assets/pdfjs/cmaps/LICENSE), [standard fonts](crates/arch_web/assets/pdfjs/standard_fonts) and [Pretendard](crates/arch_web/assets/report-fonts/Pretendard-LICENSE.txt) retain their own terms.
