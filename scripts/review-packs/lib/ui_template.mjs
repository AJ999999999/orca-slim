import {
  arr,
  chip,
  escapeHtml,
  num,
  oneOf,
  renderChecks,
  renderDocument,
  renderHeader,
  renderVerdictBar,
  safeImageSrc,
  str,
  svgDataUri,
} from './common.mjs';

const UI_CSS = `
.stage-wrap{position:relative;border:1px solid var(--border);border-radius:var(--radius);overflow:hidden;background:var(--secondary);user-select:none}
.stage{position:relative;width:100%;margin:0 auto;aspect-ratio:16/10;max-height:560px;background:var(--background);overflow:hidden}
.stage.mobile{max-width:390px;aspect-ratio:390/844;max-height:680px}
.stage img{display:block;width:100%;height:100%;object-fit:contain;pointer-events:none}
.layer-after,.layer-before,.layer-heat{position:absolute;inset:0}
.layer-before{clip-path:inset(0 calc(100% - var(--split,50%)) 0 0)}
.slider-handle{position:absolute;top:0;bottom:0;left:var(--split,50%);width:2px;background:var(--callout-note);cursor:ew-resize;z-index:5}
.slider-knob{position:absolute;top:50%;left:50%;transform:translate(-50%,-50%);width:26px;height:26px;border-radius:999px;background:var(--primary);color:var(--primary-foreground);display:flex;align-items:center;justify-content:center;font-size:11px;box-shadow:var(--shadow-md);border:1px solid var(--border-strong)}
.sbs{display:grid;grid-template-columns:1fr 1fr;gap:8px;padding:8px}
.sbs figure{margin:0;border:1px solid var(--border);border-radius:var(--radius-sm);overflow:hidden;background:var(--background)}
.sbs figcaption{padding:4px 8px;font-size:var(--text-xs);color:var(--muted-foreground);border-bottom:1px solid var(--border)}
.sbs img{display:block;width:100%;height:auto}
.overlay-box{position:absolute;inset:0;z-index:4;pointer-events:none}
.hotspot,.pin-box,.draft-box{position:absolute;pointer-events:auto;border-radius:3px}
.hotspot{border:2px solid var(--status-warning);background:color-mix(in srgb,var(--status-warning) 16%,transparent);cursor:pointer}
.hotspot.sev-high{border-color:var(--destructive);background:color-mix(in srgb,var(--destructive) 16%,transparent)}
.hotspot.active{outline:2px solid var(--foreground)}
.hotspot-tag{position:absolute;top:-18px;left:0;font-size:10px;padding:0 5px;border-radius:3px;background:var(--primary);color:var(--primary-foreground);white-space:nowrap}
.pin-box{border:2px solid var(--callout-note);background:color-mix(in srgb,var(--callout-note) 16%,transparent)}
.pin-num{position:absolute;top:-18px;left:0;font-size:10px;padding:0 5px;border-radius:999px;background:var(--callout-note);color:#fff;font-weight:600}
.draft-box{border:2px dashed var(--callout-important);background:color-mix(in srgb,var(--callout-important) 14%,transparent)}
.stage.pin-mode{cursor:crosshair}
.pin-item,.hs-item{border:1px solid var(--border);border-radius:var(--radius-sm);padding:8px;display:flex;flex-direction:column;gap:4px}
.pin-item-head,.hs-item-head{display:flex;align-items:center;gap:6px}
.pin-list,.hs-list{display:flex;flex-direction:column;gap:8px}
.heat-canvas{position:absolute;inset:0;width:100%;height:100%;mix-blend-mode:normal}
`;

