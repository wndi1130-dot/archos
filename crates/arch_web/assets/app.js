(() => {
  "use strict";

  const state = {
    healthFileBytes: null,
    healthFileName: "",
    diffBeforeBytes: null,
    diffBeforeName: "",
    diffAfterBytes: null,
    diffAfterName: "",
    lastDiff: null,
    lastCcaseText: "",
    diffFilter: "ALL",
    healthReadGen: 0,
    healthOpGen: 0,
    rollupOpGen: 0,
    beforeReadGen: 0,
    afterReadGen: 0,
    pendingFileReads: 0,
    diffOpGen: 0,
    pdfInputBytes: null,
    pdfInputName: "",
    x2pInputBytes: null,
    x2pInputName: "",
    lastGeneratedPdfB64: null,
    lastGeneratedPdfName: "",
    lastExtractedXlsxB64: null,
    lastExtractedXlsxName: "",
    pdfReadGen: 0,
    x2pReadGen: 0,
    pdfReading: false,
    x2pReading: false,
    x2pSelected: false,
    pdfOpGen: 0,
    acpOpGen: 0,
    realityPhotoBytes: null,
    realityPhotoName: "",
    realityPhotoReading: false,
    realityPhotoSelected: false,
    realityReadGen: 0,
    realityOpGen: 0,
    e2eeVerifyGen: 0,
    realityNormU: 0.46,
    realityNormV: 0.48,
    realityRev: "A",
    lastRealityBundle: null,
    wave15OpGen: 0,
    phasedOpGen: 0,
    archpdfOpGen: 0,
    tier2OpGen: 0,
    svgIngestOpGen: 0,
    svgFileReadGen: 0,
    svgFileReading: false,
    lastRealitySvgText: null,
    lastRealitySvgLoaded: false,
    hyejaOpGen: 0,
    sidecarStatusGen: 0,
    sidecarOpGen: 0,
    lastSvgPreviewUrl: null,
    evidenceBuildGen: 0,
    evidenceVerifyGen: 0,
    lastEvidenceBundle: null,
    evidenceSvgName: "",
    evidenceSvgText: "",
    evidenceSvgReading: false,
    evidenceSvgSelected: false,
    evidenceSvgReadGen: 0,
    adaptersOpGen: 0,
    adaptersLoading: false,
    adaptersData: null,
    selectedAdapterKind: "OPEN_CODE",
    demoRunning: false,
    chat: {
      threads: [],
      runs: [],
      activeThreadId: null,
      sending: false,
      selectionGen: 0,
      streamGen: 0,
      streamController: null,
      activeRunId: null,
      runCache: new Map(),
      threadLastRun: new Map(),
      activeRunCount: 0,
      maxConcurrentRuns: 2,
      pollTimer: null,
    },
  };

  const $ = (id) => document.getElementById(id);
  const SESSION_TOKEN =
    document.querySelector('meta[name="archos-session"]')?.getAttribute("content") || "";

  function showToast(msg) {
    const el = $("global-toast");
    el.textContent = msg;
    el.classList.remove("hidden");
    clearTimeout(showToast._t);
    showToast._t = setTimeout(() => el.classList.add("hidden"), 4200);
  }

  function esc(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function fmtKrw(val) {
    if (val === null || val === undefined || val === "") return "-";
    const s = String(val).trim();
    const neg = s.startsWith("-");
    const clean = neg ? s.slice(1) : s;
    const [whole, frac] = clean.split(".");
    const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
    return esc((neg ? "-" : "") + "₩" + grouped + (frac ? "." + frac : ""));
  }

  function fmtSignedKrw(val) {
    if (!val || val === "0") return "₩0";
    const s = String(val).trim();
    return s.startsWith("-") ? fmtKrw(s) : "+" + fmtKrw(s);
  }

  function toBase64(uint8) {
    let bin = "";
    const chunk = 0x8000;
    for (let i = 0; i < uint8.length; i += chunk) {
      bin += String.fromCharCode.apply(null, uint8.subarray(i, i + chunk));
    }
    return btoa(bin);
  }

  function fromBase64ToBlob(b64, mimeType) {
    const bin = atob(b64);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) {
      bytes[i] = bin.charCodeAt(i);
    }
    return new Blob([bytes], { type: mimeType });
  }

  function downloadBlobDeferred(blob, fileName) {
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = fileName;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 30000);
  }

  function downloadBase64File(b64, mimeType, fileName) {
    const blob = fromBase64ToBlob(b64, mimeType);
    downloadBlobDeferred(blob, fileName);
  }

  async function readFileBytes(file) {
    const buf = await file.arrayBuffer();
    return new Uint8Array(buf);
  }

  async function apiJson(path, payload) {
    const res = await fetch(path, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-ArchOS-Session": SESSION_TOKEN,
      },
      body: JSON.stringify(payload),
    });
    const data = await res.json();
    if (!res.ok) {
      throw new Error(data.message || data.error || `HTTP ${res.status}`);
    }
    return data;
  }

  // Accent swatch switcher (tokens.css confirmed 3 accents: #9A99FF · #5E9BFF · #38C1D2)
  const ACCENTS = {
    violet: {
      def: "#9A99FF",
      top: "#A2A1FF",
      soft: "rgba(154,153,255,0.16)",
      edge: "rgba(154,153,255,0.22)",
      line: "rgba(154,153,255,0.45)",
      ring: "rgba(154,153,255,0.55)",
    },
    blue: {
      def: "#5E9BFF",
      top: "#6BA3FF",
      soft: "rgba(94,155,255,0.16)",
      edge: "rgba(94,155,255,0.22)",
      line: "rgba(94,155,255,0.45)",
      ring: "rgba(94,155,255,0.55)",
    },
    cyan: {
      def: "#38C1D2",
      top: "#48C6D6",
      soft: "rgba(56,193,210,0.16)",
      edge: "rgba(56,193,210,0.22)",
      line: "rgba(56,193,210,0.45)",
      ring: "rgba(56,193,210,0.55)",
    },
  };
  document.querySelectorAll(".swatch-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const a = ACCENTS[btn.dataset.accent];
      if (!a) return;
      const root = document.documentElement.style;
      root.setProperty("--color-accent-default", a.def);
      root.setProperty("--color-accent-top", a.top);
      root.setProperty("--color-accent-soft", a.soft);
      root.setProperty("--color-accent-edge", a.edge);
      root.setProperty("--color-accent-line", a.line);
      root.setProperty("--color-accent-ring", a.ring);
      document.querySelectorAll(".swatch-btn").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
    });
  });

  async function copyTextSafe(text, okMsg) {
    if (!text) return;
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
        showToast(okMsg);
        return;
      }
    } catch (_) {
      // Fall through to legacy selection copy
    }
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.left = "-9999px";
    document.body.appendChild(ta);
    ta.select();
    let copied = false;
    try {
      copied = document.execCommand("copy");
    } catch (_) {
      copied = false;
    }
    ta.remove();
    showToast(copied ? okMsg : "클립보드 자동 복사가 차단되어 직접 선택 복사가 필요합니다.");
  }

  function updateDiffStepper(stage) {
    const stepper = $("diff-stepper");
    if (!stepper) return;
    stepper.querySelectorAll(".step-item").forEach((item) => {
      const s = Number(item.dataset.step || 0);
      item.classList.toggle("done", s < stage);
      item.classList.toggle("active", s === stage);
    });
  }

  // Mobile sidebar drawer controls with inert + focus restoration (COS P2-05)
  const sidebarEl = $("app-sidebar");
  const sidebarBackdrop = $("sidebar-backdrop");
  const sidebarToggleBtn = $("btn-sidebar-toggle");
  const narrowViewportMq = window.matchMedia("(max-width: 1024px)");
  function syncSidebarInert() {
    if (!sidebarEl) return;
    if (narrowViewportMq.matches) {
      sidebarEl.inert = !sidebarEl.classList.contains("open");
    } else {
      sidebarEl.inert = false;
      sidebarEl.classList.remove("open");
      if (sidebarBackdrop) sidebarBackdrop.classList.add("hidden");
      if (sidebarToggleBtn) sidebarToggleBtn.setAttribute("aria-expanded", "false");
    }
  }
  function setSidebarOpen(open, restoreFocus) {
    if (!sidebarEl || !sidebarBackdrop) return;
    sidebarEl.classList.toggle("open", open);
    sidebarBackdrop.classList.toggle("hidden", !open);
    if (sidebarToggleBtn) {
      sidebarToggleBtn.setAttribute("aria-expanded", open ? "true" : "false");
    }
    syncSidebarInert();
    if (open && narrowViewportMq.matches) {
      const target = sidebarEl.querySelector(".nav-item.active") || sidebarEl.querySelector(".nav-item");
      target?.focus();
    } else if (!open && restoreFocus) {
      sidebarToggleBtn?.focus();
    }
  }
  narrowViewportMq.addEventListener("change", syncSidebarInert);
  syncSidebarInert();
  if (sidebarToggleBtn) {
    sidebarToggleBtn.addEventListener("click", () => {
      setSidebarOpen(!sidebarEl?.classList.contains("open"), false);
    });
  }
  if (sidebarBackdrop) {
    sidebarBackdrop.addEventListener("click", () => setSidebarOpen(false, true));
  }
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && sidebarEl?.classList.contains("open")) {
      setSidebarOpen(false, true);
    }
  });

  // Sync topbar project badge with project ID input
  const projectInput = $("input-project-id");
  const topbarProjectBadge = $("topbar-project-badge");
  if (projectInput && topbarProjectBadge) {
    const syncProjectBadge = () => {
      if (!$("rv-desk").hidden) return;
      topbarProjectBadge.textContent = projectInput.value.trim() || "PRJ-LOCAL";
    };
    projectInput.addEventListener("input", syncProjectBadge);
    syncProjectBadge();
  }

  // Tabs (Sidebar Navigation)
  document.querySelector(".sidebar-nav").setAttribute("aria-orientation","vertical");
  document.querySelectorAll(".tab").forEach((btn) => {
    btn.id="tab-"+btn.dataset.tab;
    btn.setAttribute("aria-controls","panel-"+btn.dataset.tab);
    $("panel-"+btn.dataset.tab).setAttribute("aria-labelledby",btn.id);
    btn.addEventListener("keydown",e=>{
      const items=[...document.querySelectorAll(".sidebar-nav .tab")];
      const i=items.indexOf(btn);
      const to={ArrowUp:i-1,ArrowDown:i+1,Home:0,End:items.length-1}[e.key];
      if(!Number.isInteger(to))return;
      e.preventDefault();
      const next=items[(to+items.length)%items.length];
      next.focus();
      if(!narrowViewportMq.matches)next.click();
    });
    btn.addEventListener("click", () => {
      document.querySelectorAll(".tab").forEach((t) => {
        t.tabIndex=t===btn?0:-1;
        t.classList.remove("active");
        t.setAttribute("aria-selected", "false");
      });
      document.querySelectorAll(".panel").forEach((p) => p.classList.remove("active"));
      btn.classList.add("active");
      btn.setAttribute("aria-selected", "true");
      $(`panel-${btn.dataset.tab}`).classList.add("active");
      const crumb = $("active-page-title");
      if(btn.dataset.tab!=="acp")document.querySelector(".trust-pill").lastChild.textContent="로컬 처리";
      if (crumb) {
        crumb.textContent = btn.dataset.title || btn.textContent.trim();
      }
      setSidebarOpen(false,narrowViewportMq.matches&&sidebarEl.classList.contains("open"));
      window.scrollTo(0,0);
      if (btn.dataset.tab === "acp") {
        if (!state.adaptersData) {
          loadAcpAdapters().catch((e) => showToast(`에이전트 탐색 오류: ${e.message}`));
        }
        updateChatBoqContext();
        refreshChatThreads().catch(() => {});
      }
    });
  });

  // =========================================================================
  // 1. Health Checker
  // =========================================================================
  function renderHealth(rep) {
    $("health-current").textContent=state.healthFileBytes?"검산 파일　"+state.healthFileName:"예시 내역서";
    $("health-to-diff").classList.toggle("hidden",!state.healthFileBytes);
    $("health-result").classList.remove("hidden");
    const mismatch = rep.summary.total_mismatch_delta;
    const hasMismatch = mismatch && mismatch !== "0";
    $("health-kpis").innerHTML = `
      <div class="kpi"><div class="kpi-label">검사 품목 수</div><div class="kpi-value">${rep.summary.item_count}건</div><div class="kpi-sub">시트: ${esc(rep.selected_sheet)}</div></div>
      <div class="kpi ${rep.summary.error_count > 0 ? "kpi-err" : "kpi-ok"}"><div class="kpi-label">발견 오류 (ERROR)</div><div class="kpi-value">${rep.summary.error_count}건</div><div class="kpi-sub">경고 ${rep.summary.warning_count}건</div></div>
      <div class="kpi"><div class="kpi-label">재계산 총계</div><div class="kpi-value">${fmtKrw(rep.summary.recomputed_total)}</div><div class="kpi-sub">기재 총계: ${fmtKrw(rep.summary.declared_total)}</div></div>
      <div class="kpi ${hasMismatch ? "kpi-err" : "kpi-ok"}"><div class="kpi-label">총계 불일치 차액</div><div class="kpi-value">${hasMismatch ? fmtSignedKrw(mismatch) : "₩0 (일치)"}</div><div class="kpi-sub">SHA-256 ${esc(rep.file_sha256.slice(0, 12))}…</div></div>
    `;

    $("health-meta").textContent = `${rep.file_name} · ${rep.status} · 캐시:${rep.formula_cache}`;
    const findingsEl = $("health-findings");
    if (!rep.findings.length) {
      findingsEl.innerHTML = `<div class="finding INFO"><div><span class="finding-code">CLEAN</span>발견된 산술·구조 오류가 없습니다.</div></div>`;
    } else {
      findingsEl.innerHTML = rep.findings
        .map(
          (f) => `
          <div class="finding ${esc(f.severity)}">
            <div>
              <span class="finding-code">${esc(f.code)}</span>
              <strong>${esc(f.cell_ref)}</strong> — ${esc(f.message)}
            </div>
            <span class="badge ${f.severity === "ERROR" ? "badge-err" : f.severity === "WARNING" ? "badge-warn" : "badge-neutral"}">${esc(f.severity)}</span>
          </div>`
        )
        .join("");
    }

    $("health-items-tbody").innerHTML = rep.items
      .map((it) => {
        const hasDiff = it.mismatch_delta && it.mismatch_delta !== "0";
        return `
          <tr class="${hasDiff ? "row-err" : ""}">
            <td class="mono">${it.row}</td>
            <td><strong>${esc(it.name)}</strong><div class="muted">${esc(it.path.join(" > "))}</div></td>
            <td>${esc(it.spec)}</td>
            <td>${esc(it.unit)}</td>
            <td class="num">${esc(it.quantity)}</td>
            <td class="num">${fmtKrw(it.total_unit_price)}</td>
            <td class="num">${fmtKrw(it.declared_total)}</td>
            <td class="num">${fmtKrw(it.recomputed_total)}</td>
            <td class="num">${hasDiff ? `<strong style="color:var(--err)">${fmtSignedKrw(it.mismatch_delta)}</strong>` : "0"}</td>
            <td>${it.flags.map((fl) => `<span class="badge badge-warn">${esc(fl)}</span>`).join(" ") || (hasDiff ? `<span class="badge badge-err">산식불일치</span>` : `<span class="badge badge-ok">정상</span>`)}</td>
          </tr>`;
      })
      .join("");
  }

  function clearRollupResults() {
    const kpis = $("health-rollup-kpis");
    if (kpis) kpis.innerHTML = "";
    $("health-rollup-trades-wrap")?.classList.add("hidden");
    const tradesTbody = $("health-rollup-trades-tbody");
    if (tradesTbody) tradesTbody.innerHTML = "";
    $("health-rollup-waterfall-wrap")?.classList.add("hidden");
    const wfTbody = $("health-rollup-waterfall-tbody");
    if (wfTbody) wfTbody.innerHTML = "";
    const findingsEl = $("health-rollup-findings");
    if (findingsEl) findingsEl.innerHTML = "";
    const pre = $("health-rollup-pre");
    if (pre) pre.textContent = "";
  }

  function resetRollupPanel(note) {
    state.rollupOpGen += 1;
    clearRollupResults();
    $("health-rollup-body")?.classList.add("hidden");
    const badge = $("health-rollup-badge");
    if (badge) {
      badge.className = "badge badge-neutral";
      badge.textContent = note || "다중 시트 대기";
    }
  }

  function renderRollup(rep) {
    const body = $("health-rollup-body");
    const badge = $("health-rollup-badge");
    const banner = $("health-rollup-banner");
    if (!body || !badge || !banner) return;
    body.classList.remove("hidden");

    const s = rep.summary || {};
    const statusMap = {
      ROLLUP_VERIFIED: { cls: "badge-ok", bannerCls: "ok", label: "갑지↔을지 검증 일치" },
      ROLLUP_MISMATCH: { cls: "badge-err", bannerCls: "fail", label: "금액 불일치 적발" },
      SUMMARY_SHEET_NOT_FOUND: { cls: "badge-neutral", bannerCls: "ok", label: "단일 시트 (갑지 없음)" },
      ROLLUP_NEEDS_REVIEW: { cls: "badge-warn", bannerCls: "warn", label: "구조·수식 검토 필요" },
    };
    const meta = statusMap[rep.status] || { cls: "badge-warn", bannerCls: "warn", label: rep.status || "확인 필요" };
    badge.className = `badge ${meta.cls}`;
    badge.textContent = meta.label;
    banner.className = `verify-banner ${meta.bannerCls}`;

    const tradesWrap = $("health-rollup-trades-wrap");
    const tradesTbody = $("health-rollup-trades-tbody");
    const wfWrap = $("health-rollup-waterfall-wrap");
    const wfTbody = $("health-rollup-waterfall-tbody");
    const findingsEl = $("health-rollup-findings");

    if (rep.status === "SUMMARY_SHEET_NOT_FOUND") {
      banner.textContent = `단일 을지 시트(${s.visible_detail_sheet_count || 0}장) — 갑지·공사원가계산서 시트가 없어 다중 시트 대조는 생략했습니다. 다중 시트 통합문서를 올리거나 '다중시트 원가계산서 샘플'로 확인할 수 있습니다.`;
      renderKpiCards("health-rollup-kpis", [
        { label: "공개 을지 시트", value: `${s.visible_detail_sheet_count || 0}장`, sub: `숨김 제외 ${s.hidden_sheet_count || 0}장` },
        { label: "을지 재계산 합계", value: fmtKrw(s.sum_of_detail_recomputed_total), rawHtml: true },
        { label: "갑지 시트", value: "없음", sub: "단일 내역서" },
        { label: "검증 상태", value: "단일 시트", cls: "kpi-ok", sub: rep.file_name },
      ]);
      tradesWrap?.classList.add("hidden");
      wfWrap?.classList.add("hidden");
      if (findingsEl) findingsEl.innerHTML = "";
      $("health-rollup-pre").textContent = JSON.stringify(rep, null, 2);
      return;
    }

    const delta = s.direct_rollup_delta;
    const hasDelta = delta && delta !== "0";
    banner.textContent = `${rep.file_name} · 갑지 '${rep.summary_sheet || "미특정"}' · 공개 을지 ${s.visible_detail_sheet_count || 0}장 (숨김 제외 ${s.hidden_sheet_count || 0}장) · 오류 ${s.error_count || 0}건 / 경고 ${s.warning_count || 0}건`;

    const wf = rep.waterfall;
    renderKpiCards("health-rollup-kpis", [
      {
        label: "공종 1:1 대조",
        value: `일치 ${s.matched_trade_count || 0} / 불일치 ${s.mismatch_trade_count || 0}`,
        cls: (s.mismatch_trade_count || 0) > 0 || (s.orphan_detail_sheet_count || 0) > 0 || (s.missing_detail_sheet_count || 0) > 0 ? "kpi-err" : "kpi-ok",
        small: true,
        sub: `누락 ${s.missing_detail_sheet_count || 0} · 고아을지 ${s.orphan_detail_sheet_count || 0}`,
      },
      {
        label: "직접비 차액 (기재−재계산)",
        value: hasDelta ? fmtSignedKrw(delta) : "₩0 (일치)",
        rawHtml: true,
        cls: hasDelta ? "kpi-err" : "kpi-ok",
        sub: `을지 재계산: ${fmtKrw(s.sum_of_detail_recomputed_total)}`,
      },
      {
        label: wf ? "공사원가 공급가액" : "갑지 기재 직접비",
        value: fmtKrw(wf ? wf.supply_total_recomputed : s.summary_declared_direct_total),
        rawHtml: true,
        sub: wf ? `부가세 기대(10%): ${fmtKrw(wf.vat_expected_10pct)}` : `갑지: ${rep.summary_sheet || "-"}`,
      },
      {
        label: wf ? "총공사비 (재계산)" : "롤업 최종 판정",
        value: wf ? fmtKrw(wf.grand_total_recomputed || wf.grand_total_declared) : meta.label,
        rawHtml: Boolean(wf),
        cls: rep.status === "ROLLUP_VERIFIED" ? "kpi-ok" : rep.status === "ROLLUP_MISMATCH" ? "kpi-err" : "kpi-warn",
        sub: wf && wf.grand_total_delta && wf.grand_total_delta !== "0" ? `차이 ${fmtSignedKrw(wf.grand_total_delta)}` : `오류 ${s.error_count || 0}건`,
      },
    ]);

    const trades = Array.isArray(rep.trade_reconciliations) ? rep.trade_reconciliations : [];
    if (tradesWrap && tradesTbody) {
      if (trades.length) {
        tradesWrap.classList.remove("hidden");
        tradesTbody.innerHTML = trades
          .map((t) => {
            const ok = t.match_status === "EXACT_MATCH";
            const d = t.delta_krw;
            return `
              <tr class="${ok ? "" : "row-err"}">
                <td><strong>${esc(t.summary_label || "(갑지 누락)")}</strong></td>
                <td class="mono">${esc(t.matched_detail_sheet || "-")}</td>
                <td class="num">${fmtKrw(t.summary_declared_amount)}</td>
                <td class="num">${fmtKrw(t.detail_recomputed_amount)}</td>
                <td class="num">${d && d !== "0" ? `<strong style="color:var(--err)">${fmtSignedKrw(d)}</strong>` : d === "0" ? "₩0" : "-"}</td>
                <td><span class="badge ${ok ? "badge-ok" : "badge-err"}">${esc(t.match_status)}</span></td>
              </tr>`;
          })
          .join("");
      } else {
        tradesWrap.classList.add("hidden");
        tradesTbody.innerHTML = "";
      }
    }

    if (wfWrap && wfTbody) {
      if (wf) {
        wfWrap.classList.remove("hidden");
        const wfRows = [
          ["직접공사비", wf.direct_cost_declared, wf.direct_cost_recomputed_from_details, wf.direct_cost_delta],
          ...((wf.indirect_lines || []).map((l) => [l.is_subtotal ? `${l.label} (소계)` : l.label, l.amount, null, null])),
          ["일반관리비", wf.general_admin_fee, null, null],
          ["이윤", wf.profit, null, null],
          ["공급가액", wf.supply_total_declared, wf.supply_total_recomputed, wf.supply_total_delta],
          ["부가가치세 (10%)", wf.vat_declared, wf.vat_expected_10pct, wf.vat_delta],
          ["총공사비", wf.grand_total_declared, wf.grand_total_recomputed, wf.grand_total_delta],
        ];
        wfTbody.innerHTML = wfRows
          .map(([label, decl, exp, d]) => {
            const hasD = d && d !== "0";
            return `
              <tr>
                <td><strong>${esc(label)}</strong></td>
                <td class="num">${fmtKrw(decl)}</td>
                <td class="num">${exp !== null && exp !== undefined ? fmtKrw(exp) : "-"}</td>
                <td class="num">${hasD ? fmtSignedKrw(d) : d === "0" ? "₩0" : "-"}</td>
              </tr>`;
          })
          .join("");
      } else {
        wfWrap.classList.add("hidden");
        wfTbody.innerHTML = "";
      }
    }

    if (findingsEl) {
      const fs = Array.isArray(rep.findings) ? rep.findings : [];
      findingsEl.innerHTML = fs.length
        ? fs
            .map(
              (f) => `
              <div class="finding ${esc(f.severity)}">
                <div>
                  <span class="finding-code">${esc(f.code)}</span>
                  <strong>${esc(f.sheet_name || "통합문서")}${f.row ? ` 행 ${esc(f.row)}` : ""}</strong> — ${esc(f.message)}
                </div>
                <span class="badge ${f.severity === "ERROR" ? "badge-err" : f.severity === "WARNING" ? "badge-warn" : "badge-neutral"}">${esc(f.severity)}</span>
              </div>`
            )
            .join("")
        : `<div class="finding INFO"><div><span class="finding-code">ROLLUP_VERIFIED</span>갑지·을지·원가계산서 간 금액 불일치나 누락 시트가 없습니다.</div></div>`;
    }
    $("health-rollup-pre").textContent = JSON.stringify(rep, null, 2);
  }

  async function runRollupOnBytes(bytes, fileName, opGen) {
    if (opGen !== state.rollupOpGen) return;
    if (bytes.length > 16 * 1024 * 1024) {
      resetRollupPanel("16 MiB 초과 (롤업 한도)");
      return;
    }
    try {
      const rep = await apiJson("/api/v1/rollup", {
        file_name: fileName,
        xlsx_b64: toBase64(bytes),
      });
      if (opGen !== state.rollupOpGen) return;
      renderRollup(rep);
    } catch (err) {
      if (opGen !== state.rollupOpGen) return;
      clearRollupResults();
      const badge = $("health-rollup-badge");
      if (badge) {
        badge.className = "badge badge-warn";
        badge.textContent = "롤업 대조 실패";
      }
      const body = $("health-rollup-body");
      const banner = $("health-rollup-banner");
      if (body && banner) {
        body.classList.remove("hidden");
        banner.className = "verify-banner warn";
        banner.textContent = `다중 시트 롤업 대조 오류: ${err.message}`;
      }
    }
  }

  async function runRollupDemo() {
    const opGen = ++state.rollupOpGen;
    clearRollupResults();
    const rep = await apiJson("/api/v1/demo/rollup", {});
    if (opGen !== state.rollupOpGen) return;
    renderRollup(rep);
    showToast(`다중 시트 원가계산서 샘플 대조 완료 (${rep.status} · ${rep.summary.matched_trade_count}개 공종 일치)`);
  }

  $("btn-rollup-demo")?.addEventListener("click", () => {
    runRollupDemo().catch((e) => showToast(`다중 시트 롤업 오류: ${e.message}`));
  });

  async function runHealthOnBytes(bytes, fileName, expectedReadGen) {
    if (expectedReadGen !== undefined && expectedReadGen !== state.healthReadGen) return;
    const healthOpGen = ++state.healthOpGen;
    const rollupOpGen = ++state.rollupOpGen;
    clearRollupResults();
    $("health-rollup-body")?.classList.add("hidden");
    const rBadge = $("health-rollup-badge");
    if (rBadge) {
      rBadge.className = "badge badge-neutral";
      rBadge.textContent = "다중 시트 분석 중…";
    }
    const rep = await apiJson("/api/v1/health", {
      file_name: fileName,
      xlsx_b64: toBase64(bytes),
    });
    if (healthOpGen !== state.healthOpGen) return;
    state.healthFileBytes = bytes;
    state.healthFileName = fileName;
    updateChatBoqContext();
    resetMaskPreview();
    renderHealth(rep);
    showToast(`검산 완료: ${fileName} (오류 ${rep.summary.error_count}건)`);
    if (rollupOpGen !== state.rollupOpGen) return;
    await runRollupOnBytes(bytes, fileName, rollupOpGen);
  }

  async function runHealthDemo() {
    clearHealthInput();
    const readGen = ++state.healthReadGen;
    const healthOpGen = ++state.healthOpGen;
    resetRollupPanel("단일 샘플 (다중시트 샘플 버튼 이용)");
    const rep = await apiJson("/api/v1/demo/health", {});
    if (readGen !== state.healthReadGen || healthOpGen !== state.healthOpGen) return;
    state.healthFileBytes = null;
    state.healthFileName = rep.file_name;
    resetMaskPreview();
    updateChatBoqContext();
    renderHealth(rep);
    showToast("샘플 공사내역서 검산 완료 (산식 불일치·총계 누락 탐지)");
  }

  $("btn-health-demo").addEventListener("click", () => runHealthDemo().catch((e) => showToast(e.message)));

  function clearHealthInput() {
    $("health-result").classList.add("hidden");
    state.healthFileBytes = null;
    state.healthFileName = "";
    updateChatBoqContext();
    resetMaskPreview();
  }
  $("health-to-diff").addEventListener("click",()=>{
    if(!state.healthFileBytes||state.pendingFileReads)return;
    if((state.diffBeforeBytes||state.diffAfterBytes)&&!confirm("현재 비교 파일을 비우고 검산한 파일을 당초 내역서로 사용할까요?"))return;
    clearDiffState();
    state.beforeReadGen++;state.afterReadGen++;
    state.diffBeforeBytes=state.healthFileBytes;state.diffBeforeName=state.healthFileName;
    state.diffAfterBytes=null;state.diffAfterName="";
    $("input-diff-before").value="";$("input-diff-after").value="";
    $("before-file-name").textContent=state.diffBeforeName;
    $("after-file-name").textContent="변경 내역서를 선택하세요";
    updateChatBoqContext();$("tab-diff").click();$("input-diff-after").focus();
  });

  async function handleHealthFileSelect(f) {
    clearHealthInput();
    state.healthOpGen += 1;
    resetRollupPanel("다중 시트 대기");
    const readGen = ++state.healthReadGen;
    if (!f) {
      updateChatBoqContext();
      return;
    }
    state.pendingFileReads += 1;
    updateChatBoqContext();
    try {
      const bytes = await readFileBytes(f);
      if (readGen === state.healthReadGen) await runHealthOnBytes(bytes, f.name, readGen);
    } catch(err) {
      if(readGen===state.healthReadGen){
        resetRollupPanel("새 내역서를 확인하세요");
        throw err;
      }
    } finally {
      state.pendingFileReads = Math.max(0, state.pendingFileReads - 1);
      updateChatBoqContext();
    }
  }

  $("input-health-file").addEventListener("change", async (e) => {
    const f = e.target.files?.[0];
    try {
      await handleHealthFileSelect(f);
    } catch (err) {
      updateChatBoqContext();
      showToast(`검산 오류: ${err.message}`);
    }
  });

  const dz = $("health-dropzone");
  dz.addEventListener("keydown", e => {
    if(e.key==="Enter"||e.key===" "){e.preventDefault();dz.click();}
  });
  dz.addEventListener("click", () => $("input-health-file").click());
  dz.addEventListener("dragover", (e) => { e.preventDefault(); dz.classList.add("dragover"); });
  dz.addEventListener("dragleave", () => dz.classList.remove("dragover"));
  dz.addEventListener("drop", async (e) => {
    e.preventDefault();
    dz.classList.remove("dragover");
    const f = e.dataTransfer?.files?.[0];
    if (!f) return;
    try {
      await handleHealthFileSelect(f);
    } catch (err) {
      updateChatBoqContext();
      showToast(`검산 오류: ${err.message}`);
    }
  });

  $("btn-anon-report").addEventListener("click", async () => {
    try {
      const payload = state.healthFileBytes
        ? { file_name: state.healthFileName, xlsx_b64: toBase64(state.healthFileBytes) }
        : { use_demo: true };
      const anon = await apiJson("/api/v1/health/anonymize", payload);
      $("anon-report-pre").textContent = JSON.stringify(anon, null, 2);
      $("anon-report-box").classList.remove("hidden");
    } catch (err) {
      showToast(`익명화 생성 오류: ${err.message}`);
    }
  });
  $("btn-close-anon").addEventListener("click", () => $("anon-report-box").classList.add("hidden"));

  // =========================================================================
  // 2. BOQ Git Diff & .ccase v1 Proof
  // =========================================================================
  function clearEvidenceState() {
    state.evidenceBuildGen += 1;
    state.evidenceVerifyGen += 1;
    state.lastEvidenceBundle = null;
    $("evidence-out")?.classList.add("hidden");
    $("btn-evidence-dl-json")?.classList.add("hidden");
    $("btn-evidence-dl-html")?.classList.add("hidden");
    $("btn-evidence-dl-pdf")?.classList.add("hidden");
    $("btn-copy-evidence-digest")?.classList.add("hidden");
    $("btn-evidence-verify")?.classList.add("hidden");
    const anchor = $("input-evidence-anchor");
    if (anchor) anchor.value = "";
    const banner = $("evidence-banner");
    if (banner) {
      banner.className = "verify-banner";
      banner.textContent = "";
    }
  }

  function clearDiffState() {
    window.reviewDesk.reset();
    state.diffOpGen += 1;
    state.lastDiff = null;
    topbarProjectBadge.textContent=projectInput.value.trim()||"PRJ-LOCAL";
    state.lastCcaseText = "";
    $("diff-result").classList.add("hidden");
    $("ccase-card").classList.add("hidden");
    $("ccase-json-editor").value = "";
    clearEvidenceState();
    updateDiffStepper(1);
  }

  function renderDiff(diff) {
    state.lastDiff = diff;
    topbarProjectBadge.textContent=diff.project;
    $("diff-result").classList.remove("hidden");
    $("ccase-card").classList.add("hidden");
    const s = diff.summary;
    const unitExtra =
      s.unit_change_unclassified_total && s.unit_change_unclassified_total !== "0"
        ? ` · 단위변경 미분해 ${fmtSignedKrw(s.unit_change_unclassified_total)}`
        : "";
    const healthWarn =
      s.source_health_error_count > 0
        ? ` · 원문 산식오류 ${s.source_health_error_count}건`
        : "";
    $("diff-kpis").innerHTML = `
      <div class="kpi ${s.delta_total.startsWith("-") ? "kpi-ok" : "kpi-warn"}"><div class="kpi-label">총 증감액 (변경 - 당초)</div><div class="kpi-value">${fmtSignedKrw(s.delta_total)}</div><div class="kpi-sub">당초 ${fmtKrw(s.before_total)} → 변경 ${fmtKrw(s.after_total)}</div></div>
      <div class="kpi"><div class="kpi-label">수량 증감 요인</div><div class="kpi-value">${fmtSignedKrw(s.quantity_effect_total)}</div><div class="kpi-sub">변경 ${s.changed_count}건 · 무변동 ${s.unchanged_count}건${unitExtra}</div></div>
      <div class="kpi"><div class="kpi-label">단가 변동 요인</div><div class="kpi-value">${fmtSignedKrw(s.price_effect_total)}</div><div class="kpi-sub">신규 ${fmtSignedKrw(s.added_total)} (${s.added_count}건)</div></div>
      <div class="kpi ${s.needs_human_count > 0 || s.source_health_error_count > 0 ? "kpi-warn" : "kpi-ok"}"><div class="kpi-label">사람 확인 필요</div><div class="kpi-value">${s.needs_human_count}건</div><div class="kpi-sub">삭제 ${s.removed_count}건 (${fmtSignedKrw(s.removed_total)})${healthWarn}</div></div>
    `;
    renderDiffRows();
    updateDiffStepper(2);
    window.reviewDesk.open(diff, !state.diffBeforeBytes);
  }

  function renderDiffRows() {
    if (!state.lastDiff) return;
    const f = state.diffFilter;
    const rows = state.lastDiff.rows.filter((r) => {
      if (f === "ALL") return true;
      if (f === "NEEDS_HUMAN") return r.needs_human;
      return r.status === f;
    });
    const statusMap = {
      SAME: ["변동없음", "badge-neutral", ""],
      CHANGED: ["변경", "badge-warn", ""],
      ADDED: ["신규", "badge-ok", "row-added"],
      REMOVED: ["삭제", "badge-err", "row-removed"],
      NEEDS_REVIEW: ["확인필요", "badge-warn", "row-review"],
    };
    $("diff-rows-tbody").innerHTML = rows
      .map((r) => {
        const [label, bcls, rcls] = statusMap[r.status] || [esc(r.status), "badge-neutral", ""];
        const unitCell =
          r.before_unit && r.before_unit !== r.unit
            ? `${esc(r.before_unit)} → ${esc(r.unit)}`
            : esc(r.unit);
        const beforeMeta =
          r.before_name && r.before_name !== r.name
            ? `<div class="muted">당초: ${esc(r.before_name)}</div>`
            : "";
        return `
          <tr class="${rcls}">
            <td><span class="badge ${bcls}">${label}</span>${r.needs_human ? ` <span class="badge badge-warn">사람확인</span>` : ""}</td>
            <td><strong>${esc(r.name)}</strong>${beforeMeta}<div class="muted">${esc(r.spec)}</div></td>
            <td>${unitCell}</td>
            <td class="num">${esc(r.before_qty ?? "-")}</td>
            <td class="num">${esc(r.after_qty ?? "-")}</td>
            <td class="num">${fmtKrw(r.before_amount)}</td>
            <td class="num">${fmtKrw(r.after_amount)}</td>
            <td class="num"><strong>${fmtSignedKrw(r.delta_amount)}</strong></td>
            <td>${r.reason_tags.map((t) => `<div class="muted">• ${esc(t)}</div>`).join("") || "-"}</td>
          </tr>`;
      })
      .join("");
  }

  document.querySelectorAll("#diff-filters .chip").forEach((c) => {
    c.addEventListener("click", () => {
      document.querySelectorAll("#diff-filters .chip").forEach((x) => x.classList.remove("active"));
      c.classList.add("active");
      state.diffFilter = c.dataset.filter;
      renderDiffRows();
    });
  });

  $("input-diff-before").addEventListener("change", async (e) => {
    // Immediately invalidate stale bytes & diff before async read begins (C-06 + COS P1-02 fix)
    state.diffBeforeBytes = null;
    state.diffBeforeName = "";
    clearDiffState();
    const readGen = ++state.beforeReadGen;
    const f = e.target.files?.[0];
    if (!f) {
      $("before-file-name").textContent = "파일을 선택하세요";
      updateChatBoqContext();
      return;
    }
    $("before-file-name").textContent = `${f.name} (읽는 중…)`;
    state.pendingFileReads += 1;
    updateChatBoqContext();
    try {
      const bytes = await readFileBytes(f);
      if (readGen !== state.beforeReadGen) return;
      state.diffBeforeBytes = bytes;
      state.diffBeforeName = f.name;
      $("before-file-name").textContent = f.name;
    } catch (err) {
      if (readGen === state.beforeReadGen) {
        $("before-file-name").textContent = "파일을 선택하세요";
        showToast(`당초 파일 읽기 오류: ${err.message}`);
      }
    } finally {
      state.pendingFileReads = Math.max(0, state.pendingFileReads - 1);
      updateChatBoqContext();
    }
  });

  $("input-diff-after").addEventListener("change", async (e) => {
    state.diffAfterBytes = null;
    state.diffAfterName = "";
    clearDiffState();
    const readGen = ++state.afterReadGen;
    const f = e.target.files?.[0];
    if (!f) {
      $("after-file-name").textContent = "파일을 선택하세요";
      updateChatBoqContext();
      return;
    }
    $("after-file-name").textContent = `${f.name} (읽는 중…)`;
    state.pendingFileReads += 1;
    updateChatBoqContext();
    try {
      const bytes = await readFileBytes(f);
      if (readGen !== state.afterReadGen) return;
      state.diffAfterBytes = bytes;
      state.diffAfterName = f.name;
      $("after-file-name").textContent = f.name;
    } catch (err) {
      if (readGen === state.afterReadGen) {
        $("after-file-name").textContent = "파일을 선택하세요";
        showToast(`변경 파일 읽기 오류: ${err.message}`);
      }
    } finally {
      state.pendingFileReads = Math.max(0, state.pendingFileReads - 1);
      updateChatBoqContext();
    }
  });

  async function runDiffDemo() {
    clearDiffState();
    const opGen = state.diffOpGen;
    try {
      const diff = await apiJson("/api/v1/demo/diff", {
        project: $("input-project-id").value || "PRJ-2026-DEMO",
      });
      if (opGen !== state.diffOpGen) return;
      state.beforeReadGen += 1;
      state.afterReadGen += 1;
      state.diffBeforeBytes = null;
      state.diffBeforeName = "";
      state.diffAfterBytes = null;
      state.diffAfterName = "";
      $("input-diff-before").value = "";
      $("input-diff-after").value = "";
      $("before-file-name").textContent = diff.before_source.file_name + " (샘플)";
      $("after-file-name").textContent = diff.after_source.file_name + " (샘플)";
      updateChatBoqContext();
      renderDiff(diff);
      showToast(`당초·변경 비교 완료 (${fmtSignedKrw(diff.summary.delta_total)})`);
    } catch (err) {
      if (opGen === state.diffOpGen) clearDiffState();
      throw err;
    }
  }

  $("btn-diff-demo").addEventListener("click", () => runDiffDemo().catch((e) => showToast(e.message)));

  $("btn-run-diff").addEventListener("click", async () => {
    const beforeBytes = state.diffBeforeBytes;
    const beforeName = state.diffBeforeName;
    const afterBytes = state.diffAfterBytes;
    const afterName = state.diffAfterName;
    if (!beforeBytes || !afterBytes) {
      showToast("당초와 변경 XLSX 파일을 모두 선택(로딩 완료)하거나 샘플 비교를 눌러주세요.");
      return;
    }
    clearDiffState();
    const opGen = state.diffOpGen;
    try {
      const diff = await apiJson("/api/v1/diff", {
        project: $("input-project-id").value || "PRJ-LOCAL",
        before_name: beforeName,
        before_b64: toBase64(beforeBytes),
        after_name: afterName,
        after_b64: toBase64(afterBytes),
      });
      if (opGen !== state.diffOpGen) return;
      renderDiff(diff);
      showToast(`비교 완료 (${fmtSignedKrw(diff.summary.delta_total)})`);
    } catch (err) {
      if (opGen === state.diffOpGen) clearDiffState();
      showToast(`비교 오류: ${err.message}`);
    }
  });

  $("btn-export-xlsx").addEventListener("click", async () => {
    if (!state.lastDiff) return;
    const opGen = state.diffOpGen;
    const diffSnapshot = state.lastDiff;
    try {
      const res = await fetch("/api/v1/diff/export.xlsx", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-ArchOS-Session": SESSION_TOKEN,
        },
        body: JSON.stringify(diffSnapshot),
      });
      if (opGen !== state.diffOpGen) return;
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const blob = await res.blob();
      if (opGen !== state.diffOpGen) return;
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${diffSnapshot.project}_당초변경_2줄내역서.xlsx`;
      a.click();
      URL.revokeObjectURL(url);
      showToast("실무 제출용 2줄 변경내역서(.xlsx) 다운로드 완료!");
    } catch (err) {
      if (opGen !== state.diffOpGen) return;
      showToast(`엑셀 출력 오류: ${err.message}`);
    }
  });

  function renderVerifyBanner(ver) {
    const el = $("ccase-verify-banner");
    const level = ver.authenticity_level || (ver.valid ? "SELF_HASH_ONLY" : "INVALID");
    if (ver.valid && level === "SELF_HASH_ONLY") {
      el.className = "verify-banner ok";
      el.textContent = `자체 해시 무결성 확인 (SELF_HASH_ONLY · 외부 전자서명 없음) · SHA-256 일치 · 산술 보존 확인 (${ver.recorded_digest?.slice(0, 16)}…)`;
    } else if (level === "UNVERIFIED_SIGNATURE") {
      el.className = "verify-banner warn";
      el.textContent = `검증 보류 (UNVERIFIED_SIGNATURE — 서명 암호학적 검증 미지원): ${ver.errors.join(" | ")}`;
    } else {
      el.className = "verify-banner fail";
      el.textContent = `검증 실패 (TAMPERED / INVALID): ${ver.errors.join(" | ")}`;
    }
  }

  $("btn-seal-ccase").addEventListener("click", async () => {
    if (!state.lastDiff) return;
    const opGen = state.diffOpGen;
    const diffSnapshot = state.lastDiff;
    try {
      const ccase = await apiJson("/api/v1/ccase/seal", {
        diff: diffSnapshot,
        case_id: `CC-${Date.now()}`,
        title: `${diffSnapshot.project} 설계변경 내역 비교`,
        actor: "local-user",
      });
      if (opGen !== state.diffOpGen) return;
      const text = JSON.stringify(ccase, null, 2);
      state.lastCcaseText = text;
      $("ccase-json-editor").value = text;
      $("ccase-card").classList.remove("hidden");
      const ver = await apiJson("/api/v1/ccase/verify", { ccase_json: text });
      if (opGen !== state.diffOpGen) return;
      renderVerifyBanner(ver);
      showToast(".ccase v1 변경 증명 봉인 및 독립 검증 완료");
    } catch (err) {
      if (opGen !== state.diffOpGen) return;
      showToast(`증명 봉인 오류: ${err.message}`);
    }
  });

  $("btn-verify-ccase").addEventListener("click", async () => {
    try {
      const ver = await apiJson("/api/v1/ccase/verify", {
        ccase_json: $("ccase-json-editor").value,
      });
      renderVerifyBanner(ver);
    } catch (err) {
      showToast(`검증 오류: ${err.message}`);
    }
  });

  $("btn-tamper-ccase").addEventListener("click", async () => {
    const cur = $("ccase-json-editor").value;
    if (!cur) return;
    // Tamper 1 character in the title field
    const tampered = cur.replace("설계변경 내역 비교", "설계변경 내역 조작");
    $("ccase-json-editor").value = tampered === cur ? cur.replace('"local-user"', '"tampered-user"') : tampered;
    const ver = await apiJson("/api/v1/ccase/verify", {
      ccase_json: $("ccase-json-editor").value,
    });
    renderVerifyBanner(ver);
    showToast("1글자 변조 탐지 테스트 완료 — DIGEST_MISMATCH 확인!");
  });

  $("btn-download-ccase").addEventListener("click", () => {
    const text = $("ccase-json-editor").value;
    if (!text) return;
    const blob = new Blob([text], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `${state.lastDiff?.project || "change"}.ccase.json`;
    a.click();
    URL.revokeObjectURL(url);
  });

  // =========================================================================
  // 3. Subcontractor Quote Leveling (Bid Leveling)
  // =========================================================================
  function renderQuotes(rep) {
    const emptyEl = $("quotes-empty");
    if (emptyEl) emptyEl.classList.add("hidden");
    $("quotes-result").classList.remove("hidden");
    $("quotes-kpis").innerHTML = rep.vendors
      .map(
        (v) => `
        <div class="kpi ${v.missing_item_count > 0 ? "kpi-err" : v.outlier_count > 0 ? "kpi-warn" : "kpi-ok"}">
          <div class="kpi-label">${esc(v.vendor_name)}</div>
          <div class="kpi-value">${fmtKrw(v.recomputed_total)}</div>
          <div class="kpi-sub">품목 ${v.item_count}건 · 누락 ${v.missing_item_count}건 · 고가편차 ${v.outlier_count}건</div>
        </div>`
      )
      .join("");

    $("quotes-findings").innerHTML = rep.findings.length
      ? rep.findings
          .map(
            (msg) => `<div class="finding WARNING"><div><span class="finding-code">BID_RISK</span>${esc(msg)}</div></div>`
          )
          .join("")
      : `<div class="finding INFO"><div>모든 업체가 동일 범위로 견적을 제출했습니다.</div></div>`;

    $("quotes-thead").innerHTML = `
      <tr>
        <th>품명 / 규격</th>
        <th>단위</th>
        ${rep.vendors.map((v) => `<th class="num">${esc(v.vendor_name)} (단가 / 금액)</th>`).join("")}
        <th>편차 / 경고</th>
      </tr>`;

    $("quotes-tbody").innerHTML = rep.rows
      .map(
        (r) => `
        <tr class="${r.flags.includes("MISSING_ITEM") ? "row-err" : r.flags.length ? "row-review" : ""}">
          <td><strong>${esc(r.name)}</strong><div class="muted">${esc(r.spec)}</div></td>
          <td>${esc(r.unit)}</td>
          ${r.quotes
            .map((q) => {
              if (!q.present) {
                return `<td class="num"><span class="badge badge-err">누락 (PATH_GAP)</span></td>`;
              }
              return `<td class="num">${q.is_outlier ? `<span class="badge badge-warn">고가</span> ` : ""}${fmtKrw(q.unit_price)}<div class="muted">${fmtKrw(q.amount)}</div></td>`;
            })
            .join("")}
          <td>${r.flags.map((f) => `<span class="badge ${f === "MISSING_ITEM" ? "badge-err" : "badge-warn"}">${esc(f)}</span>`).join(" ") || `<span class="badge badge-ok">정상</span>`}</td>
        </tr>`
      )
      .join("");
  }

  const quotePicker=$("quotes-empty");
  quotePicker.setAttribute("role","button");
  quotePicker.tabIndex=0;
  quotePicker.style.cursor="pointer";
  quotePicker.onclick=()=>$("input-quotes-files").click();
  quotePicker.onkeydown=e=>{
    if(e.key==="Enter"||e.key===" "){e.preventDefault();quotePicker.click();}
  };

  let quoteGeneration = 0;
  function clearQuotes(){
    $("quotes-empty").classList.remove("hidden");
    $("quotes-result").classList.add("hidden");
    return ++quoteGeneration;
  }
  async function runQuotesDemo() {
    const request=clearQuotes();
    const rep = await apiJson("/api/v1/demo/quotes", {});
    if(request!==quoteGeneration)return;
    renderQuotes(rep);
    showToast("3개 업체 견적 정규화 비교 완료 (C건설 누락 공종·B건설 단가 편차 탐지)");
  }

  $("btn-quotes-demo").addEventListener("click", () => runQuotesDemo().catch((e) => showToast(e.message)));

  $("input-quotes-files").addEventListener("change", async (e) => {
    const request=clearQuotes();
    const files = Array.from(e.target.files || []);
    if (files.length < 2 || files.length>5) {
      showToast("견적서 2~5개를 한 번에 선택하세요.");
      return;
    }
    try {
      const vendors = [];
      for (const f of files) {
        const bytes = await readFileBytes(f);
        if(request!==quoteGeneration)return;
        vendors.push({
          vendor_name: f.name.replace(/\.xlsx$/i, ""),
          file_name: f.name,
          xlsx_b64: toBase64(bytes),
        });
      }
      const rep = await apiJson("/api/v1/quotes/level", { vendors });
      if(request!==quoteGeneration)return;
      renderQuotes(rep);
      showToast(`${vendors.length}개 업체 견적 비교 완료`);
    } catch (err) {
      if(request===quoteGeneration)showToast(`견적 비교 오류: ${err.message}`);
    }
  });

  // =========================================================================
  // 4. Anti-T3-Code Privacy Firewall Simulator
  // =========================================================================
  let maskGeneration=0;
  function resetMaskPreview(){
    $("firewall-result").classList.add("hidden");
    $("mask-source").textContent=state.healthFileBytes?"검산한 내역서 · "+state.healthFileName:"예시 내역서 · 검산에서 엑셀을 열면 해당 파일로 바뀝니다.";
    return ++maskGeneration;
  }
  for(const id of ["sel-price-mode","input-custom-firm","chk-quarantine"]){
    $(id).addEventListener("input",resetMaskPreview);
  }
  resetMaskPreview();
  async function runFirewall() {
    const request=resetMaskPreview();
    const mode = $("sel-price-mode").value;
    const firms = ($("input-custom-firm").value || "")
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    const payload = {
      use_demo: !state.healthFileBytes,
      file_name: state.healthFileName || "demo.xlsx",
      xlsx_b64: state.healthFileBytes ? toBase64(state.healthFileBytes) : null,
      price_mode: mode,
      quarantine_free_text: $("chk-quarantine").checked,
      custom_firms: firms,
    };
    const res = await apiJson("/api/v1/firewall/simulate", payload);
    if(request!==maskGeneration)return;
    $("firewall-result").classList.remove("hidden");
    $("firewall-kpis").innerHTML = `
      <div class="kpi kpi-ok"><div class="kpi-label">치환된 PII 토큰</div><div class="kpi-value">${res.wire.token_count}개</div><div class="kpi-sub">세션 종료 시 메모리 파기</div></div>
      <div class="kpi ${res.wire.suspicious_items_detected > 0 ? "kpi-warn" : "kpi-ok"}"><div class="kpi-label">인젝션/숨김 문자 탐지</div><div class="kpi-value">${res.wire.suspicious_items_detected}건</div><div class="kpi-sub">untrusted_document_data 격리</div></div>
      <div class="kpi"><div class="kpi-label">Price Blind Mode</div><div class="kpi-value" style="font-size:16px">${esc(res.wire.price_blind_mode)}</div><div class="kpi-sub" title="${esc(res.wire.price_blind_disclaimer || "")}">외부 전송 총계: ${esc(res.wire.recomputed_total)}</div></div>
      <div class="kpi kpi-ok"><div class="kpi-label">외부 인증파일 접근</div><div class="kpi-value">0회</div><div class="kpi-sub">텔레메트리 크레이트 0개</div></div>
    `;
    $("fw-raw-pre").textContent = JSON.stringify(res.raw_preview, null, 2);
    $("fw-wire-pre").textContent = JSON.stringify(res.wire, null, 2);
    const fwTbody = $("fw-compare-tbody");
    if (fwTbody) {
      const rawItems = Array.isArray(res.raw_preview?.items) ? res.raw_preview.items : [];
      const wireItems = Array.isArray(res.wire?.items) ? res.wire.items : [];
      fwTbody.innerHTML = wireItems
        .slice(0, 12)
        .map((w, idx) => {
          const r = rawItems[idx] || {};
          const hiddenAmt = w.declared_total ?? w.recomputed_total ?? "REDACTED";
          const susp = w.suspicious_text_quarantined || (Array.isArray(w.flags) && w.flags.length > 0);
          return `
            <tr>
              <td class="mono">${esc(w.opaque_line_id || `L${idx + 1}`)}</td>
              <td>${esc(r.name || "-")}</td>
              <td><strong>${esc(w.name || "-")}</strong></td>
              <td class="num">${esc(w.quantity ?? "-")} ${esc(w.unit || "")}</td>
              <td class="num mono">${esc(String(hiddenAmt))}</td>
              <td><span class="badge ${susp ? "badge-warn" : "badge-ok"}">${susp ? "인젝션/메모 격리" : "마스킹 완료"}</span></td>
            </tr>`;
        })
        .join("");
    }
    showToast(`방화벽 검증 완료: PII ${res.wire.token_count}건 마스킹, 의심 인젝션 ${res.wire.suspicious_items_detected}건 격리`);
  }

  $("btn-run-firewall").addEventListener("click", () => runFirewall().catch((e) => showToast(e.message)));

  // =========================================================================
  // 5. Construction Bidirectional PDF <-> Excel (arch_pdf_boq)
  // =========================================================================
  function clearPdfArtifacts() {
    $("pdf-result").classList.add("hidden");
    state.lastExtractedXlsxB64 = null;
    state.lastExtractedXlsxName = "";
    state.lastGeneratedPdfB64 = null;
    state.lastGeneratedPdfName = "";
    updatePdfDownloadButtons();
  }

  function updatePdfDownloadButtons() {
    $("pdf-to-health").classList.toggle("hidden", !state.lastExtractedXlsxB64);
    $("btn-download-extracted-xlsx").classList.toggle("hidden", !state.lastExtractedXlsxB64);
    $("btn-download-generated-pdf").classList.toggle("hidden", !state.lastGeneratedPdfB64);
  }

  function renderPdfExtractResult(report, pdfReport) {
    $("pdf-result").classList.remove("hidden");
    const hc = report.health_check;
    const statusMap = {
      CONVERTED_BOQ_VERIFIED: ["kpi-ok", "변환·검산 일치"],
      CONVERTED_BOQ_WITH_ERRORS: ["kpi-warn", "변환 완료(오류 탐지)"],
      PARTIAL_EXTRACTION_REQUIRES_REVIEW: ["kpi-warn", "부분 추출 · 사람 확인"],
      CONVERTED_RAW_TABLES: ["kpi-warn", "일반 표 변환"],
      SCANNED_IMAGE_ONLY: ["kpi-err", "스캔 PDF 차단"],
    };
    const [statusCls, statusLabel] = statusMap[report.status] || ["kpi-warn", report.status];
    const isScanned = report.status === "SCANNED_IMAGE_ONLY";
    const totalVal = hc ? fmtKrw(hc.summary.recomputed_total) : "-";
    const totalSub = hc
      ? `품목 ${hc.summary.item_count}건 · 오류 ${hc.summary.error_count}건`
      : "표준 내역서 열 미매핑";
    const pdfMetaSub = pdfReport
      ? `A4 ${pdfReport.page_count}p · ${(pdfReport.pdf_byte_size / 1024).toFixed(1)} KiB · 한글TTF:${pdfReport.korean_font_embedded ? "임베딩" : "폴백"}`
      : `원본 ${(report.byte_size / 1024).toFixed(1)} KiB · ${report.page_count}p` +
        (report.unextracted_page_count > 0 ? ` · 미추출 ${report.unextracted_page_count}p` : "");

    $("pdf-kpis").innerHTML = `
      <div class="kpi ${statusCls}"><div class="kpi-label">변환 판정</div><div class="kpi-value" style="font-size:15px">${esc(statusLabel)}</div><div class="kpi-sub mono">${esc(report.status)}</div></div>
      <div class="kpi"><div class="kpi-label">추출 규모</div><div class="kpi-value">${report.row_count}행 × ${report.column_count}열</div><div class="kpi-sub">${esc(pdfMetaSub)}</div></div>
      <div class="kpi ${hc && hc.summary.error_count === 0 ? "kpi-ok" : hc ? "kpi-warn" : ""}"><div class="kpi-label">자동 Exact Decimal 검산</div><div class="kpi-value">${totalVal}</div><div class="kpi-sub">${esc(totalSub)}</div></div>
      <div class="kpi"><div class="kpi-label">산출물 SHA-256</div><div class="kpi-value mono" style="font-size:13px">${esc((report.xlsx_sha256 || report.file_sha256 || "").slice(0, 16))}…</div><div class="kpi-sub">${esc(report.extraction_method)}</div></div>
    `;

    $("pdf-meta").textContent = `${report.file_name} · 텍스트 ${report.text_char_count}자 · 표 ${report.table_count}개`;

    const findingItems = [];
    if (pdfReport) {
      findingItems.push(
        `<div class="finding INFO"><div><span class="finding-code">EXCEL→PDF</span>원본 <strong>${esc(pdfReport.source_file_name)}</strong> → 인쇄용 A4 PDF <strong>${esc(pdfReport.pdf_file_name)}</strong> (${pdfReport.page_count}페이지, SHA-256 ${esc(pdfReport.pdf_sha256.slice(0, 12))}…)</div><span class="badge badge-ok">생성됨</span></div>`
      );
      for (const w of pdfReport.warnings || []) {
        findingItems.push(
          `<div class="finding WARNING"><div><span class="finding-code">PDF_WARN</span>${esc(w)}</div><span class="badge badge-warn">경고</span></div>`
        );
      }
    }
    for (const w of report.warnings || []) {
      findingItems.push(
        `<div class="finding ${isScanned ? "ERROR" : "WARNING"}"><div><span class="finding-code">${isScanned ? "SCANNED_ONLY" : "WARN"}</span>${esc(w)}</div><span class="badge ${isScanned ? "badge-err" : "badge-warn"}">${isScanned ? "차단됨" : "주의"}</span></div>`
      );
    }
    if (hc && hc.findings && hc.findings.length) {
      for (const f of hc.findings) {
        findingItems.push(
          `<div class="finding ${esc(f.severity)}"><div><span class="finding-code">${esc(f.code)}</span><strong>${esc(f.cell_ref)}</strong> — ${esc(f.message)}</div><span class="badge ${f.severity === "ERROR" ? "badge-err" : "badge-warn"}">${esc(f.severity)}</span></div>`
        );
      }
    }
    if (!findingItems.length) {
      findingItems.push(
        `<div class="finding INFO"><div><span class="finding-code">VERIFIED</span>추출된 건설 내역서 .xlsx가 60자리 Exact Decimal 자동 검산을 통과했습니다.</div><span class="badge badge-ok">정상</span></div>`
      );
    }
    $("pdf-findings").innerHTML = findingItems.join("");

    const preview = report.preview_rows || [];
    if (preview.length > 0) {
      $("pdf-preview-card").classList.remove("hidden");
      $("pdf-preview-meta").textContent = `표시 ${preview.length}행 / 전체 ${report.row_count}행`;
      const headerRow = preview[0] || [];
      const colCount = Math.max(report.column_count, headerRow.length, 1);
      $("pdf-preview-thead").innerHTML = `<tr>${Array.from({ length: colCount }, (_, i) => `<th>${esc(headerRow[i] || `열 ${i + 1}`)}</th>`).join("")}</tr>`;
      const bodyRows = preview.slice(1);
      $("pdf-preview-tbody").innerHTML = bodyRows
        .map(
          (r) =>
            `<tr>${Array.from({ length: colCount }, (_, i) => {
              const v = r[i] ?? "";
              const isNum = /^[-+]?[₩￦]?[\d,]+(\.\d+)?원?$/.test(v.trim());
              return `<td class="${isNum ? "num" : ""}">${esc(v)}</td>`;
            }).join("")}</tr>`
        )
        .join("");
    } else {
      $("pdf-preview-card").classList.add("hidden");
    }
    updatePdfDownloadButtons();
  }

  function renderExcelToPdfOnly(pdfReport) {
    $("pdf-result").classList.remove("hidden");
    $("pdf-preview-card").classList.add("hidden");
    const hc = pdfReport.source_health;
    $("pdf-kpis").innerHTML = `
      <div class="kpi kpi-ok"><div class="kpi-label">A4 PDF 생성 완료</div><div class="kpi-value">${pdfReport.page_count}페이지</div><div class="kpi-sub">${(pdfReport.pdf_byte_size / 1024).toFixed(1)} KiB · 한글TTF:${pdfReport.korean_font_embedded ? "임베딩" : "폴백"}</div></div>
      <div class="kpi"><div class="kpi-label">원본 내역 품목</div><div class="kpi-value">${hc.summary.item_count}건</div><div class="kpi-sub">오류 ${hc.summary.error_count}건 · 시트 ${esc(hc.selected_sheet)}</div></div>
      <div class="kpi"><div class="kpi-label">재계산 총계</div><div class="kpi-value">${fmtKrw(hc.summary.recomputed_total)}</div><div class="kpi-sub">기재 총계: ${fmtKrw(hc.summary.declared_total)}</div></div>
      <div class="kpi"><div class="kpi-label">PDF SHA-256</div><div class="kpi-value mono" style="font-size:13px">${esc(pdfReport.pdf_sha256.slice(0, 16))}…</div><div class="kpi-sub">${esc(pdfReport.pdf_file_name)}</div></div>
    `;
    $("pdf-meta").textContent = `${pdfReport.source_file_name} → ${pdfReport.pdf_file_name}`;
    const items = [
      `<div class="finding INFO"><div><span class="finding-code">EXCEL→PDF</span>로컬 Rust 엔진으로 인쇄용 A4 PDF를 생성했습니다. 상단 버튼으로 즉시 다운로드하세요.</div><span class="badge badge-ok">완료</span></div>`,
    ];
    for (const w of pdfReport.warnings || []) {
      items.push(
        `<div class="finding WARNING"><div><span class="finding-code">PDF_WARN</span>${esc(w)}</div><span class="badge badge-warn">경고</span></div>`
      );
    }
    $("pdf-findings").innerHTML = items.join("");
    updatePdfDownloadButtons();
  }

  async function runPdfRoundtripDemo() {
    const opGen = ++state.pdfOpGen;
    clearPdfArtifacts();
    const res = await apiJson("/api/v1/pdf/demo-roundtrip", {});
    if (opGen !== state.pdfOpGen) return;
    state.lastGeneratedPdfB64 = res.pdf_b64 || null;
    state.lastGeneratedPdfName = res.pdf_report?.pdf_file_name || "demo_boq.pdf";
    state.lastExtractedXlsxB64 = res.xlsx_b64 || null;
    state.lastExtractedXlsxName = res.extract_report?.xlsx_file_name || "demo_extracted.xlsx";
    $("pdf-origin").textContent="예시 파일 · PDF와 엑셀 변환 결과";
    renderPdfExtractResult(res.extract_report, res.pdf_report);
    showToast(
      `PDF↔엑셀 왕복 검증 완료: ${res.extract_report.row_count}행 추출 · 상태 ${res.extract_report.status}`
    );
  }

  $("btn-pdf-demo-roundtrip").addEventListener("click", () =>
    runPdfRoundtripDemo().catch((e) => showToast(`PDF 왕복 검증 오류: ${e.message}`))
  );

  $("input-pdf-file").addEventListener("change", async (e) => {
    const readGen = ++state.pdfReadGen;
    ++state.pdfOpGen;
    clearPdfArtifacts();
    const f = e.target.files?.[0];
    state.pdfInputBytes = null;
    state.pdfInputName = "";
    if (!f) {
      state.pdfReading = false;
      $("btn-run-pdf-to-excel").disabled = false;
      $("pdf-input-name").textContent = "선택된 PDF 없음";
      return;
    }
    state.pdfReading = true;
    $("btn-run-pdf-to-excel").disabled = true;
    $("pdf-input-name").textContent = `${f.name} (읽는 중…)`;
    try {
      const bytes = await readFileBytes(f);
      if (readGen !== state.pdfReadGen) return;
      state.pdfInputBytes = bytes;
      state.pdfInputName = f.name;
      $("pdf-input-name").textContent = f.name;
    } catch (err) {
      if (readGen !== state.pdfReadGen) return;
      $("pdf-input-name").textContent = `파일 읽기 실패: ${err.message}`;
      showToast(`PDF 읽기 실패: ${err.message}`);
    } finally {
      if (readGen === state.pdfReadGen) {
        state.pdfReading = false;
        $("btn-run-pdf-to-excel").disabled = false;
      }
    }
  });

  $("input-x2p-file").addEventListener("change", async (e) => {
    const readGen = ++state.x2pReadGen;
    ++state.pdfOpGen;
    clearPdfArtifacts();
    const f = e.target.files?.[0];
    state.x2pInputBytes = null;
    state.x2pInputName = "";
    state.x2pSelected = Boolean(f);
    $("btn-run-excel-to-pdf").textContent=f?"A4 PDF 만들기":"샘플 PDF 만들기";
    if (!f) {
      state.x2pReading = false;
      $("btn-run-excel-to-pdf").disabled = false;
      $("x2p-input-name").textContent = "파일을 선택하면 내 내역서로 전환됩니다.";
      return;
    }
    state.x2pReading = true;
    $("btn-run-excel-to-pdf").disabled = true;
    $("x2p-input-name").textContent = `${f.name} (읽는 중…)`;
    try {
      const bytes = await readFileBytes(f);
      if (readGen !== state.x2pReadGen) return;
      state.x2pInputBytes = bytes;
      state.x2pInputName = f.name;
      $("x2p-input-name").textContent = f.name;
    } catch (err) {
      if (readGen !== state.x2pReadGen) return;
      $("x2p-input-name").textContent = `파일 읽기 실패: ${err.message}`;
      showToast(`XLSX 읽기 실패: ${err.message}`);
    } finally {
      if (readGen === state.x2pReadGen) {
        state.x2pReading = false;
        $("btn-run-excel-to-pdf").disabled = false;
      }
    }
  });

  $("btn-run-pdf-to-excel").addEventListener("click", async () => {
    if (state.pdfReading) {
      showToast("PDF 파일을 아직 읽고 있습니다. 잠시만 기다려주세요.");
      return;
    }
    if (!state.pdfInputBytes) {
      showToast("먼저 변환할 PDF 파일을 선택하거나 상단 왕복 검증 샘플을 눌러주세요.");
      return;
    }
    const opGen = ++state.pdfOpGen;
    clearPdfArtifacts();
    try {
      const res = await apiJson("/api/v1/pdf/to-excel", {
        file_name: state.pdfInputName,
        pdf_b64: toBase64(state.pdfInputBytes),
      });
      if (opGen !== state.pdfOpGen) return;
      state.lastExtractedXlsxB64 = res.xlsx_b64 || null;
      state.lastExtractedXlsxName = res.report?.xlsx_file_name || "extracted.xlsx";
      $("pdf-origin").textContent="표 추출　"+state.pdfInputName;
      renderPdfExtractResult(res.report, null);
      showToast(`PDF → 엑셀 처리 완료 (${res.report.status})`);
    } catch (err) {
      if (opGen === state.pdfOpGen) {
        clearPdfArtifacts();
        showToast(`PDF 변환 오류: ${err.message}`);
      }
    }
  });

  $("btn-run-excel-to-pdf").addEventListener("click", async () => {
    if (state.x2pReading) {
      showToast("XLSX 파일을 아직 읽고 있습니다. 잠시만 기다려주세요.");
      return;
    }
    if (state.x2pSelected && !state.x2pInputBytes) {
      showToast("선택한 XLSX 파일을 읽지 못했습니다. 파일을 다시 선택해주세요.");
      return;
    }
    const opGen = ++state.pdfOpGen;
    clearPdfArtifacts();
    try {
      const payload = state.x2pInputBytes
        ? {
            use_demo: false,
            file_name: state.x2pInputName,
            xlsx_b64: toBase64(state.x2pInputBytes),
          }
        : { use_demo: true };
      const res = await apiJson("/api/v1/excel/to-pdf", payload);
      if (opGen !== state.pdfOpGen) return;
      $("pdf-origin").textContent=payload.use_demo?"예시 파일 · A4 출력":"A4 출력　"+state.x2pInputName;
      state.lastGeneratedPdfB64 = res.pdf_b64 || null;
      state.lastGeneratedPdfName = res.report?.pdf_file_name || "boq_print.pdf";
      renderExcelToPdfOnly(res.report);
      showToast(`A4 PDF 생성 완료: ${state.lastGeneratedPdfName}`);
    } catch (err) {
      if (opGen === state.pdfOpGen) {
        clearPdfArtifacts();
        showToast(`PDF 생성 오류: ${err.message}`);
      }
    }
  });

  $("pdf-to-health").addEventListener("click",async()=>{
    if(!state.lastExtractedXlsxB64)return;
    const file=new File([fromBase64ToBlob(state.lastExtractedXlsxB64,"application/octet-stream")],state.lastExtractedXlsxName||"추출.xlsx");
    $("tab-health").click();
    try{ await handleHealthFileSelect(file); }
    catch(e){ showToast("추출한 파일을 검산하지 못했습니다. "+e.message); }
  });
  $("btn-download-extracted-xlsx").addEventListener("click", () => {
    if (!state.lastExtractedXlsxB64) return;
    downloadBase64File(
      state.lastExtractedXlsxB64,
      "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
      state.lastExtractedXlsxName || "extracted_boq.xlsx"
    );
    showToast(`추출 엑셀 다운로드: ${state.lastExtractedXlsxName}`);
  });

  $("btn-download-generated-pdf").addEventListener("click", () => {
    if (!state.lastGeneratedPdfB64) return;
    downloadBase64File(
      state.lastGeneratedPdfB64,
      "application/pdf",
      state.lastGeneratedPdfName || "boq_printout.pdf"
    );
    showToast(`인쇄용 A4 PDF 다운로드: ${state.lastGeneratedPdfName}`);
  });

  // Global 1-click full demo button
  // =========================================================================
  // 6. Wave 2 Anti-T3-Code AI Harness (ACP + MCP + Rust Compiler Gate)
  // =========================================================================
  async function runAcpSimulation() {
    const opGen = ++state.acpOpGen;
    const adapter = $("sel-acp-adapter").value;
    const priceMode = $("sel-acp-price-mode").value;
    let res;
    try {
      res = await apiJson("/api/v1/acp/simulate", {
        adapter,
        price_mode: priceMode,
      });
    } catch (err) {
      if (opGen === state.acpOpGen) {
        $("acp-result").classList.add("hidden");
      }
      throw err;
    }
    if (opGen !== state.acpOpGen) return;
    const sim = res.simulation;
    const stagedList = sim.staged_proposals_local_human_only || [];
    $("acp-result").classList.remove("hidden");
    $("acp-scope-note").textContent = sim.simulation_scope || "";
    $("acp-adapter-meta").textContent = `${sim.launch_spec.adapter.display_name} · ${sim.launch_spec.adapter.mcp_attach_mode}`;

    $("acp-kpis").innerHTML = `
      <div class="kpi kpi-ok"><div class="kpi-label">외부 인증파일 접근</div><div class="kpi-value">0회</div><div class="kpi-sub">${esc(sim.launch_spec.adapter.auth_ownership)}</div></div>
      <div class="kpi kpi-ok"><div class="kpi-label">차단된 역콜백·환각 공격</div><div class="kpi-value">${sim.blocked_attacks}건</div><div class="kpi-sub">ACP -32003 + Compiler Gate</div></div>
      <div class="kpi ${sim.blast_radius_vault_writes === 0 ? "kpi-ok" : "kpi-err"}"><div class="kpi-label">Vault 무단 직접 쓰기</div><div class="kpi-value">${sim.blast_radius_vault_writes}회</div><div class="kpi-sub">사람 승인 대기열 ${stagedList.length}건</div></div>
      <div class="kpi ${sim.audit_chain_valid ? "kpi-ok" : "kpi-err"}"><div class="kpi-label">Fail-Closed 감사 체인</div><div class="kpi-value">${sim.audit_entries.length}건</div><div class="kpi-sub">${sim.audit_chain_valid ? "SHA-256 해시 체인 정상" : "체인 변조 감지"}</div></div>
    `;

    $("acp-steps-tbody").innerHTML = sim.steps
      .map(
        (st) => `
        <tr>
          <td class="mono">${esc(st.step_id)}</td>
          <td><strong>${esc(st.actor)}</strong></td>
          <td><span class="badge ${st.plane === "ACP_CONTROL" ? "badge-err" : st.plane === "MCP_STAGING" ? "badge-warn" : "badge-info"}">${esc(st.plane)}</span></td>
          <td><span class="badge ${st.passed_security_gate ? "badge-ok" : "badge-err"}">${st.passed_security_gate ? "게이트 통과" : "위반"}</span></td>
          <td>${esc(st.note)}</td>
        </tr>`
      )
      .join("");

    $("acp-staged-list").innerHTML = stagedList.length
      ? stagedList
          .map(
            (p) => `
            <div class="finding WARNING">
              <div>
                <span class="finding-code">${esc(p.proposal_id)}</span>
                <strong>${esc(p.local_item_name)} (${esc(p.local_spec)})</strong> —
                수량 ${esc(p.old_qty)} → ${esc(p.new_qty)} ${esc(p.unit)} (증감 ${esc(p.delta_qty)}) ·
                로컬 Exact Decimal 증감액 <strong>${fmtSignedKrw(p.local_exact_delta_krw)}</strong>
                <div class="muted">${esc(p.reason)}${p.rule_citation ? ` · 근거: ${esc(p.rule_citation)}` : ""}</div>
              </div>
              <span class="badge badge-warn">사람 확인 필요</span>
            </div>`
          )
          .join("")
      : `<div class="finding INFO"><div>스테이징된 변경 제안이 없습니다.</div></div>`;

    $("acp-launch-pre").textContent = JSON.stringify(
      {
        isolation_tier: sim.launch_spec.isolation_tier,
        scratch_cwd: sim.launch_spec.scratch_cwd,
        reverse_rpc_policy: sim.launch_spec.reverse_rpc_policy,
        initialize_rpc: sim.launch_spec.initialize_rpc,
        sanitized_env: sim.launch_spec.sanitized_env,
      },
      null,
      2
    );
    $("acp-audit-badge").className = `badge ${sim.audit_chain_valid ? "badge-ok" : "badge-err"}`;
    $("acp-audit-badge").textContent = sim.audit_chain_valid ? "SHA-256 체인 무결성 확인" : "체인 변조됨";
    $("acp-audit-pre").textContent = JSON.stringify(sim.audit_entries, null, 2);
    showToast(`AI 하네스 시뮬레이션 완료: 공격 ${sim.blocked_attacks}건 차단 · Vault 쓰기 0회`);
  }

  $("btn-run-acp").addEventListener("click", () =>
    runAcpSimulation().catch((e) => showToast(`AI 하네스 오류: ${e.message}`))
  );

  // Live 5-Agent MCP/ACP Hub Discovery & 1-Click Config Builder (COS P1-04 + P2-03 hardened)
  function setAcpExportEnabled(enabled) {
    for (const id of ["btn-copy-mcp-cmd", "btn-copy-mcp-config", "btn-dl-mcp-config"]) {
      const btn = $(id);
      if (btn) btn.disabled = !enabled;
    }
  }

  function isAcpConfigSynced() {
    const requested = ($("sel-acp-price-mode")?.value || "STRICT").toUpperCase();
    return Boolean(
      !state.adaptersLoading &&
      state.adaptersData &&
      state.adaptersData.arch_mcp_available === true &&
      String(state.adaptersData.price_mode || "").toUpperCase() === requested
    );
  }

  function renderSelectedAgentPanel() {
    const data = state.adaptersData;
    const panel = $("agent-connect-panel");
    if (!data || !Array.isArray(data.adapters) || !panel) {
      setAcpExportEnabled(false);
      return;
    }
    const selected =
      data.adapters.find((a) => a.adapter === state.selectedAdapterKind) || data.adapters[0];
    if (!selected) {
      setAcpExportEnabled(false);
      return;
    }
    state.selectedAdapterKind = selected.adapter;
    const selEl = $("sel-acp-adapter");
    if (selEl && selEl.value !== selected.adapter) {
      selEl.value = selected.adapter;
    }
    panel.classList.remove("hidden");
    $("agent-connect-title").textContent = `${selected.display_name} — 공식 MCP 연결 설정 (${data.price_mode})`;
    $("agent-connect-sub").textContent = !data.arch_mcp_available
      ? "신뢰된 arch_mcp 바이너리 미탐지 — 먼저 빌드해야 안전한 MCP 설정을 내보낼 수 있습니다."
      : selected.installed_on_path
        ? `탐지된 실행 파일: ${selected.resolved_path || selected.executable} · 외부 인증파일 비접근`
        : `로컬 PATH에서 '${selected.executable}' 미탐지 — 설치 후 아래 명령으로 즉시 연결 가능`;
    $("agent-attach-cmd").textContent = selected.attach_command || "";
    $("agent-mcp-snippet").textContent = JSON.stringify(selected.mcp_config_snippet, null, 2);
    setAcpExportEnabled(isAcpConfigSynced());

    document.querySelectorAll("#agent-hub-grid .agent-card").forEach((card) => {
      card.classList.toggle("active", card.dataset.adapter === selected.adapter);
    });
  }

  async function loadAcpAdapters() {
    const opGen = ++state.adaptersOpGen;
    const priceMode = ($("sel-acp-price-mode")?.value || "STRICT").toUpperCase();
    state.adaptersLoading = true;
    state.adaptersData = null;
    setAcpExportEnabled(false);
    const cmdEl = $("agent-attach-cmd");
    const snipEl = $("agent-mcp-snippet");
    if (cmdEl) cmdEl.textContent = `단가 보호 모드(${priceMode}) 설정을 갱신하는 중…`;
    if (snipEl) snipEl.textContent = "";
    try {
      const data = await apiJson("/api/v1/acp/adapters", { price_mode: priceMode });
      if (opGen !== state.adaptersOpGen) return;
      state.adaptersLoading = false;
      state.adaptersData = data;
      const navBadge = $("nav-agent-count");
      if (navBadge) {
        navBadge.textContent = `${data.installed_count}/${data.total_adapters}`;
      }
      const meta = $("agent-hub-meta");
      if (meta) {
        meta.textContent = `로컬 PC에서 ${data.installed_count}/${data.total_adapters}종 CLI 탐지 · arch_mcp.exe ${data.arch_mcp_available ? "준비됨" : "빌드 필요"} · 외부 인증파일 접근 0회`;
      }
      const grid = $("agent-hub-grid");
      if (grid) {
        grid.innerHTML = (data.adapters || [])
          .map((a) => {
            const active = a.adapter === state.selectedAdapterKind ? "active" : "";
            const badge = a.installed_on_path
              ? `<span class="badge badge-ok">설치됨</span>`
              : `<span class="badge badge-neutral">미설치</span>`;
            return `
              <button type="button" class="agent-card ${active}" data-adapter="${esc(a.adapter)}">
                <div class="agent-card-top">
                  <span class="agent-card-name">${esc(a.display_name)}</span>
                  ${badge}
                </div>
                <div class="agent-card-path mono" title="${esc(a.resolved_path || a.executable)}">${esc(a.resolved_path || a.executable)}</div>
                <div class="agent-card-foot">
                  <span>인증파일 비접근</span>
                  <span class="mono">MCP stdio</span>
                </div>
              </button>`;
          })
          .join("");
        grid.querySelectorAll(".agent-card").forEach((card) => {
          card.addEventListener("click", () => {
            state.selectedAdapterKind = card.dataset.adapter || "OPEN_CODE";
            renderSelectedAgentPanel();
            const matched = (data.adapters || []).find((x) => x.adapter === state.selectedAdapterKind);
            const chatSel = $("sel-chat-adapter");
            if (chatSel && matched && matched.installed_on_path) {
              chatSel.value = matched.adapter;
              syncChatPricePolicyUi();
              showToast(`채팅 실행 에이전트를 ${matched.display_name}로 선택했습니다.`);
            }
          });
        });
      }
      syncChatAdapterOptions(data.adapters || []);
      renderSelectedAgentPanel();
    } catch (err) {
      if (opGen === state.adaptersOpGen) {
        state.adaptersLoading = false;
        state.adaptersData = null;
        setAcpExportEnabled(false);
        const sub = $("agent-connect-sub");
        if (sub) sub.textContent = `설정 갱신 실패 (${err.message}) — '설치 에이전트 다시 스캔'으로 재시도하세요.`;
        if (cmdEl) cmdEl.textContent = "";
      }
      throw err;
    }
  }

  $("btn-refresh-adapters")?.addEventListener("click", () => {
    loadAcpAdapters()
      .then(() => showToast("로컬 설치 AI 에이전트 5종을 다시 스캔했습니다."))
      .catch((e) => showToast(`에이전트 스캔 오류: ${e.message}`));
  });
  $("sel-acp-adapter")?.addEventListener("change", (e) => {
    state.selectedAdapterKind = e.target.value;
    renderSelectedAgentPanel();
  });
  $("sel-acp-price-mode")?.addEventListener("change", () => {
    loadAcpAdapters().catch((e) => showToast(`설정 갱신 오류: ${e.message}`));
  });
  $("btn-copy-mcp-cmd")?.addEventListener("click", () => {
    if (!isAcpConfigSynced()) {
      showToast("선택된 단가 보호 모드의 설정이 아직 준비되지 않았습니다.");
      return;
    }
    copyTextSafe($("agent-attach-cmd")?.textContent || "", "에이전트 MCP 연결 명령을 복사했습니다!");
  });
  $("btn-copy-mcp-config")?.addEventListener("click", () => {
    if (!isAcpConfigSynced()) {
      showToast("선택된 단가 보호 모드의 설정이 아직 준비되지 않았습니다.");
      return;
    }
    copyTextSafe($("agent-mcp-snippet")?.textContent || "", "archos_mcp.json 설정을 복사했습니다!");
  });
  $("btn-dl-mcp-config")?.addEventListener("click", () => {
    if (!isAcpConfigSynced()) {
      showToast("선택된 단가 보호 모드의 설정이 아직 준비되지 않았습니다.");
      return;
    }
    const txt = $("agent-mcp-snippet")?.textContent || "";
    if (!txt) return;
    downloadTextFile(txt, "application/json;charset=utf-8", "archos_mcp.json");
    showToast("archos_mcp.json 설정 파일을 저장했습니다!");
  });

  // =========================================================================
  // 6B. T3-Style Multi-Agent Live Streaming Chat Studio (POST + SSE + Cancel)
  // =========================================================================
  const CHAT_ADAPTER_LABELS = {
    ARCHOS_SANDBOX_MCP: "ArchOS 샌드박스 (로컬 MCP)",
    CODEX_CLI: "Codex CLI (GPT / Sol)",
    CLAUDE_CODE: "Claude Code",
    OLLAMA_LOCAL: "Ollama · 로컬 모델",
    OPEN_CODE: "OpenCode (ACP)",
    GEMINI_CLI: "Gemini CLI",
  };

  function updateChatBoqContext() {
    const el = $("chat-boq-context");
    if (el) {
      if (state.pendingFileReads > 0) {
        el.textContent = "내역서 확인 중… 완료되면 질문할 수 있습니다.";
      } else if (state.diffBeforeBytes && state.diffAfterBytes) {
        el.textContent = `비교 파일　${state.diffBeforeName} → ${state.diffAfterName}`;
      } else if (state.healthFileBytes && state.healthFileName) {
        el.textContent = `검산 파일　${state.healthFileName}`;
      } else {
        el.textContent = "예시 내역서　·　설계변경이나 검산에서 파일을 먼저 선택할 수 있습니다.";
      }
    }
    const sendBtn = $("btn-chat-send");
    if (sendBtn) {
      sendBtn.disabled =
        state.pendingFileReads > 0 || state.chat.sending || Boolean(state.chat.activeRunId);
    }
    syncChatPricePolicyUi();
  }

  function syncChatAdapterOptions(adapters) {
    const sel = $("sel-chat-adapter");
    if (!sel) return;
    const byKey = new Map((adapters || []).map((a) => [a.adapter, a]));
    for (const opt of Array.from(sel.options)) {
      if (opt.value === "ARCHOS_SANDBOX_MCP") {
        opt.textContent = "기본 검산 · 이 PC";
        continue;
      }
      const info = byKey.get(opt.value);
      const base = CHAT_ADAPTER_LABELS[opt.value] || opt.value;
      if (info) {
        opt.textContent = info.installed_on_path ? `${base} · 설치됨` : `${base} · 미설치`;
      }
    }
  }

  function abortChatStreamViewer() {
    state.chat.streamGen += 1;
    if (state.chat.streamController) {
      try {
        state.chat.streamController.abort();
      } catch (_) {}
      state.chat.streamController = null;
    }
  }

  function ensureRunCache(runId, meta) {
    let entry = state.chat.runCache.get(runId);
    if (!entry) {
      entry = {
        runId,
        lastSeq: 0,
        adapterName: meta?.adapterName || "에이전트",
        priceMode: meta?.priceMode || "STRICT",
        status: "RUNNING",
        assistantText: "",
        thinkingText: "",
        tools: [],
        stderrLines: [],
        audit: null,
        errorMsg: "",
        elapsedMs: 0,
        pid: null,
      };
      state.chat.runCache.set(runId, entry);
    }
    return entry;
  }

  function setChatRunStatus(status, detail) {
    const pill = $("chat-run-status-pill");
    const strip = $("chat-audit-strip");
    const stopBtn = $("btn-chat-stop");
    const sendBtn = $("btn-chat-send");
    if (pill) {
      const map = {
        IDLE: ["badge badge-neutral", "대기 중"],
        RUNNING: ["badge badge-info", "실시간 스트리밍 중…"],
        COMPLETED: ["badge badge-ok", "실행 완료"],
        CANCELLED: ["badge badge-warn", "사용자 중단됨"],
        FAILED: ["badge badge-err", "실행 오류"],
      };
      const [cls, label] = map[status] || map.IDLE;
      pill.className = cls;
      pill.textContent = label;
    }
    if (strip && typeof detail === "string") {
      strip.textContent = detail;
    }
    const isRunning = status === "RUNNING";
    if (stopBtn) stopBtn.classList.toggle("hidden", !isRunning || !state.chat.activeRunId);
    if (sendBtn) sendBtn.disabled = state.pendingFileReads > 0 || state.chat.sending || isRunning;
  }

  function renderChatThreads() {
    const listEl = $("chat-thread-list");
    if (!listEl) return;
    listEl.textContent = "";
    const threads = state.chat.threads || [];
    if (!threads.length) {
      const empty = document.createElement("div");
      empty.className = "chat-thread-empty";
      empty.textContent = "질문을 보내면 대화가 표시됩니다.";
      listEl.appendChild(empty);
      return;
    }
    for (const th of threads) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "chat-thread-item" + (th.thread_id === state.chat.activeThreadId ? " active" : "");
      btn.dataset.threadId = th.thread_id;

      const title = document.createElement("div");
      title.className = "chat-thread-title";
      title.textContent = th.title || "새 대화";

      const meta = document.createElement("div");
      meta.className = "chat-thread-meta";
      const left = document.createElement("span");
      left.textContent = `${CHAT_ADAPTER_LABELS[th.adapter] || th.adapter_name || th.adapter}`;
      const right = document.createElement("span");
      if (th.active_run_id) {
        const dot = document.createElement("span");
        dot.className = "chat-live-dot";
        right.appendChild(dot);
        right.appendChild(document.createTextNode(" 실행중"));
      } else {
        right.textContent = `${(th.turns || []).length}턴 · ${th.price_mode || "STRICT"}`;
      }
      meta.appendChild(left);
      meta.appendChild(right);

      btn.appendChild(title);
      btn.appendChild(meta);
      btn.addEventListener("click", () => selectChatThread(th.thread_id));
      listEl.appendChild(btn);
    }
  }

  function buildAuditFooterEl(audit, elapsedMs) {
    const foot = document.createElement("div");
    foot.className = "chat-audit-footer";
    const mk = (cls, txt) => {
      const b = document.createElement("span");
      b.className = `badge ${cls}`;
      b.textContent = txt;
      return b;
    };
    foot.appendChild(
      mk(
        audit.audit_chain_valid ? "badge-ok" : "badge-err",
        `감사 체인 ${audit.audit_entry_count}건 (${audit.audit_chain_valid ? "정상" : "오류"})`
      )
    );
    if (audit.price_leak_checked) {
      foot.appendChild(
        mk(
          audit.strict_price_leak_count === 0 ? "badge-ok" : "badge-err",
          `단가 유출 ${audit.strict_price_leak_count}건`
        )
      );
    }
    if (audit.staged_proposals > 0) {
      foot.appendChild(mk("badge-warn", `컴파일러 게이트 승인 대기 ${audit.staged_proposals}건`));
    }
    foot.appendChild(
      mk(audit.scratch_cleaned ? "badge-neutral" : "badge-warn", audit.scratch_cleaned ? "임시폴더 정리 완료" : "임시폴더 잔류")
    );
    if (elapsedMs > 0) {
      foot.appendChild(mk("badge-neutral", `${elapsedMs}ms`));
    }
    return foot;
  }

  function buildToolTimelineEl(tools) {
    const wrap = document.createElement("div");
    wrap.className = "chat-tool-timeline";
    for (const t of tools) {
      const row = document.createElement("div");
      row.className = "chat-tool-chip mono";
      const left = document.createElement("span");
      left.textContent = `${t.kind === "call" ? "▶ MCP 호출" : t.isError ? "✕ MCP 거부" : "✓ MCP 응답"} · ${t.toolName}: ${t.summary}`;
      const badge = document.createElement("span");
      badge.className = `badge ${t.kind === "call" ? "badge-info" : t.isError ? "badge-err" : "badge-ok"}`;
      badge.textContent = t.kind === "call" ? "CALL" : t.isError ? "BLOCK" : "PASS";
      row.appendChild(left);
      row.appendChild(badge);
      wrap.appendChild(row);
    }
    return wrap;
  }

  function renderChatMessages() {
    const box = $("chat-messages");
    if (!box) return;
    const wasNearBottom = box.scrollHeight - box.scrollTop - box.clientHeight < 64;
    box.textContent = "";

    const thread = (state.chat.threads || []).find((t) => t.thread_id === state.chat.activeThreadId);
    const liveRunId = thread?.active_run_id || state.chat.activeRunId || state.chat.threadLastRun.get(state.chat.activeThreadId || "");
    const liveCache = liveRunId ? state.chat.runCache.get(liveRunId) : null;

    if (!thread && !liveCache) {
      const welcome = document.createElement("div");
      welcome.className = "chat-welcome";
      const strong = document.createElement("strong");
      strong.textContent = "어떤 항목을 확인할까요?";
      const p = document.createElement("p");
      p.className = "muted";
      p.textContent =
        "아래 질문을 고르거나 직접 입력하세요. 기본 검산은 이 PC에서 실행됩니다. 외부 AI를 사용하면 전송 전 확인합니다.";
      welcome.appendChild(strong);
      welcome.appendChild(p);
      box.appendChild(welcome);
      setChatRunStatus("IDLE", `질문을 입력하세요`);
      return;
    }

    const turns = thread?.turns ? [...thread.turns] : [];
    // If liveCache is RUNNING, avoid duplicating assistant turn; if COMPLETED and already persisted in turns, attach tool/audit footer to last assistant turn
    const lastTurnIdx = turns.length - 1;
    for (let i = 0; i < turns.length; i += 1) {
      const turn = turns[i];
      const msg = document.createElement("div");
      msg.className = `chat-msg ${turn.role === "user" ? "chat-msg-user" : "chat-msg-assistant"}`;

      const head = document.createElement("div");
      head.className = "chat-msg-head";
      const who = document.createElement("strong");
      // COS UI-02: render each turn's OWN saved adapter/price_mode/model metadata!
      const turnAdapterLabel =
        CHAT_ADAPTER_LABELS[turn.adapter] ||
        turn.adapter_name ||
        CHAT_ADAPTER_LABELS[thread?.adapter] ||
        thread?.adapter_name ||
        "에이전트";
      const turnPriceMode = turn.price_mode || thread?.price_mode || "STRICT";
      const turnModelSuffix = turn.model ? ` (${turn.model})` : "";
      who.textContent =
        turn.role === "user"
          ? `나 · ${turnPriceMode}`
          : `${turnAdapterLabel}${turnModelSuffix} · ${turnPriceMode}`;
      head.appendChild(who);
      msg.appendChild(head);

      const turnRunCache = turn.run_id ? state.chat.runCache.get(turn.run_id) : null;
      const attachCache =
        turnRunCache ||
        (turn.role === "assistant" && i === lastTurnIdx && liveCache && liveCache.status === "COMPLETED"
          ? liveCache
          : null);
      if (turn.role === "assistant" && attachCache?.thinkingText) {
        const thBox = document.createElement("div");
        thBox.className = "chat-thinking-box mono";
        thBox.textContent = attachCache.thinkingText;
        msg.appendChild(thBox);
      }
      if (turn.role === "assistant" && attachCache?.tools?.length) {
        msg.appendChild(buildToolTimelineEl(attachCache.tools));
      }

      const body = document.createElement("div");
      body.className = "chat-msg-body";
      body.textContent = turn.text;
      msg.appendChild(body);

      if (turn.role === "assistant" && attachCache?.audit) {
        msg.appendChild(buildAuditFooterEl(attachCache.audit, attachCache.elapsedMs));
      }
      box.appendChild(msg);
    }

    // Show active / failed / cancelled run bubble when not yet persisted as an assistant turn
    const showLiveBubble =
      liveCache &&
      (liveCache.status === "RUNNING" ||
        liveCache.status === "FAILED" ||
        liveCache.status === "CANCELLED" ||
        (liveCache.status === "COMPLETED" && (turns.length === 0 || turns[lastTurnIdx]?.role !== "assistant")));

    if (showLiveBubble) {
      const msg = document.createElement("div");
      msg.className =
        "chat-msg chat-msg-assistant" + (liveCache.status === "FAILED" ? " chat-msg-error" : "");
      const head = document.createElement("div");
      head.className = "chat-msg-head";
      const who = document.createElement("strong");
      who.textContent = `${liveCache.adapterName} · ${liveCache.priceMode}${liveCache.pid ? ` · PID ${liveCache.pid}` : ""}`;
      const stBadge = document.createElement("span");
      stBadge.className = `badge ${
        liveCache.status === "RUNNING"
          ? "badge-info"
          : liveCache.status === "COMPLETED"
            ? "badge-ok"
            : liveCache.status === "CANCELLED"
              ? "badge-warn"
              : "badge-err"
      }`;
      stBadge.textContent =
        liveCache.status === "RUNNING"
          ? "스트리밍 중…"
          : liveCache.status === "COMPLETED"
            ? "완료"
            : liveCache.status === "CANCELLED"
              ? "중단됨"
              : "오류";
      head.appendChild(who);
      head.appendChild(stBadge);
      msg.appendChild(head);

      if (liveCache.thinkingText) {
        const thBox = document.createElement("div");
        thBox.className = "chat-thinking-box mono";
        thBox.textContent = liveCache.thinkingText;
        msg.appendChild(thBox);
      }
      if (liveCache.tools.length) {
        msg.appendChild(buildToolTimelineEl(liveCache.tools));
      }
      // COS UI-01: render partial assistant text AND terminal error/cancel banner in SEPARATE nodes!
      if (liveCache.assistantText || liveCache.status === "RUNNING") {
        const body = document.createElement("div");
        body.className = "chat-msg-body";
        body.textContent = liveCache.assistantText || "응답을 기다리는 중…";
        msg.appendChild(body);
      }
      if (liveCache.errorMsg) {
        const errBox = document.createElement("div");
        errBox.className = "finding " + (liveCache.status === "CANCELLED" ? "WARNING" : "ERROR");
        errBox.textContent = liveCache.errorMsg;
        msg.appendChild(errBox);
      }

      if (liveCache.stderrLines.length) {
        const det = document.createElement("details");
        det.className = "raw-drawer";
        const sum = document.createElement("summary");
        sum.textContent = `CLI 표준오류 로그 (${liveCache.stderrLines.length}줄)`;
        const pre = document.createElement("pre");
        pre.className = "code-scroll";
        pre.textContent = liveCache.stderrLines.join("\n");
        det.appendChild(sum);
        det.appendChild(pre);
        msg.appendChild(det);
      }
      if (liveCache.audit) {
        msg.appendChild(buildAuditFooterEl(liveCache.audit, liveCache.elapsedMs));
      }
      box.appendChild(msg);
    }

    if (liveCache) {
      const auditLabel = liveCache.audit?.audit_status || (liveCache.audit?.audit_chain_valid ? "VERIFIED" : "CHECK");
      const stripText = liveCache.audit
        ? `감사 ${liveCache.audit.audit_entry_count}건(${auditLabel}) · 임시폴더 ${liveCache.audit.scratch_cleaned ? "정리됨" : "확인필요"}`
        : liveCache.status === "RUNNING"
          ? `PID ${liveCache.pid || "-"} · 실시간 SSE 수신 중 (seq ${liveCache.lastSeq})`
          : `상태: ${liveCache.status}`;
      setChatRunStatus(liveCache.status, stripText);
    } else {
      setChatRunStatus("IDLE", `스레드 ${thread?.thread_id || ""} · 턴 ${turns.length}개`);
    }

    if (wasNearBottom) {
      box.scrollTop = box.scrollHeight;
    }
  }

  function syncChatPricePolicyUi() {
    const selAdapter = $("sel-chat-adapter");
    const selPrice = $("sel-chat-price-mode");
    const gateChk = $("chk-chat-gate-demo");
    if (!selAdapter || !selPrice) return;
    const isCloud = ["CLAUDE_CODE", "CODEX_CLI", "OPEN_CODE", "GEMINI_CLI"].includes(selAdapter.value);
    $("btn-chat-send").textContent=isCloud?"전송 전 확인":"검토 요청";
    document.querySelector(".trust-pill").lastChild.textContent=isCloud&&$("panel-acp").classList.contains("active")?"외부 AI 선택":"로컬 처리";
    const offOpt = Array.from(selPrice.options).find((o) => o.value === "OFF");
    if (offOpt) {
      offOpt.disabled = isCloud;
      offOpt.textContent = isCloud ? "단가 OFF (로컬 전용 — 외부 CLI 차단)" : "단가 OFF (로컬 전용)";
    }
    if (isCloud && selPrice.value === "OFF") {
      selPrice.value = "STRICT";
      showToast("외부 클라우드 CLI는 단가 OFF 모드를 허용하지 않아 STRICT로 전환했습니다.");
    }
    if (gateChk) {
      const hasRealBoq = Boolean(state.healthFileBytes || (state.diffBeforeBytes && state.diffAfterBytes));
      const allowGate = selAdapter.value === "ARCHOS_SANDBOX_MCP" && !hasRealBoq;
      gateChk.disabled = !allowGate;
      if (!allowGate) gateChk.checked = false;
    }
  }

  function updateChatBackgroundPoller() {
    if (state.chat.activeRunCount > 0 && !state.chat.pollTimer) {
      state.chat.pollTimer = setInterval(() => {
        refreshChatThreads().catch(() => {});
      }, 4000);
    } else if (state.chat.activeRunCount === 0 && state.chat.pollTimer) {
      clearInterval(state.chat.pollTimer);
      state.chat.pollTimer = null;
    }
  }

  async function refreshChatThreads() {
    const snap = await apiJson("/api/v1/agent/runs/list", {});
    state.chat.threads = Array.isArray(snap.threads) ? snap.threads : [];
    state.chat.runs = Array.isArray(snap.runs) ? snap.runs : [];
    state.chat.activeRunCount = snap.active_run_count || 0;
    state.chat.maxConcurrentRuns = snap.max_concurrent_runs || 2;

    // COS RES-01: prune evicted runCache & threadLastRun entries bounded to server snapshot!
    const validRunIds = new Set(state.chat.runs.map((r) => r.run_id));
    const validThreadIds = new Set(state.chat.threads.map((t) => t.thread_id));
    for (const rid of Array.from(state.chat.runCache.keys())) {
      if (!validRunIds.has(rid)) state.chat.runCache.delete(rid);
    }
    for (const [tid, rid] of Array.from(state.chat.threadLastRun.entries())) {
      if (!validThreadIds.has(tid) || !validRunIds.has(rid)) {
        state.chat.threadLastRun.delete(tid);
      }
    }
    // Reconcile cached status with authoritative server run state (COS VSM-07/08)
    for (const r of state.chat.runs) {
      const c = state.chat.runCache.get(r.run_id);
      if (c && r.state && r.state !== "RUNNING" && r.state !== "QUEUED" && c.status === "RUNNING") {
        c.status = r.state;
        c.elapsedMs = r.elapsed_ms || c.elapsedMs;
      }
    }

    if (
      state.chat.activeThreadId &&
      !validThreadIds.has(state.chat.activeThreadId)
    ) {
      state.chat.activeThreadId = null;
      state.chat.activeRunId = null;
    } else if (state.chat.activeThreadId) {
      const cur = state.chat.threads.find((t) => t.thread_id === state.chat.activeThreadId);
      if (cur && !cur.active_run_id && state.chat.activeRunId && !state.chat.streamController) {
        state.chat.activeRunId = null;
      }
    }
    updateChatBackgroundPoller();
    renderChatThreads();
    renderChatMessages();
  }

  async function selectChatThread(threadId) {
    state.chat.selectionGen += 1;
    const mySelGen = state.chat.selectionGen;
    abortChatStreamViewer();
    state.chat.activeThreadId = threadId;
    state.chat.activeRunId = null;
    renderChatThreads();
    // COS VSM-08: fetch latest server snapshot on thread switch so background completions reflect immediately!
    await refreshChatThreads().catch(() => {});
    if (mySelGen !== state.chat.selectionGen) return;

    const thread = (state.chat.threads || []).find((t) => t.thread_id === threadId);
    state.chat.activeRunId = thread?.active_run_id || null;
    if (thread) {
      const selA = $("sel-chat-adapter");
      const selP = $("sel-chat-price-mode");
      const inpM = $("input-chat-model");
      if (selA && thread.adapter) selA.value = thread.adapter;
      if (selP && thread.price_mode) selP.value = thread.price_mode;
      if (inpM) inpM.value = thread.model || "";
      syncChatPricePolicyUi();
    }
    renderChatThreads();
    renderChatMessages();
    if (thread?.active_run_id) {
      attachRunStream(thread.active_run_id, thread.thread_id, {
        adapterName: thread.adapter_name,
        priceMode: thread.price_mode,
      }).catch(() => {});
    }
  }

  function applyStreamEvent(cache, seq, ev) {
    if (seq <= cache.lastSeq) return false;
    cache.lastSeq = seq;
    if (!ev || typeof ev !== "object") return false;
    switch (ev.kind) {
      case "run_started":
        cache.status = "RUNNING";
        cache.adapterName = ev.adapter_name || cache.adapterName;
        cache.priceMode = ev.price_mode || cache.priceMode;
        cache.pid = ev.pid ?? null;
        break;
      case "assistant_delta":
        cache.assistantText += String(ev.text || "");
        break;
      case "thinking_delta":
        cache.thinkingText += (cache.thinkingText ? "\n" : "") + String(ev.text || "");
        break;
      case "tool_call":
        cache.tools.push({
          kind: "call",
          toolName: String(ev.tool_name || "mcp_tool"),
          summary: String(ev.summary || ""),
          isError: false,
        });
        break;
      case "tool_result":
        cache.tools.push({
          kind: "result",
          toolName: String(ev.tool_name || "mcp_tool"),
          summary: String(ev.summary || ""),
          isError: Boolean(ev.is_error),
        });
        break;
      case "stderr_line":
        if (cache.stderrLines.length < 40) {
          cache.stderrLines.push(String(ev.text || ""));
        }
        break;
      case "audit_summary":
        cache.audit = ev;
        break;
      case "run_completed":
        cache.status = "COMPLETED";
        cache.elapsedMs = ev.elapsed_ms || 0;
        if (!cache.assistantText && ev.final_text) {
          cache.assistantText = String(ev.final_text);
        }
        return true;
      case "run_cancelled":
        cache.status = "CANCELLED";
        cache.elapsedMs = ev.elapsed_ms || 0;
        cache.errorMsg = String(ev.reason || "사용자가 실행을 중단했습니다.");
        return true;
      case "run_failed":
        cache.status = "FAILED";
        cache.elapsedMs = ev.elapsed_ms || 0;
        cache.errorMsg = `[${ev.code || "ERROR"}] ${ev.message || "에이전트 실행 실패"}`;
        return true;
      default:
        break;
    }
    return false;
  }

  async function attachRunStream(runId, threadId, meta, attempt = 0) {
    abortChatStreamViewer();
    const myGen = state.chat.streamGen;
    const controller = new AbortController();
    state.chat.streamController = controller;
    state.chat.activeRunId = runId;
    state.chat.threadLastRun.set(threadId, runId);
    const cache = ensureRunCache(runId, meta);
    renderChatMessages();

    try {
      const res = await fetch("/api/v1/agent/runs/events", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-ArchOS-Session": SESSION_TOKEN,
        },
        body: JSON.stringify({ run_id: runId, after_seq: cache.lastSeq }),
        signal: controller.signal,
      });
      // COS VSM-03: recover cleanly from 410 CURSOR_EXPIRED by syncing authoritative snapshot!
      if (res.status === 410) {
        state.chat.streamController = null;
        await refreshChatThreads().catch(() => {});
        showToast("이벤트 링버퍼 구간을 지나 서버 최신 스냅샷으로 동기화했습니다.");
        return;
      }
      if (!res.ok) {
        const errData = await res.json().catch(() => ({}));
        throw new Error(errData.message || `HTTP ${res.status}`);
      }
      if (!res.body) {
        throw new Error("브라우저 스트림 리더 미지원");
      }
      const reader = res.body.getReader();
      const decoder = new TextDecoder("utf-8");
      let buf = "";
      let reachedTerminal = false;
      let cursorExpired = false;

      const drainFrames = () => {
        let splitIdx;
        while ((splitIdx = buf.indexOf("\n\n")) !== -1) {
          const frame = buf.slice(0, splitIdx);
          buf = buf.slice(splitIdx + 2);
          const evName = frame
            .split("\n")
            .find((l) => l.startsWith("event:"))
            ?.slice(6)
            .trim();
          if (evName === "cursor.expired") {
            cursorExpired = true;
            return;
          }
          const dataLines = frame
            .split("\n")
            .filter((l) => l.startsWith("data:"))
            .map((l) => l.slice(5).trimStart());
          if (!dataLines.length) continue;
          try {
            const parsed = JSON.parse(dataLines.join("\n"));
            const isTerm = applyStreamEvent(cache, Number(parsed.seq || 0), parsed.event);
            if (isTerm) reachedTerminal = true;
            if (state.chat.activeThreadId === threadId) {
              renderChatMessages();
            }
          } catch (_) {}
        }
      };

      while (true) {
        const { value, done } = await reader.read();
        if (myGen !== state.chat.streamGen) return;
        if (done) {
          buf += decoder.decode().replace(/\r\n/g, "\n");
          if (buf.trim() && !buf.endsWith("\n\n")) buf += "\n\n";
          drainFrames();
          break;
        }
        buf += decoder.decode(value, { stream: true }).replace(/\r\n/g, "\n");
        drainFrames();
        if (cursorExpired) break;
      }

      if (myGen !== state.chat.streamGen) return;
      state.chat.streamController = null;
      await refreshChatThreads().catch(() => {});
      if (myGen !== state.chat.streamGen) return;

      // COS VSM-07: if stream closed without terminal event and server still shows run active, reconnect!
      const serverRun = (state.chat.runs || []).find((r) => r.run_id === runId);
      const stillActiveOnServer =
        serverRun && (serverRun.state === "RUNNING" || serverRun.state === "QUEUED");
      if (!reachedTerminal && !cursorExpired && stillActiveOnServer && attempt < 3) {
        setTimeout(() => {
          if (state.chat.activeThreadId === threadId && state.chat.streamGen === myGen) {
            attachRunStream(runId, threadId, meta, attempt + 1).catch(() => {});
          }
        }, 600 * (attempt + 1));
        return;
      }
      if (!stillActiveOnServer) {
        if (state.chat.activeRunId === runId) state.chat.activeRunId = null;
        if (serverRun && cache.status === "RUNNING") {
          cache.status = serverRun.state;
        }
        renderChatMessages();
      }
    } catch (err) {
      if (err?.name === "AbortError" || myGen !== state.chat.streamGen) return;
      state.chat.streamController = null;
      // COS VSM-07: sync authoritative server state instead of falsely marking a live server run FAILED!
      await refreshChatThreads().catch(() => {});
      if (myGen !== state.chat.streamGen) return;
      const serverRun = (state.chat.runs || []).find((r) => r.run_id === runId);
      const stillActive =
        serverRun && (serverRun.state === "RUNNING" || serverRun.state === "QUEUED");
      if (stillActive && attempt < 3) {
        setTimeout(() => {
          if (state.chat.activeThreadId === threadId && state.chat.streamGen === myGen) {
            attachRunStream(runId, threadId, meta, attempt + 1).catch(() => {});
          }
        }, 800 * (attempt + 1));
        return;
      }
      if (!stillActive && state.chat.activeRunId === runId) {
        state.chat.activeRunId = null;
      }
      if (!stillActive && cache.status === "RUNNING") {
        cache.status = serverRun?.state || "FAILED";
        cache.errorMsg = `스트림 연결 종료: ${err.message}`;
      }
      renderChatMessages();
      showToast(`채팅 스트림 연결 상태 알림: ${err.message}`);
    }
  }

  async function sendChatPrompt() {
    if (state.pendingFileReads > 0) {
      showToast("선택한 내역서 파일을 아직 읽는 중입니다. 완료된 뒤 다시 전송해 주세요.");
      return;
    }
    if (state.chat.sending || state.chat.activeRunId) return;
    const inputEl = $("input-chat-prompt");
    const prompt = (inputEl?.value || "").trim();
    if (!prompt) {
      showToast("에이전트에게 보낼 질문을 입력해 주세요.");
      inputEl?.focus();
      return;
    }
    const adapter = $("sel-chat-adapter")?.value || "ARCHOS_SANDBOX_MCP";
    const priceMode = $("sel-chat-price-mode")?.value || "STRICT";
    const modelRaw = ($("input-chat-model")?.value || "").trim();
    if(["CLAUDE_CODE","CODEX_CLI","OPEN_CODE","GEMINI_CLI"].includes(adapter)){
      const promptText=["외부 AI에 이번 요청을 보낼까요?",CHAT_ADAPTER_LABELS[adapter],
        $("chat-boq-context").textContent,priceMode==="STRICT"?"단가 가림":"비율로 바꾼 금액 사용",
        "질문과 같은 대화의 이전 내용은 가림 없이 전달될 수 있습니다. 민감한 내용은 제거하세요.",prompt].join("\n\n");
      if(!window.confirm(promptText))return;
    }
    const hasRealBoq = Boolean(
      state.healthFileBytes || (state.diffBeforeBytes && state.diffAfterBytes)
    );
    const runCompilerGateDemo = Boolean(
      $("chk-chat-gate-demo")?.checked &&
      adapter === "ARCHOS_SANDBOX_MCP" &&
      !hasRealBoq
    );
    const payload = {
      adapter,
      price_mode: priceMode,
      prompt,
      run_compiler_gate_demo: runCompilerGateDemo,
    };
    if (modelRaw) payload.model = modelRaw;
    if (state.chat.activeThreadId) payload.thread_id = state.chat.activeThreadId;
    if (state.diffBeforeBytes && state.diffAfterBytes) {
      payload.xlsx_name = state.diffBeforeName || "before.xlsx";
      payload.xlsx_b64 = toBase64(state.diffBeforeBytes);
      payload.after_xlsx_name = state.diffAfterName || "after.xlsx";
      payload.after_xlsx_b64 = toBase64(state.diffAfterBytes);
    } else if (state.healthFileBytes && state.healthFileName) {
      payload.xlsx_name = state.healthFileName;
      payload.xlsx_b64 = toBase64(state.healthFileBytes);
    }

    // COS VSM-06 + UI-03: track selectionGen and isolate list-refresh errors from run attach!
    const startSelGen = state.chat.selectionGen;
    state.chat.sending = true;
    setChatRunStatus("RUNNING", "격리 세션 준비 중…");
    let started;
    try {
      started = await apiJson("/api/v1/agent/runs/start", payload);
    } catch (err) {
      state.chat.sending = false;
      setChatRunStatus("FAILED", `실행 시작 실패: ${err.message}`);
      showToast(`에이전트 실행 오류: ${err.message}`);
      return;
    }

    state.chat.sending = false;
    if (inputEl) inputEl.value = "";
    state.chat.threadLastRun.set(started.thread_id, started.run_id);
    ensureRunCache(started.run_id, {
      adapterName: started.adapter_name,
      priceMode: started.price_mode,
    });

    // If user switched to another thread or clicked "+ 새 스레드" while /start was in flight,
    // keep their current view intact and only refresh the sidebar list!
    if (startSelGen !== state.chat.selectionGen) {
      await refreshChatThreads().catch(() => {});
      showToast("백그라운드 스레드에서 에이전트 실행이 시작되었습니다.");
      return;
    }

    state.chat.activeThreadId = started.thread_id;
    state.chat.activeRunId = started.run_id;
    await refreshChatThreads().catch(() => {});
    if (startSelGen !== state.chat.selectionGen) return;
    await attachRunStream(started.run_id, started.thread_id, {
      adapterName: started.adapter_name,
      priceMode: started.price_mode,
    });
  }

  $("sel-chat-adapter")?.addEventListener("change", () => {
    syncChatPricePolicyUi();
  });

  $("btn-chat-send")?.addEventListener("click", () => {
    sendChatPrompt();
  });

  $("input-chat-prompt")?.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      e.preventDefault();
      sendChatPrompt();
    }
  });

  $("btn-chat-stop")?.addEventListener("click", async () => {
    const runId = state.chat.activeRunId;
    if (!runId) return;
    const stopBtn = $("btn-chat-stop");
    if (stopBtn) stopBtn.disabled = true;
    try {
      await apiJson("/api/v1/agent/runs/cancel", { run_id: runId });
      showToast("중단 신호를 전송했습니다 — 자식 프로세스 트리를 안전 종료 중입니다.");
    } catch (err) {
      showToast(`중단 요청 오류: ${err.message}`);
    } finally {
      if (stopBtn) stopBtn.disabled = false;
    }
  });

  $("btn-chat-new-thread")?.addEventListener("click", () => {
    state.chat.selectionGen += 1;
    abortChatStreamViewer();
    state.chat.activeThreadId = null;
    state.chat.activeRunId = null;
    renderChatThreads();
    renderChatMessages();
    $("input-chat-prompt")?.focus();
    showToast("새 대화를 시작합니다.");
  });

  document.querySelectorAll(".chat-quick-chip").forEach((chip) => {
    chip.addEventListener("click", () => {
      const inputEl = $("input-chat-prompt");
      if (!inputEl) return;
      inputEl.value = chip.dataset.prompt || "";
      const gateChk = $("chk-chat-gate-demo");
      if (gateChk && !gateChk.disabled) {
        gateChk.checked = chip.dataset.gateDemo === "1";
      }
      inputEl.focus();
    });
  });

  syncChatPricePolicyUi();
  updateChatBoqContext();

  // =========================================================================
  // 7. Wave 2 Reality Commit (Blueprint 3-Anchor Pin + EXIF Strip + WebCrypto E2EE)
  // =========================================================================
  function b64UrlToUint8(b64u) {
    const clean = String(b64u || "").trim().replace(/^#k=/, "");
    if (!clean || !/^[A-Za-z0-9_-]+$/.test(clean)) {
      throw new Error("INVALID_BASE64URL_CHARACTERS");
    }
    const std = clean.replace(/-/g, "+").replace(/_/g, "/");
    const pad = std.length % 4 === 0 ? "" : "=".repeat(4 - (std.length % 4));
    const bin = atob(std + pad);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }

  function clearRealityResult() {
    $("photo-status").textContent=state.realityPhotoSelected?"선택 사진 · 처리 전":"예시 사진";
    $("photo-status").className="badge badge-neutral";
    ++state.e2eeVerifyGen;
    state.lastRealityBundle = null;
    $("reality-result").classList.add("hidden");
    $("reality-photo-preview-wrap").classList.add("hidden");
    $("reality-clean-img").removeAttribute("src");
    $("reality-photo-meta").textContent = "";
    $("reality-provenance-note").textContent = "";
    $("reality-kpis").innerHTML = "";
    $("reality-e2ee-banner").className = "verify-banner";
    $("reality-e2ee-banner").textContent = "";
    $("reality-client-key-box").textContent = "";
    $("reality-envelope-pre").textContent = "";
    $("reality-decrypted-pre").textContent = "";
  }

  function updateBlueprintVisual() {
    const rev = state.realityRev;
    let u = state.realityNormU;
    let v = state.realityNormV;
    let worldMm = [Math.round(u * 18000), Math.round(v * 12000)];
    let invariantNote = "";
    const rect = $("bp-corridor-rect");
    const label = $("bp-corridor-label");
    const tag = $("bp-rev-tag");
    if (rev === "B") {
      rect.setAttribute("x", String(0.26 * 600));
      rect.setAttribute("y", String(0.20 * 380));
      label.setAttribute("x", String(0.26 * 600 + 12));
      label.setAttribute("y", String(0.20 * 380 + 21));
      tag.textContent = "A-103　/　변경 B · 기준점 이동";
      if (state.lastRealityBundle?.rev_b_remap?.remapped_pin?.norm_xy) {
        const rp = state.lastRealityBundle.rev_b_remap.remapped_pin;
        u = rp.norm_xy[0];
        v = rp.norm_xy[1];
        if (Array.isArray(rp.world_mm) && rp.world_mm.length === 2) {
          worldMm = [Math.round(rp.world_mm[0]), Math.round(rp.world_mm[1])];
        }
        invariantNote = state.lastRealityBundle.rev_b_remap.world_mm_invariant_note
          ? ` · ${state.lastRealityBundle.rev_b_remap.world_mm_invariant_note}`
          : "";
      } else {
        const relU = Math.max(0, Math.min(1, (u - 0.2) / 0.5));
        const relV = Math.max(0, Math.min(1, (v - 0.25) / 0.5));
        u = 0.26 + relU * 0.5;
        v = 0.2 + relV * 0.5;
        invariantNote = " · 물리 좌표(world_mm) 보존";
      }
    } else {
      rect.setAttribute("x", String(0.20 * 600));
      rect.setAttribute("y", String(0.25 * 380));
      label.setAttribute("x", String(0.20 * 600 + 12));
      label.setAttribute("y", String(0.25 * 380 + 21));
      tag.textContent = "A-103　/　당초 A · 18,000 × 12,000 mm";
      if (state.lastRealityBundle?.rev_a_pin?.world_mm) {
        const wm = state.lastRealityBundle.rev_a_pin.world_mm;
        worldMm = [Math.round(wm[0]), Math.round(wm[1])];
      }
    }
    const px = Math.round(u * 600);
    const py = Math.round(v * 380);
    $("bp-pin-marker").setAttribute("transform", `translate(${px}, ${py})`);
    $("reality-coord-readout").textContent =
      `${rev}안 · 3층 복도　가로 ${worldMm[0].toLocaleString("ko-KR")} mm　세로 ${worldMm[1].toLocaleString("ko-KR")} mm${invariantNote ? "　·　위치 환산" : ""}`;
  }

  $("reality-blueprint-svg").addEventListener("click", (e) => {
    const svg = $("reality-blueprint-svg");
    const box = svg.getBoundingClientRect();
    if (box.width <= 0 || box.height <= 0) return;
    ++state.realityOpGen;
    state.realityRev = "A";
    document.querySelectorAll("#reality-rev-toggle .chip").forEach((c) => {
      c.classList.toggle("active", c.dataset.rev === "A");
    });
    state.realityNormU = Math.max(0.02, Math.min(0.98, (e.clientX - box.left) / box.width));
    state.realityNormV = Math.max(0.02, Math.min(0.98, (e.clientY - box.top) / box.height));
    clearRealityResult();
    updateBlueprintVisual();
  });

  $("input-reality-memo").addEventListener("input", () => {
    ++state.realityOpGen;
    clearRealityResult();
  });

  document.querySelectorAll("#reality-rev-toggle .chip").forEach((c) => {
    c.addEventListener("click", () => {
      document.querySelectorAll("#reality-rev-toggle .chip").forEach((x) => x.classList.remove("active"));
      c.classList.add("active");
      state.realityRev = c.dataset.rev;
      updateBlueprintVisual();
    });
  });

  $("input-reality-photo").addEventListener("change", async (e) => {
    const readGen = ++state.realityReadGen;
    ++state.realityOpGen;
    clearRealityResult();
    const f = e.target.files?.[0];
    state.realityPhotoBytes = null;
    state.realityPhotoName = "";
    state.realityPhotoSelected = Boolean(f);
    $("photo-status").textContent=f?"사진 읽는 중":"예시 사진";
    $("btn-run-reality").textContent=f?"선택한 사진으로 만들기":"예시 사진으로 만들기";
    if (!f) {
      state.realityPhotoReading = false;
      $("btn-run-reality").disabled = false;
      $("reality-photo-name").textContent = "사진을 선택하면 실제 사진으로 바뀝니다.";
      return;
    }
    state.realityPhotoReading = true;
    $("btn-run-reality").disabled = true;
    $("reality-photo-name").textContent = `${f.name} (읽는 중…)`;
    try {
      const bytes = await readFileBytes(f);
      if (readGen !== state.realityReadGen) return;
      state.realityPhotoBytes = bytes;
      $("photo-status").textContent="선택 사진 · 처리 전";
      state.realityPhotoName = f.name;
      $("reality-photo-name").textContent = f.name;
    } catch (err) {
      if (readGen !== state.realityReadGen) return;
      $("photo-status").textContent="사진 읽기 실패";
      $("reality-photo-name").textContent = `읽기 실패: ${err.message}`;
      showToast(`사진 읽기 실패: ${err.message}`);
    } finally {
      if (readGen === state.realityReadGen) {
        state.realityPhotoReading = false;
        $("btn-run-reality").disabled = false;
      }
    }
  });

  async function verifyE2eeInBrowserWebCrypto(tamperKey) {
    const bundle = state.lastRealityBundle;
    if (!bundle?.sealed_share) return;
    const verifyGen = ++state.e2eeVerifyGen;
    const env = bundle.sealed_share.envelope;
    let keyStr = bundle.sealed_share.fragment_key_b64url;
    if (tamperKey) {
      const flip = keyStr[0] === "A" ? "B" : "A";
      keyStr = flip + keyStr.slice(1);
    }
    const banner = $("reality-e2ee-banner");
    let keyBytes = null;
    try {
      // COS P0 3-4: STRICT ZERO-KNOWLEDGE — NEVER transmit #k= to any server!
      if (!globalThis.crypto?.subtle) {
        throw new Error(
          "WEBCRYPTO_UNAVAILABLE: Zero-Knowledge 정책상 #k= 키는 서버로 전송하지 않습니다. 로컬호스트/HTTPS 보안 컨텍스트에서 실행하세요."
        );
      }
      if (env.format !== "archos-reality-e2ee-1" || env.algorithm !== "AES-256-GCM") {
        throw new Error("UNSUPPORTED_E2EE_FORMAT_OR_ALG");
      }
      // COS 2-5/2-6: Recompute canonical JSON AAD locally from outer pin_id/rev_id!
      const expectedAad = JSON.stringify([env.format, env.pin_id, env.rev_id]);
      if (env.aad !== expectedAad) {
        throw new Error("AAD_BINDING_MISMATCH");
      }
      keyBytes = b64UrlToUint8(keyStr);
      if (keyBytes.length !== 32) {
        throw new Error("INVALID_AES256_KEY_LENGTH");
      }
      const ivBytes = b64UrlToUint8(env.nonce_b64url);
      if (ivBytes.length !== 12) {
        throw new Error("INVALID_AESGCM_NONCE_LENGTH");
      }
      const ctBytes = b64UrlToUint8(env.ciphertext_b64url);
      const aadBytes = new TextEncoder().encode(expectedAad);
      const cryptoKey = await crypto.subtle.importKey("raw", keyBytes, { name: "AES-GCM" }, false, ["decrypt"]);
      if (verifyGen !== state.e2eeVerifyGen) return;
      const plainBuf = await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: ivBytes, additionalData: aadBytes },
        cryptoKey,
        ctBytes
      );
      if (verifyGen !== state.e2eeVerifyGen) return;
      const opened = JSON.parse(new TextDecoder().decode(plainBuf));
      // COS 2-5/2-6: Cross-verify inner payload IDs match outer authenticated envelope IDs
      if (opened?.pin?.pin_id !== env.pin_id || opened?.pin?.rev_id !== env.rev_id) {
        throw new Error("INNER_OUTER_ID_MISMATCH");
      }
      if (typeof opened?.ccase?.case_digest !== "string" || opened.ccase.case_digest.length !== 64) {
        throw new Error("DECRYPTED_CCASE_DIGEST_INVALID");
      }
      banner.className = "verify-banner ok";
      banner.textContent = `브라우저 WebCrypto AES-256-GCM 복호화·AAD·ID 교차검증 성공 (서버 키 전송 0) · PIN ${opened.pin.pin_id} · .ccase ${opened.ccase.case_digest.slice(0, 16)}…`;
      $("reality-decrypted-pre").textContent = JSON.stringify(
        {
          decrypted_in: "Browser Native window.crypto.subtle (AES-256-GCM, Zero-Server-Fallback)",
          canonical_aad_verified: expectedAad,
          inner_outer_id_verified: true,
          pin: opened.pin,
          requested_change_note: opened.requested_change_note,
          ccase_digest: opened.ccase.case_digest,
        },
        null,
        2
      );
    } catch (err) {
      if (verifyGen !== state.e2eeVerifyGen) return;
      banner.className = "verify-banner fail";
      banner.textContent = `복호화 차단 (Fail-Closed · AES-GCM 인증 태그 또는 검증 실패): ${err.message || err.name}`;
      $("reality-decrypted-pre").textContent = JSON.stringify(
        { status: "AUTH_TAG_OR_VERIFY_REJECTED", tampered_key_test: Boolean(tamperKey), reason: String(err.message || err.name) },
        null,
        2
      );
      if (tamperKey) showToast("#k= 1글자 변조 차단 확인 (AES-256-GCM Fail-Closed)");
    } finally {
      if (keyBytes) keyBytes.fill(0);
    }
  }

  async function runRealityCommit() {
    if (state.realityPhotoReading) {
      showToast("사진을 아직 읽고 있습니다. 잠시만 기다려주세요.");
      return;
    }
    if (state.realityPhotoSelected && !state.realityPhotoBytes) {
      showToast("선택한 사진을 읽지 못했습니다. 다시 선택해주세요.");
      return;
    }
    const opGen = ++state.realityOpGen;
    clearRealityResult();
    const payload = {
      use_demo: !state.realityPhotoBytes,
      photo_name: state.realityPhotoName || null,
      photo_b64: state.realityPhotoBytes ? toBase64(state.realityPhotoBytes) : null,
      norm_u: state.realityNormU,
      norm_v: state.realityNormV,
      memo: $("input-reality-memo").value.trim() || (state.realityPhotoBytes?"현장 사진 첨부":"예시 사진 · 위치 확인"),
    };
    const bundle = await apiJson("/api/v1/reality/commit", payload);
    if (opGen !== state.realityOpGen) return;
    state.lastRealityBundle = bundle;
    $("photo-status").textContent=payload.use_demo?"예시 사진 · 처리 완료":"선택 사진 · 처리 완료";
    $("photo-status").className="badge badge-ok";
    updateBlueprintVisual();

    $("reality-result").classList.remove("hidden");
    $("reality-provenance-note").textContent = bundle.sheet_provenance_notice || "";
    $("reality-photo-preview-wrap").classList.remove("hidden");
    $("reality-clean-img").src = `data:image/png;base64,${bundle.stripped_photo.clean_png_b64}`;
    $("reality-photo-meta").textContent = `${bundle.stripped_photo.evidence.name} · ${bundle.stripped_photo.width}×${bundle.stripped_photo.height} · SHA-256 ${bundle.stripped_photo.evidence.sha256.slice(0, 16)}…`;

    const sp = bundle.stripped_photo;
    const remap = bundle.rev_b_remap;
    const shareFrag = bundle.sealed_share.share_url_fragment;
    $("reality-kpis").innerHTML = `
      <div class="kpi kpi-ok"><div class="kpi-label">EXIF·GPS 물리 말소</div><div class="kpi-value">잔존 ${sp.remaining_metadata_chunks}건</div><div class="kpi-sub">원본 메타 청크: ${sp.original_had_metadata_markers ? "감지 → 0건 말소" : "없음 (무메타 재인코딩)"}</div></div>
      <div class="kpi kpi-ok"><div class="kpi-label">Rev A→B 핀 재매핑</div><div class="kpi-value" style="font-size:14px">${esc(remap.remapped_pin.remap_state)}</div><div class="kpi-sub">${esc(remap.strategy)}</div></div>
      <div class="kpi ${bundle.ccase_valid ? "kpi-ok" : "kpi-err"}"><div class="kpi-label">.ccase v1 승격</div><div class="kpi-value">${bundle.ccase_valid ? "SELF_HASH_ONLY" : "INVALID"}</div><div class="kpi-sub mono">${esc(bundle.ccase.case_digest.slice(0, 16))}…</div></div>
      <div class="kpi kpi-ok"><div class="kpi-label">로컬 봉인 #k=</div><div class="kpi-value" style="font-size:14px">AES-256-GCM</div><div class="kpi-sub">로컬 127.0.0.1 생성 256-bit (외부 릴레이 전송 0)</div></div>
    `;

    // COS P1 3-5: NEVER mix #k= key material into the relay ciphertext envelope preview!
    $("reality-client-key-box").textContent = `로컬 단독 보유 키 (외부 릴레이 전송 금지): ${shareFrag}`;
    $("reality-envelope-pre").textContent = JSON.stringify(bundle.sealed_share.envelope, null, 2);
    await verifyE2eeInBrowserWebCrypto(false);
    if (opGen !== state.realityOpGen) return;
    showToast("현장 사진 EXIF 0바이트 말소 + 3중 앵커 핀 + AES-256-GCM #k= 봉인 완료!");
  }

  $("btn-run-reality").addEventListener("click", () =>
    runRealityCommit().catch((e) => showToast(`Reality Commit 오류: ${e.message}`))
  );
  $("btn-webcrypto-open").addEventListener("click", () => verifyE2eeInBrowserWebCrypto(false));
  $("btn-webcrypto-tamper").addEventListener("click", () => verifyE2eeInBrowserWebCrypto(true));
  $("btn-copy-e2ee-key")?.addEventListener("click", () => {
    const frag = state.lastRealityBundle?.sealed_share?.share_url_fragment || "";
    if (!frag) return;
    copyTextSafe(frag, "#k= 로컬 전용 키 프래그먼트를 복사했습니다 (외부 서버 미전송).");
  });

  // =========================================================================
  // 8. Wave 1.5 Long-Tail Prescriptions, ArchPDF, Tier-2 Live Proof & SVG Ingest
  // =========================================================================
  let lastArchPdfB64 = null;
  let lastArchPdfName = "";

  function setActiveRuleTile(btnId) {
    document.querySelectorAll(".rule-tile").forEach((t) => {
      t.classList.toggle("active", t.id === btnId);
    });
  }

  function renderKpiCards(containerId, cards) {
    const el = $(containerId);
    if (!el) return;
    el.innerHTML = (cards || [])
      .map(
        (c) => `
        <div class="kpi ${esc(c.cls || "")}">
          <div class="kpi-label">${esc(c.label)}</div>
          <div class="kpi-value"${c.small ? ' style="font-size:14px"' : ""}>${c.rawHtml ? c.value : esc(c.value)}</div>
          ${c.sub ? `<div class="kpi-sub">${esc(c.sub)}</div>` : ""}
        </div>`
      )
      .join("");
  }

  function renderFindingsHtml(findings) {
    if (!Array.isArray(findings) || !findings.length) {
      return `<div class="finding INFO"><div><span class="finding-code">CLEAN</span>특이 지적 사항이 없습니다.</div></div>`;
    }
    return `<div class="finding-list">${findings
      .map((f) => {
        const sev = String(f.severity || "INFO").toUpperCase();
        const bCls = sev === "ERROR" ? "badge-err" : sev === "WARNING" || sev === "WARN" ? "badge-warn" : "badge-neutral";
        const fCls = sev === "ERROR" ? "ERROR" : sev === "WARNING" || sev === "WARN" ? "WARNING" : "INFO";
        const msg = f.message || f.detail || f.clause_excerpt || "";
        const code = f.code || f.rule_code || "INFO";
        return `
          <div class="finding ${fCls}">
            <div><span class="finding-code">${esc(code)}</span>${esc(msg)}</div>
            <span class="badge ${bCls}">${esc(sev)}</span>
          </div>`;
      })
      .join("")}</div>`;
  }

  function renderTab1Structured(btnId, summaryText, bannerCls, kpis, structuredHtml, payload) {
    setActiveRuleTile(btnId);
    $("wave15-tab1-out").classList.remove("hidden");
    const banner = $("wave15-tab1-summary");
    banner.className = `verify-banner ${bannerCls}`;
    banner.textContent = summaryText;
    renderKpiCards("wave15-tab1-kpis", kpis);
    const box = $("wave15-tab1-structured");
    if (box) box.innerHTML = structuredHtml || "";
    $("wave15-tab1-pre").textContent = JSON.stringify(payload, null, 2);
  }

  $("btn-wave15-xray").addEventListener("click", async () => {
    const opGen = ++state.wave15OpGen;
    try {
      const payload = state.healthFileBytes
        ? {
            use_demo: false,
            file_name: state.healthFileName || "upload.xlsx",
            xlsx_b64: toBase64(state.healthFileBytes),
          }
        : { use_demo: true };
      const rep = await apiJson("/api/v1/wave15/xray", payload);
      if (opGen !== state.wave15OpGen) return;
      const bCls = rep.risk_level === "CLEAN" ? "ok" : rep.risk_level === "MODERATE_REVIEW_NEEDED" ? "warn" : "fail";
      const kpis = [
        { label: "위험 등급", value: rep.risk_level, cls: bCls === "ok" ? "kpi-ok" : bCls === "warn" ? "kpi-warn" : "kpi-err", small: true, sub: `전체 시트 ${rep.total_sheets}개` },
        { label: "숨김 시트 · 행", value: `${rep.hidden_sheet_count} / ${rep.hidden_row_count}`, cls: rep.hidden_sheet_count + rep.hidden_row_count > 0 ? "kpi-warn" : "kpi-ok", sub: "숨겨진 내역 위험" },
        { label: "외부 링크 · 수식 오류", value: `${rep.external_link_count} / ${rep.formula_error_count}`, cls: rep.external_link_count + rep.formula_error_count > 0 ? "kpi-err" : "kpi-ok", sub: "깨진 참조·수식" },
        { label: "문자열 숫자 셀", value: `${rep.text_number_cell_count}건`, cls: rep.text_number_cell_count > 0 ? "kpi-warn" : "kpi-ok", sub: "SUM 누락 유발 가능" },
      ];
      renderTab1Structured(
        "btn-wave15-xray",
        `내역서 엑스레이 (${rep.risk_level}) · 시트 ${rep.total_sheets}개 · 숨김시트 ${rep.hidden_sheet_count} · 숨김행 ${rep.hidden_row_count} · 외부링크 ${rep.external_link_count} · 수식오류 ${rep.formula_error_count} · 문자열숫자 ${rep.text_number_cell_count}`,
        bCls,
        kpis,
        renderFindingsHtml(rep.findings),
        rep
      );
      showToast(`내역서 엑스레이 스캔 완료: ${rep.risk_level}`);
    } catch (err) {
      if (opGen === state.wave15OpGen) showToast(`엑스레이 오류: ${err.message}`);
    }
  });

  $("btn-wave15-seumter").addEventListener("click", async () => {
    const opGen = ++state.wave15OpGen;
    try {
      const rep = await apiJson("/api/v1/wave15/seumter-area", { use_demo: true });
      if (opGen !== state.wave15OpGen) return;
      const kpis = [
        { label: "총 면적 괴리", value: `${rep.parity_gap_m2} ㎡`, cls: rep.is_exact_parity ? "kpi-ok" : "kpi-warn", sub: rep.is_exact_parity ? "끝수 완전 일치" : "반올림 끝수 괴리 발생" },
        { label: "불일치 층 수", value: `${rep.floor_mismatch_count ?? 0}개 층`, cls: (rep.floor_mismatch_count ?? 0) > 0 ? "kpi-warn" : "kpi-ok", sub: `반올림 모드 ${rep.rounding_mode || "-"}` },
        { label: "개별 반올림 합계", value: `${rep.sum_of_rounded_m2 ?? "-"} ㎡`, sub: "실별 반올림 누적" },
        { label: "원본 합계 반올림", value: `${rep.rounded_of_sum_m2 ?? "-"} ㎡`, sub: "전체 합산 후 반올림" },
      ];
      const floors = Array.isArray(rep.floors) ? rep.floors : [];
      const tableHtml = floors.length
        ? `<div class="table-wrap"><table class="data-table"><thead><tr><th>층</th><th class="num">실별 합계(㎡)</th><th class="num">총합 반올림(㎡)</th><th class="num">괴리(㎡)</th><th>판정</th></tr></thead><tbody>${floors
            .map(
              (fl) => `
              <tr class="${fl.is_exact_parity ? "" : "row-review"}">
                <td><strong>${esc(fl.floor)}</strong></td>
                <td class="num">${esc(fl.sum_of_rounded_m2)}</td>
                <td class="num">${esc(fl.rounded_of_sum_m2)}</td>
                <td class="num">${esc(fl.parity_gap_m2)}</td>
                <td><span class="badge ${fl.is_exact_parity ? "badge-ok" : "badge-warn"}">${fl.is_exact_parity ? "일치" : "끝수 괴리"}</span></td>
              </tr>`
            )
            .join("")}</tbody></table></div>`
        : "";
      renderTab1Structured(
        "btn-wave15-seumter",
        rep.summary_notice,
        rep.is_exact_parity ? "ok" : "warn",
        kpis,
        tableHtml,
        rep
      );
      showToast(
        `세움터 0.01㎡ 끝수 패리티 검산 완료 (총괴리 ${rep.parity_gap_m2}㎡ · 불일치 층 ${rep.floor_mismatch_count ?? 0}개)`
      );
    } catch (err) {
      if (opGen === state.wave15OpGen) showToast(`세움터 검산 오류: ${err.message}`);
    }
  });

  $("btn-wave15-phased").addEventListener("click", async () => {
    const opGen = ++state.phasedOpGen;
    try {
      const rep = await apiJson("/api/v1/wave15/phased-demo", {});
      if (opGen !== state.phasedOpGen) return;
      $("wave15-phased-out").classList.remove("hidden");
      const banner = $("wave15-phased-banner");
      banner.className = `verify-banner ${rep.conserved_ok ? "ok" : "fail"}`;
      banner.textContent = `장기계속 차수 보존 (${rep.conserved_ok ? "정상 보존" : "초과·미등재 적발"}) · 총차 ${fmtKrw(rep.total_contract_amount)} · 차수합계 ${fmtKrw(rep.sum_phases_amount)} · 초과 ${rep.over_allocated_count}건 · 총차미등재 ${rep.orphan_item_count}건`;
      renderKpiCards("wave15-phased-kpis", [
        { label: "총차 계약금액", value: fmtKrw(rep.total_contract_amount), rawHtml: true },
        { label: "차수별 합계금액", value: fmtKrw(rep.sum_phases_amount), rawHtml: true, cls: rep.conserved_ok ? "kpi-ok" : "kpi-warn" },
        { label: "물량·금액 초과", value: `${rep.over_allocated_count}건`, cls: rep.over_allocated_count > 0 ? "kpi-err" : "kpi-ok" },
        { label: "총차 미등재 품목", value: `${rep.orphan_item_count}건`, cls: rep.orphan_item_count > 0 ? "kpi-err" : "kpi-ok" },
      ]);
      const pRows = Array.isArray(rep.items) ? rep.items : [];
      const box = $("wave15-phased-structured");
      if (box) {
        box.innerHTML = pRows.length
          ? `<div class="table-wrap"><table class="data-table"><thead><tr><th>품명 / 규격</th><th class="num">총차 수량</th><th class="num">차수 합계</th><th class="num">잔여/초과</th><th>상태</th></tr></thead><tbody>${pRows
              .map(
                (r) => `
                <tr class="${r.status === "CONSERVED" ? "" : "row-err"}">
                  <td><strong>${esc(r.name)}</strong><div class="muted">${esc(r.spec || "")}</div></td>
                  <td class="num">${esc(r.total_qty ?? "-")}</td>
                  <td class="num">${esc(r.sum_phase_qty ?? "-")}</td>
                  <td class="num">${esc(r.remaining_qty ?? "-")}</td>
                  <td><span class="badge ${r.status === "CONSERVED" ? "badge-ok" : "badge-err"}">${esc(r.status)}</span></td>
                </tr>`
              )
              .join("")}</tbody></table></div>`
          : "";
      }
      $("wave15-phased-pre").textContent = JSON.stringify(rep, null, 2);
      showToast("장기계속 차수별(1차·2차·총차) 물량 보존 대조 완료!");
    } catch (err) {
      if (opGen === state.phasedOpGen) showToast(`차수 보존 대조 오류: ${err.message}`);
    }
  });

  $("btn-archpdf-demo").addEventListener("click", async () => {
    const opGen = ++state.archpdfOpGen;
    lastArchPdfB64 = null;
    lastArchPdfName = "";
    $("btn-download-archpdf").classList.add("hidden");
    try {
      const res = await apiJson("/api/v1/pdf/archpdf-demo", {});
      if (opGen !== state.archpdfOpGen) return;
      const proof = res.extracted_proof;
      const proofValid = proof?.valid === true;
      const banner = $("archpdf-banner");
      banner.classList.remove("hidden");
      if (proofValid && res.archpdf_b64) {
        lastArchPdfB64 = res.archpdf_b64;
        lastArchPdfName = res.pdf_file_name || "ArchPDF_proof.pdf";
        $("btn-download-archpdf").classList.remove("hidden");
        banner.className = "verify-banner ok";
        banner.textContent = `ArchPDF 무손실 .ccase 임베딩·역추출 검증 완료 (${proof.attachment_name} · ${proof.authenticity_level} · ${proof.binding_scope || "SELF_HASH_ONLY"} · SHA-256 ${(proof.recorded_digest || "").slice(0, 16)}… · 오차 0.00%)`;
        showToast("ArchPDF (.ccase ISO /EmbeddedFiles 첨부) 생성·검증 완료!");
      } else {
        banner.className = "verify-banner fail";
        banner.textContent = `ArchPDF 검증 실패 (다운로드 차단): ${(proof?.errors || ["proof invalid"]).join(" | ")}`;
        showToast("ArchPDF 검증 실패 — 다운로드를 차단했습니다.");
      }
    } catch (err) {
      if (opGen === state.archpdfOpGen) showToast(`ArchPDF 오류: ${err.message}`);
    }
  });

  $("btn-download-archpdf").addEventListener("click", () => {
    if (!lastArchPdfB64) return;
    downloadBase64File(lastArchPdfB64, "application/pdf", lastArchPdfName || "ArchPDF_proof.pdf");
    showToast(`ArchPDF 다운로드: ${lastArchPdfName}`);
  });

  $("btn-run-tier2-live").addEventListener("click", async () => {
    const opGen = ++state.tier2OpGen;
    try {
      const res = await apiJson("/api/v1/acp/tier2-live-proof", {
        adapter: $("sel-acp-adapter").value,
        price_mode: $("sel-acp-price-mode").value,
      });
      if (opGen !== state.tier2OpGen) return;
      const pr = res.proof;
      $("acp-tier2-card").classList.remove("hidden");
      // COS W-06: drive badge, banner, AND toast strictly from server `all_checks_passed`!
      const ok = pr.all_checks_passed === true;
      $("acp-tier2-badge").className = `badge ${ok ? "badge-ok" : "badge-err"}`;
      $("acp-tier2-badge").textContent = ok ? `PID ${pr.child_pid} · 실프로세스 통과` : "검증 실패";
      const sum = $("acp-tier2-summary");
      sum.className = `verify-banner ${ok ? "ok" : "fail"}`;
      sum.textContent = `${pr.executable_name} (PID ${pr.child_pid}, ${pr.elapsed_ms}ms) · RPC ${pr.rpc_response_count}회 · 제안스테이징=${pr.valid_proposal_staged} · 디스크 audit.jsonl ${pr.disk_audit_entry_count}건 체인=${pr.disk_audit_chain_valid} · 단가유출 ${pr.strict_price_leak_count}건 · 스크래치삭제=${pr.scratch_cleaned_after_run}`;
      renderKpiCards("acp-tier2-kpis", [
        { label: "격리 프로세스", value: `PID ${pr.child_pid}`, cls: ok ? "kpi-ok" : "kpi-err", sub: `${pr.executable_name} · ${pr.elapsed_ms}ms` },
        { label: "단가 유출 검사", value: `${pr.strict_price_leak_count}건`, cls: pr.strict_price_leak_count === 0 ? "kpi-ok" : "kpi-err", sub: pr.price_leak_checked ? "STRICT 무유출 확인" : "SCALED/OFF 모드" },
        { label: "환각 차단 · 정상 스테이징", value: `${pr.hallucination_blocked ? "차단" : "실패"} / ${pr.valid_proposal_staged ? "통과" : "실패"}`, cls: pr.hallucination_blocked && pr.valid_proposal_staged ? "kpi-ok" : "kpi-err", small: true, sub: `RPC 응답 ${pr.rpc_response_count}회` },
        { label: "디스크 감사 체인", value: `${pr.disk_audit_entry_count}건`, cls: pr.disk_audit_chain_valid ? "kpi-ok" : "kpi-err", sub: pr.scratch_cleaned_after_run ? "임시 스크래치 삭제됨" : "스크래치 잔존" },
      ]);
      $("acp-tier2-pre").textContent = JSON.stringify(res, null, 2);
      showToast(
        ok
          ? `실프로세스(PID ${pr.child_pid}) 격리·제안 스테이징·감사 체인 검증 통과!`
          : `실프로세스 검증 실패: 상세 진단 로그를 확인하세요.`
      );
    } catch (err) {
      if (opGen === state.tier2OpGen) showToast(`실프로세스 오류: ${err.message}`);
    }
  });

  function showSanitizedSvgBlobPreview(sanitizedSvg) {
    const img = $("sidecar-svg-preview");
    if (state.lastSvgPreviewUrl) {
      URL.revokeObjectURL(state.lastSvgPreviewUrl);
      state.lastSvgPreviewUrl = null;
    }
    if (!sanitizedSvg) {
      img.classList.add("hidden");
      img.removeAttribute("src");
      return;
    }
    const blob = new Blob([sanitizedSvg], { type: "image/svg+xml" });
    const url = URL.createObjectURL(blob);
    state.lastSvgPreviewUrl = url;
    img.src = url;
    img.classList.remove("hidden");
  }

  function renderSvgStructured(parsed, cal) {
    if (!parsed) return;
    const polyMap = parsed.room_polygon_areas_norm || {};
    const openingMap = parsed.opening_tag_counts || {};
    const openingEntries = Object.entries(openingMap);
    const totalOpenings = openingEntries.reduce((acc, [, n]) => acc + Number(n || 0), 0);
    renderKpiCards("reality-svg-kpis", [
      { label: "추출된 실 (RoomBox)", value: `${parsed.rooms.length}개 실`, cls: "kpi-ok", sub: `정밀 다각형 ${Object.keys(polyMap).length}실` },
      { label: "벽체 직교 정합률", value: `${(parsed.orthogonal_line_ratio * 100).toFixed(1)}%`, cls: parsed.orthogonal_line_ratio >= 0.9 ? "kpi-ok" : "kpi-warn", sub: `벽체 선분 ${parsed.line_count}개` },
      { label: "추출 창호 기호", value: `${totalOpenings}개소`, sub: `${openingEntries.length}종 규격` },
      {
        label: "2-Point 스케일 보정",
        value: cal ? `${Math.round(cal.sheet_width_mm)}×${Math.round(cal.sheet_height_mm)}mm` : "미보정",
        small: true,
        sub: cal ? `${cal.mm_per_pixel_at_2048.toFixed(1)} mm/px (@2048)` : "실측 기준선 입력 필요",
      },
    ]);
    const openEl = $("reality-svg-openings");
    if (openEl) {
      if (openingEntries.length) {
        openEl.classList.remove("hidden");
        openEl.innerHTML = openingEntries
          .map(([tag, cnt]) => `<span class="badge badge-info mono">${esc(tag)} × ${esc(cnt)}</span>`)
          .join("");
      } else {
        openEl.classList.add("hidden");
        openEl.innerHTML = "";
      }
    }
    const roomsWrap = $("reality-svg-rooms-wrap");
    const roomsTbody = $("reality-svg-rooms-tbody");
    if (roomsWrap && roomsTbody) {
      if (parsed.rooms.length) {
        roomsWrap.classList.remove("hidden");
        roomsTbody.innerHTML = parsed.rooms
          .map((rm) => {
            const hasPoly = Object.prototype.hasOwnProperty.call(polyMap, rm.room_id);
            const uv = `[${rm.min_uv[0].toFixed(3)}, ${rm.min_uv[1].toFixed(3)}] → [${rm.max_uv[0].toFixed(3)}, ${rm.max_uv[1].toFixed(3)}]`;
            return `
              <tr>
                <td><strong>${esc(rm.room_id)}</strong></td>
                <td class="mono">${esc(uv)}</td>
                <td class="num"><span class="badge ${hasPoly ? "badge-ok" : "badge-neutral"}">${hasPoly ? "POLYGON_SHOELACE" : "BBOX"}</span></td>
              </tr>`;
          })
          .join("");
      } else {
        roomsWrap.classList.add("hidden");
        roomsTbody.innerHTML = "";
      }
    }
  }

  function clearSvgParsedView(errorBannerMsg) {
    showSanitizedSvgBlobPreview(null);
    const kpis = $("reality-svg-kpis");
    if (kpis) kpis.innerHTML = "";
    const openEl = $("reality-svg-openings");
    if (openEl) {
      openEl.classList.add("hidden");
      openEl.innerHTML = "";
    }
    $("reality-svg-rooms-wrap")?.classList.add("hidden");
    const roomsTbody = $("reality-svg-rooms-tbody");
    if (roomsTbody) roomsTbody.innerHTML = "";
    const cadWarnBanner = $("reality-cad-norm-banner");
    if (cadWarnBanner) {
      cadWarnBanner.classList.add("hidden");
      cadWarnBanner.textContent = "";
    }
    const pre = $("reality-svg-pre");
    if (pre) pre.textContent = "";
    if (errorBannerMsg) {
      $("reality-svg-ingest-card")?.classList.remove("hidden");
      const banner = $("reality-svg-banner");
      if (banner) {
        banner.className = "verify-banner fail";
        banner.textContent = errorBannerMsg;
      }
    }
  }

  async function runSvgIngest(svgText, providedOpGen) {
    const opGen = providedOpGen ?? ++state.svgIngestOpGen;
    const isDemo = svgText === null || svgText === undefined;
    if (!isDemo && String(svgText).trim().length === 0) {
      if (opGen === state.svgIngestOpGen) {
        clearSvgParsedView("업로드한 SVG 파일이 비어 있습니다 (0바이트).");
      }
      throw new Error("업로드한 SVG 파일이 비어 있습니다 (0바이트).");
    }
    const normalizeCad = Boolean($("chk-reality-normalize-cad")?.checked);
    // COS W-03 + P1-06: distinguish demo strictly via `svgText == null`, never truthiness!
    const payload = isDemo
      ? { use_demo: true, known_distance_mm: 9000, normalize_cad: normalizeCad }
      : { use_demo: false, svg_text: svgText, normalize_cad: normalizeCad };
    let res;
    try {
      res = await apiJson("/api/v1/reality/svg-ingest", payload);
    } catch (err) {
      if (opGen === state.svgIngestOpGen) {
        clearSvgParsedView(`SVG 파싱·세정 거부: ${err.message}`);
      }
      throw err;
    }
    if (opGen !== state.svgIngestOpGen) return;
    state.lastRealitySvgText = isDemo ? null : svgText;
    state.lastRealitySvgLoaded = true;
    const p = res.parsed;
    const cal = res.calibration;
    const cn = res.cad_normalize;
    $("reality-svg-ingest-card").classList.remove("hidden");
    showSanitizedSvgBlobPreview(p.sanitized_svg);
    renderSvgStructured(p, cal);
    const banner = $("reality-svg-banner");
    banner.className = "verify-banner ok";
    const calText = cal
      ? `2-Point 보정 ${Math.round(cal.sheet_width_mm)}×${Math.round(cal.sheet_height_mm)}mm (2048px 기준 ${cal.mm_per_pixel_at_2048.toFixed(1)}mm/px)`
      : "2-Point 스케일 미보정 (실측 기준선 2점 입력 필요)";
    const cadText = cn
      ? ` · CAD 정규화(변환 ${cn.flattened_transforms}·곡선 ${cn.flattened_curve_commands}·원 ${cn.flattened_circles})`
      : "";
    banner.textContent = `SVG AST Allowlist 세정·파싱 완료 · 자동 RoomBox ${p.rooms.length}실 · 직교율 ${(p.orthogonal_line_ratio * 100).toFixed(1)}%${cadText} · ${calText}`;
    const cadWarnBanner = $("reality-cad-norm-banner");
    if (cadWarnBanner) {
      if (cn && cn.curved_room_boundary_detected) {
        cadWarnBanner.className = "verify-banner warn";
        cadWarnBanner.textContent =
          "주의: 곡선 경계가 포함된 실이 다각형으로 근사되었습니다 (CURVED_BOUNDARY_APPROXIMATED) — 면적·치수 최종 확인이 필요합니다.";
      } else {
        cadWarnBanner.classList.add("hidden");
        cadWarnBanner.textContent = "";
      }
    }
    $("reality-svg-pre").textContent = JSON.stringify(
      {
        rooms: p.rooms,
        opening_tag_counts: p.opening_tag_counts,
        calibration: cal,
        cad_normalize: cn,
        sidecar_catalog: res.sidecar_catalog,
      },
      null,
      2
    );
    showToast(
      cal
        ? `SVG 도면 파싱 완료: ${p.rooms.length}개 실 앵커 및 2-Point 스케일 보정 완료`
        : `SVG 도면 파싱 완료: ${p.rooms.length}개 실 앵커 추출 (스케일 미보정)`
    );
  }

  $("btn-reality-svg-demo").addEventListener("click", () => {
    state.svgFileReadGen += 1;
    state.svgFileReading = false;
    const opGen = ++state.svgIngestOpGen;
    state.lastRealitySvgText = null;
    runSvgIngest(null, opGen).catch((e) => {
      if (opGen === state.svgIngestOpGen) showToast(`SVG 파싱 오류: ${e.message}`);
    });
  });

  $("input-reality-svg").addEventListener("change", async (e) => {
    const readGen = ++state.svgFileReadGen;
    const f = e.target.files?.[0];
    if (!f) {
      state.svgFileReading = false;
      return;
    }
    state.svgFileReading = true;
    let text;
    try {
      text = await f.text();
    } catch (err) {
      if (readGen === state.svgFileReadGen) {
        state.svgFileReading = false;
        showToast(`SVG 파일 읽기 오류: ${err.message}`);
      }
      return;
    }
    if (readGen !== state.svgFileReadGen) return;
    state.svgFileReading = false;
    state.lastRealitySvgText = text;
    state.lastRealitySvgLoaded = true;
    const opGen = ++state.svgIngestOpGen;
    try {
      await runSvgIngest(text, opGen);
    } catch (err) {
      if (opGen === state.svgIngestOpGen) {
        const hint = $("chk-reality-normalize-cad")?.checked
          ? ""
          : " (곡선·변환 포함 CAD SVG라면 '곡선·변환 CAD 정규화'를 켜고 다시 시도하세요)";
        showToast(`SVG 업로드/세정 차단: ${err.message}${hint}`);
      }
    }
  });

  $("chk-reality-normalize-cad")?.addEventListener("change", () => {
    // COS P1-03: if a newer SVG file is currently being read, let it finish with the new checkbox value.
    if (state.svgFileReading || !state.lastRealitySvgLoaded) return;
    const opGen = ++state.svgIngestOpGen;
    runSvgIngest(state.lastRealitySvgText, opGen).catch((e) => {
      if (opGen === state.svgIngestOpGen) showToast(`SVG 정규화/파싱 오류: ${e.message}`);
    });
  });

  async function probeSidecarStatus() {
    const gen = ++state.sidecarStatusGen;
    const st = await apiJson("/api/v1/reality/sidecar/status", {});
    if (gen !== state.sidecarStatusGen) return;
    $("reality-svg-ingest-card").classList.remove("hidden");
    const badge = $("sidecar-badge");
    badge.textContent = `사이드카 ${st.state}`;
    badge.className =
      st.state === "READY"
        ? "badge badge-ok"
        : st.state === "WRONG_SERVICE"
        ? "badge badge-warn"
        : "badge badge-neutral";
    const cmdBox = $("sidecar-serve-cmd");
    cmdBox.textContent = `# 로컬 127.0.0.1 Unlimited-SVG 사이드카 실행 예시 (외부 전송 0):\n${st.serve_command}`;
    cmdBox.classList.remove("hidden");
    // COS P1-04: never wipe an already-rendered SVG diagram or CAD warning banner when probing sidecar status!
    if (!state.lastRealitySvgLoaded) {
      const banner = $("reality-svg-banner");
      banner.className = st.state === "READY" ? "verify-banner ok" : "verify-banner warn";
      banner.textContent = `로컬 비전 사이드카 상태: ${st.state} · 정책: ${st.egress_policy}`;
      $("reality-svg-pre").textContent = JSON.stringify(st, null, 2);
    }
    showToast(`로컬 비전 사이드카 상태: ${st.state}`);
  }

  $("btn-sidecar-status").addEventListener("click", () => {
    probeSidecarStatus().catch((e) => showToast(`사이드카 상태 점검 오류: ${e.message}`));
  });

  $("input-reality-plan-png").addEventListener("change", async (e) => {
    // COS P1-04: share `svgIngestOpGen` across SVG & PNG sidecar results targeting the same panel!
    state.svgFileReadGen += 1;
    state.svgFileReading = false;
    const opGen = ++state.svgIngestOpGen;
    const f = e.target.files?.[0];
    if (!f) return;
    try {
      const buf = new Uint8Array(await f.arrayBuffer());
      if (opGen !== state.svgIngestOpGen) return;
      const b64 = toBase64(buf);
      const res = await apiJson("/api/v1/reality/sidecar/blueprint-to-svg", {
        file_name: f.name,
        image_b64: b64,
      });
      if (opGen !== state.svgIngestOpGen) return;
      state.lastRealitySvgLoaded = false;
      state.lastRealitySvgText = null;
      $("reality-svg-ingest-card").classList.remove("hidden");
      $("reality-cad-norm-banner")?.classList.add("hidden");
      showSanitizedSvgBlobPreview(res.parsed?.sanitized_svg);
      renderSvgStructured(res.parsed, null);
      const banner = $("reality-svg-banner");
      banner.className = "verify-banner ok";
      banner.textContent = `사이드카 추론 + Rust AST Allowlist 세정 완료 · RoomBox ${res.parsed.rooms.length}실 · ${res.inference.elapsed_ms}ms`;
      $("reality-svg-pre").textContent = JSON.stringify(res, null, 2);
      showToast(`로컬 사이드카 도면→SVG 변환 완료 (${res.parsed.rooms.length}실)`);
    } catch (err) {
      if (opGen === state.svgIngestOpGen) {
        clearSvgParsedView(`사이드카 추론 차단/오류: ${err.message}`);
        showToast(`사이드카 추론 차단/오류: ${err.message}`);
      }
    }
  });

  // Hyeja 7-Rule Long-Tail Construction Governance Engine buttons inside Tab 1
  $("btn-hyeja-safety").addEventListener("click", async () => {
    const opGen = ++state.hyejaOpGen;
    try {
      const rep = await apiJson("/api/v1/hyeja/safety-fee", {
        work_type: "BUILDING",
        material_cost_krw: "300000000",
        direct_labor_cost_krw: "200000000",
        owner_supplied_material_cost_krw: "400000000",
        health_manager_target: false,
        declared_safety_fee_krw: "15000000",
        change_order_input: null,
      });
      if (opGen !== state.hyejaOpGen) return;
      const kpis = [
        { label: "법정 최소 기준액", value: fmtKrw(rep.legal_basis_fee_krw), rawHtml: true, cls: "kpi-ok", sub: rep.cap_1_2x_triggered ? "관급 제외 1.2배 상한 적용" : "관급 포함 산출액 적용" },
        { label: "관급 제외 × 1.2 한도", value: fmtKrw(rep.without_owner_cap_1_2x_krw), rawHtml: true, sub: `관급 포함: ${rep.with_owner_supplied?.fee_krw || "-"}원` },
        { label: "신고 산안비", value: fmtKrw(rep.declared_safety_fee_krw), rawHtml: true, sub: rep.work_type_label },
        { label: "부족 / 초과 판정", value: rep.shortfall_krw ? `-${rep.shortfall_krw}원` : rep.excess_krw ? `+${rep.excess_krw}원` : "적정", cls: rep.shortfall_krw ? "kpi-err" : rep.excess_krw ? "kpi-warn" : "kpi-ok", small: true, sub: `지적 ${rep.findings.length}건` },
      ];
      renderTab1Structured(
        "btn-hyeja-safety",
        `산안비 1.2배 캡 검산 완료 · 법정 기준액 ${rep.legal_basis_fee_krw}원 · 관급미포함×1.2 한도 ${rep.without_owner_cap_1_2x_krw}원 · 지적 ${rep.findings.length}건`,
        rep.shortfall_krw ? "fail" : rep.findings.length > 0 ? "warn" : "ok",
        kpis,
        renderFindingsHtml(rep.findings),
        rep
      );
      showToast("산안비 1.2배 캡 검산 완료!");
    } catch (e) {
      if (opGen === state.hyejaOpGen) showToast(`산안비 검산 오류: ${e.message}`);
    }
  });

  $("btn-hyeja-settlement").addEventListener("click", async () => {
    const opGen = ++state.hyejaOpGen;
    try {
      const rep = await apiJson("/api/v1/hyeja/settlement", {
        lines: [
          {
            item: "HEALTH_INSURANCE",
            contract_budget_krw: "5000000",
            receipt_amount_krw: "4400000",
            receipt_includes_vat: true,
          },
          {
            item: "INDUSTRIAL_ACCIDENT_INSURANCE",
            contract_budget_krw: "3000000",
            receipt_amount_krw: "2500000",
            receipt_includes_vat: false,
          },
        ],
        unsettled_advance_deduction_krw: null,
      });
      if (opGen !== state.hyejaOpGen) return;
      const kpis = [
        { label: "최종 인정 정산액", value: fmtKrw(rep.total_recognized_amount_krw), rawHtml: true, cls: "kpi-ok" },
        { label: "발주처 환수 예정", value: fmtKrw(rep.total_refund_to_owner_krw), rawHtml: true, cls: rep.total_refund_to_owner_krw !== "0" ? "kpi-warn" : "kpi-ok" },
        { label: "비정산 비목 보호", value: fmtKrw(rep.total_protected_amount_krw), rawHtml: true, cls: "kpi-ok", sub: "산재·고용보험 보호" },
        { label: "혼입 부가세 제거", value: fmtKrw(rep.total_vat_stripped_krw), rawHtml: true, sub: "VAT 10% 분리" },
      ];
      const rowsHtml = `<div class="table-wrap"><table class="data-table"><thead><tr><th>정산 비목</th><th>분류</th><th class="num">도급내역</th><th class="num">공급가액</th><th class="num">인정액</th><th class="num">환수/보호</th></tr></thead><tbody>${(rep.lines || [])
        .map(
          (l) => `
          <tr>
            <td><strong>${esc(l.item_label || l.item)}</strong></td>
            <td><span class="badge ${l.settlement_class === "NON_SETTLEMENT_FIXED" ? "badge-decided" : "badge-info"}">${esc(l.settlement_class)}</span></td>
            <td class="num">${fmtKrw(l.contract_budget_krw)}</td>
            <td class="num">${fmtKrw(l.clean_supply_amount_krw)}</td>
            <td class="num"><strong>${fmtKrw(l.recognized_amount_krw)}</strong></td>
            <td class="num">${l.refund_to_owner_krw !== "0" ? `환수 ${fmtKrw(l.refund_to_owner_krw)}` : `보호 ${fmtKrw(l.protected_amount_krw)}`}</td>
          </tr>`
        )
        .join("")}</tbody></table></div>`;
      renderTab1Structured(
        "btn-hyeja-settlement",
        `준공 사후정산·VAT 클리너 완료 · 인정 정산액 ${rep.total_recognized_amount_krw}원 · 환수 예정 ${rep.total_refund_to_owner_krw}원 · 비정산 보호 ${rep.total_protected_amount_krw}원`,
        rep.findings.length > 0 ? "warn" : "ok",
        kpis,
        rowsHtml,
        rep
      );
      showToast("준공 사후정산·VAT 혼입 검증 완료!");
    } catch (e) {
      if (opGen === state.hyejaOpGen) showToast(`준공 정산 오류: ${e.message}`);
    }
  });

  $("btn-hyeja-defect").addEventListener("click", async () => {
    const opGen = ++state.hyejaOpGen;
    try {
      const rep = await apiJson("/api/v1/hyeja/defect-liability", {
        use_demo: !state.healthFileBytes,
        file_name: state.healthFileBytes ? state.healthFileName : null,
        xlsx_b64: state.healthFileBytes ? toBase64(state.healthFileBytes) : null,
        context: { structure_scale: "LARGE_PUBLIC_BUILDING" },
      });
      if (opGen !== state.hyejaOpGen) return;
      const kpis = [
        { label: "분류 품목 수", value: `${rep.total_item_count}건`, sub: rep.conservation_ok ? "금액 보존 100%" : "보존 확인 필요" },
        { label: "사람 확인 격리", value: `${rep.needs_human_count}건`, cls: rep.needs_human_count > 0 ? "kpi-warn" : "kpi-ok", sub: fmtKrw(rep.needs_human_amount_krw) },
        { label: "대상 총 내역액", value: fmtKrw(rep.total_boq_amount_krw), rawHtml: true },
        { label: "금액 보존 검증", value: rep.conservation_ok ? "일치" : "불일치", cls: rep.conservation_ok ? "kpi-ok" : "kpi-err" },
      ];
      const rowsHtml = `<div class="table-wrap"><table class="data-table"><thead><tr><th>품명</th><th>하자 구간</th><th class="num">보증 기간</th><th class="num">금액</th><th>분류 근거</th></tr></thead><tbody>${(rep.items || [])
        .slice(0, 20)
        .map(
          (it) => `
          <tr class="${it.tier === "NEEDS_HUMAN_CLASSIFICATION" ? "row-review" : ""}">
            <td><strong>${esc(it.name)}</strong></td>
            <td><span class="badge ${it.tier === "NEEDS_HUMAN_CLASSIFICATION" ? "badge-warn" : "badge-info"}">${esc(it.tier)}</span></td>
            <td class="num">${it.warranty_years != null ? `${esc(it.warranty_years)}년` : "확인필요"}</td>
            <td class="num">${fmtKrw(it.amount_krw)}</td>
            <td class="muted">${esc(it.matched_rule || it.reason || "-")}</td>
          </tr>`
        )
        .join("")}</tbody></table></div>`;
      renderTab1Structured(
        "btn-hyeja-defect",
        `하자담보책임기간 분류 완료 · 전체 ${rep.total_item_count}품목 · 사람확인 격리 ${rep.needs_human_count}건`,
        rep.needs_human_count > 0 ? "warn" : "ok",
        kpis,
        rowsHtml,
        rep
      );
      showToast("하자담보책임기간 자동 분류 완료!");
    } catch (e) {
      if (opGen === state.hyejaOpGen) showToast(`하자담보 분류 오류: ${e.message}`);
    }
  });

  $("btn-hyeja-unfair").addEventListener("click", async () => {
    const opGen = ++state.hyejaOpGen;
    try {
      const rep = await apiJson("/api/v1/hyeja/unfair-clauses", {
        contract_text:
          "제12조 현장 민원처리 비용은 수급사업자가 전액 부담하며, 발주처 사유로 공기연장이 발생해도 간접비 청구권을 포기한다.",
      });
      if (opGen !== state.hyejaOpGen) return;
      const kpis = [
        { label: "탐지 의심 특약", value: `${rep.finding_count}건`, cls: rep.finding_count > 0 ? "kpi-err" : "kpi-ok", sub: "하도급법 제3조의4 패턴" },
        { label: "탐지 유형 코드", value: `${(rep.codes_detected || []).length}종`, sub: (rep.codes_detected || []).join(", ") || "없음" },
        { label: "스캔 문단 수", value: `${rep.paragraph_count ?? 1}개`, sub: "로컬 정규식 스캔" },
        { label: "외부 전송", value: "0 바이트", cls: "kpi-ok", sub: "계약서 PC 내부 처리" },
      ];
      renderTab1Structured(
        "btn-hyeja-unfair",
        `2026 부당특약 스캔 완료 · 탐지 ${rep.finding_count}건 (하도급법 제3조의4 로컬 스캔)`,
        rep.finding_count > 0 ? "fail" : "ok",
        kpis,
        renderFindingsHtml(rep.findings),
        rep
      );
      showToast(`2026 부당특약 ${rep.finding_count}건 탐지!`);
    } catch (e) {
      if (opGen === state.hyejaOpGen) showToast(`부당특약 스캔 오류: ${e.message}`);
    }
  });

  $("btn-hyeja-clock").addEventListener("click", async () => {
    const opGen = ++state.hyejaOpGen;
    try {
      const rep = await apiJson("/api/v1/hyeja/contract-clock", {
        jurisdiction: "METRO_LOCAL",
        contract_date: "2026-01-01",
        as_of_date: "2026-05-01",
        adjustment_request_date: "2026-04-15",
        supplement_days: 5,
        initial_contract_amount_krw: "3000000000",
        cumulative_increase_krw: "350000000",
        bid_rate_pct: "84.50",
      });
      if (opGen !== state.hyejaOpGen) return;
      const kpis = [
        { label: "물가변동(ESC) 90일 경과일", value: rep.esc_90_days_elapsed_date, small: true, cls: rep.esc_window_open_as_of ? "kpi-ok" : "kpi-warn", sub: rep.esc_window_open_as_of ? "조정 요건 경과" : "90일 미경과" },
        { label: "사전계약심사", value: rep.pre_contract_review.required ? "필수 대상" : "비대상", cls: rep.pre_contract_review.required ? "kpi-warn" : "kpi-ok", small: true, sub: rep.pre_contract_review.threshold_rule || "" },
        { label: "86% 저가낙찰 심의", value: rep.low_bid_deliberation.required ? "필수 대상" : "비대상", cls: rep.low_bid_deliberation.required ? "kpi-warn" : "kpi-ok", small: true },
        { label: "조정 법정 기한", value: rep.adjustment_deadline_date || "-", small: true, sub: rep.adjustment_days_remaining_as_of != null ? `잔여 ${rep.adjustment_days_remaining_as_of}일` : "" },
      ];
      renderTab1Structured(
        "btn-hyeja-clock",
        `설계변경·ESC 법정 시계 판독 · ESC 90일(${rep.esc_90_days_elapsed_date}) · 계약심사 ${rep.pre_contract_review.required ? "필수" : "비대상"} · 86% 심의 ${rep.low_bid_deliberation.required ? "필수" : "비대상"}`,
        rep.pre_contract_review.required || rep.low_bid_deliberation.required ? "warn" : "ok",
        kpis,
        renderFindingsHtml(rep.findings),
        rep
      );
      showToast("설계변경·ESC 법정 시계 판독 완료!");
    } catch (e) {
      if (opGen === state.hyejaOpGen) showToast(`계약 시계 판독 오류: ${e.message}`);
    }
  });

  $("btn-hyeja-drawings").addEventListener("click", async () => {
    const opGen = ++state.hyejaOpGen;
    try {
      const rep = await apiJson("/api/v1/hyeja/drawing-register", {
        register_rows: [
          { sheet_no: "A-101", title: "1층 평면도", revision: "Rev.02", issue_date: "2026-11-15" },
          { sheet_no: "A-102", title: "2층 평면도", revision: "Rev.01", issue_date: "2026-11-15" },
          { sheet_no: "A-103", title: "3층 평면도", revision: "Rev.02", issue_date: "2026-11-15" },
        ],
        files: [
          { file_name: "A101_1F_평면도_R2.pdf" },
          { file_name: "A-102_2F_평면도_Rev00.pdf" },
          { file_name: "S-301_미등재상세_R1.pdf" },
        ],
        title_blocks: [
          { sheet_no: "A-101", title: "1층 평면도", revision: "2", issue_date: "2026-11-15" },
          { sheet_no: "A-102", title: "2층 평면도", revision: "1", issue_date: "2026-11-20" },
        ],
      });
      if (opGen !== state.hyejaOpGen) return;
      const kpis = [
        { label: "3중 일치 도면", value: `${rep.matched_clean_count} / ${rep.register_count}`, cls: rep.all_consistent ? "kpi-ok" : "kpi-warn", sub: "도면목록·파일·표제란" },
        { label: "치명 불일치 (ERROR)", value: `${rep.error_count}건`, cls: rep.error_count > 0 ? "kpi-err" : "kpi-ok" },
        { label: "주의 경고 (WARN)", value: `${rep.warn_count}건`, cls: rep.warn_count > 0 ? "kpi-warn" : "kpi-ok" },
        { label: "검사 파일 / 표제란", value: `${rep.file_count} / ${rep.title_block_count}` },
      ];
      renderTab1Structured(
        "btn-hyeja-drawings",
        `도면목록↔파일명↔표제란 3중 대조 완료 · 정상 ${rep.matched_clean_count}/${rep.register_count} · 오류 ${rep.error_count}건 · 경고 ${rep.warn_count}건`,
        rep.error_count > 0 ? "fail" : !rep.all_consistent ? "warn" : "ok",
        kpis,
        renderFindingsHtml(rep.findings),
        rep
      );
      showToast("도면목록 3중 정합성 대조 완료!");
    } catch (e) {
      if (opGen === state.hyejaOpGen) showToast(`도면목록 대조 오류: ${e.message}`);
    }
  });

  $("btn-hyeja-openings").addEventListener("click", async () => {
    const opGen = ++state.hyejaOpGen;
    try {
      const rep = await apiJson("/api/v1/hyeja/opening-reconcile", {
        drawing_opening_counts: { "WD-1": 10, "AD-1": 4, "FD-2": 3, "SD-1": 2 },
        boq_items: [
          {
            row: 2, line_key: "L2", path: ["창호공사"], name: "목재문 설치", spec: "WD-1 900x2100",
            unit: "EA", quantity: "10", material_price: null, labor_price: null, expense_price: null,
            total_unit_price: "280000", declared_total: "2800000", recomputed_total: "2800000",
            mismatch_delta: "0", price_basis: "TOTAL_UNIT_PRICE", flags: [], note: "",
          },
          {
            row: 3, line_key: "L3", path: ["창호공사"], name: "알루미늄도어", spec: "AD-1 1200x2100",
            unit: "틀", quantity: "3", material_price: null, labor_price: null, expense_price: null,
            total_unit_price: "650000", declared_total: "1950000", recomputed_total: "1950000",
            mismatch_delta: "0", price_basis: "TOTAL_UNIT_PRICE", flags: [], note: "",
          },
          {
            row: 4, line_key: "L4", path: ["창호공사"], name: "강화유리문", spec: "SD-1 1800x2100",
            unit: "조", quantity: "4", material_price: null, labor_price: null, expense_price: null,
            total_unit_price: "920000", declared_total: "3680000", recomputed_total: "3680000",
            mismatch_delta: "0", price_basis: "TOTAL_UNIT_PRICE", flags: [], note: "",
          },
          {
            row: 5, line_key: "L5", path: ["철근공사"], name: "이형철근 배근", spec: "SD400 D13",
            unit: "ton", quantity: "40", material_price: null, labor_price: null, expense_price: null,
            total_unit_price: "1100000", declared_total: "44000000", recomputed_total: "44000000",
            mismatch_delta: "0", price_basis: "TOTAL_UNIT_PRICE", flags: [], note: "",
          },
        ],
      });
      if (opGen !== state.hyejaOpGen) return;
      const kpis = [
        { label: "수량 완전 일치", value: `${rep.matched_count}종`, cls: "kpi-ok" },
        { label: "내역 부족 · 미등재", value: `${rep.shortage_count + rep.missing_in_boq_count}종`, cls: rep.shortage_count + rep.missing_in_boq_count > 0 ? "kpi-err" : "kpi-ok", sub: `부족 ${rep.shortage_count} · 미등재 ${rep.missing_in_boq_count}` },
        { label: "내역 과다 · 고아", value: `${rep.excess_count + rep.orphan_in_boq_count}종`, cls: rep.excess_count + rep.orphan_in_boq_count > 0 ? "kpi-warn" : "kpi-ok" },
        { label: "사람 확인 격리", value: `${rep.needs_human_count}종`, cls: rep.needs_human_count > 0 ? "kpi-warn" : "kpi-ok", sub: "SD400 철근 비오탐 확인" },
      ];
      const rowsHtml = `<div class="table-wrap"><table class="data-table"><thead><tr><th>창호 기호</th><th class="num">도면 수량</th><th class="num">내역서 수량</th><th class="num">차이</th><th>판정</th><th>상세</th></tr></thead><tbody>${(rep.rows || [])
        .map((r) => {
          const bCls = r.status === "MATCHED" ? "badge-ok" : r.status === "BOQ_SHORTAGE" || r.status === "MISSING_IN_BOQ" ? "badge-err" : "badge-warn";
          const rCls = r.status === "MATCHED" ? "" : r.status === "BOQ_SHORTAGE" || r.status === "MISSING_IN_BOQ" ? "row-err" : "row-review";
          return `
            <tr class="${rCls}">
              <td class="mono"><strong>${esc(r.opening_tag)}</strong></td>
              <td class="num">${esc(r.drawing_qty)}</td>
              <td class="num">${esc(r.boq_qty)}</td>
              <td class="num"><strong>${esc(r.delta_qty)}</strong></td>
              <td><span class="badge ${bCls}">${esc(r.status)}</span></td>
              <td class="muted">${esc(r.detail)}</td>
            </tr>`;
        })
        .join("")}</tbody></table></div>`;
      renderTab1Structured(
        "btn-hyeja-openings",
        `창호 기호 SVG↔BOQ 수량 대조 완료 · 일치 ${rep.matched_count} · 부족 ${rep.shortage_count} · 미등재 ${rep.missing_in_boq_count} · 과다 ${rep.excess_count} (SD400 철근 비오탐 확인)`,
        rep.shortage_count + rep.missing_in_boq_count > 0 ? "fail" : !rep.all_reconciled ? "warn" : "ok",
        kpis,
        rowsHtml,
        rep
      );
      showToast("창호 기호 SVG↔BOQ 수량 대조 완료!");
    } catch (e) {
      if (opGen === state.hyejaOpGen) showToast(`창호 수량 대조 오류: ${e.message}`);
    }
  });

  function downloadTextFile(text, mimeType, fileName) {
    const blob = new Blob([text], { type: mimeType });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = fileName;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }

  function renderEvidenceBundle(res, modeLabel) {
    state.lastEvidenceBundle = res;
    const checks = Array.isArray(res.derivation_checks) ? res.derivation_checks : [];
    const matchedCount = checks.filter((c) => c.matches).length;
    const allMatched = checks.length > 0 && matchedCount === checks.length;
    const anchorInput = $("input-evidence-anchor");
    if (anchorInput) anchorInput.value = "";

    $("evidence-out").classList.remove("hidden");
    $("btn-evidence-dl-json").classList.remove("hidden");
    $("btn-evidence-dl-html").classList.remove("hidden");
    $("btn-evidence-dl-pdf").classList.toggle("hidden", !res.archpdf_evidence?.archpdf_b64);
    $("btn-copy-evidence-digest")?.classList.remove("hidden");
    $("btn-evidence-verify").classList.remove("hidden");

    renderKpiCards("evidence-kpis", [
      { label: "봉인 증빙 리프", value: `${res.leaf_count}건`, cls: "kpi-ok", sub: modeLabel },
      { label: "독립 재연산 일치", value: `${matchedCount} / ${checks.length}`, cls: allMatched ? "kpi-ok" : "kpi-err", sub: allMatched ? "원본→도출 100% 재현" : "재연산 불일치 감지" },
      { label: "ArchPDF 무손실 임베딩", value: res.archpdf_evidence?.valid ? "검증 통과" : "미포함", cls: res.archpdf_evidence?.valid ? "kpi-ok" : "kpi-warn", small: true, sub: res.archpdf_evidence ? `${(res.archpdf_evidence.byte_size / 1024).toFixed(1)} KiB · ${res.archpdf_evidence.assurance_level}` : "" },
      { label: "번들 SHA-256 다이제스트", value: `${String(res.bundle_digest || "").slice(0, 16)}…`, small: true, sub: `Merkle ${String(res.merkle_root || "").slice(0, 12)}…` },
    ]);

    const banner = $("evidence-banner");
    banner.className = res.verification?.valid && allMatched ? "verify-banner ok" : "verify-banner fail";
    banner.textContent =
      `RFC 6962 법적 증빙 번들 봉인 완료 (${modeLabel}) · 리프 ${res.leaf_count}건 · 독립 재연산 일치 ${matchedCount}/${checks.length} · ArchPDF 임베딩 ${res.archpdf_evidence?.valid ? "통과(" + res.archpdf_evidence.assurance_level + ")" : "미확인"} · Merkle ${String(res.merkle_root).slice(0, 16)}…`;

    const derivWrap = $("evidence-derivations-wrap");
    const derivTbody = $("evidence-derivations-tbody");
    if (derivWrap && derivTbody) {
      if (checks.length) {
        derivWrap.classList.remove("hidden");
        derivTbody.innerHTML = checks
          .map(
            (c) => `
            <tr class="${c.matches ? "" : "row-err"}">
              <td class="mono"><strong>${esc(c.leaf_id)}</strong></td>
              <td class="mono">${esc(c.producer)}</td>
              <td><span class="badge ${c.matches ? "badge-ok" : "badge-err"}">${c.matches ? "일치" : "불일치"}</span></td>
              <td class="muted">${esc(c.detail)}</td>
            </tr>`
          )
          .join("");
      } else {
        derivWrap.classList.add("hidden");
      }
    }

    $("evidence-pre").textContent = JSON.stringify(
      {
        bundle_digest: res.bundle_digest,
        merkle_root: res.merkle_root,
        leaf_count: res.leaf_count,
        verification: res.verification,
        archpdf_evidence: res.archpdf_evidence
          ? {
              pdf_file_name: res.archpdf_evidence.pdf_file_name,
              byte_size: res.archpdf_evidence.byte_size,
              pdf_sha256: res.archpdf_evidence.pdf_sha256,
              valid: res.archpdf_evidence.valid,
              assurance_level: res.archpdf_evidence.assurance_level,
              binding_scope: res.archpdf_evidence.binding_scope,
            }
          : null,
        derivation_checks: checks,
      },
      null,
      2
    );
    updateDiffStepper(3);
  }

  $("input-evidence-svg")?.addEventListener("change", async (e) => {
    const readGen = ++state.evidenceSvgReadGen;
    clearEvidenceState();
    state.evidenceSvgName = "";
    state.evidenceSvgText = "";
    const statusEl = $("evidence-svg-status");
    const buildBtn = $("btn-evidence-build-real");
    const f = e.target.files?.[0];
    state.evidenceSvgSelected = Boolean(f);
    if (!f) {
      state.evidenceSvgReading = false;
      if (buildBtn) buildBtn.disabled = false;
      if (statusEl) statusEl.textContent = "첨부 도면 없음 (당초·변경 내역서만으로 발행 가능)";
      return;
    }
    state.evidenceSvgReading = true;
    if (buildBtn) buildBtn.disabled = true;
    if (statusEl) statusEl.textContent = `도면 읽는 중: ${f.name}…`;
    try {
      const txt = await f.text();
      if (readGen !== state.evidenceSvgReadGen) return;
      state.evidenceSvgName = f.name;
      state.evidenceSvgText = txt;
      if (statusEl) statusEl.textContent = `첨부 도면 준비됨: ${f.name} (${(txt.length / 1024).toFixed(1)} KiB)`;
    } catch (err) {
      if (readGen === state.evidenceSvgReadGen) {
        if (statusEl) statusEl.textContent = `도면 읽기 실패: ${err.message}`;
        showToast(`도면 SVG 읽기 오류: ${err.message}`);
      }
    } finally {
      if (readGen === state.evidenceSvgReadGen) {
        state.evidenceSvgReading = false;
        if (buildBtn) buildBtn.disabled = false;
      }
    }
  });

  $("btn-evidence-build-real")?.addEventListener("click", async () => {
    if (state.evidenceSvgReading) {
      showToast("첨부한 SVG 도면을 아직 읽고 있습니다. 잠시 후 다시 눌러주세요.");
      return;
    }
    if (state.evidenceSvgSelected && !state.evidenceSvgText) {
      showToast("선택한 SVG 도면을 읽지 못했습니다. 파일을 다시 선택하거나 선택 해제해 주세요.");
      return;
    }
    if (!state.diffBeforeBytes || !state.diffAfterBytes) {
      showToast("상단에서 당초(A안)와 변경(B안) .xlsx 파일을 먼저 선택하거나, 샘플 증빙 번들을 실행해 주세요.");
      return;
    }
    const buildGen = ++state.evidenceBuildGen;
    try {
      const project = state.lastDiff?.project || ($("input-project-id")?.value || "PRJ-LOCAL").trim() || "PRJ-LOCAL";
      const payload = {
        project,
        bundle_id: `EVID-${Date.now()}`,
        case_id: `CC-${Date.now()}`,
        title: `${project} 실제 내역서 기반 설계변경 증빙 번들`,
        actor: "local-workbench",
        before_name: state.diffBeforeName,
        before_xlsx_b64: toBase64(state.diffBeforeBytes),
        after_name: state.diffAfterName,
        after_xlsx_b64: toBase64(state.diffAfterBytes),
        plan_svgs: state.evidenceSvgText
          ? [{ file_name: state.evidenceSvgName || "plan.svg", svg_text: state.evidenceSvgText }]
          : [],
        include_archpdf: true,
      };
      const res = await apiJson("/api/v1/evidence/build", payload);
      if (buildGen !== state.evidenceBuildGen) return;
      state.evidenceVerifyGen += 1;
      renderEvidenceBundle(res, "실제 업로드 파일");
      showToast("실제 내역서 기반 RFC 6962 법적 증빙 번들 + ArchPDF 발행 완료!");
    } catch (e) {
      if (buildGen === state.evidenceBuildGen) showToast(`실제 파일 증빙 발행 오류: ${e.message}`);
    }
  });

  $("btn-evidence-demo").addEventListener("click", async () => {
    const buildGen = ++state.evidenceBuildGen;
    try {
      const project = ($("input-project-id")?.value || "PRJ-2026-DEMO").trim() || "PRJ-2026-DEMO";
      const res = await apiJson("/api/v1/evidence/demo-bundle", { project });
      if (buildGen !== state.evidenceBuildGen) return;
      state.evidenceVerifyGen += 1;
      renderEvidenceBundle(res, "합성 샘플");
      showToast("RFC 6962 법적 증빙 번들 + ArchPDF 임베딩 검증 완료!");
    } catch (e) {
      if (buildGen === state.evidenceBuildGen) showToast(`증빙 번들 오류: ${e.message}`);
    }
  });

  $("btn-copy-evidence-digest")?.addEventListener("click", () => {
    const d = state.lastEvidenceBundle?.bundle_digest || "";
    if (!d) return;
    copyTextSafe(d, "번들 SHA-256 다이제스트를 복사했습니다!");
  });

  $("btn-evidence-dl-json").addEventListener("click", () => {
    if (!state.lastEvidenceBundle?.bundle_json) return;
    downloadTextFile(state.lastEvidenceBundle.bundle_json, "application/json;charset=utf-8", "archos_change_order.evidence.json");
  });

  $("btn-evidence-dl-html").addEventListener("click", () => {
    if (!state.lastEvidenceBundle?.html) return;
    downloadTextFile(state.lastEvidenceBundle.html, "text/html;charset=utf-8", "archos_change_order_submission_a4.html");
  });

  $("btn-evidence-dl-pdf").addEventListener("click", () => {
    const ap = state.lastEvidenceBundle?.archpdf_evidence;
    if (!ap?.archpdf_b64) return;
    const bin = atob(ap.archpdf_b64);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
    const blob = new Blob([bytes], { type: "application/pdf" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = ap.pdf_file_name || "ArchPDF_Evidence.pdf";
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  });

  const evidenceAnchorInput = $("input-evidence-anchor");
  if (evidenceAnchorInput) {
    evidenceAnchorInput.addEventListener("input", () => {
      state.evidenceVerifyGen += 1;
      const banner = $("evidence-banner");
      if (banner && state.lastEvidenceBundle) {
        banner.className = "verify-banner";
        banner.textContent = "외부 앵커 입력이 변경되었습니다 — '번들 앵커 재검증'을 눌러 다시 검증하세요.";
      }
    });
  }

  $("btn-evidence-verify").addEventListener("click", async () => {
    const cur = state.lastEvidenceBundle;
    if (!cur?.bundle_json) return;
    const targetDigest = cur.bundle_digest;
    const verifyGen = ++state.evidenceVerifyGen;
    const anchorInput = $("input-evidence-anchor");
    const expectedDigest = anchorInput ? anchorInput.value.trim() : "";
    const banner = $("evidence-banner");
    banner.className = "verify-banner";
    banner.textContent = "증빙 번들 재검증 실행 중...";
    try {
      const payload = { bundle_json: cur.bundle_json };
      if (expectedDigest) {
        payload.expected_bundle_digest = expectedDigest;
      }
      const rep = await apiJson("/api/v1/evidence/verify", payload);
      const currentDigest = anchorInput ? anchorInput.value.trim() : "";
      if (
        verifyGen !== state.evidenceVerifyGen ||
        state.lastEvidenceBundle?.bundle_digest !== targetDigest ||
        currentDigest !== expectedDigest
      ) {
        return;
      }
      banner.className = rep.valid ? "verify-banner ok" : "verify-banner fail";
      if (!rep.valid) {
        banner.textContent = `증빙 번들 재검증 실패 (${rep.assurance_level || "FAILED"}): ${(rep.errors || []).join(", ")}`;
      } else if (rep.assurance_level === "ANCHOR_MATCHED") {
        banner.textContent = "외부 앵커 대조 검증 통과 (ANCHOR_MATCHED) · 입력한 기준 다이제스트·머클 루트 완전 일치";
      } else {
        banner.textContent = "자체 해시 무결성 통과 (SELF_HASH_ONLY) · 외부 앵커 미입력 — 별도 보관한 기준 SHA-256 입력 시 앵커 대조 완료";
      }
      showToast(
        rep.valid
          ? (rep.assurance_level === "ANCHOR_MATCHED"
            ? "RFC 6962 외부 앵커 대조 통과!"
            : "RFC 6962 자체 무결성 통과 (SELF_HASH_ONLY)")
          : "증빙 번들 검증 실패"
      );
    } catch (e) {
      if (
        verifyGen === state.evidenceVerifyGen &&
        state.lastEvidenceBundle?.bundle_digest === targetDigest
      ) {
        banner.className = "verify-banner fail";
        banner.textContent = `증빙 재검증 실패 (미검증): ${e.message}`;
        showToast(`증빙 재검증 오류: ${e.message}`);
      }
    }
  });

  // Global 1-click full demo button (COS P2-04: single-flight guard + bounded concurrency <= 1 semaphore slot)
  $("btn-load-demo").addEventListener("click", async () => {
    if(state.healthFileBytes||state.diffBeforeBytes||state.diffAfterBytes||state.realityPhotoSelected||state.pdfInputBytes||state.x2pInputBytes){
      showToast("현재 작업은 유지했습니다. 다른 창에서 전체 샘플을 열거나 메뉴별 샘플을 선택하세요.");
      return;
    }
    if (state.demoRunning) {
      showToast("전체 샘플 체험이 이미 실행 중입니다.");
      return;
    }
    const demoBtn = $("btn-load-demo");
    state.demoRunning = true;
    if (demoBtn) demoBtn.disabled = true;
    try {
      await Promise.all([runHealthDemo(), runDiffDemo(), runQuotesDemo()]);
      await runFirewall();
      await runPdfRoundtripDemo();
      await runAcpSimulation();
      await runRealityCommit();
      await loadAcpAdapters();
      showToast("모든 메뉴에 예시를 불러왔습니다.");
    } catch (err) {
      showToast(`데모 실행 오류: ${err.message}`);
    } finally {
      state.demoRunning = false;
      if (demoBtn) demoBtn.disabled = false;
    }
  });

  window.reviewDesk.init({ showToast, clearDiffState:()=>{
    clearDiffState();
    state.beforeReadGen++;state.afterReadGen++;
    state.diffBeforeBytes=null;state.diffAfterBytes=null;state.diffBeforeName="";state.diffAfterName="";
    for(const slot of ["before","after"]){$("input-diff-"+slot).value="";$(slot+"-file-name").textContent="파일을 선택하세요";}
    updateChatBoqContext();
  }});
  document.querySelector('[data-tab="diff"]').click();
  // Auto-discover installed local AI agent CLIs quietly on page startup (read-only PATH check, 0 auth reads).
  loadAcpAdapters().catch(() => {});
})();