export function makeDemoScreenshots() {
  const beforeDesktop = svgDataUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="900" viewBox="0 0 1440 900">
      <rect width="1440" height="900" fill="#111113"/>
      <rect x="0" y="0" width="1440" height="56" fill="#18181b"/>
      <text x="28" y="34" fill="#fafafa" font-family="sans-serif" font-size="18" font-weight="600">Customer Portal (Baseline)</text>
      <rect x="28" y="84" width="240" height="780" rx="8" fill="#18181b" stroke="#27272a"/>
      <rect x="292" y="84" width="1120" height="140" rx="8" fill="#18181b" stroke="#27272a"/>
      <text x="320" y="135" fill="#fafafa" font-family="sans-serif" font-size="22" font-weight="600">Quarterly Invoices</text>
      <text x="320" y="170" fill="#a1a1aa" font-family="sans-serif" font-size="14">3 open balances · Next billing cycle May 1</text>
      <rect x="1210" y="120" width="170" height="44" rx="6" fill="#27272a"/>
      <text x="1245" y="147" fill="#fafafa" font-family="sans-serif" font-size="14">Export CSV</text>
      <rect x="292" y="248" width="1120" height="616" rx="8" fill="#18181b" stroke="#27272a"/>
    </svg>`,
  );
  const afterDesktop = svgDataUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="900" viewBox="0 0 1440 900">
      <rect width="1440" height="900" fill="#0a0a0a"/>
      <rect x="0" y="0" width="1440" height="56" fill="#171717"/>
      <text x="28" y="34" fill="#f0f0f0" font-family="sans-serif" font-size="18" font-weight="600">Customer Portal (Candidate)</text>
      <rect x="28" y="84" width="240" height="780" rx="8" fill="#171717" stroke="#262626"/>
      <rect x="292" y="84" width="1120" height="140" rx="8" fill="#171717" stroke="#262626"/>
      <text x="320" y="135" fill="#f0f0f0" font-family="sans-serif" font-size="22" font-weight="600">Quarterly Invoices</text>
      <text x="320" y="170" fill="#acacac" font-family="sans-serif" font-size="14">3 open balances · Next billing cycle May 1</text>
      <rect x="1190" y="118" width="190" height="48" rx="6" fill="#4493f8"/>
      <text x="1228" y="147" fill="#0a0a0a" font-family="sans-serif" font-size="14" font-weight="600">Download CSV</text>
      <rect x="292" y="248" width="1120" height="616" rx="8" fill="#171717" stroke="#262626"/>
      <rect x="320" y="280" width="1060" height="54" rx="6" fill="#262626"/>
      <text x="340" y="313" fill="#86efac" font-family="sans-serif" font-size="14">INV-2026-0412 · Paid · $1,420.00</text>
    </svg>`,
  );
  const beforeMobile = svgDataUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="390" height="844" viewBox="0 0 390 844">
      <rect width="390" height="844" fill="#111113"/>
      <rect x="0" y="0" width="390" height="52" fill="#18181b"/>
      <text x="16" y="32" fill="#fafafa" font-family="sans-serif" font-size="15">Portal (Baseline)</text>
      <rect x="16" y="72" width="358" height="140" rx="8" fill="#18181b" stroke="#27272a"/>
      <text x="32" y="112" fill="#fafafa" font-family="sans-serif" font-size="18">Quarterly Invoices</text>
      <rect x="32" y="144" width="140" height="40" rx="6" fill="#27272a"/>
      <text x="58" y="169" fill="#fafafa" font-family="sans-serif" font-size="13">Export CSV</text>
    </svg>`,
  );
  const afterMobile = svgDataUri(
    `<svg xmlns="http://www.w3.org/2000/svg" width="390" height="844" viewBox="0 0 390 844">
      <rect width="390" height="844" fill="#0a0a0a"/>
      <rect x="0" y="0" width="390" height="52" fill="#171717"/>
      <text x="16" y="32" fill="#f0f0f0" font-family="sans-serif" font-size="15">Portal (Candidate)</text>
      <rect x="16" y="72" width="358" height="140" rx="8" fill="#171717" stroke="#262626"/>
      <text x="32" y="112" fill="#f0f0f0" font-family="sans-serif" font-size="18">Quarterly Invoices</text>
      <rect x="32" y="144" width="160" height="40" rx="6" fill="#4493f8"/>
      <text x="56" y="169" fill="#0a0a0a" font-family="sans-serif" font-size="13" font-weight="600">Download CSV</text>
    </svg>`,
  );
  return { beforeDesktop, afterDesktop, beforeMobile, afterMobile };
}

export function buildUiDemoSpec() {
  const s = makeDemoScreenshots();
  return {
    title: 'Sample Web Portal — Invoices Header & Table Migration',
    workItemId: 'wi-demo-ui-01',
    appId: 'sample-web-portal',
    summary: 'React 19 + Vite invoice view migrated from legacy table wrapper. Deterministic seeded fixture (3 invoices).',
    viewports: [
      { id: '1440x900', label: '1440×900', beforeSrc: s.beforeDesktop, afterSrc: s.afterDesktop, diffPct: 4.2 },
      { id: '390x844', label: '390×844', beforeSrc: s.beforeMobile, afterSrc: s.afterMobile, diffPct: 2.8 },
    ],
    hotspots: [
      {
        id: 'hs-cta',
        viewport: '1440x900',
        x: 0.82,
        y: 0.13,
        w: 0.14,
        h: 0.06,
        severity: 'warn',
        label: 'Primary CTA color & label changed ("Export CSV" → "Download CSV")',
      },
      {
        id: 'hs-row',
        viewport: '1440x900',
        x: 0.22,
        y: 0.31,
        w: 0.74,
        h: 0.07,
        severity: 'info',
        label: 'Seeded invoice row INV-2026-0412 rendered in new table',
      },
    ],
    checks: [
      { label: 'Playwright visual capture (1440×900, 390×844)', status: 'pass', detail: '0 console errors, 0 failed requests' },
      { label: 'DOM accessibility tree (axe-core)', status: 'pass', detail: '0 critical/serious violations' },
      { label: 'Pixel diff threshold <= 5.0%', status: 'pass', detail: '4.2% desktop, 2.8% mobile' },
    ],
    options: [
      { id: 'accept_visual_delta', label: 'Accept new CTA & table layout', recommended: true },
      { id: 'revert_cta_copy', label: 'Keep layout, revert CTA copy to Export CSV' },
    ],
  };
}

function normalizeUiSpec(input = {}) {
  const viewports = arr(input.viewports, 8)
    .filter((v) => v && typeof v === 'object')
    .map((v, i) => ({
      id: str(v.id || `vp-${i}`, 32).replace(/[^A-Za-z0-9_.-]/g, '') || `vp-${i}`,
      label: str(v.label || v.id || `Viewport ${i + 1}`, 40),
      beforeSrc: safeImageSrc(v.beforeSrc),
      afterSrc: safeImageSrc(v.afterSrc),
      heatmapSrc: safeImageSrc(v.heatmapSrc),
      diffPct: num(v.diffPct, 0, 0, 100),
    }));
  const hotspots = arr(input.hotspots, 100)
    .filter((h) => h && typeof h === 'object')
    .map((h, i) => ({
      id: str(h.id || `hs-${i}`, 64),
      viewport: str(h.viewport || (viewports[0] && viewports[0].id) || '1440x900', 32),
      x: num(h.x, 0, 0, 1),
      y: num(h.y, 0, 0, 1),
      w: num(h.w, 0.1, 0.01, 1),
      h: num(h.h, 0.08, 0.01, 1),
      severity: oneOf(h.severity, ['high', 'warn', 'info'], 'warn'),
      label: str(h.label, 300),
    }));
  return {
    title: str(input.title || 'UI Visual Review', 200),
    workItemId: str(input.workItemId, 64),
    appId: str(input.appId, 64),
    summary: str(input.summary, 600),
    viewports,
    hotspots,
    checks: arr(input.checks, 100),
    options: arr(input.options, 12),
  };
}

function uiPageScript(shell, data) {
  'use strict';
  var doc = document;
  var state = {
    mode: 'slider',
    viewport: (data.viewports[0] && data.viewports[0].id) || '',
    split: 50,
    pinMode: false,
    pins: [],
    activeHotspot: null,
  };
  var modes = ['slider', 'side', 'heatmap'];
  var stage = doc.getElementById('ui-stage');
  var sbs = doc.getElementById('ui-sbs');
  var beforeImg = doc.getElementById('ui-before-img');
  var afterImg = doc.getElementById('ui-after-img');
  var beforeLayer = doc.getElementById('ui-before-layer');
  var heatLayer = doc.getElementById('ui-heat-layer');
  var heatCanvas = doc.getElementById('ui-heat-canvas');
  var sbsBefore = doc.getElementById('ui-sbs-before');
  var sbsAfter = doc.getElementById('ui-sbs-after');
  var sliderHandle = doc.getElementById('ui-slider');
  var overlay = doc.getElementById('ui-overlay');
  var pinBtn = doc.getElementById('ui-pin-btn');
  var pinList = doc.getElementById('ui-pin-list');
  var hsList = doc.getElementById('ui-hs-list');
  var diffBadge = doc.getElementById('ui-diff-badge');
  var layoutEl = doc.getElementById('ui-layout');

  function currentVp() {
    for (var i = 0; i < data.viewports.length; i++) {
      if (data.viewports[i].id === state.viewport) return data.viewports[i];
    }
    return data.viewports[0] || { id: '', label: '', beforeSrc: '', afterSrc: '', heatmapSrc: '', diffPct: 0 };
  }
  function setSplit(pct) {
    state.split = Math.max(0, Math.min(100, pct));
    if (stage) stage.style.setProperty('--split', state.split + '%');
  }
  function computeHeatmap(vp) {
    if (!heatCanvas || !vp.beforeSrc || !vp.afterSrc) return;
    var ctx = heatCanvas.getContext('2d');
    if (!ctx) return;
    var w = 320;
    var h = vp.id === '390x844' ? 692 : 200;
    heatCanvas.width = w;
    heatCanvas.height = h;
    var imgA = new Image();
    var imgB = new Image();
    var loaded = 0;
    function onLoad() {
      loaded += 1;
      if (loaded < 2) return;
      var cA = doc.createElement('canvas');
      var cB = doc.createElement('canvas');
      cA.width = cB.width = w;
      cA.height = cB.height = h;
      var gA = cA.getContext('2d');
      var gB = cB.getContext('2d');
      gA.drawImage(imgA, 0, 0, w, h);
      gB.drawImage(imgB, 0, 0, w, h);
      try {
        var dA = gA.getImageData(0, 0, w, h).data;
        var dB = gB.getImageData(0, 0, w, h).data;
        var out = ctx.createImageData(w, h);
        for (var i = 0; i < dA.length; i += 4) {
          var diff = Math.abs(dA[i] - dB[i]) + Math.abs(dA[i + 1] - dB[i + 1]) + Math.abs(dA[i + 2] - dB[i + 2]);
          if (diff > 24) {
            out.data[i] = 255;
            out.data[i + 1] = 80;
            out.data[i + 2] = 60;
            out.data[i + 3] = Math.min(235, 90 + Math.floor(diff / 3));
          } else {
            out.data[i] = dB[i];
            out.data[i + 1] = dB[i + 1];
            out.data[i + 2] = dB[i + 2];
            out.data[i + 3] = 55;
          }
        }
        ctx.putImageData(out, 0, 0);
      } catch (_e) {
        ctx.clearRect(0, 0, w, h);
      }
    }
    imgA.onload = onLoad;
    imgB.onload = onLoad;
    imgA.src = vp.beforeSrc;
    imgB.src = vp.afterSrc;
  }
  function renderPinsAndHotspots() {
    if (!overlay) return;
    overlay.textContent = '';
    var vp = currentVp();
    data.hotspots
      .filter(function (h) {
        return !h.viewport || h.viewport === vp.id;
      })
      .forEach(function (h) {
        var box = doc.createElement('div');
        box.className = 'hotspot sev-' + h.severity + (state.activeHotspot === h.id ? ' active' : '');
        box.style.left = h.x * 100 + '%';
        box.style.top = h.y * 100 + '%';
        box.style.width = h.w * 100 + '%';
        box.style.height = h.h * 100 + '%';
        box.title = h.label;
        var tag = doc.createElement('span');
        tag.className = 'hotspot-tag';
        tag.textContent = h.id;
        box.appendChild(tag);
        box.addEventListener('click', function (ev) {
          ev.stopPropagation();
          state.activeHotspot = h.id;
          renderPinsAndHotspots();
          renderSidebar();
        });
        overlay.appendChild(box);
      });
    state.pins
      .filter(function (p) {
        return !p.viewport || p.viewport === vp.id;
      })
      .forEach(function (p, idx) {
        var box = doc.createElement('div');
        box.className = 'pin-box';
        box.style.left = p.x * 100 + '%';
        box.style.top = p.y * 100 + '%';
        box.style.width = Math.max(p.w, 0.02) * 100 + '%';
        box.style.height = Math.max(p.h, 0.02) * 100 + '%';
        var tag = doc.createElement('span');
        tag.className = 'pin-num';
        tag.textContent = '#' + (idx + 1);
        box.appendChild(tag);
        overlay.appendChild(box);
      });
  }
  function renderSidebar() {
    if (hsList) {
      hsList.textContent = '';
      var hs = data.hotspots.filter(function (h) {
        return !h.viewport || h.viewport === state.viewport;
      });
      if (!hs.length) {
        var emptyHs = doc.createElement('p');
        emptyHs.className = 'muted small';
        emptyHs.textContent = 'No auto-flagged hotspots for this viewport.';
        hsList.appendChild(emptyHs);
      } else {
        hs.forEach(function (h) {
          var item = doc.createElement('div');
          item.className = 'hs-item';
          var head = doc.createElement('div');
          head.className = 'hs-item-head';
          var chipEl = doc.createElement('span');
          chipEl.className = 'chip ' + (h.severity === 'high' ? 'chip-danger' : h.severity === 'warn' ? 'chip-warning' : 'chip-info');
          chipEl.textContent = h.severity;
          var btn = doc.createElement('button');
          btn.type = 'button';
          btn.className = 'btn small';
          btn.textContent = h.id;
          btn.addEventListener('click', function () {
            state.activeHotspot = h.id;
            renderPinsAndHotspots();
          });
          head.appendChild(chipEl);
          head.appendChild(btn);
          var lbl = doc.createElement('div');
          lbl.className = 'small';
          lbl.textContent = h.label;
          item.appendChild(head);
          item.appendChild(lbl);
          hsList.appendChild(item);
        });
      }
    }
    if (pinList) {
      pinList.textContent = '';
      if (!state.pins.length) {
        var empty = doc.createElement('p');
        empty.className = 'muted small';
        empty.textContent = 'Click "Pin comment" then drag on the screenshot.';
        pinList.appendChild(empty);
      } else {
        state.pins.forEach(function (p, idx) {
          var item = doc.createElement('div');
          item.className = 'pin-item';
          var head = doc.createElement('div');
          head.className = 'pin-item-head';
          var title = doc.createElement('strong');
          title.className = 'small';
          title.textContent = '#' + (idx + 1) + ' (' + (p.viewport || 'default') + ')';
          var coords = doc.createElement('span');
          coords.className = 'muted small mono grow';
          coords.textContent = p.x.toFixed(2) + ',' + p.y.toFixed(2);
          var del = doc.createElement('button');
          del.type = 'button';
          del.className = 'btn small';
          del.textContent = 'Delete';
          del.addEventListener('click', function () {
            state.pins = state.pins.filter(function (x) {
              return x.id !== p.id;
            });
            renderPinsAndHotspots();
            renderSidebar();
          });
          head.appendChild(title);
          head.appendChild(coords);
          head.appendChild(del);
          var body = doc.createElement('div');
          body.className = 'small';
          body.textContent = p.note;
          item.appendChild(head);
          item.appendChild(body);
          pinList.appendChild(item);
        });
      }
    }
  }
  function renderView() {
    var vp = currentVp();
    if (diffBadge) diffBadge.textContent = vp.diffPct.toFixed(1) + '% pixel diff';
    if (beforeImg) beforeImg.src = vp.beforeSrc || '';
    if (afterImg) afterImg.src = vp.afterSrc || '';
    if (sbsBefore) sbsBefore.src = vp.beforeSrc || '';
    if (sbsAfter) sbsAfter.src = vp.afterSrc || '';
    var isSide = state.mode === 'side';
    var isHeat = state.mode === 'heatmap';
    if (stage) {
      stage.hidden = isSide;
      stage.classList.toggle('mobile', vp.id === '390x844');
      stage.classList.toggle('pin-mode', state.pinMode);
    }
    if (sbs) sbs.hidden = !isSide;
    if (beforeLayer) beforeLayer.hidden = isHeat;
    if (sliderHandle) sliderHandle.hidden = state.mode !== 'slider';
    if (heatLayer) heatLayer.hidden = !isHeat;
    if (isHeat) computeHeatmap(vp);
    Array.prototype.forEach.call(doc.querySelectorAll('[data-mode]'), function (b) {
      b.setAttribute('aria-pressed', b.getAttribute('data-mode') === state.mode ? 'true' : 'false');
    });
    Array.prototype.forEach.call(doc.querySelectorAll('[data-vp]'), function (b) {
      b.setAttribute('aria-pressed', b.getAttribute('data-vp') === state.viewport ? 'true' : 'false');
    });
    if (pinBtn) pinBtn.setAttribute('aria-pressed', state.pinMode ? 'true' : 'false');
    renderPinsAndHotspots();
    renderSidebar();
  }

  Array.prototype.forEach.call(doc.querySelectorAll('[data-mode]'), function (b) {
    b.addEventListener('click', function () {
      state.mode = b.getAttribute('data-mode');
      renderView();
    });
  });
  Array.prototype.forEach.call(doc.querySelectorAll('[data-vp]'), function (b) {
    b.addEventListener('click', function () {
      state.viewport = b.getAttribute('data-vp');
      renderView();
    });
  });
  if (pinBtn) {
    pinBtn.addEventListener('click', function () {
      state.pinMode = !state.pinMode;
      renderView();
    });
  }

  if (stage && sliderHandle) {
    var draggingSlider = false;
    var dragPin = null;
    var draftEl = null;
    sliderHandle.addEventListener('pointerdown', function (ev) {
      ev.stopPropagation();
      draggingSlider = true;
      sliderHandle.setPointerCapture(ev.pointerId);
    });
    stage.addEventListener('pointerdown', function (ev) {
      if (!state.pinMode || state.mode === 'side') return;
      var rect = stage.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      dragPin = {
        x0: Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width)),
        y0: Math.max(0, Math.min(1, (ev.clientY - rect.top) / rect.height)),
        x1: 0,
        y1: 0,
      };
      dragPin.x1 = dragPin.x0;
      dragPin.y1 = dragPin.y0;
      draftEl = doc.createElement('div');
      draftEl.className = 'draft-box';
      if (overlay) overlay.appendChild(draftEl);
      stage.setPointerCapture(ev.pointerId);
    });
    stage.addEventListener('pointermove', function (ev) {
      var rect = stage.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      if (draggingSlider) {
        setSplit(((ev.clientX - rect.left) / rect.width) * 100);
      } else if (dragPin && draftEl) {
        dragPin.x1 = Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
        dragPin.y1 = Math.max(0, Math.min(1, (ev.clientY - rect.top) / rect.height));
        var lx = Math.min(dragPin.x0, dragPin.x1);
        var ly = Math.min(dragPin.y0, dragPin.y1);
        draftEl.style.left = lx * 100 + '%';
        draftEl.style.top = ly * 100 + '%';
        draftEl.style.width = Math.abs(dragPin.x1 - dragPin.x0) * 100 + '%';
        draftEl.style.height = Math.abs(dragPin.y1 - dragPin.y0) * 100 + '%';
      }
    });
    stage.addEventListener('pointerup', function () {
      draggingSlider = false;
      if (!dragPin) return;
      var box = {
        x: Math.min(dragPin.x0, dragPin.x1),
        y: Math.min(dragPin.y0, dragPin.y1),
        w: Math.max(0.04, Math.abs(dragPin.x1 - dragPin.x0)),
        h: Math.max(0.04, Math.abs(dragPin.y1 - dragPin.y0)),
      };
      if (box.x + box.w > 1) box.w = 1 - box.x;
      if (box.y + box.h > 1) box.h = 1 - box.y;
      dragPin = null;
      if (draftEl && draftEl.parentNode) draftEl.parentNode.removeChild(draftEl);
      draftEl = null;
      var noteEl = doc.getElementById('ov-note');
      var seeded = noteEl && noteEl.value.trim() ? noteEl.value.trim() : 'Pinned UI issue';
      state.pins.push({
        id: 'pin-' + Date.now().toString(36) + '-' + (state.pins.length + 1),
        x: Number(box.x.toFixed(4)),
        y: Number(box.y.toFixed(4)),
        w: Number(box.w.toFixed(4)),
        h: Number(box.h.toFixed(4)),
        viewport: state.viewport,
        note: seeded,
      });
      state.pinMode = false;
      renderView();
    });
  }

  shell.provider = {
    getPins: function () {
      return state.pins.slice();
    },
    setPins: function (pins) {
      state.pins = Array.isArray(pins) ? pins.slice() : [];
      renderPinsAndHotspots();
      renderSidebar();
    },
  };
  shell.onCycle = function () {
    state.mode = modes[(modes.indexOf(state.mode) + 1) % modes.length];
    renderView();
  };
  shell.onAction = function (action) {
    if (action === 'toggle_sidebar' && layoutEl) layoutEl.classList.toggle('no-side');
  };
  renderView();
}

export function renderUiPack(rawSpec) {
  const spec = normalizeUiSpec(rawSpec);
  const vpBtns = spec.viewports
    .map(
      (v, i) =>
        `<button type="button" data-vp="${escapeHtml(v.id)}" aria-pressed="${i === 0 ? 'true' : 'false'}">${escapeHtml(v.label)}</button>`,
    )
    .join('');

  const bodyHtml = `${renderHeader({
    title: spec.title,
    workItemId: spec.workItemId,
    appId: spec.appId,
    summary: spec.summary,
    extraChips: `<span class="chip chip-info" id="ui-diff-badge">0.0% pixel diff</span>`,
  })}
<div class="toolbar">
  <div class="seg" role="group" aria-label="Diff mode">
    <button type="button" data-mode="slider" aria-pressed="true">Slider</button>
    <button type="button" data-mode="side" aria-pressed="false">Side-by-Side</button>
    <button type="button" data-mode="heatmap" aria-pressed="false">Diff Heatmap</button>
  </div>
  <div class="seg" role="group" aria-label="Viewport">${vpBtns}</div>
  <button type="button" class="btn" id="ui-pin-btn" aria-pressed="false">Pin comment</button>
  <span class="grow"></span>
  <span class="muted small">Drag slider · Click "Pin comment" then drag box on screenshot</span>
</div>
<main class="layout" id="ui-layout">
  <div class="stack">
    <section class="card">
      <div class="stage-wrap">
        <div class="stage" id="ui-stage">
          <div class="layer-after"><img id="ui-after-img" alt="Candidate screenshot"></div>
          <div class="layer-before" id="ui-before-layer"><img id="ui-before-img" alt="Baseline screenshot"></div>
          <div class="layer-heat" id="ui-heat-layer" hidden><canvas class="heat-canvas" id="ui-heat-canvas"></canvas></div>
          <div class="overlay-box" id="ui-overlay"></div>
          <div class="slider-handle" id="ui-slider"><div class="slider-knob">⇄</div></div>
        </div>
        <div class="sbs" id="ui-sbs" hidden>
          <figure><figcaption>Baseline</figcaption><img id="ui-sbs-before" alt="Baseline"></figure>
          <figure><figcaption>Candidate</figcaption><img id="ui-sbs-after" alt="Candidate"></figure>
        </div>
      </div>
    </section>
    <section class="card">
      <h2>Automated Checks</h2>
      ${renderChecks(spec.checks)}
    </section>
  </div>
  <aside class="side">
    <section class="card">
      <h2>Auto-Flagged Hotspots (${spec.hotspots.length})</h2>
      <div class="hs-list" id="ui-hs-list"></div>
    </section>
    <section class="card">
      <h2>Pinned Comments</h2>
      <div class="pin-list" id="ui-pin-list"></div>
    </section>
  </aside>
</main>
${renderVerdictBar(spec.options)}`;

  return renderDocument({
    kind: 'ui',
    title: spec.title,
    bodyHtml,
    data: { viewports: spec.viewports, hotspots: spec.hotspots },
    extraCss: UI_CSS,
    pageFn: uiPageScript,
  });
}
