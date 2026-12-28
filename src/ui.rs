//! Server-rendered premium HTML UI. Pure rendering functions keep data sourcing explicit:
//! landing figures come from replay_example, preview figures are passed in from
//! preview_from_comparison, statuses from combined_status_json, gateway rows from
//! SnapshotStore::load, and receipt rows from ReceiptStore.

use axum::http::StatusCode;
use serde_json::Value;

use crate::catalog;
use crate::compare::QuoteRow;
use crate::receipts::Receipt;
use crate::{form_decode, QuoteParams};

pub(crate) const LOGO_MARK_PNG: &[u8] = include_bytes!("../assets/logo-mark.png");
pub(crate) const LOGO_OWNER_PNG: &[u8] = include_bytes!("../assets/logo-owner.png");
pub(crate) const BANNER_JPG: &[u8] = include_bytes!("../assets/banner.jpg");
/// Vendored Three.js 0.170.0 module build (MIT, header preserved in file), served
/// self-hosted so the landing hero never depends on a CDN at runtime.
pub(crate) const THREE_MODULE_JS: &[u8] = include_bytes!("../assets/three.module.min.js");

/// Landing hero WebGL scene (abstract GPU rack). Lazy dynamic import, static
/// single frame under prefers-reduced-motion, CSS fallback on any failure.
const HERO_JS: &str = r##"
// Hero GPU Tensor-Die Lattice & NVLink Interconnect Pulses (distinct from spheres/racks).
(() => {
  'use strict';
  const CYAN = 0x22D3EE, ICE = 0x38BDF8, EMERALD = 0x34D399, STEEL = 0x334155, DIE_BG = 0x0B1220;
  function boot() {
    try {
      const target = document.getElementById('hero-canvas');
      const stage = target && target.closest('.chainlens-hero');
      if (!target || !stage) return;
      const nav = window.navigator || {};
      const conn = nav.connection || nav.mozConnection || nav.webkitConnection;
      if ((conn && conn.saveData) || (typeof nav.deviceMemory === 'number' && nav.deviceMemory <= 2)) return;
      const motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
      const fineQuery = window.matchMedia('(pointer: fine)');
      const schedule = window.requestIdleCallback
        ? (cb) => window.requestIdleCallback(cb, { timeout: 1400 })
        : (cb) => window.setTimeout(cb, 100);
      schedule(() => {
        import('/assets/three.module.min.js?v=0.170.0')
          .then((THREE) => initScene(THREE, target, stage, motionQuery, fineQuery, motionQuery.matches))
          .catch(() => {});
      });
    } catch (_) {}
  }
  function initScene(THREE, target, stage, motionQuery, fineQuery, reducedMotion) {
    let renderer, rafId = 0, lastTime = 0, elapsed = 0, inView = true, contextLost = false;
    let onFinePointer = fineQuery.matches && !reducedMotion;
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, powerPreference: 'high-performance' });
      if (!renderer.getContext() || renderer.getContext().isContextLost()) return;
      renderer.setClearColor(0x000000, 0);
      renderer.domElement.setAttribute('aria-hidden', 'true');
      renderer.domElement.style.cssText = 'position:absolute;inset:0;width:100%;height:100%;display:block;';
      target.appendChild(renderer.domElement);
    } catch (_) { return; }

    const scene = new THREE.Scene();
    scene.fog = new THREE.FogExp2(0x070a0f, 0.042);
    const camera = new THREE.PerspectiveCamera(42, 2, 0.1, 90);
    camera.position.set(0, 6.4, 15.8);
    camera.lookAt(0, -0.6, -1.5);

    const root = new THREE.Group();
    scene.add(root);

    // Subtle perspective GPU wafer / SM tensor core floor grid
    const floorGrid = new THREE.GridHelper(34, 34, CYAN, STEEL);
    floorGrid.position.y = -3.1;
    floorGrid.material.transparent = true;
    floorGrid.material.opacity = 0.22;
    floorGrid.material.depthWrite = false;
    root.add(floorGrid);

    // Two low-profile architectural wireframe HBM/GPU blade clusters flanking the sides
    const dieGeo = new THREE.BoxGeometry(0.95, 0.14, 0.95);
    const dieEdges = new THREE.EdgesGeometry(dieGeo);
    const edgeMatCyan = new THREE.LineBasicMaterial({ color: CYAN, transparent: true, opacity: 0.42 });
    const edgeMatSteel = new THREE.LineBasicMaterial({ color: 0x64748b, transparent: true, opacity: 0.34 });
    const capMat = new THREE.MeshBasicMaterial({ color: DIE_BG, transparent: true, opacity: 0.55 });
    const coreMatCyan = new THREE.MeshBasicMaterial({ color: CYAN, transparent: true, opacity: 0.45 });
    const coreMatEmerald = new THREE.MeshBasicMaterial({ color: EMERALD, transparent: true, opacity: 0.55 });

    const dieTiles = [];
    const buildCluster = (ox, oz) => {
      const g = new THREE.Group();
      for (let ix = -2; ix <= 2; ix++) {
        for (let iz = -2; iz <= 2; iz++) {
          const dist = Math.hypot(ix, iz);
          if (dist > 2.65) continue;
          const tile = new THREE.Group();
          const mesh = new THREE.Mesh(dieGeo, capMat);
          const wire = new THREE.LineSegments(dieEdges, (ix + iz) % 2 === 0 ? edgeMatCyan : edgeMatSteel);
          tile.add(mesh, wire);
          if ((ix === 0 && iz === 0) || (Math.abs(ix) === 1 && Math.abs(iz) === 1)) {
            const led = new THREE.Mesh(
              new THREE.BoxGeometry(0.24, 0.03, 0.24),
              (ix + iz === 0) ? coreMatEmerald : coreMatCyan
            );
            led.position.y = 0.085;
            tile.add(led);
          }
          const baseY = -2.85 + Math.max(0, 2.2 - dist) * 0.16;
          tile.position.set(ox + ix * 1.12, baseY, oz + iz * 1.12);
          g.add(tile);
          dieTiles.push({ tile, baseY, phase: ix * 0.7 + iz * 0.9 + ox * 0.2, dist });
        }
      }
      return g;
    };

    const leftCluster = buildCluster(-8.6, -1.6);
    const rightCluster = buildCluster(8.6, -1.6);
    root.add(leftCluster, rightCluster);

    // Subtle horizontal fiber-optic / NVLink data traces with travelling packets
    const busLines = [];
    const packets = [];
    const packetGeo = new THREE.BoxGeometry(0.55, 0.04, 0.06);
    const trackYs = [-2.55, -2.15, -1.65, -2.8];
    const trackZs = [-2.8, -0.9, -4.4, 0.8];
    for (let i = 0; i < 4; i++) {
      const pts = [new THREE.Vector3(-15, trackYs[i], trackZs[i]), new THREE.Vector3(15, trackYs[i], trackZs[i])];
      const lGeo = new THREE.BufferGeometry().setFromPoints(pts);
      const lMat = new THREE.LineBasicMaterial({ color: i % 2 === 0 ? ICE : STEEL, transparent: true, opacity: i % 2 === 0 ? 0.24 : 0.2 });
      const line = new THREE.Line(lGeo, lMat);
      root.add(line);
      busLines.push(line);

      const pMat = new THREE.MeshBasicMaterial({
        color: i % 3 === 0 ? EMERALD : CYAN,
        transparent: true, opacity: 0.85
      });
      const pkt = new THREE.Mesh(packetGeo, pMat);
      pkt.position.set(-14 + i * 7, trackYs[i], trackZs[i]);
      root.add(pkt);
      packets.push({ mesh: pkt, speed: 3.4 + i * 0.85, dir: i % 2 === 0 ? 1 : -1 });
    }

    // Minimal ambient precision dust
    const small = (window.innerWidth || 1200) < 760;
    const count = small ? 60 : 120;
    const pos = new Float32Array(count * 3), col = new Float32Array(count * 3);
    const cC = new THREE.Color(CYAN), cE = new THREE.Color(EMERALD), cS = new THREE.Color(0x94a3b8);
    for (let i = 0; i < count; i++) {
      pos[i * 3] = (Math.random() - 0.5) * 28;
      pos[i * 3 + 1] = (Math.random() - 0.35) * 8;
      pos[i * 3 + 2] = -1.5 - Math.random() * 9;
      const c = i % 6 === 0 ? cE : (i % 2 === 0 ? cC : cS);
      col[i * 3] = c.r; col[i * 3 + 1] = c.g; col[i * 3 + 2] = c.b;
    }
    const pGeo = new THREE.BufferGeometry();
    pGeo.setAttribute('position', new THREE.BufferAttribute(pos, 3));
    pGeo.setAttribute('color', new THREE.BufferAttribute(col, 3));
    const stars = new THREE.Points(pGeo, new THREE.PointsMaterial({
      size: 0.06, vertexColors: true, transparent: true, opacity: 0.45, depthWrite: false
    }));
    root.add(stars);

    const sizeToStage = () => {
      try {
        const w = Math.max(1, stage.clientWidth || 1200);
        const h = Math.max(1, stage.clientHeight || 600);
        renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, w < 760 ? 1.5 : 2));
        renderer.setSize(w, h, false);
        camera.aspect = w / h;
        camera.updateProjectionMatrix();
        const wide = w >= 900;
        leftCluster.position.x = wide ? 0 : 3.2;
        rightCluster.position.x = wide ? 0 : -3.2;
      } catch (_) {}
    };

    let curX = 0, curY = 0, tgtX = 0, tgtY = 0;
    const draw = (t, dt) => {
      if (!reducedMotion && onFinePointer) {
        const k = Math.min(1, dt * 3.0);
        curX += (tgtX - curX) * k; curY += (tgtY - curY) * k;
        root.rotation.y = curX * 0.06;
        camera.position.y = 6.4 - curY * 0.45;
        camera.lookAt(0, -0.6, -1.5);
      }
      for (const item of dieTiles) {
        const wave = Math.sin(t * 1.4 + item.phase) * 0.14;
        item.tile.position.y = item.baseY + wave;
      }
      for (const p of packets) {
        p.mesh.position.x += p.dir * p.speed * dt;
        if (p.mesh.position.x > 15) p.mesh.position.x = -15;
        if (p.mesh.position.x < -15) p.mesh.position.x = 15;
      }
      stars.rotation.y = t * 0.01;
      renderer.render(scene, camera);
    };

    function stopLoop() {
      if (rafId) window.cancelAnimationFrame(rafId);
      rafId = 0; lastTime = 0;
    }
    const syncLoop = () => {
      try {
        if (reducedMotion || contextLost || document.hidden || !inView) stopLoop();
        else if (!rafId) rafId = window.requestAnimationFrame(tick);
      } catch (_) {}
    };
    const tick = (now) => {
      rafId = 0;
      try {
        if (contextLost || document.hidden || !inView) return;
        const dt = lastTime ? Math.min((now - lastTime) / 1000, 0.05) : 0.016;
        lastTime = now; elapsed += dt;
        draw(elapsed, dt);
        rafId = window.requestAnimationFrame(tick);
      } catch (_) { stopLoop(); stage.classList.remove('is-live'); }
    };
    sizeToStage();
    try { draw(0, 0); stage.classList.add('is-live'); } catch (_) { return; }
    renderer.domElement.addEventListener('webglcontextlost', (e) => {
      e.preventDefault(); contextLost = true; stopLoop(); stage.classList.remove('is-live');
    });
    renderer.domElement.addEventListener('webglcontextrestored', () => {
      contextLost = false; sizeToStage(); draw(elapsed, 0); stage.classList.add('is-live'); syncLoop();
    });
    try {
      new ResizeObserver(() => { sizeToStage(); if (reducedMotion) renderer.render(scene, camera); }).observe(stage);
      if ('IntersectionObserver' in window) {
        new IntersectionObserver((entries) => {
          inView = !entries.length || entries[entries.length - 1].isIntersecting;
          syncLoop();
        }, { threshold: 0.02 }).observe(stage);
      }
      document.addEventListener('visibilitychange', syncLoop);
      window.addEventListener('pointermove', (e) => {
        if (!onFinePointer || reducedMotion) return;
        tgtX = Math.max(-1, Math.min(1, (e.clientX / window.innerWidth - 0.5) * 2));
        tgtY = Math.max(-1, Math.min(1, (e.clientY / window.innerHeight - 0.5) * 2));
      }, { passive: true });
      if (motionQuery.addEventListener) motionQuery.addEventListener('change', (e) => {
        reducedMotion = e.matches; if (reducedMotion) { root.rotation.set(0, 0, 0); draw(elapsed, 0); } syncLoop();
      });
    } catch (_) {}
    syncLoop();
  }
  try {
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot, { once: true });
    else boot();
  } catch (_) {}
})();
"##;

const TESTNET_TX: &str = "0x64cf141ce085aee91f86c76baaa59d85527b24d3b70213ea9f581de0660be40c";
const TESTNET_RECEIPT_ID: &str = "4e9c929b-e22c-4ac3-b3ea-3721b527d7b4";
const TESTNET_EXPLORER_URL: &str =
    "https://testnet.monadvision.com/tx/0x64cf141ce085aee91f86c76baaa59d85527b24d3b70213ea9f581de0660be40c";

/// Escape untrusted text for both HTML text nodes and double-quoted attributes.
pub(crate) fn esc(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn str_at<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn money(value: &Value) -> String {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .map(|n| format!("${n:.2}"))
        .unwrap_or_else(|| "—".to_string())
}

fn short_prefix(value: &str, len: usize) -> &str {
    value.get(..len).unwrap_or(value)
}

fn hash_html(hash: &str) -> String {
    if hash.is_empty() {
        return "<span class=\"mono muted\">—</span>".to_string();
    }
    format!(
        "<span class=\"mono hash\" title=\"{full}\">{short}…</span>",
        full = esc(hash),
        short = esc(short_prefix(hash, 12))
    )
}

fn optional_mono(value: Option<&str>, max: usize) -> String {
    match value.filter(|s| !s.is_empty()) {
        Some(s) if max > 0 => format!(
            "<span class=\"mono wrap-anywhere\" title=\"{full}\">{short}</span>",
            full = esc(s),
            short = esc(short_prefix(s, max))
        ),
        Some(s) => format!("<span class=\"mono wrap-anywhere\">{}</span>", esc(s)),
        None => "<span class=\"muted\">—</span>".to_string(),
    }
}

fn source_host(url: &str) -> String {
    let without_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let host = without_scheme.split('/').next().unwrap_or(without_scheme);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

fn external_source_link(url: &str) -> String {
    if url.is_empty() {
        return "<span class=\"muted\">Hidden</span>".to_string();
    }
    format!(
        "<a class=\"table-link mono wrap-anywhere\" href=\"{href}\" target=\"_blank\" rel=\"noopener noreferrer\">{host} ↗</a>",
        href = esc(url),
        host = esc(&source_host(url))
    )
}

fn freshness_badge(freshness: &Value) -> String {
    let status = str_at(freshness, "status");
    if status.is_empty() {
        return String::new();
    }
    let source = str_at(freshness, "sourceType");
    let checked_at = str_at(freshness, "checkedAt");
    let checked_date = str_at(freshness, "checkedDate");
    let age = freshness
        .get("ageSeconds")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let threshold = freshness
        .get("thresholdSeconds")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let label = match status {
        "fresh" => format!("Fresh · {source} · checked {checked_at}"),
        "stale" => format!("Stale · {source} · excluded"),
        "curated" if threshold > 0 && age > threshold => {
            format!("Curated · older than 7 days · checked {checked_date}")
        }
        "curated" => format!("Curated · checked {checked_date}"),
        other => format!("{other} · {source}"),
    };
    format!(
        "<span class=\"badge freshness-badge freshness-{cls}\" data-freshness-status=\"{status}\" data-freshness-source=\"{source}\">{label}</span>",
        cls = esc(status),
        status = esc(status),
        source = esc(source),
        label = esc(&label)
    )
}

fn status_pill(status: &str) -> String {
    let modifier = match status {
        "configured" | "settled" | "ok" => "positive",
        "pending-approval" | "pending-key" | "settlement_attempted" => "pending",
        "public-fallback" => "fallback",
        s if s.starts_with("settlement_pending") || s.starts_with("settlement_unknown") => "warn",
        "error" => "danger",
        _ => "neutral",
    };
    format!(
        "<span class=\"status-pill status-{modifier}\">{text}</span>",
        text = esc(status)
    )
}

fn selected(current: &str, expected: &str) -> &'static str {
    if current.eq_ignore_ascii_case(expected) {
        "selected"
    } else {
        ""
    }
}

fn quote_query(params: &QuoteParams) -> String {
    format!(
        "gpu={}&hours={}&variant={}&billing={}",
        params.gpu, params.hours, params.variant, params.billing
    )
}

fn quote_path(params: &QuoteParams) -> String {
    format!("/api/quote?{}", quote_query(params))
}

fn raw_form_value(raw_query: Option<&str>, name: &str, default: &str) -> String {
    if let Some(q) = raw_query {
        for pair in q.split('&').filter(|p| !p.is_empty()) {
            let (raw_key, raw_val) = pair.split_once('=').unwrap_or((pair, ""));
            if form_decode(raw_key) == name {
                return form_decode(raw_val);
            }
        }
    }
    default.to_string()
}

fn code_block(label: &str, command: &str) -> String {
    format!(
        "<div class=\"code-block\"><div class=\"code-head\"><span>{label}</span><button type=\"button\" class=\"copy-btn js-only\" aria-label=\"Copy command\">Copy</button></div><pre><code>{code}</code></pre></div>",
        label = esc(label),
        code = esc(command)
    )
}

#[derive(Clone, Debug)]
pub(crate) struct PageViewer {
    pub email: String,
    pub csrf_token: String,
}

fn layout_with_viewer(
    title: &str,
    active: &str,
    description: &str,
    body_class: &str,
    content: &str,
    viewer: Option<&PageViewer>,
) -> String {
    let is_active = |href: &str| if active == href { " aria-current=\"page\"" } else { "" };
    let docs_hub_active = matches!(active, "/docs" | "/receipts");

    let auth_actions = match viewer {
        Some(v) => format!(
            "<a href=\"/dashboard\" class=\"data-badge\" aria-current=\"{dc}\" title=\"{full}\"><span class=\"live-dot\" aria-hidden=\"true\"></span>Dashboard</a><a href=\"/dashboard\" class=\"nav-email\" title=\"{full}\">{email}</a><form method=\"post\" action=\"/logout\" class=\"nav-logout-form\"><input type=\"hidden\" name=\"_csrf\" value=\"{csrf}\"><button type=\"submit\" class=\"nav-logout-btn\">Logout</button></form>",
            dc = if active == "/dashboard" { "page" } else { "false" },
            full = esc(&v.email),
            email = esc(&v.email),
            csrf = esc(&v.csrf_token),
        ),
        None => format!(
            "<a class=\"data-badge\" href=\"/dashboard\"{dc} title=\"API Keys &amp; account dashboard\"><span class=\"live-dot\" aria-hidden=\"true\"></span>Dashboard</a><a class=\"nav-login\" href=\"/login\">Login</a><a class=\"btn btn-primary nav-cta\" href=\"/signup\">Sign up</a>",
            dc = if active == "/dashboard" { " aria-current=\"page\"" } else { "" },
        ),
    };

    let mobile_cls = |href: &str| if active == href { " active" } else { "" };

    format!(
        r##"<!doctype html>
<html lang="en" style="background-color:#070a0f;color:#f4f7fb;color-scheme:dark;">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="description" content="{description}">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{description}">
<meta property="og:type" content="website">
<meta property="og:image" content="https://rackcite.sieralabs.com/assets/banner.jpg">
<meta name="twitter:card" content="summary_large_image">
<meta name="theme-color" content="#070a0f">
<link rel="icon" type="image/png" href="/assets/logo-mark.png">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
<link href="https://fonts.googleapis.com/css2?family=Bricolage+Grotesque:wght@600;700;800&family=Inter:wght@400;500;600;700&family=JetBrains+Mono:wght@400;500;600;700&display=swap" rel="stylesheet">
<title>{title}</title>
<style>{css}</style>
</head>
<body class="{body_class}" style="background-color:#070a0f;color:#f4f7fb;">
<a class="skip-link" href="#main">Skip to content</a>
<header class="site-header">
  <div class="nav-inner">
    <a class="brand" href="/" aria-label="RackCite home">
      <span class="logo-tile"><img src="/assets/logo-mark.png" alt="" width="24" height="20"></span>
      <span class="brand-name">RackCite<span class="brand-dot">.</span></span>
    </a>
    <nav class="nav-links" aria-label="Primary">
      <a href="/console"{c_console}>Console</a>
      <a href="/fixing"{c_fixing}>Fixing</a>
      <a href="/accuracy"{c_accuracy}>Accuracy</a>
      <div class="nav-mega-wrap" data-mega-wrap>
        <button type="button" class="nav-mega-trigger{docs_active_cls}" data-mega-trigger aria-expanded="false" aria-controls="docs-mega-panel">
          <span>Docs</span>
          <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 4.5 6 7.5 9 4.5"/></svg>
        </button>
        <div id="docs-mega-panel" class="nav-mega-panel" aria-label="Documentation and developer surfaces">
          <div class="nav-mega-col">
            <div class="nav-mega-label">Documentation</div>
            <a href="/docs"{c_docs}><strong>API &amp; Agent Guide</strong><span>x402 v2 exact flow, parameters, errors, and curl quick starts</span></a>
            <a href="/docs#freshness"><strong>Methodology &amp; Freshness</strong><span>Comparable-only rules, SHA-256 hashes, and provider SLA</span></a>
            <a href="/openapi.json"><strong>OpenAPI 3.1 JSON</strong><span>Machine-readable schema with x-payment-info metadata</span></a>
            <a href="/llms.txt"><strong>llms.txt</strong><span>Compact discovery guide for autonomous agents</span></a>
          </div>
          <div class="nav-mega-col">
            <div class="nav-mega-label">Developers &amp; Ledger</div>
            <a href="/receipts"{c_receipts}><strong>Receipts Ledger</strong><span>Mainnet settlements and labelled testnet proof records</span></a>
            <a href="/mcp"><strong>MCP Endpoint</strong><span>POST /mcp tools: catalog, preview, replay, fixing, live</span></a>
            <a href="/api/live/feed"><strong>Live Feed JSON</strong><span>Ticker set, counters, fixing sparkline, and real events</span></a>
            <a href="/status"><strong>Status JSON</strong><span>Provider freshness and runtime health snapshots</span></a>
          </div>
        </div>
      </div>
      <a href="/pricing"{c_pricing}>Pricing</a>
      <a href="/receipts" class="nav-link-secondary"{c_receipts_s}>Receipts</a>
    </nav>
    <div class="nav-actions">{auth_actions}</div>
  </div>
</header>
<main id="main" class="container main-stack">
{content}
</main>
<footer class="site-footer">
  <div class="container">
    <div class="footer-inner">
      <div class="footer-brand">
        <span class="footer-logo-tile"><img src="/assets/logo-mark.png" alt="RackCite logo" width="32" height="26"></span>
        <div><strong>RackCite<span class="brand-dot">.</span></strong><p class="muted">Sourced comparable GPU quotes across the full catalog. Every price cited, paid per query via x402 on Monad (primary) or Base (second rail).</p></div>
      </div>
      <div class="footer-links">
        <a href="/console">Console</a>
        <a href="/pricing">Pricing</a>
        <a href="/fixing">Fixing history</a>
        <a href="/accuracy">Accuracy</a>
        <a href="/receipts">Receipts</a>
        <a href="/docs">Docs</a>
        <a href="/api/live/feed">Live feed JSON</a>
        <a href="/status">Status JSON</a>
        <a href="/openapi.json">OpenAPI</a>
      </div>
    </div>
    <div class="footer-bottom mono"><span>Monad eip155:143 primary · Base eip155:8453 second</span><span>x402 v2 exact · 0.02 USDC per query</span></div>
  </div>
</footer>
<nav class="mobile-bottom-nav" aria-label="Mobile navigation">
  <a class="mobile-bottom-item{m_home}" href="/">
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 10.5 12 3l9 7.5"/><path d="M5 9.5V20h14V9.5"/></svg>
    <span>Home</span>
  </a>
  <a class="mobile-bottom-item{m_console}" href="/console">
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/></svg>
    <span>Console</span>
  </a>
  <a class="mobile-bottom-item{m_fixing}" href="/fixing">
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 19V5M9 19v-6M14 19v-9M19 19v-4"/></svg>
    <span>Fixing</span>
  </a>
  <a class="mobile-bottom-item{m_docs}" href="/docs">
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20"/><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z"/></svg>
    <span>Docs</span>
  </a>
  <a class="mobile-bottom-item{m_pricing}" href="/pricing">
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 2v20M17 5H9.5a3.5 3.5 0 0 0 0 7h5a3.5 3.5 0 0 1 0 7H6"/></svg>
    <span>Pricing</span>
  </a>
</nav>
<script>{js}</script>
</body>
</html>"##,
        title = esc(title),
        description = esc(description),
        body_class = esc(body_class),
        css = CSS,
        js = JS,
        content = content,
        auth_actions = auth_actions,
        c_console = is_active("/console"),
        c_fixing = is_active("/fixing"),
        c_accuracy = is_active("/accuracy"),
        c_docs = is_active("/docs"),
        c_receipts = is_active("/receipts"),
        c_receipts_s = is_active("/receipts"),
        c_pricing = is_active("/pricing"),
        docs_active_cls = if docs_hub_active { " active" } else { "" },
        m_home = mobile_cls("/"),
        m_console = mobile_cls("/console"),
        m_fixing = mobile_cls("/fixing"),
        m_docs = mobile_cls("/docs"),
        m_pricing = mobile_cls("/pricing"),
    )
}

/// Render per-provider freshness derived at request time (never hardcoded).
fn provider_freshness_table(freshness: &Value) -> String {
    let rows: String = freshness
        .get("providers")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|p| {
                    let live_fetch = p.get("liveFetch").and_then(Value::as_bool).unwrap_or(false);
                    let source = if live_fetch {
                        "live-api + curated fallback"
                    } else {
                        str_at(p, "sourceType")
                    };
                    format!(
                        "<tr><td data-label=\"Provider\"><strong>{provider}</strong></td><td data-label=\"Source type\" class=\"mono\">{source}</td><td data-label=\"Rows\" class=\"mono\">{rows}</td><td data-label=\"Variants\" class=\"mono\">{variants}</td><td data-label=\"Newest checkedAt\" class=\"mono small-mono\">{newest}</td><td data-label=\"Oldest checkedAt\" class=\"mono small-mono\">{oldest}</td><td data-label=\"Labelled (&gt;7d)\" class=\"mono\">{labelled}</td><td data-label=\"Excluded (&gt;30d / stale)\" class=\"mono\">{excluded}</td><td data-label=\"State\" class=\"mono\">{state}</td></tr>",
                        provider = esc(str_at(p, "provider")),
                        source = esc(source),
                        rows = p.get("rowCount").and_then(Value::as_u64).unwrap_or(0),
                        variants = p.get("variantCount").and_then(Value::as_u64).unwrap_or(0),
                        newest = esc(p.get("newestCheckedAt").and_then(Value::as_str).unwrap_or("—")),
                        oldest = esc(p.get("oldestCheckedAt").and_then(Value::as_str).unwrap_or("—")),
                        labelled = p.get("labelledCuratedCount").and_then(Value::as_u64).unwrap_or(0),
                        excluded = p.get("excludedCount").and_then(Value::as_u64).unwrap_or(0),
                        state = esc(p.get("freshnessState").and_then(Value::as_str).unwrap_or("—")),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    format!(
        "<div class=\"panel table-panel\"><table class=\"data-table\"><thead><tr><th>Provider</th><th>Source type</th><th>Rows</th><th>Variants</th><th>Newest checkedAt</th><th>Oldest checkedAt</th><th>Labelled (&gt;7d)</th><th>Excluded (&gt;30d / stale)</th><th>State</th></tr></thead><tbody>{rows}</tbody></table></div>"
    )
}

pub(crate) fn landing_page(
    replay: &Value,
    snapshot_rows: &[QuoteRow],
    price_atomic: &str,
    viewer: Option<&PageViewer>,
    live_feed: &Value,
) -> String {
    let gpu = str_at(replay, "gpu");
    let variant = str_at(replay, "variant");
    let billing = str_at(replay, "billing");
    let hours = replay.get("hours").and_then(Value::as_u64).unwrap_or(168);
    let params = QuoteParams {
        gpu: gpu.to_string(),
        hours,
        variant: variant.to_string(),
        billing: billing.to_string(),
    };
    let quote_href = quote_path(&params);
    let quotes = replay
        .get("quotes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let rejected = replay
        .get("rejectedQuotes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let checked_at = quotes
        .first()
        .map(|q| str_at(q, "checkedAt"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| str_at(replay, "generatedAt"));
    let checked_date = short_prefix(checked_at, 10);

    let (verdict_body, mobile_verdict) = match (quotes.first(), quotes.get(1)) {
        (Some(winner), Some(runner)) => {
            let winner_name = str_at(winner, "provider");
            let runner_name = str_at(runner, "provider");
            let savings = money(&replay["savingsVsMostExpensiveUsd"]);
            let body = format!(
                r##"<article class="hero-proof-card verdict-card" aria-labelledby="verdict-title">
  <span class="hero-proof-scan" aria-hidden="true"></span>
  <div class="hero-proof-head">
    <span class="hero-proof-badge">
      <span class="hero-gpu-leds" aria-hidden="true"><i></i><i></i><i></i><i></i></span>
      VERIFIED COMPARABLE QUOTE · {gpu} {variant} · {billing}
    </span>
    <a href="/api/replay" class="hero-proof-link">Inspect replay JSON ↗</a>
  </div>
  <div class="hero-proof-grid">
    <div class="hero-proof-cell">
      <span class="hero-proof-label">#01 Comparable Leader</span>
      <strong class="hero-proof-value" id="verdict-title">{winner}</strong>
      <span class="hero-proof-sub">{freshness_badge}</span>
    </div>
    <div class="hero-proof-cell">
      <span class="hero-proof-label">Rate &amp; {hours}h Total</span>
      <strong class="hero-proof-value mono ember-val">{rate}<small>/h</small></strong>
      <span class="hero-proof-sub">{total} total · {variant} · {billing}</span>
    </div>
    <div class="hero-proof-cell">
      <span class="hero-proof-label">Saves vs {runner}</span>
      <strong class="hero-proof-value mono sage-val">{savings}</strong>
      <span class="hero-proof-sub">vs {runner_total} ({runner})</span>
    </div>
  </div>
  <div class="hero-proof-footer">
    <p class="hero-proof-disclosure"><strong>Example snapshot · checked {date} · not a live quote.</strong> {verbatim} <a class="text-link-inline" href="{quote_href}">Paid quote challenge (HTTP 402)</a></p>
    <div class="hero-proof-ctas">
      <a class="btn btn-secondary btn-compact" href="/console">Open console</a>
      <a class="btn btn-ghost btn-compact" href="/fixing">Fixing ledger</a>
    </div>
  </div>
</article>"##,
                winner = esc(winner_name),
                runner = esc(runner_name),
                gpu = esc(gpu),
                variant = esc(variant),
                billing = esc(billing),
                date = esc(checked_date),
                hours = hours,
                rate = money(&winner["pricePerHourUsd"]),
                total = money(&winner["totalUsd"]),
                runner_total = money(&runner["totalUsd"]),
                savings = savings,
                verbatim = esc(str_at(replay, "verdict")),
                quote_href = esc(&quote_href),
                freshness_badge = freshness_badge(&replay["freshness"]),
            );
            let bar = format!(
                r##"<div class="mobile-verdict" role="region" aria-label="Example verdict summary">
  <div class="mobile-verdict-copy"><span>Example · not live</span><strong>{winner} <b class="lime mono">{rate}/h</b></strong><small>Saves {savings} vs {runner}</small></div>
  <a class="btn btn-primary btn-compact" href="/api/replay">Free replay</a>
</div>"##,
                winner = esc(winner_name),
                rate = money(&winner["pricePerHourUsd"]),
                savings = savings,
                runner = esc(runner_name),
            );
            (body, bar)
        }
        _ => (
            "<article class=\"panel verdict-card\"><h2>No comparable replay rows returned</h2><p class=\"muted\">The replay payload did not include ranked quotes.</p></article>".to_string(),
            String::new(),
        ),
    };

    let mut rows_html = String::new();
    for (idx, q) in quotes.iter().enumerate() {
        let provider = str_at(q, "provider");
        let rank_badge = if idx == 0 {
            "<span class=\"mini-badge\">Cheapest</span>"
        } else {
            ""
        };
        rows_html.push_str(&format!(
            r##"<tr class="{row_class}">
  <td data-label="Provider"><div class="provider-cell"><strong>{provider}</strong>{rank_badge}</div></td>
  <td data-label="Variant" class="mono">{variant}</td>
  <td data-label="Billing"><span class="mono">{billing}</span></td>
  <td data-label="$/h" class="price-cell mono">{rate}<small>/h</small></td>
  <td data-label="Total {hours}h" class="mono">{total}</td>
  <td data-label="Source">{source}</td>
  <td data-label="checkedAt" class="mono small-mono">{checked}</td>
  <td data-label="snapshotHash">{hash}</td>
</tr>"##,
            row_class = if idx == 0 { "winner-row" } else { "" },
            provider = esc(provider),
            rank_badge = rank_badge,
            variant = esc(str_at(q, "variant")),
            billing = esc(str_at(q, "billing")),
            rate = money(&q["pricePerHourUsd"]),
            hours = hours,
            total = money(&q["totalUsd"]),
            source = external_source_link(str_at(q, "sourceUrl")),
            checked = esc(str_at(q, "checkedAt")),
            hash = hash_html(str_at(q, "snapshotHash")),
        ));
    }

    let mut passages_html = String::new();
    for q in &quotes {
        passages_html.push_str(&format!(
            "<li><strong>{provider} {variant}</strong> <span class=\"badge\">{kind}</span><p class=\"passage-text\">“{passage}”</p><code class=\"block-hash\">{hash}</code></li>",
            provider = esc(str_at(q, "provider")),
            variant = esc(str_at(q, "variant")),
            kind = esc(str_at(q, "sourcePassageKind")),
            passage = esc(str_at(q, "sourcePassage")),
            hash = esc(str_at(q, "snapshotHash")),
        ));
    }

    let mut rejected_rows = String::new();
    for r in &rejected {
        let reasons = r
            .get("rejectionReasons")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| format!("<li><code>{}</code></li>", esc(s)))
                    .collect::<String>()
            })
            .unwrap_or_default();
        rejected_rows.push_str(&format!(
            r##"<tr>
  <td data-label="Provider"><strong>{provider}</strong></td>
  <td data-label="Variant" class="mono">{variant}</td>
  <td data-label="Billing" class="mono">{billing}</td>
  <td data-label="$/h" class="mono">{rate}<small>/h</small></td>
  <td data-label="Total" class="mono">{total}</td>
  <td data-label="Why rejected" class="reasons-cell"><ul class="reason-list">{reasons}</ul></td>
  <td data-label="Source">{source}</td>
  <td data-label="snapshotHash">{hash}</td>
</tr>"##,
            provider = esc(str_at(r, "provider")),
            variant = esc(str_at(r, "variant")),
            billing = esc(str_at(r, "billing")),
            rate = money(&r["pricePerHourUsd"]),
            total = money(&r["totalUsd"]),
            reasons = reasons,
            source = external_source_link(str_at(r, "sourceUrl")),
            hash = hash_html(str_at(r, "snapshotHash")),
        ));
    }

    let evidence_strip = if snapshot_rows.is_empty() {
        "<div class=\"empty-state\"><strong>No gateway snapshot rows stored yet</strong><p>This evidence strip only renders rows returned by <code>snapshot_store.load()</code>. No gateway-refreshed price has been persisted here yet; curated replay figures above are labelled separately.</p></div>".to_string()
    } else {
        let cards = snapshot_rows
            .iter()
            .map(|row| {
                let provider_lower = row.provider.to_ascii_lowercase();
                let caveat = if provider_lower.contains("lambda") {
                    "per-GPU price from the HGX H100 node row"
                } else if provider_lower.contains("vast") {
                    "typical marketplace rate"
                } else {
                    "gateway-refreshed provider snapshot row"
                };
                let evidence = row.evidence_id.as_deref().map(|id| {
                    format!(
                        "<span class=\"mono wrap-anywhere\" title=\"{full}\">{short}…</span>",
                        full = esc(id),
                        short = esc(short_prefix(id, 12))
                    )
                }).unwrap_or_else(|| "<span class=\"muted\">evidenceId not supplied</span>".to_string());
                format!(
                    r##"<article class="evidence-card">
  <div class="evidence-head"><strong>{provider}</strong><span class="badge mono">{variant} · {billing}</span></div>
  <p class="evidence-price mono">${price:.2}<small>/GPU·h</small></p>
  <p class="evidence-caveat">{caveat}</p>
  <dl class="mini-meta"><div><dt>checkedAt</dt><dd class="mono">{checked}</dd></div><div><dt>evidenceId</dt><dd>{evidence}</dd></div></dl>
  <div class="evidence-source">{source}</div>
</article>"##,
                    provider = esc(&row.provider),
                    variant = esc(&row.variant),
                    billing = esc(&row.billing),
                    price = row.price_per_hour_usd,
                    caveat = caveat,
                    checked = esc(&row.checked_at),
                    evidence = evidence,
                    source = external_source_link(&row.source_url),
                )
            })
            .collect::<String>();
        format!("<div class=\"evidence-grid\">{cards}</div>")
    };

    let (gpu_count, variant_count) = catalog::catalog_count();
    let provider_freshness = crate::compare::provider_freshness_json(crate::accounts::now_unix());
    let provider_freshness_rows = provider_freshness_table(&provider_freshness);
    let catalog_chips: String = catalog::gpu_list()
        .into_iter()
        .map(|g| {
            format!(
                "<a class=\"badge mono\" href=\"/console?gpu={gpu}\">{label}</a>",
                gpu = esc(g),
                label = esc(g)
            )
        })
        .collect();

    let fixing_count = live_feed
        .get("fixingSparkline")
        .and_then(|s| s.get("points"))
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let hero_pill_text = if fixing_count == 1 {
        format!(
            "LIVE · {gpu_count} GPU models ({variant_count} variants) · 1 H100 fixing · Monad eip155:143"
        )
    } else if fixing_count > 1 {
        format!(
            "LIVE · {gpu_count} GPU models ({variant_count} variants) · {fixing_count} H100 fixings · Monad eip155:143"
        )
    } else {
        format!(
            "LIVE · {gpu_count} GPU models ({variant_count} variants) · Monad eip155:143"
        )
    };
    let hero_gpu_options: String = catalog::gpu_list()
        .into_iter()
        .map(|g| {
            format!(
                "<option value=\"{g}\"{sel}>{g}</option>",
                g = esc(g),
                sel = if g == gpu { " selected" } else { "" },
            )
        })
        .collect();
    let live_board = live_board_section(live_feed);
    let content = format!(
        r##"
<div class="hero-zone">
<section class="chainlens-hero" id="overview" aria-label="Hero overview">
  <div class="hero-three-stage hero-stage" aria-hidden="true">
    <div class="hero-chip hero-chip-a mono">H100 · SXM</div>
    <div class="hero-canvas" id="hero-canvas"></div>
    <svg class="hero-radar-fallback" viewBox="0 0 1280 560" preserveAspectRatio="xMidYMid slice" fill="none">
      <path d="M0 440 L1280 440 M0 480 L1280 480 M0 390 L1280 390" stroke="rgba(34,211,238,0.09)"/>
      <path d="M220 320 L380 390 L220 460 L60 390 Z" stroke="rgba(34,211,238,0.18)"/>
      <path d="M1060 320 L1220 390 L1060 460 L900 390 Z" stroke="rgba(52,211,153,0.16)"/>
      <rect x="170" y="370" width="24" height="24" rx="4" stroke="rgba(34,211,238,0.22)"/>
      <rect x="1086" y="370" width="24" height="24" rx="4" stroke="rgba(52,211,153,0.22)"/>
    </svg>
  </div>
  <div class="hero-vignette" aria-hidden="true"></div>
  <div class="hero-foreground">
    <div class="hero-live-pill">
      <span class="live-dot" aria-hidden="true"></span>
      <span data-hero-pill-text data-gpu-count="{gpu_count}" data-variant-count="{variant_count}">{hero_pill_text}</span>
    </div>
    <p class="eyebrow eyebrow-ember">GPU rental intelligence for agents</p>
    <h1>
      <span class="hero-static-line">Know the cheapest</span>
      <span class="hero-cycle-wrap" data-hero-cycle>
        <span class="hero-cycle-word hero-cycle-sizer" aria-hidden="true">GPU quote before you rent.</span>
        <span class="hero-cycle-word hero-cycle-active" data-cycle-item>GPU quote before you rent.</span>
        <span class="hero-cycle-word" data-cycle-item hidden>every row cited &amp; hashed.</span>
        <span class="hero-cycle-word" data-cycle-item hidden>same variant, same billing.</span>
      </span>
    </h1>
    <p class="hero-subtitle">Compare H100, H200, B200, A100, RTX 4090 and all {gpu_count} GPU models ({variant_count} variants) — same variant, same billing, every row sourced and settled at 0.02 USDC via x402 on Monad or Base.</p>

    <form class="hero-trace-bar" method="get" action="/console" aria-label="Quick GPU quote check">
      <label class="sr-only" for="hero-gpu">GPU model</label>
      <select id="hero-gpu" name="gpu" aria-label="GPU model">{hero_gpu_options}</select>
      <span class="bar-divider" aria-hidden="true"></span>
      <label class="sr-only" for="hero-hours">Rental hours</label>
      <input id="hero-hours" name="hours" type="number" min="1" max="8760" value="{hours}" aria-label="Hours" />
      <span class="bar-unit mono">hrs</span>
      <button type="submit" class="btn btn-primary hero-bar-btn">Check Quote →</button>
    </form>

    <div class="hero-subactions">
      <span>Free preview · Zero wallet connect · HTTP 402 · x402 v2 exact</span>
      <a class="text-action" href="#live-board-title">Explore live board ↓</a>
      <a class="text-action" href="/dashboard">API dashboard →</a>
      <a class="text-action" href="/api/catalog">Catalog JSON ↗</a>
    </div>

    {verdict_body}

    <div class="sponsors-strip" aria-label="Settlement rails and verification">
      <span class="sponsors-label">Built for agents</span>
      <span class="sponsor-badge mono"><i class="sp-dot ember"></i>Monad · eip155:143</span>
      <span class="sponsor-badge mono"><i class="sp-dot blue"></i>Base · eip155:8453</span>
      <span class="sponsor-badge mono"><i class="sp-dot sage"></i>x402 v2 exact · 0.02 USDC</span>
      <span class="sponsor-badge mono"><i class="sp-dot cream"></i>SHA-256 Fixings</span>
    </div>
  </div>
</section>
</div>
<script type="module">{hero_js}</script>

{live_board}

<section class="section-block" aria-labelledby="compare-title">
  <div class="section-heading"><div><span class="eyebrow">Comparable set</span><h2 id="compare-title">Same variant, same billing mode, ranked</h2></div><p class="section-note">{gpu} · {variant} · {billing} · {hours}h</p></div>
  <div class="panel table-panel">
    <table class="data-table">
      <thead><tr><th>Provider</th><th>Variant</th><th>Billing</th><th>$/h</th><th>Total {hours}h</th><th>Source</th><th>checkedAt</th><th>snapshotHash</th></tr></thead>
      <tbody>{rows_html}</tbody>
    </table>
  </div>
  <details class="evidence-details"><summary>Verbatim source passages and full SHA-256 hashes ({quote_count})</summary><ul class="passage-list">{passages_html}</ul></details>
</section>


<section class="section-block" aria-labelledby="flow-title">
  <div class="section-heading"><div><span class="eyebrow">One system, four verbs</span><h2 id="flow-title">Ask. Compare. Pay. Verify.</h2></div><span class="monad-badge mono">eip155:143</span></div>
  <ol class="steps-grid">
    <li class="panel step-card"><span class="step-num mono">01 · ASK</span><h3>Ask for a GPU</h3><p><code>GET /api/preview?gpu=H100&amp;variant=SXM&amp;hours=168</code></p><p class="muted">Free real cheapest verdict, limited fields.</p></li>
    <li class="panel step-card"><span class="step-num mono">02 · COMPARE</span><h3>Compare comparable-only</h3><p><code>same variant · same billing · sourced</code></p><p class="muted">Cheaper non-comparable rows are rejected with reasons, never ranked.</p></li>
    <li class="panel step-card"><span class="step-num mono">03 · PAY</span><h3>Pay the 402</h3><p><code>GET /api/quote → 402 → 0.02 USDC</code></p><p class="muted">x402 v2 exact on Monad (primary, eip155:143) or Base (second rail, eip155:8453). No account required to pay; optional API keys link usage.</p></li>
    <li class="panel step-card"><span class="step-num mono">04 · VERIFY</span><h3>Verify the receipt</h3><p><code>receipt.txHash → Monad RPC</code></p><p class="muted">Source passage + SHA-256 snapshot hash recompute from the row.</p></li>
  </ol>
</section>

<section class="section-block" aria-labelledby="proof-live-title">
  <div class="section-heading"><div><span class="eyebrow">Proof, not promises</span><h2 id="proof-live-title">Everything here is real and callable</h2></div><span class="badge badge-lime">live</span></div>
  <div class="panel table-panel"><table class="data-table">
    <thead><tr><th>Surface</th><th>Where</th><th>Status</th></tr></thead>
    <tbody>
      <tr><td><strong>Free verdict preview</strong></td><td><a class="text-link mono" href="/api/preview?gpu=H100&amp;variant=SXM&amp;hours=168">/api/preview</a></td><td><span class="badge badge-lime">live</span></td></tr>
      <tr><td><strong>Deterministic replay + hashes</strong></td><td><a class="text-link mono" href="/api/replay">/api/replay</a></td><td><span class="badge badge-lime">live</span></td></tr>
      <tr><td><strong>GPU catalog</strong></td><td><a class="text-link mono" href="/api/catalog">/api/catalog</a></td><td><span class="badge badge-lime">live · {gpu_count} models</span></td></tr>
      <tr><td><strong>Paid quote challenge</strong></td><td><code class="mono">curl -i 'https://rackcite.sieralabs.com{quote_href_esc}'</code></td><td><span class="badge badge-violet">402 · 0.02 USDC</span></td></tr>
      <tr><td><strong>Agent surface</strong></td><td><a class="text-link mono" href="/mcp">/mcp</a> · <a class="text-link mono" href="/llms.txt">/llms.txt</a> · <a class="text-link mono" href="/.well-known/x402">/.well-known/x402</a></td><td><span class="badge badge-lime">live</span></td></tr>
      <tr><td><strong>Receipts</strong></td><td><a class="text-link mono" href="/receipts">/receipts</a></td><td><span class="badge">mainnet empty · testnet proof labelled</span></td></tr>
      <tr><td><strong>Accuracy + status</strong></td><td><a class="text-link mono" href="/api/accuracy">/api/accuracy</a> · <a class="text-link mono" href="/status">/status</a></td><td><span class="badge">honest status</span></td></tr>
    </tbody></table></div>
</section>

<section class="section-block" aria-labelledby="pricing-title">
  <div class="section-heading"><div><span class="eyebrow">Price ladder</span><h2 id="pricing-title">Free verdict. Cited ranking per query.</h2></div><span class="monad-badge mono">pay per call · no subscription</span></div>
  <div class="pricing-grid">
    <article class="panel pricing-card"><span class="badge badge-lime">FREE</span><h3>Preview verdict</h3><p class="pricing-price mono">$0</p><p class="muted">Real cheapest comparable provider, $/h, total, savings. Ranking and sources locked.</p><div class="cta-row"><a class="btn btn-secondary" href="/console">Open preview</a></div></article>
    <article class="panel pricing-card pricing-featured"><span class="badge badge-violet">PAID · x402</span><h3>Full cited ranking</h3><p class="pricing-price mono">0.02 USDC</p><p class="muted">Every comparable + rejected row, sourceUrl, sourcePassage, snapshotHash, receipt.</p><div class="cta-row"><a class="btn btn-primary" href="/pricing">See pricing details</a></div></article>
    <article class="panel pricing-card"><span class="badge mono">FIXINGS</span><h3>Fixing history</h3><p class="pricing-price mono">Live</p><p class="muted">Hash-chained dated fixings on <a class="text-link" href="/fixing">/fixing</a>. History begins at first recorded snapshot; alerts are not live.</p><div class="cta-row"><a class="btn btn-ghost" href="/fixing">Inspect fixings</a></div></article>
  </div>
</section>

<section class="why-monad-card panel" aria-labelledby="why-monad-title">
  <div class="why-monad-copy">
    <span class="eyebrow eyebrow-lime">Why Monad</span>
    <h2 id="why-monad-title">Settlement at the speed of an API call.</h2>
    <p class="lead">Sub-second finality makes per-call x402 settlement feel like an ordinary API round trip, and agents pay in the same USDC used across Monad DeFi — no account or API key on either side.</p>
  </div>
  <div class="why-monad-grid">
    <div class="why-point"><span class="why-k mono">eip155:143</span><strong>Monad mainnet · primary rail</strong><small>Sub-second finality · native USDC settlement</small></div>
    <div class="why-point"><span class="why-k mono">0.02 USDC</span><strong>Fixed per paid query</strong><small>20000 atomic units · no subscription</small></div>
    <div class="why-point"><span class="why-k mono">eip155:8453</span><strong>Base mainnet · second rail</strong><small>Same payTo · no account required to pay</small></div>
  </div>
</section>

<section class="section-block" aria-labelledby="catalog-title">
  <div class="section-heading"><div><span class="eyebrow">GPU catalog</span><h2 id="catalog-title">{gpu_count} GPU models · {variant_count} variants</h2></div><a class="text-link mono" href="/api/catalog">/api/catalog</a></div>
  <p class="muted">Live RunPod and Vast.ai pricing where mapped, plus curated Lambda, Hyperstack and Shadeform 1x GPU snapshots. Every comparison stays comparable-only: exact variant and billing match, sourced and timestamped. Pick a model to open it in the console.</p>
  <div class="panel">
    <div class="chip-grid">{catalog_chips}</div>
  </div>
</section>

<section class="section-block" aria-labelledby="providers-title">
  <div class="section-heading"><div><span class="eyebrow">Sources &amp; freshness</span><h2 id="providers-title">Provider freshness</h2></div><a class="text-link mono" href="/status">/status · providers</a></div>
  <p class="muted">Per-provider row counts, source type, newest/oldest <code>checkedAt</code> and stale/excluded counts derived at request time from <code>data/quotes.json</code> and catalog live mappings — never hardcoded. Curated rows older than 7 days stay included but labelled; older than 30 days they are excluded. <a class="text-link" href="/docs#freshness">Freshness SLA</a> · <a class="text-link" href="/accuracy">per-provider accuracy</a>.</p>
  {provider_freshness_rows}
</section>

<section class="section-block muted-section" aria-labelledby="rejected-title">
  <div class="section-heading"><div><span class="eyebrow">Excluded from ranking</span><h2 id="rejected-title">Rejected quotes are cheaper — and not comparable</h2></div><span class="badge">rejectedQuotes: {rejected_count}</span></div>
  <p class="muted">Different PCIe variants or reserved billing can look cheaper on a price-only feed. RackCite never mixes them into the ranking; each row explains why in <code>rejectionReasons</code>.</p>
  <div class="panel table-panel muted-panel">
    <table class="data-table rejected-table">
      <thead><tr><th>Provider</th><th>Variant</th><th>Billing</th><th>$/h</th><th>Total</th><th>rejectionReasons</th><th>Source</th><th>snapshotHash</th></tr></thead>
      <tbody>{rejected_rows}</tbody>
    </table>
  </div>
</section>

<section class="section-block" aria-labelledby="evidence-title">
  <div class="section-heading"><div><span class="eyebrow">Research gateway evidence</span><h2 id="evidence-title">Refreshed provider snapshots</h2></div><a class="text-link" href="/status">Status JSON</a></div>
  <p class="muted">Context only — not ranked. A typical marketplace rate (Vast.ai) is not a bookable comparable on-demand quote, and a per-GPU node price (Lambda) is not a single-GPU rental; neither enters the ranking above until it carries a verbatim source passage with matching variant and billing mode. That is why a lower evidence number never silently beats the verdict.</p>
  {evidence_strip}
</section>

<section class="proof-strip" aria-label="Payment and settlement proof">
  <div class="proof-item"><span class="proof-label">Price</span><strong class="mono lime-text">0.02 USDC</strong><small>per paid query</small></div>
  <div class="proof-item"><span class="proof-label">Network</span><strong class="mono">Monad</strong><span class="monad-badge mono">eip155:143</span></div>
  <div class="proof-item"><span class="proof-label">Protocol</span><strong class="mono">x402 v2</strong><small class="mono">scheme: exact</small></div>
  <div class="proof-item"><span class="proof-label">Settlement</span><strong>On-chain receipt</strong><small>txHash + <code>PAYMENT-RESPONSE</code></small></div>
</section>

<section class="split-feature">
  <div class="panel discovery-card">
    <span class="eyebrow eyebrow-ember">Agent &amp; developer discovery</span>
    <h2>One engine, callable everywhere.</h2>
    <p class="muted">Plug RackCite straight into autonomous agents, CI checks, or Python/TypeScript backends with zero scraping.</p>
    <div class="discovery-list">
      <a class="discovery-row" href="/mcp"><div><strong>MCP Server</strong><span class="mono">/mcp</span></div><span class="badge badge-sage">live</span></a>
      <a class="discovery-row" href="/llms.txt"><div><strong>Agent Index</strong><span class="mono">/llms.txt</span></div><span class="badge">text</span></a>
      <a class="discovery-row" href="/openapi.json"><div><strong>OpenAPI 3.1 Spec</strong><span class="mono">/openapi.json</span></div><span class="badge">schema</span></a>
      <a class="discovery-row" href="/.well-known/x402"><div><strong>x402 Discovery</strong><span class="mono">/.well-known/x402</span></div><span class="badge badge-violet">x402 v2</span></a>
      <a class="discovery-row" href="/api/catalog"><div><strong>Full GPU Catalog</strong><span class="mono">{gpu_count} models · {variant_count} variants</span></div><span class="badge badge-sage">live</span></a>
    </div>
  </div>
  <div class="panel curl-card">
    <span class="eyebrow">Try it from your terminal</span>
    <h2>Free replay first. Paid data on 402.</h2>
    {curl_replay}
    {curl_challenge}
    <div class="cta-row">
      <a class="btn btn-secondary" href="/console">Preview console</a>
      <a class="btn btn-ghost" href="/docs">Read the docs</a>
    </div>
  </div>
</section>

<section class="section-block" aria-labelledby="how-title">
  <div class="section-heading"><div><span class="eyebrow">HTTP-native payment</span><h2 id="how-title">How 402 works</h2></div><span class="mono muted">{price_atomic} atomic units</span></div>
  <ol class="steps-grid">
    <li class="panel step-card"><span class="step-num mono">01</span><h3>Request the quote</h3><p>Call <code>GET /api/quote</code> with <code>gpu</code>, <code>hours</code>, <code>variant</code>, and <code>billing=on-demand</code>.</p></li>
    <li class="panel step-card"><span class="step-num mono">02</span><h3>Receive HTTP 402</h3><p>Unpaid requests get a <code>PAYMENT-REQUIRED</code> header and JSON body with x402 v2 <code>exact</code> requirements on <code>eip155:143</code> for <code>{price_atomic}</code> atomic USDC (0.02 USDC).</p></li>
    <li class="panel step-card"><span class="step-num mono">03</span><h3>Sign and retry</h3><p>Your x402 client signs USDC EIP-712 authorization and retries with <code>PAYMENT-SIGNATURE</code>. RackCite verifies and settles via the facilitator, failing closed on errors.</p></li>
    <li class="panel step-card"><span class="step-num mono">04</span><h3>Get quotes + receipt</h3><p>A settled response returns ranked quotes, passages, hashes, a persisted <code>receipt</code> object, and base64 <code>PAYMENT-RESPONSE</code>. Mainnet history appears on <a href="/receipts">Receipts</a>.</p></li>
  </ol>
</section>
{mobile_verdict}
"##,
        quote_href_esc = esc(&quote_href),
        hero_js = HERO_JS,
        verdict_body = verdict_body,
        gpu = esc(gpu),
        variant = esc(variant),
        billing = esc(billing),
        hours = hours,
        rows_html = rows_html,
        quote_count = quotes.len(),
        passages_html = passages_html,
        rejected_count = rejected.len(),
        rejected_rows = rejected_rows,
        evidence_strip = evidence_strip,
        gpu_count = gpu_count,
        variant_count = variant_count,
        provider_freshness_rows = provider_freshness_rows,
        catalog_chips = catalog_chips,
        curl_replay = code_block(
            "Free deterministic replay",
            "curl -s https://rackcite.sieralabs.com/api/replay"
        ),
        curl_challenge = code_block(
            "Unpaid x402 challenge (HTTP 402 + PAYMENT-REQUIRED)",
            &format!("curl -i -s 'https://rackcite.sieralabs.com{quote_href}'"),
        ),
        price_atomic = esc(price_atomic),
        mobile_verdict = mobile_verdict,
        live_board = live_board,
        hero_pill_text = esc(&hero_pill_text),
        hero_gpu_options = hero_gpu_options,
    );

    layout_with_viewer(
        "RackCite — Cheapest comparable GPU quotes, cited",
        "/",
        "Before an agent rents a GPU, RackCite compares only matching GPU variant and billing quotes — every row sourced, timestamped, and settled via x402 on Monad (eip155:143, primary) or Base (eip155:8453, second rail).",
        "landing-page",
        &content,
        viewer,
    )
}

fn render_status_summary(status: &Value) -> String {
    let items = [
        ("QuickNode RPC", "quicknode"),
        ("Alchemy RPC", "alchemy"),
        ("Chainstack RPC", "chainstack"),
        ("Fortytwo pass 1", "fortytwo"),
        ("Z.ai pass 2", "zai"),
        ("PostHog analytics", "analytics"),
    ];
    let mut out = String::new();
    for (label, key) in items {
        let entry = &status[key];
        let pill_status = str_at(entry, "status");
        let env_name = str_at(entry, "env");
        out.push_str(&format!(
            "<div class=\"status-chip\"><div><strong>{label}</strong><span class=\"mono chip-env\">{env}</span></div>{pill}</div>",
            label = esc(label),
            env = esc(env_name),
            pill = status_pill(if pill_status.is_empty() { "unknown" } else { pill_status })
        ));
    }
    let gateway = &status["researchGateway"];
    let gw_status = if gateway["configured"].as_bool() == Some(true) {
        "configured"
    } else {
        "pending-key"
    };
    out.push_str(&format!(
        "<div class=\"status-chip\"><div><strong>Research gateway</strong><span class=\"mono chip-env\">RESEARCH_GATEWAY_KEY</span></div>{pill}</div>",
        pill = status_pill(gw_status)
    ));
    out
}

/// Pure error fragment renderer: handlers pair the 400 status with this HTML
/// for both full-page loads and partial swaps.
pub(crate) fn render_preview_error(message: &str) -> (StatusCode, String) {
    (
        StatusCode::BAD_REQUEST,
        format!(
            r##"<section class="panel error-panel" role="alert">
  <div class="error-icon mono" aria-hidden="true">400</div>
  <div><span class="eyebrow">invalid_parameters</span><h2>We couldn’t validate those quote parameters</h2><p class="error-message">{message}</p><p class="muted">Use a catalog <code>gpu</code> (e.g. <code>H100</code>, <code>A100</code>, <code>RTX4090</code> — full list at <a class="text-link" href="/api/catalog">/api/catalog</a>), a <code>variant</code> valid for that GPU, <code>hours</code> between 1 and 8760, and <code>billing=on-demand</code>. Spot and reserved rates are not sourced yet and are rejected before any payment challenge.</p></div>
</section>"##,
            message = esc(message)
        ),
    )
}

/// Pure full-page public console renderer around an already-rendered preview fragment.
pub(crate) fn console_page(
    raw_query: Option<&str>,
    status: &Value,
    fragment: (StatusCode, String),
    viewer: Option<&PageViewer>,
    live_feed: &Value,
) -> (StatusCode, String) {
    let (code, fragment_html) = fragment;
    let gpu_raw = raw_form_value(raw_query, "gpu", "H100");
    let hours_raw = raw_form_value(raw_query, "hours", "168");
    let variant_raw = raw_form_value(raw_query, "variant", "SXM");

    let selected_gpu = catalog::lookup_gpu(&gpu_raw).unwrap_or("H100");
    let gpu_variants = catalog::variants_for(selected_gpu);
    let selected_variant = catalog::lookup_variant(selected_gpu, &variant_raw)
        .map(|v| v.variant)
        .or_else(|| catalog::default_variant(selected_gpu).map(|v| v.variant))
        .unwrap_or("SXM");

    let mut gpu_options = String::new();
    for g in catalog::gpu_list() {
        gpu_options.push_str(&format!(
            "<option value=\"{g}\" {sel}>{g}</option>",
            g = esc(g),
            sel = selected(g, selected_gpu)
        ));
    }
    let mut variant_options = String::new();
    for v in &gpu_variants {
        variant_options.push_str(&format!(
            "<option value=\"{variant}\" {sel}>{variant}</option>",
            variant = esc(v.variant),
            sel = selected(v.variant, selected_variant)
        ));
    }

    let hours_valid = !hours_raw.is_empty()
        && hours_raw.bytes().all(|b| b.is_ascii_digit())
        && hours_raw
            .parse::<u64>()
            .map(|n| (1..=8760).contains(&n))
            .unwrap_or(false);
    let hours_error_hidden = if hours_valid { " hidden" } else { "" };
    let hours_invalid_attr = if hours_valid {
        ""
    } else {
        " aria-invalid=\"true\""
    };
    let hours_error_text = if hours_valid {
        ""
    } else {
        "Hours must be an integer between 1 and 8760 (inclusive)."
    };

    let (gpu_count, variant_count) = catalog::catalog_count();
    let featured_gpus = [
        "H100", "H200", "B200", "A100", "RTX4090", "L40S", "MI300X", "GH200",
    ];
    let mut gpu_chips = String::new();
    for raw_g in featured_gpus {
        if let Some(canon) = catalog::lookup_gpu(raw_g) {
            let def_variant = catalog::default_variant(canon).map(|v| v.variant).unwrap_or("SXM");
            let is_active = canon == selected_gpu;
            let chip_cls = if is_active { "gpu-chip is-active" } else { "gpu-chip" };
            let aria = if is_active { " aria-current=\"true\"" } else { "" };
            gpu_chips.push_str(&format!(
                "<a class=\"{cls}\" href=\"/console?gpu={gpu}&amp;variant={variant}&amp;hours={hours}\"{aria}><span class=\"gpu-chip-name mono\">{gpu}</span><span class=\"gpu-chip-sub mono\">{variant}</span></a>",
                cls = chip_cls,
                gpu = esc(canon),
                variant = esc(def_variant),
                hours = esc(&hours_raw),
                aria = aria,
            ));
        }
    }
    let form = format!(
        r##"<form class="panel console-form" method="get" action="/console" data-preview-form novalidate>
  <div class="form-head console-form-head"><div><span class="eyebrow">Public preview console · no login needed</span><h2>Quote request</h2></div><div class="term-head-right"><span class="term-dots" aria-hidden="true"><i></i><i></i><i></i></span><span class="badge mono">GET /console</span></div></div>
  <div class="form-grid">
    <label class="field"><span>GPU model</span><select name="gpu" data-gpu-select>{gpu_options}</select><small>{gpu_count} catalog GPU models; changing GPU loads its default variant and keeps hours and billing</small></label>
    <label class="field"><span>Variant</span><select name="variant">{variant_options}</select><small>Variants for {selected_gpu} (of {variant_count} catalog variants); only matching variants rank together</small></label>
    <label class="field"><span>Hours</span><input class="mono" id="hours-input" type="number" name="hours" min="1" max="8760" step="1" required value="{hours}" aria-describedby="hours-help hours-error"{hours_invalid_attr}><small id="hours-help">Integer 1 to 8760 hours inclusive; default 168</small><p class="field-error" id="hours-error" aria-live="polite"{hours_error_hidden}>{hours_error_text}</p></label>
    <div class="field"><span id="billing-field-label">Billing mode</span><div class="billing-static" aria-labelledby="billing-field-label"><span class="badge mono billing-badge">On-demand</span></div><input type="hidden" name="billing" value="on-demand"><small>On-demand only; spot/reserved are not sourced yet (HTTP 400)</small></div>
  </div>
  <div class="form-actions">
    <button type="submit" class="btn btn-primary" data-label-default="Run free preview">Run free preview</button>
    <span class="muted form-note">Works without JavaScript. Free preview shows the real cheapest verdict; full ranking, other provider prices, and source details stay locked.</span>
    <p class="preview-status" id="preview-status" role="status" aria-live="polite"></p>
  </div>
</form>"##,
        gpu_options = gpu_options,
        variant_options = variant_options,
        selected_gpu = esc(selected_gpu),
        gpu_count = gpu_count,
        variant_count = variant_count,
        hours = esc(&hours_raw),
        hours_error_hidden = hours_error_hidden,
        hours_invalid_attr = hours_invalid_attr,
        hours_error_text = hours_error_text,
    );

    let live_board = live_board_section(live_feed);
    let content = format!(
        r##"<section class="page-head console-head">
  <div class="eyebrow-row"><span class="eyebrow"><span class="pulse-dot" aria-hidden="true"></span>Public console · free · no login needed</span><span class="badge mono">COMPARABLE-ONLY ENGINE</span></div>
  <h1>Real cheapest verdict. Other prices and sources locked.</h1>
  <p class="lead">Same comparison engine as paid <code>/api/quote</code>, free in preview: real cheapest hourly rate, total, and savings for your exact GPU, variant, hours, and on-demand billing. Full ranking, other prices, and source passages stay locked until x402 settlement. <a class="text-link" href="/dashboard">Open dashboard</a></p>
</section>
<div class="console-workspace">
  <div class="gpu-strip" role="group" aria-label="Quick GPU selection">
    <div class="gpu-strip-head"><span class="eyebrow">GPU quick select</span><span class="muted small-note">Preserves hours · {gpu_count} catalog models</span></div>
    <div class="gpu-chip-grid">{gpu_chips}</div>
  </div>
  {form}
  <div id="preview-result" class="preview-result" aria-live="polite">{fragment_html}</div>
</div>
{live_board}
<section class="section-block console-status-section" aria-labelledby="dash-status-title">
  <div class="section-heading"><div><span class="eyebrow">Runtime configuration</span><h2 id="dash-status-title">Provider status</h2></div><a class="text-link" href="/status">Status JSON</a></div>
  <div class="status-chip-grid">{chips}</div>
  <p class="muted small-note">Statuses come from <code>combined_status_json()</code> environment presence only. They do not prove credits, live RPC health, or active third-party integrations.</p>
</section>"##,
        gpu_chips = gpu_chips,
        form = form,
        fragment_html = fragment_html,
        live_board = live_board,
        chips = render_status_summary(status),
    );

    (
        code,
        layout_with_viewer(
            "Console — RackCite public preview console",
            "/console",
            "Public free GPU quote preview console (no login needed) showing the real cheapest comparable verdict and an unpaid x402 402 challenge link.",
            "console-page",
            &content,
            viewer,
        ),
    )
}

/// Pure renderer for a preview payload produced by `preview_from_comparison`.
pub(crate) fn render_preview_result(
    params: &QuoteParams,
    preview: &Value,
    price_atomic: &str,
) -> String {
    let verdict = &preview["verdict"];
    let quote_count = verdict["quoteCount"].as_u64().unwrap_or(0);
    let rejected_count = verdict["rejectedCount"].as_u64().unwrap_or(0);
    let hours = preview["hours"].as_u64().unwrap_or(params.hours);

    let locked_items = preview["locked"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|item| format!("<li><code>{}</code></li>", esc(item)))
                .collect::<String>()
        })
        .unwrap_or_default();

    let notes = preview["notes"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|n| format!("<li>{}</li>", esc(n)))
                .collect::<String>()
        })
        .unwrap_or_default();

    let verdict_key = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}",
        params.gpu,
        params.variant,
        params.billing,
        hours,
        str_at(verdict, "cheapestProvider"),
        verdict["pricePerHourUsd"],
        verdict["totalUsd"],
        verdict["savingsVsMostExpensiveUsd"],
        quote_count
    );

    let verdict_panel = if quote_count > 0 {
        let cheapest = str_at(verdict, "cheapestProvider");
        let checked_at = str_at(verdict, "checkedAt");
        let source_type = str_at(verdict, "sourceType");
        let generated_at = str_at(preview, "generatedAt");
        let freshness = &verdict["freshness"];
        let freshness_html = freshness_badge(freshness);
        let freshness_status = str_at(freshness, "status");
        let freshness_source = str_at(freshness, "sourceType");
        let freshness_age = freshness
            .get("ageSeconds")
            .and_then(Value::as_i64)
            .map(|n| format!("{n}s"))
            .unwrap_or_else(|| "—".to_string());
        let freshness_threshold = freshness
            .get("thresholdSeconds")
            .and_then(Value::as_i64)
            .map(|n| format!("{n}s"))
            .unwrap_or_else(|| "—".to_string());
        format!(
            r##"<section class="panel preview-panel" data-verdict-key="{verdict_key}" aria-labelledby="preview-heading">
    <div class="preview-head">
      <div><span class="eyebrow eyebrow-lime">Free limited preview · Real cheapest verdict</span><h2 id="preview-heading">{cheapest} leads for {gpu} {variant} · {billing}</h2></div>
      <span class="badge mono">{gpu} · {variant} · {hours}h · {billing}</span>
    </div>
    <p class="snapshot-label">Comparison result from the real quote engine — only the cheapest comparable row is shown in the free preview.</p>
    <div class="freshness-row">{freshness_html}<span class="muted small-note">SLA: live-api rows fresh for 60 minutes; curated rows labelled with checked date and excluded after 30 days.</span></div>
    <div class="verdict-metrics preview-metrics">
      <div class="metric"><span class="metric-label">Hourly rate ($/h)</span><strong class="metric-value lime mono">{rate}<small>/h</small></strong><span class="metric-sub">Cheapest provider: {cheapest}</span></div>
      <div class="metric"><span class="metric-label">Total for {hours} hours</span><strong class="metric-value mono">{total}</strong><span class="metric-sub">{variant} · {billing}</span></div>
      <div class="metric"><span class="metric-label">Savings vs most expensive</span><strong class="metric-value lime mono">{savings}</strong><span class="metric-sub">Best minus highest comparable quote total</span></div>
    </div>
    <div class="metric-strip">
      <div class="mini-stat"><span>Comparable quotes checked (quoteCount)</span><strong class="mono">{quote_count}</strong></div>
      <div class="mini-stat"><span>Rejected as non-comparable (rejectedCount)</span><strong class="mono">{rejected_count}</strong></div>
      <div class="mini-stat"><span>Comparability</span><strong class="mono">matching variant</strong></div>
    </div>
    <dl class="mini-meta">
      <div><dt>Cheapest provider</dt><dd>{cheapest}</dd></div>
      <div><dt>checkedAt</dt><dd class="mono">{checked_at}</dd></div>
      <div><dt>sourceType</dt><dd class="mono">{source_type}</dd></div>
      <div><dt>freshness</dt><dd class="mono">{freshness_status} · {freshness_age} / {freshness_threshold} · {freshness_source}</dd></div>
      <div><dt>generatedAt</dt><dd class="mono">{generated_at}</dd></div>
    </dl>
    <details class="evidence-details"><summary>Preview notes</summary><ul class="passage-list plain-list">{notes}</ul></details>
  </section>"##,
            cheapest = esc(cheapest),
            verdict_key = esc(&verdict_key),
            gpu = esc(&params.gpu),
            variant = esc(&params.variant),
            hours = hours,
            billing = esc(&params.billing),
            rate = money(&verdict["pricePerHourUsd"]),
            total = money(&verdict["totalUsd"]),
            savings = money(&verdict["savingsVsMostExpensiveUsd"]),
            quote_count = quote_count,
            rejected_count = rejected_count,
            checked_at = esc(checked_at),
            source_type = esc(source_type),
            generated_at = esc(generated_at),
            freshness_html = freshness_html,
            freshness_status = esc(freshness_status),
            freshness_age = esc(&freshness_age),
            freshness_threshold = esc(&freshness_threshold),
            freshness_source = esc(freshness_source),
            notes = notes,
        )
    } else {
        format!(
            r##"<section class="panel preview-panel" data-verdict-key="{verdict_key}" aria-labelledby="preview-heading">
    <div class="preview-head">
      <div><span class="eyebrow eyebrow-lime">Free limited preview · HTTP 200</span><h2 id="preview-heading">No comparable quote found</h2></div>
      <span class="badge mono">{gpu} · {variant} · {hours}h · {billing}</span>
    </div>
    <div class="honesty-note"><strong>No comparable quote was found for this gpu+variant+billing right now.</strong> Nothing was invented: there is no cheapest provider, hourly price, total, or savings to report, and rejected non-comparable rows are not substituted into the verdict.</div>
    <div class="metric-strip">
      <div class="mini-stat"><span>Comparable quotes checked (quoteCount)</span><strong class="mono">{quote_count}</strong></div>
      <div class="mini-stat"><span>Rejected as non-comparable (rejectedCount)</span><strong class="mono">{rejected_count}</strong></div>
      <div class="mini-stat"><span>Verdict price</span><strong class="mono">none</strong></div>
    </div>
    <p class="muted small-note">checkedAt and sourceType are unavailable for an empty verdict. You can still open the unpaid 402 challenge or inspect the free fixed replay example below.</p>
    <details class="evidence-details"><summary>Preview notes</summary><ul class="passage-list plain-list">{notes}</ul></details>
  </section>"##,
            verdict_key = esc(&verdict_key),
            gpu = esc(&params.gpu),
            variant = esc(&params.variant),
            hours = hours,
            billing = esc(&params.billing),
            quote_count = quote_count,
            rejected_count = rejected_count,
            notes = notes,
        )
    };

    let query = quote_query(params);
    let quote_href = format!("/api/quote?{query}");
    let preview_href = format!("/api/preview?{query}");

    format!(
        r##"<div class="preview-stack">
  {verdict_panel}

  <section class="panel preview-panel" aria-labelledby="locked-title">
    <div class="preview-head"><div><span class="eyebrow">Limited by design</span><h3 id="locked-title">What stays locked in the free preview</h3></div><span class="badge mono">locked</span></div>
    <p class="muted">The free preview is limited to the real cheapest comparable verdict above. These items require paid <code>GET /api/quote</code> (0.02 USDC via x402 on <code>eip155:143</code> Monad primary, or <code>eip155:8453</code> Base second rail):</p>
    <ul class="passage-list plain-list locked-grid">{locked_items}</ul>
  </section>

  <aside class="paid-panel panel" aria-labelledby="paid-title">
    <div class="paid-main">
      <span class="eyebrow">Unlock exact sourced prices</span>
      <h3 id="paid-title">Paid comparison via x402</h3>
      <p>Get live/current sourced comparable rows, exact passages, verifiable hashes, and a settlement receipt. This page never connects a wallet or initiates payment.</p>
      <div class="paid-terms">
        <div><span>Price</span><strong class="mono lime-text">0.02 USDC</strong></div>
        <div><span>Atomic amount</span><strong class="mono">{price_atomic} atomic</strong></div>
        <div><span>Network</span><strong class="mono">eip155:143</strong> <span class="monad-badge">Monad</span> <span class="muted">primary · Base eip155:8453 second</span></div>
      </div>
    </div>
    <div class="paid-actions">
      <a class="btn btn-primary" href="{quote_href_esc}" target="_blank" rel="noopener noreferrer">Open unpaid 402 challenge (JSON)</a>
      <p class="muted small-note">Opening the link is an unpaid GET and returns HTTP 402 + <code>PAYMENT-REQUIRED</code>. An x402-capable agent client then signs <code>PAYMENT-SIGNATURE</code> and retries.</p>
      <div class="link-row">
        <a class="text-link" href="/api/replay">Exact free replay (<code>/api/replay</code>)</a>
        <a class="text-link mono" href="{preview_href_esc}">Preview JSON</a>
      </div>
    </div>
  </aside>
</div>"##,
        verdict_panel = verdict_panel,
        locked_items = locked_items,
        price_atomic = esc(price_atomic),
        quote_href_esc = esc(&quote_href),
        preview_href_esc = esc(&preview_href),
    )
}

pub(crate) fn receipts_page(
    receipts: &[Receipt],
    _price_atomic: &str,
    viewer: Option<&PageViewer>,
) -> String {
    let settled_count = receipts.iter().filter(|r| r.status == "settled").count();
    let attempt_count = receipts.len() - settled_count;

    let empty_mainnet = if settled_count == 0 {
        "<div class=\"empty-state mainnet-empty\"><strong>No mainnet receipts yet</strong><p>The mainnet receipt store has no settled payments recorded. Settlement attempts, when present, are shown separately below with their exact lifecycle status and are never labelled as settled payments.</p></div>".to_string()
    } else {
        String::new()
    };

    let mut rows = String::new();
    for r in receipts {
        let tx_cell = if r.tx_hash.is_empty() {
            "<span class=\"muted\">Not assigned yet</span>".to_string()
        } else {
            format!(
                "<span class=\"mono tx-chip wrap-anywhere\" title=\"{full}\">{full}</span>",
                full = esc(&r.tx_hash)
            )
        };
        rows.push_str(&format!(
            r##"<tr>
  <td data-label="Status">{status}</td>
  <td data-label="ID" class="mono small-mono wrap-anywhere">{id}</td>
  <td data-label="txHash">{tx}</td>
  <td data-label="Payer" class="payer-cell">{payer}</td>
  <td data-label="Amount" class="mono amount-cell">{amount}</td>
  <td data-label="Network" class="mono">{network}</td>
  <td data-label="settledAt" class="mono small-mono wrap-anywhere">{settled_at}</td>
  <td data-label="Resource" class="mono small-mono wrap-anywhere">{resource}</td>
</tr>"##,
            status = status_pill(&r.status),
            id = esc(&r.id),
            tx = tx_cell,
            payer = optional_mono(r.payer.as_deref(), 0),
            amount = esc(&r.amount),
            network = esc(&r.network),
            settled_at = esc(&r.settled_at),
            resource = esc(&r.resource),
        ));
    }

    let ledger = if rows.is_empty() {
        "<div class=\"panel muted-panel empty-panel\"><p class=\"muted\">Receipt store returned an empty list. No settled or attempted mainnet records are available to display.</p></div>".to_string()
    } else {
        format!(
            "<div class=\"panel table-panel\"><table class=\"data-table receipts-table\"><thead><tr><th>Status</th><th>ID</th><th>txHash</th><th>Payer</th><th>Amount (atomic)</th><th>Network</th><th>settledAt</th><th>Resource</th></tr></thead><tbody>{rows}</tbody></table></div>"
        )
    };

    let content = format!(
        r##"<section class="page-head ledger-head">
  <span class="eyebrow">Public settlement ledger</span>
  <h1>Mainnet receipts &amp; reconciliation attempts</h1>
  <p class="lead">Persisted records from the RackCite receipt store, shown verbatim with their lifecycle status. Rows are never upgraded to “settled” unless the facilitator reported success.</p>
  <div class="cta-row">
    <a class="btn btn-secondary" href="/api/receipts">Always JSON: /api/receipts</a>
    <a class="btn btn-ghost" href="/receipts?format=json">Raw /receipts JSON</a>
  </div>
</section>

  <section class="metric-strip receipt-stats">
  <div class="panel mini-stat"><span>Settled mainnet receipts</span><strong class="mono">{settled_count}</strong></div>
  <div class="panel mini-stat"><span>Attempt / pending records</span><strong class="mono">{attempt_count}</strong></div>
  <div class="panel mini-stat"><span>Total store records</span><strong class="mono">{total_count}</strong></div>
</section>

{empty_mainnet}
{ledger}

<section class="panel testnet-card" aria-labelledby="testnet-proof-title">
  <div class="testnet-badge-row"><span class="badge badge-violet">TESTNET-ONLY</span><span class="mono muted">Monad testnet · eip155:10143 · 0.02 USDC</span></div>
  <h2 id="testnet-proof-title">End-to-end x402 settlement proof (testnet)</h2>
  <p class="testnet-warning"><strong>This is not a mainnet payment.</strong> One x402 exact testnet settlement of 0.02 USDC proved the paid flow end to end. No mainnet payment or mainnet settlement is claimed by this card.</p>
  <dl class="proof-dl">
    <div><dt>Testnet transaction hash</dt><dd class="mono wrap-anywhere">{tx}</dd></div>
    <div><dt>Receipt ID</dt><dd class="mono wrap-anywhere">{receipt_id}</dd></div>
    <div><dt>Network</dt><dd class="mono">Monad testnet (eip155:10143)</dd></div>
    <div><dt>Amount</dt><dd class="mono">0.02 USDC</dd></div>
  </dl>
  <p class="muted small-note"><a class="text-link" href="{explorer}" target="_blank" rel="noopener noreferrer">MonadVision testnet explorer ↗</a> — external explorer (testnet.monadvision.com) opened in a new tab; this page does not claim independent chain verification on load.</p>
</section>"##,
        settled_count = settled_count,
        attempt_count = attempt_count,
        total_count = receipts.len(),
        empty_mainnet = empty_mainnet,
        ledger = ledger,
        tx = TESTNET_TX,
        receipt_id = TESTNET_RECEIPT_ID,
        explorer = TESTNET_EXPLORER_URL,
    );

    layout_with_viewer(
        "Receipts — RackCite settlement ledger",
        "/receipts",
        "Mainnet x402 settlement receipts and attempts, plus a clearly labelled Monad testnet-only proof.",
        "receipts-page",
        &content,
        viewer,
    )
}

pub(crate) fn receipts_error_page(viewer: Option<&PageViewer>) -> String {
    layout_with_viewer(
        "Receipts unavailable — RackCite",
        "/receipts",
        "The receipts store could not be read.",
        "receipts-page",
        "<section class=\"panel error-panel\" role=\"alert\"><div class=\"error-icon mono\">500</div><div><span class=\"eyebrow\">receipts_unavailable</span><h1>Receipts store unavailable</h1><p class=\"muted\">RackCite could not read the receipts store. No receipt or payment status is inferred from this error. JSON clients also receive HTTP 500 <code>receipts_unavailable</code> from <a href=\"/api/receipts\">/api/receipts</a>.</p></div></section>",
        viewer,
    )
}

pub(crate) fn perks_page(status: &Value, accuracy: &Value, viewer: Option<&PageViewer>) -> String {
    let specs = [
        ("Fortytwo", "fortytwo", "FORTYTWO_API_KEY", "Pass 1 — structured pricing extractor. Extracts provider, GPU, variant, hourly price, unit, billing, and a verbatim sourceSpan. Independent of Z.ai; never a fallback for Z.ai."),
        ("Z.ai", "zai", "ZAI_API_KEY", "Pass 2 — verbatim exception and caveat transcriber. Receives only the original source text, never pass-1 output. Independent of Fortytwo."),
        ("QuickNode", "quicknode", "QUICKNODE_RPC_URL", "Monad RPC access. Uses the public Monad RPC fallback when no dedicated endpoint variable is present."),
        ("Chainstack", "chainstack", "CHAINSTACK_RPC_URL", "Optional Monad RPC provider perk. Core quote comparison does not depend on it."),
        ("Alchemy", "alchemy", "ALCHEMY_RPC_URL", "Monad RPC access. Uses a public Monad RPC fallback when no dedicated endpoint variable is present."),
    ];

    let mut cards = String::new();
    for (title, key, default_env, role) in specs {
        let entry = &status[key];
        let state_str = str_at(entry, "status");
        let env_name = match str_at(entry, "env") {
            "" => default_env,
            v => v,
        };
        cards.push_str(&format!(
            r##"<article class="panel perk-card">
  <div class="perk-head"><h2>{title}</h2>{pill}</div>
  <p class="perk-role">{role}</p>
  <dl class="perk-meta"><div><dt>Environment variable</dt><dd><code>{env}</code></dd></div></dl>
</article>"##,
            title = esc(title),
            pill = status_pill(if state_str.is_empty() {
                "unknown"
            } else {
                state_str
            }),
            role = esc(role),
            env = esc(env_name),
        ));
    }

    let analytics = &status["analytics"];
    let analytics_status = str_at(analytics, "status");
    cards.push_str(&format!(
        r##"<article class="panel perk-card">
  <div class="perk-head"><h2>PostHog analytics</h2>{pill}</div>
  <p class="perk-role">Optional server-side product analytics. When the API key is absent, capture is a no-op. Events use a fixed service distinct_id and do not include user PII or secret values.</p>
  <dl class="perk-meta"><div><dt>Environment variable</dt><dd><code>{env}</code></dd></div><div><dt>Optional host variable</dt><dd><code>POSTHOG_HOST</code></dd></div></dl>
</article>"##,
        pill = status_pill(if analytics_status.is_empty() { "pending-key" } else { analytics_status }),
        env = esc(match str_at(analytics, "env") { "" => "POSTHOG_API_KEY", v => v }),
    ));

    let gw = &status["researchGateway"];
    let gw_status = if gw["configured"].as_bool() == Some(true) {
        "configured"
    } else {
        "pending-key"
    };
    let interval = gw
        .get("refreshIntervalSecs")
        .and_then(Value::as_u64)
        .map(|n| format!("{n} seconds"))
        .unwrap_or_else(|| "not reported".to_string());
    let last_updated = gw["lastUpdatedAt"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(esc)
        .unwrap_or_else(|| "Never updated (null)".to_string());
    let snapshot_rows = gw
        .get("snapshotFileRows")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let attempts = gw.get("attempts").and_then(Value::as_array);
    let attempts_html = match attempts {
        Some(list) if !list.is_empty() => {
            let mut items = String::new();
            for attempt in list {
                let ok = attempt["ok"].as_bool() == Some(true);
                let evidence = match attempt["evidenceId"].as_str() {
                    Some(ev) => format!(
                        "<span class=\"mono wrap-anywhere\" title=\"{full}\">{short}</span>",
                        full = esc(ev),
                        short = esc(short_prefix(ev, 16))
                    ),
                    None => "<span class=\"mono muted\">null</span>".to_string(),
                };
                let error_html = match attempt["error"].as_str() {
                    Some(err) if !err.is_empty() => format!(
                        "<div class=\"attempt-error mono wrap-anywhere\">{err}</div>",
                        err = esc(err)
                    ),
                    _ => String::new(),
                };
                items.push_str(&format!(
                    "<li><div class=\"attempt-head\"><strong>{provider}</strong>{pill}<span class=\"mono muted\">{checked}</span></div><div class=\"attempt-ids\"><span>evidenceId: {evidence}</span></div>{error_html}</li>",
                    provider = esc(str_at(attempt, "provider")),
                    pill = if ok { status_pill("ok") } else { status_pill("error") },
                    checked = esc(str_at(attempt, "checkedAt")),
                    evidence = evidence,
                    error_html = error_html,
                ));
            }
            format!("<ul class=\"attempt-list\">{items}</ul>")
        }
        _ => "<p class=\"muted\">No gateway refresh attempts recorded yet.</p>".to_string(),
    };

    let baseline = &accuracy["baseline"];
    let metrics = &baseline["metrics"];
    let fortytwo_model = &accuracy["model"]["fortytwo"];
    let zai_model = &accuracy["model"]["zai"];
    let inference_model = &accuracy["model"]["inference"];

    let content = format!(
        r##"<section class="page-head">
  <span class="eyebrow">Integrations &amp; perks</span>
  <h1>Honest configuration status. Zero perk theatre.</h1>
  <p class="lead">Pills below are taken from <code>combined_status_json()</code> (the payload behind <code>/status</code>). They report environment variable presence or public RPC fallback — never secret values.</p>
  <div class="honesty-banner"><strong>No credits or active perks are claimed.</strong> A <code>configured</code> pill only means a corresponding environment variable is non-empty on this server. It does not prove credits, balance, quota, live RPC health, or that a provider perk is active. <code>pending-approval</code>, <code>pending-key</code>, and <code>public-fallback</code> are likewise configuration labels, not live probes.</div>
</section>

<section class="perk-grid" aria-label="Perk status cards">
  {cards}
</section>

<section class="panel gateway-card" aria-labelledby="gw-title">
  <div class="perk-head"><div><span class="eyebrow">Research gateway</span><h2 id="gw-title">Snapshot refresh evidence</h2></div>{gw_pill}</div>
  <p class="muted">The <code>{gw_pill_text}</code> label above is derived directly from <code>researchGateway.configured</code> in <code>combined_status_json()</code> (false → <code>pending-key</code> because no gateway API key/key file is present). Only environment variable names are listed.</p>
  <dl class="perk-meta gateway-meta">
    <div><dt>Key environment variables</dt><dd><code>RESEARCH_GATEWAY_KEY</code> / <code>RESEARCH_GATEWAY_KEY_FILE</code></dd></div>
    <div><dt>Interval variable</dt><dd><code>SNAPSHOT_REFRESH_INTERVAL_SECS</code></dd></div>
    <div><dt>Gateway refresh interval</dt><dd class="mono">{interval}</dd></div>
    <div><dt>lastUpdatedAt</dt><dd class="mono">{last_updated}</dd></div>
    <div><dt>Stored snapshot rows</dt><dd class="mono">{snapshot_rows}</dd></div>
  </dl>
  <h3>Latest attempts per provider</h3>
  {attempts_html}
</section>

<section class="panel accuracy-card" aria-labelledby="acc-title">
  <div class="perk-head"><div><span class="eyebrow">Accuracy honesty</span><h2 id="acc-title">Baseline parser ≠ model accuracy</h2></div><a class="text-link" href="/api/accuracy">/api/accuracy</a></div>
  <p>The reported metrics come from <code>accuracy_report()</code> on a deterministic string parser over human-transcribed template lines: <code>{method}</code> on {cases} cases, overall field accuracy <code>{overall}</code>, case exact match <code>{exact}</code>. They are <strong>not</strong> Fortytwo or Z.ai model accuracy.</p>
  <div class="accuracy-flags mono">
    <span>isModelAccuracy: <b>{is_model}</b></span>
    <span>Fortytwo: status={f_status}, modelAccuracy=null</span>
    <span>Z.ai: status={z_status}, modelAccuracy=null</span>
    <span>Inference provider: status={i_status}, modelAccuracy={i_ma}</span>
  </div>
  <p class="muted small-note">Model accuracy stays <code>null</code> until real model outputs are scored. Without keys, pass status is <code>pending-approval</code> (a configured key only changes the label to <code>configured</code> until outputs are measured). An OpenAI-compatible inference provider is available for both passes independently, env-gated by <code>INFERENCE_API_KEY</code>; its <code>modelAccuracy</code> stays <code>null</code> until measured. Inference passes are not wired into quote pricing.</p>
</section>"##,
        cards = cards,
        gw_pill = status_pill(gw_status),
        gw_pill_text = gw_status,
        interval = esc(&interval),
        last_updated = last_updated,
        snapshot_rows = snapshot_rows,
        attempts_html = attempts_html,
        method = esc(str_at(baseline, "method")),
        cases = metrics
            .get("caseCount")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        overall = esc(&metrics["overallFieldAccuracy"].to_string()),
        exact = esc(&metrics["caseExactMatchRate"].to_string()),
        is_model = baseline["isModelAccuracy"].as_bool().unwrap_or(false),
        f_status = esc(str_at(fortytwo_model, "status")),
        z_status = esc(str_at(zai_model, "status")),
        i_status = esc(str_at(inference_model, "status")),
        i_ma = if inference_model["modelAccuracy"].is_null() {
            "null"
        } else {
            "measured"
        },
    );

    layout_with_viewer(
        "Integrations status — RackCite",
        "",
        "Honest environment-presence status for RPC, inference, analytics, and research-gateway integrations.",
        "perks-page",
        &content,
        viewer,
    )
}

pub(crate) fn accuracy_error_page(viewer: Option<&PageViewer>) -> String {
    let content = r##"<section class="page-head">
  <span class="eyebrow">Verdict accuracy · unavailable</span>
  <h1>Verdict accuracy log could not be read</h1>
  <p class="lead">RackCite could not read <code>VERDICT_ACCURACY_FILE</code>. No accuracy, counts, or chain validity are claimed while the log is unreadable. Retry shortly; JSON clients receive HTTP 500 <code>verdict_accuracy_unavailable</code> from <a class="text-link" href="/api/verdict-accuracy">/api/verdict-accuracy</a>.</p>
</section>"##;
    layout_with_viewer(
        "Verdict accuracy unavailable — RackCite",
        "/accuracy",
        "Verdict accuracy log unavailable error page.",
        "accuracy-page",
        content,
        viewer,
    )
}

pub(crate) fn accuracy_page(summary: &Value, viewer: Option<&PageViewer>) -> String {
    let snapshot_count = summary
        .get("snapshotCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let recheck_count = summary
        .get("recheckCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let holds_count = summary
        .get("holdsCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pending_count = summary
        .get("pendingSnapshotCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let resolved_count = summary
        .get("resolvedSnapshotCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let interval = summary
        .get("intervalSecs")
        .and_then(Value::as_u64)
        .unwrap_or(3600);
    let chain_valid = summary
        .get("chainValid")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let scope = &summary["scope"];
    let catalog_variants = scope
        .get("catalogVariantCount")
        .and_then(Value::as_u64)
        .unwrap_or(50);
    let scope_variants = scope
        .get("scopeVariantCount")
        .and_then(Value::as_u64)
        .unwrap_or(catalog_variants);
    let variants_with_snapshots = scope
        .get("variantsWithSnapshots")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let variants_with_rechecks = scope
        .get("variantsWithRechecks")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let first_full_scope = scope.get("firstFullScopeAt").and_then(Value::as_str);
    let scope_copy = match first_full_scope {
        Some(at) => format!(
            "Full-catalog verdict accuracy covers all {scope_variants} catalog variants at 168h on-demand since {at}; earlier history covers only H100 SXM on-demand 168h and remains valid and counted. No history is backfilled."
        ),
        None => format!(
            "Verdict accuracy is configured for all {scope_variants} catalog variants at 168h on-demand; the first full-catalog snapshots appear on the next hourly tick. Earlier history covers only H100 SXM on-demand 168h and remains valid and counted. No history is backfilled."
        ),
    };
    let small_sample_note = if summary.get("smallSample").and_then(Value::as_bool) == Some(true) {
        " · small sample (n < 5)"
    } else {
        ""
    };
    let chain_badge = if chain_valid {
        "<span class=\"badge badge-lime\">chain valid</span>".to_string()
    } else {
        "<span class=\"badge freshness-stale\">chain invalid</span>".to_string()
    };
    let accuracy_html = match (
        summary.get("accuracyPct").and_then(Value::as_f64),
        summary.get("accuracy").and_then(Value::as_f64),
    ) {
        (Some(pct), Some(frac)) => format!(
            "<strong class=\"mono\">{pct:.2}%</strong> <span class=\"muted\">({holds}/{total} holding · ratio {frac:.4}{small})</span>",
            pct = pct,
            holds = holds_count,
            total = recheck_count,
            frac = frac,
            small = small_sample_note,
        ),
        _ => "<strong class=\"mono\">Not measured yet</strong> <span class=\"muted\">(null until the first recheck)</span>".to_string(),
    };
    let history_begins = summary
        .get("historyBeginsAt")
        .and_then(Value::as_str)
        .unwrap_or("—");
    let provider_freshness_rows = provider_freshness_table(
        &crate::compare::provider_freshness_json(crate::accounts::now_unix()),
    );

    let variant_rows: String = summary
        .get("byVariant")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|r| {
                    let n = r.get("recheckCount").and_then(Value::as_u64).unwrap_or(0);
                    let acc = match r.get("accuracyPct").and_then(Value::as_f64) {
                        Some(pct) if n > 0 => format!(
                            "{pct:.2}% (n={n}{small})",
                            small = if r.get("smallSample").and_then(Value::as_bool) == Some(true) { ", small sample" } else { "" }
                        ),
                        _ => "not enough resolved snapshots yet (n=0)".to_string(),
                    };
                    format!(
                        "<tr><td data-label=\"GPU\" class=\"mono\">{gpu}</td><td data-label=\"Variant\" class=\"mono\">{variant}</td><td data-label=\"Snapshots\" class=\"mono\">{snaps}</td><td data-label=\"Rechecks (n)\" class=\"mono\">{n}</td><td data-label=\"Holds\" class=\"mono\">{holds}</td><td data-label=\"Pending\" class=\"mono\">{pending}</td><td data-label=\"Accuracy\">{acc}</td></tr>",
                        gpu = esc(str_at(r, "gpu")),
                        variant = esc(str_at(r, "variant")),
                        snaps = r.get("snapshotCount").and_then(Value::as_u64).unwrap_or(0),
                        n = n,
                        holds = r.get("holdsCount").and_then(Value::as_u64).unwrap_or(0),
                        pending = r.get("pendingCount").and_then(Value::as_u64).unwrap_or(0),
                        acc = esc(&acc),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let provider_rows: String = summary
        .get("byProvider")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|r| {
                    let n = r.get("resolvedCount").and_then(Value::as_u64).unwrap_or(0);
                    let acc = match r.get("accuracyPct").and_then(Value::as_f64) {
                        Some(pct) if n > 0 => format!(
                            "{pct:.2}% (n={n}{small})",
                            small = if r.get("smallSample").and_then(Value::as_bool) == Some(true) { ", small sample" } else { "" }
                        ),
                        _ => "not enough resolved snapshots yet (n=0)".to_string(),
                    };
                    format!(
                        "<tr><td data-label=\"Provider\"><strong>{provider}</strong></td><td data-label=\"Quoted snapshots\" class=\"mono\">{quoted}</td><td data-label=\"Resolved rechecks (n)\" class=\"mono\">{n}</td><td data-label=\"Holds\" class=\"mono\">{holds}</td><td data-label=\"Was recheck cheapest\" class=\"mono\">{rc}</td><td data-label=\"Accuracy\">{acc}</td></tr>",
                        provider = esc(str_at(r, "provider")),
                        quoted = r.get("quotedSnapshotCount").and_then(Value::as_u64).unwrap_or(0),
                        n = n,
                        holds = r.get("holdsCount").and_then(Value::as_u64).unwrap_or(0),
                        rc = r.get("recheckCheapestCount").and_then(Value::as_u64).unwrap_or(0),
                        acc = esc(&acc),
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    let records = summary
        .get("records")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let total_records = records.len();
    let shown_records: Vec<Value> = records.iter().rev().take(200).cloned().collect();
    let records_note = if total_records > shown_records.len() {
        format!(
            "Showing the latest {} of {} stored records; the full retained log is in /api/verdict-accuracy.",
            shown_records.len(),
            total_records
        )
    } else {
        String::new()
    };
    let table_html = if records.is_empty() {
        format!(
            r##"<div class="empty-state"><strong>No verdict snapshots recorded yet</strong><p>The periodic job records the first snapshot on its next tick (every {interval} seconds), then rechecks the same query later. History starts from zero — nothing is backfilled or fabricated, so accuracy stays null until a real snapshot/recheck pair exists.</p></div>"##,
            interval = interval
        )
    } else {
        let mut rows = String::new();
        for r in &shown_records {
            let kind = str_at(r, "kind");
            let quoted_provider = r.get("provider").and_then(Value::as_str).unwrap_or("—");
            let quoted_price = r
                .get("pricePerHourUsd")
                .and_then(Value::as_f64)
                .map(|p| format!("${p:.2}/h"))
                .unwrap_or_else(|| "—".to_string());
            let recheck_provider = r.get("recheckProvider").and_then(Value::as_str);
            let recheck_price = r.get("recheckPricePerHourUsd").and_then(Value::as_f64);
            let recheck_html = match (recheck_provider, recheck_price) {
                (Some(p), Some(price)) => format!("{} at ${:.2}/h", esc(p), price),
                (Some(p), None) => esc(p),
                _ if kind == "recheck" => "No comparable quote".to_string(),
                _ => "Pending recheck".to_string(),
            };
            let holds_html = match r.get("stillHolds").and_then(Value::as_bool) {
                Some(true) => "<span class=\"badge badge-lime\">holds</span>".to_string(),
                Some(false) => "<span class=\"badge freshness-stale\">changed</span>".to_string(),
                None => "<span class=\"muted\">—</span>".to_string(),
            };
            let delta_html = r
                .get("priceDeltaUsd")
                .and_then(Value::as_f64)
                .map(|d| {
                    format!(
                        "{}{:.2}",
                        if d > 0.0 {
                            "+$"
                        } else if d < 0.0 {
                            "-$"
                        } else {
                            "$"
                        },
                        d.abs()
                    )
                })
                .unwrap_or_else(|| "—".to_string());
            let source_type = r.get("sourceType").and_then(Value::as_str).unwrap_or("—");
            let fstatus = r
                .pointer("/freshness/status")
                .and_then(Value::as_str)
                .unwrap_or("—");
            let hash = str_at(r, "hash");
            let hash_short: String = hash.chars().take(12).collect();
            let quoted_html = format!("{} at {}", esc(quoted_provider), esc(&quoted_price));
            rows.push_str(&format!(
                "<tr><td data-label=\"Recorded\" class=\"mono small-mono wrap-anywhere\">{at}</td><td data-label=\"Kind\" class=\"mono\">{kind}</td><td data-label=\"Query\" class=\"mono\">{gpu} · {variant} · {billing} · {hours}h</td><td data-label=\"Quoted\">{quoted}</td><td data-label=\"Recheck\">{recheck}</td><td data-label=\"Holds\">{holds}</td><td data-label=\"Price delta\" class=\"mono\">{delta}</td><td data-label=\"Source / freshness\" class=\"mono small-mono\">{src} · {fstatus}</td><td data-label=\"Hash\" class=\"mono small-mono\" title=\"{hash}\">{hash_short}…</td></tr>",
                at = esc(str_at(r, "recordedAt")),
                kind = esc(kind),
                gpu = esc(str_at(r, "gpu")),
                variant = esc(str_at(r, "variant")),
                billing = esc(str_at(r, "billing")),
                hours = r.get("hours").and_then(Value::as_u64).unwrap_or(0),
                quoted = quoted_html,
                recheck = recheck_html,
                holds = holds_html,
                delta = esc(&delta_html),
                src = esc(source_type),
                fstatus = esc(fstatus),
                hash = esc(hash),
                hash_short = esc(&hash_short),
            ));
        }
        format!(
            "<p class=\"muted small-note\">{note}</p><div class=\"panel table-panel records-panel\"><table class=\"data-table\"><thead><tr><th>Recorded</th><th>Kind</th><th>Query</th><th>Quoted</th><th>Recheck</th><th>Holds</th><th>Price delta</th><th>Source / freshness</th><th>Hash</th></tr></thead><tbody>{rows}</tbody></table></div>",
            note = esc(&records_note)
        )
    };

    let content = format!(
        r##"<section class="page-head">
  <span class="eyebrow">Verdict accuracy · starts from zero</span>
  <h1>Did the quoted cheapest verdict still hold later?</h1>
  <p class="lead">A periodic job snapshots the quoted cheapest comparable verdict (gpu, variant, billing, provider, price, timestamp, sourceType, freshness) for all catalog variants at 168h on-demand and later rechecks the same queries, recording whether the quoted cheapest still holds and the price delta. Records are append-only and SHA-256 hash-chained. Nothing is backfilled or invented.</p>
  <p class="muted small-note">{scope_copy} This is <strong>verdict accuracy</strong> (did quoted prices stay cheapest at recheck). It is distinct from <a class="text-link" href="/api/accuracy">/api/accuracy</a>, which reports inference parser/model accuracy.</p>
</section>

<section class="metric-strip receipt-stats accuracy-stats" aria-label="Verdict accuracy counters">
  <div class="panel mini-stat"><span>Snapshots</span><strong class="mono">{snapshots}</strong></div>
  <div class="panel mini-stat"><span>Rechecks</span><strong class="mono">{rechecks}</strong></div>
  <div class="panel mini-stat"><span>Still holds</span><strong class="mono">{holds}</strong></div>
  <div class="panel mini-stat"><span>Pending / resolved snapshots</span><strong class="mono">{pending} / {resolved}</strong></div>
  <div class="panel mini-stat"><span>Chain</span><strong>{chain_badge}</strong></div>
</section>

<section class="section-block" aria-labelledby="va-metric-title">
  <div class="section-heading"><div><span class="eyebrow">Measured from logged records only</span><h2 id="va-metric-title">Accuracy</h2></div><span class="badge mono">interval {interval}s</span></div>
  <div class="panel"><p>{accuracy_html}</p><p class="muted small-note">History begins at <span class="mono">{history_begins}</span>. Scope: {variants_with_snapshots} of {catalog_variants} catalog variants have snapshots; {variants_with_rechecks} have resolved rechecks. stillHolds means the same provider was still cheapest at the same price at recheck time; priceDeltaUsd is recheck price minus quoted price. Every percentage is shown with n (holds/rechecks); small-sample results (n&lt;5) are labelled.</p></div>
</section>

<section class="section-block" aria-labelledby="va-variant-title">
  <div class="section-heading"><div><span class="eyebrow">Per-variant breakdown</span><h2 id="va-variant-title">By catalog variant</h2></div><span class="badge mono">{scope_variants} variants in scope</span></div>
  <div class="panel table-panel va-variant-panel"><table class="data-table"><thead><tr><th>GPU</th><th>Variant</th><th>Snapshots</th><th>Rechecks (n)</th><th>Holds</th><th>Pending</th><th>Accuracy</th></tr></thead><tbody>{variant_rows}</tbody></table></div>
</section>

<section class="section-block" aria-labelledby="va-provider-title">
  <div class="section-heading"><div><span class="eyebrow">Per-provider accuracy</span><h2 id="va-provider-title">Where verdict-accuracy data supports it</h2></div><span class="badge mono">counts with n</span></div>
  <div class="panel table-panel"><table class="data-table"><thead><tr><th>Provider</th><th>Quoted snapshots</th><th>Resolved rechecks (n)</th><th>Holds</th><th>Was recheck cheapest</th><th>Accuracy</th></tr></thead><tbody>{provider_rows}</tbody></table></div>
  <p class="muted small-note">Per-provider accuracy counts only logged snapshot/recheck pairs where that provider was the quoted cheapest; it is not inferred from fixing data. Zero resolved pairs show "not enough resolved snapshots yet (n=0)".</p>
</section>

<section class="section-block" aria-labelledby="va-freshness-title">
  <div class="section-heading"><div><span class="eyebrow">Provider freshness</span><h2 id="va-freshness-title">Sources &amp; freshness per provider</h2></div><span class="badge mono">derived at request time</span></div>
  {provider_freshness_rows}
  <p class="muted small-note">Derived from <code>data/quotes.json</code> row metadata and catalog live mappings at request time (also in <code>/status</code> under <code>providers</code>). This is row freshness, separate from the verdict-accuracy table above; per-provider accuracy is never inferred from fixing or freshness data.</p>
</section>

<section class="section-block" aria-labelledby="va-log-title">
  <div class="section-heading"><div><span class="eyebrow">Hash-chained log</span><h2 id="va-log-title">Records</h2></div><a class="text-link mono" href="/api/verdict-accuracy">/api/verdict-accuracy</a></div>
  {table_html}
</section>

<div class="cta-row"><a class="btn btn-primary" href="/api/verdict-accuracy">Verdict accuracy JSON</a><a class="btn btn-secondary" href="/api/accuracy">Inference accuracy JSON</a><a class="btn btn-ghost" href="/console">Try console</a></div>"##,
        snapshots = snapshot_count,
        rechecks = recheck_count,
        holds = holds_count,
        pending = pending_count,
        resolved = resolved_count,
        chain_badge = chain_badge,
        interval = interval,
        accuracy_html = accuracy_html,
        history_begins = esc(history_begins),
        scope_copy = esc(&scope_copy),
        variants_with_snapshots = variants_with_snapshots,
        variants_with_rechecks = variants_with_rechecks,
        catalog_variants = catalog_variants,
        scope_variants = scope_variants,
        variant_rows = variant_rows,
        provider_rows = provider_rows,
        provider_freshness_rows = provider_freshness_rows,
        table_html = table_html,
    );
    layout_with_viewer(
        "Verdict accuracy — RackCite",
        "/accuracy",
        "Verdict-accuracy log: periodic snapshot and recheck of the quoted cheapest verdict, hash-chained from zero with honest empty state.",
        "accuracy-page",
        &content,
        viewer,
    )
}

pub(crate) fn pricing_page(viewer: Option<&PageViewer>) -> String {
    let mut gpu_options = String::from("<option value=\"\">Any GPU (optional)</option>");
    for g in catalog::gpu_list() {
        gpu_options.push_str(&format!("<option value=\"{g}\">{g}</option>", g = esc(g)));
    }
    let content = format!(
        r##"<section class="page-head pricing-head">
  <span class="eyebrow">Pricing · honest and pay-per-call</span>
  <h1>Free preview. 0.02 USDC per paid verdict. No subscriptions.</h1>
  <p class="lead">RackCite charges per request via x402 on Monad mainnet (eip155:143, primary rail) or Base mainnet (eip155:8453, second rail). There is no checkout, no recurring plan, and no fake buy button — only the free preview, the x402 paid endpoint, and a price-alert waitlist that is not live yet.</p>
</section>

<section class="section-block" aria-labelledby="tiers-title">
  <div class="section-heading"><div><span class="eyebrow">Tiers</span><h2 id="tiers-title">What exists today</h2></div><span class="badge mono">no subscription</span></div>
  <div class="pricing-grid">
    <div class="panel pricing-card">
      <span class="badge badge-lime">Free</span>
      <h3>Limited preview</h3>
      <p class="pricing-price mono">$0</p>
      <p class="muted">Real cheapest comparable verdict with the freshness badge, no account needed.</p>
      <ul>
        <li>Cheapest provider, hourly rate, total, savings</li>
        <li>One cheapest row only; full ranking locked</li>
        <li>Public console and <code>/api/preview</code></li>
      </ul>
      <div class="cta-row"><a class="btn btn-primary" href="/console">Open free preview</a><a class="btn btn-ghost" href="/api/preview?gpu=H100&amp;variant=SXM&amp;hours=168">Preview JSON</a></div>
    </div>
    <div class="panel pricing-card pricing-featured">
      <div class="pricing-badge-row"><span class="badge badge-violet">Paid · x402</span><span class="mono pricing-top-tag">PER CALL</span></div>
      <h3>Full cited verdict</h3>
      <p class="pricing-price mono">0.02 USDC <small>/ call</small></p>
      <p class="muted">Pay-per-call via x402 v2 exact on Monad mainnet (eip155:143, primary) or Base mainnet (eip155:8453, second rail, same payTo). No subscription, no account required.</p>
      <ul>
        <li>Full ranked comparison for the exact variant and billing</li>
        <li>Source URLs, verbatim passages, snapshot hashes</li>
        <li>Settlement receipt and freshness metadata</li>
      </ul>
      <div class="cta-row"><a class="btn btn-primary" href="/docs">x402 docs</a><a class="btn btn-ghost" href="/api/quote?gpu=H100&amp;variant=SXM&amp;hours=168&amp;billing=on-demand">Unpaid 402 challenge</a></div>
    </div>
    <div class="panel pricing-card">
      <span class="badge">Waitlist</span>
      <h3>Price alerts</h3>
      <p class="pricing-price mono">Not live yet</p>
      <p class="muted">Alerts are not live yet. Join the waitlist and we will only contact you if alerts launch.</p>
      <form class="waitlist-form" method="post" action="/api/waitlist" data-waitlist-form novalidate>
        <input type="hidden" name="intent" value="price_alert">
        <label class="field"><span>Email</span><input type="email" name="email" required maxlength="254" autocomplete="email" placeholder="you@example.com"></label>
        <label class="field"><span>GPU (optional)</span><select name="gpu">{gpu_options}</select></label>
        <div class="form-actions"><button type="submit" class="btn btn-primary" data-label-default="Join waitlist">Join waitlist</button></div>
        <p class="waitlist-status muted small-note" role="status" aria-live="polite">No emails are sent today. Stored append-only with mode 0600; never publicly listed.</p>
      </form>
    </div>
  </div>
</section>

<section class="section-block" aria-labelledby="pricing-faq-title">
  <div class="section-heading"><div><span class="eyebrow">Details</span><h2 id="pricing-faq-title">What you pay and what you get</h2></div></div>
  <div class="panel">
    <ul class="plain-list pricing-faq-list">
      <li><strong>Paid endpoint:</strong> <code>GET /api/quote?gpu=H100&amp;variant=SXM&amp;hours=168&amp;billing=on-demand</code> returns HTTP 402 with x402 v2 payment requirements until paid: two accepts entries, Monad eip155:143 first (primary) and Base eip155:8453 second, both 0.02 USDC (20000 atomic units), same payTo.</li>
      <li><strong>Two rails:</strong> Monad stays the headline rail; Base USDC is accepted alongside it. No settled Base payment is claimed until one is recorded on <a class="text-link" href="/receipts">/receipts</a>.</li>
      <li><strong>No subscription:</strong> there is no recurring billing, no plan checkout, and no stored card. Each paid call settles separately via x402.</li>
      <li><strong>Freshness SLA:</strong> paid verdicts require a fresh live-api row (60 minutes); curated rows are labelled with their checked date and excluded after 30 days.</li>
      <li><strong>Alerts:</strong> price alerts are a waitlist only — not a live feature. Joining does not subscribe you to anything yet.</li>
      <li><strong>Questions or API details:</strong> see <a class="text-link" href="/docs">/docs</a> and <a class="text-link" href="/openapi.json">/openapi.json</a>.</li>
    </ul>
  </div>
</section>"##,
        gpu_options = gpu_options,
    );
    layout_with_viewer(
        "Pricing — RackCite",
        "/pricing",
        "Honest RackCite pricing: free limited preview, 0.02 USDC per paid verdict via x402 (no subscription), and price-alert waitlist (not live yet).",
        "pricing-page",
        &content,
        viewer,
    )
}

pub(crate) fn docs_page(
    accuracy: &Value,
    price_atomic: &str,
    viewer: Option<&PageViewer>,
) -> String {
    let provider_freshness_rows = provider_freshness_table(
        &crate::compare::provider_freshness_json(crate::accounts::now_unix()),
    );
    let endpoints = [
        ("GET", "/", "Free", "text/html", "Landing page with replay verdict, live market board ticker/activity, comparable/rejected tables, gateway evidence, and 402 explainer."),
        ("GET", "/console", "Free · no login needed", "text/html", "Public limited preview console (fixed on-demand billing, inline hours validation, GPU change preserving hours, live board) rendering the real cheapest verdict with locked ranking/sources and paid panel (HTTP 400 with rendered error panel on invalid parameters)."),
        ("GET", "/partials/preview", "Free", "text/html fragment", "Limited preview verdict fragment for progressive enhancement of the public console: real cheapest comparable verdict, locked items list, and paid panel; HTTP 200 on valid params, HTTP 400 with error fragment on invalid params."),
        ("GET / POST", "/login", "Free (CSRF on POST)", "text/html", "Account login form (POST sets rackcite_session HttpOnly cookie, 303 to next or /dashboard). Invalid credentials and unknown email return the same generic message and 401; rate limit 429 after 10 failed tries per email+IP in 15 min (in-memory)."),
        ("GET / POST", "/signup", "Free (CSRF on POST)", "text/html", "Account signup (email + password >= 10 chars, Argon2 hash). Creates a session and 303 redirects to /dashboard."),
        ("POST", "/logout", "CSRF required", "303 redirect", "Deletes server-side session and clears rackcite_session cookie, 303 to /. GET /logout only redirects safely without mutating state."),
        ("GET", "/dashboard", "Session required", "text/html", "Authenticated account dashboard (unauthenticated -> 303 /login?next=/dashboard): usage counters, API key create (full key shown once) and revoke, watchlist add/remove with real current cheapest comparison, quote history, and account receipts, plus live market board."),
        ("POST", "/dashboard/api-keys", "Session + CSRF", "text/html", "Create named API key (rc_live_...); returns dashboard page showing full plaintext key once. Only SHA-256 hash persisted."),
        ("POST", "/dashboard/api-keys/revoke", "Session + CSRF + confirm", "text/html", "Revoke own API key (requires confirm=yes); revoked keys rejected with 401 on API endpoints."),
        ("POST", "/dashboard/watchlist", "Session + CSRF", "text/html", "Add watchlist item (catalog gpu + matching variant, target_price > 0 USD/hour)."),
        ("POST", "/dashboard/watchlist/remove", "Session + CSRF", "text/html", "Remove own watchlist item by item_id."),
        ("GET", "/fixing", "Free", "text/html", "Hash-chained periodic fixing page: full-catalog dated rows (all 50 variants attempted; absent variants counted), truncated hash/prevHash, H100 SXM sparkline, derived full-catalog-since note, honest history-begins note."),
        ("GET", "/api/fixing", "Free", "application/json", "Latest fixing snapshot plus chainValid, intervalSecs, history count, and derived scope (firstFullScopeEntryAt, variant counts/coverage)."),
        ("GET", "/api/fixing/history", "Free", "application/json", "Dated fixing history ({fixings, count, chainValid, historyBeginsAt, scope}) with additive per-entry variantCount/catalogVariantCount/absentVariantCount/fullScope, ?limit= 1..=500 (default 50)."),
        ("GET", "/api/live/feed", "Free", "application/json", "Live market board feed: generatedAt, real cheapest ticker rows (with deltaVsPrevFixingPct vs latest fixing), counters, real-only activity, and fixing summary."),
        ("GET", "/receipts", "Free", "text/html or application/json", "Content-negotiated receipts page or unchanged {receipts:[...]} JSON; ?format=html / ?format=json override Accept."),
        ("GET", "/api/receipts", "Free", "application/json", "Always returns {receipts:[...]} JSON (or 500 receipts_unavailable), regardless of Accept."),        ("GET", "/docs", "Free", "text/html", "This human-readable HTML API and UI documentation."),
        ("GET", "/openapi.json", "Free", "application/json", "OpenAPI 3.1 machine-readable specification."),
        ("GET", "/api/preview", "Free", "application/json", "Free limited preview JSON (limited: true): real cheapest comparable verdict and cheapest row only (provider, pricePerHourUsd, totalUsd, checkedAt, sourceType, comparable, freshness); full ranking, other provider prices, and source details locked. Freshness SLA: live-api rows older than 60 minutes are stale and excluded; curated rows are labelled curated with checkedDate and excluded after 30 days."),
        ("GET", "/api/catalog", "Free", "application/json", "GPU and variant catalog ({gpus:[{gpu,variants:[{variant,memoryGb,liveProviders,curatedProviders}]}],count,variantCount,notes}); liveProviders lists live RunPod/Vast.ai mappings, curatedProviders lists sourced snapshot providers per gpu+variant (Lambda, Hyperstack, Shadeform where listed)."),
        ("GET", "/api/replay", "Free", "application/json", "Deterministic 168h H100 SXM on-demand example snapshot checked 2026-12-24 with exact passages, hashes, rejectedQuotes, and proof links."),
        ("GET", "/.well-known/402index-verify.txt", "Free", "text/plain", "402 Index domain-claim verification file: returns the public verification hash as the entire body (env override 402INDEX_VERIFY_HASH)."),
        ("GET", "/api/quote", "0.02 USDC x402", "application/json", "Paid comparison; unpaid GET returns HTTP 402 + PAYMENT-REQUIRED with two accepts entries (Monad eip155:143 first, Base eip155:8453 second, same payTo). Per-network facilitator routing; fail-closed on mismatch/unsupported network/facilitator error; network-scoped replay key (409 payment_replay_detected). Settled responses include receipt with network + txHash, freshness on verdict/rows, and PAYMENT-RESPONSE (network fallback). Atomic replay reservation: settled/in-flight duplicate 409; clean settle failure releases payload; settlement_pending/timeout/5xx allows identical-body reconcile retry that re-submits /settle directly without a second /verify; X-PAYMENT fallback accepted; 402 has Cache-Control no-store. Refuses with HTTP 503 no_fresh_live_rows before settlement when no fresh live-api row exists (not charged)."),
        ("GET", "/status", "Free", "application/json", "combined_status_json(): integration status keys plus inference, analytics, researchGateway (env presence only), and additive providers freshness (per-provider sourceType, row counts, newest/oldest checkedAt, labelled/excluded counts derived at request time from data/quotes.json)."),
        ("GET", "/api/accuracy", "Free", "application/json", "Inference accuracy_report(): deterministic baseline metrics and model status with modelAccuracy null until measured. Distinct from /api/verdict-accuracy."),
        ("GET", "/accuracy", "Free", "text/html", "Verdict-accuracy log page: periodic snapshot and later recheck of the quoted cheapest verdict for all 50 catalog variants at 168h on-demand (legacy H100-only history retained), per-variant and per-provider breakdowns with n, small-sample labels, hash-chained from zero with honest empty state."),
        ("GET", "/api/verdict-accuracy", "Free", "application/json", "Verdict-accuracy log JSON: chainValid, snapshotCount, recheckCount, holdsCount, accuracy (null until first recheck), pendingSnapshotCount, resolvedSnapshotCount, scope, byVariant[], byProvider[], historyBeginsAt, intervalSecs, records[]."),
        ("GET", "/pricing", "Free", "text/html", "Honest pricing tiers: free limited preview, 0.02 USDC per-call paid verdict via x402, and price-alert waitlist (not live yet)."),
        ("POST", "/api/waitlist", "Free (rate limited)", "application/json", "Join the price-alert waitlist (email, intent=price_alert, optional gpu/variant/provider). Append-only JSONL in WAITLIST_FILE mode 0600; 5 requests per IP per 10 min; duplicate returns alreadyRegistered:true; no GET listing."),
        ("GET", "/health", "Free", "application/json", "Liveness check {\"ok\":true,\"service\":\"rackcite\"}."),
        ("POST", "/admin/refresh-snapshot", "Admin token", "application/json", "Manual fail-soft refresh of Lambda SXM and Vast.ai typical rows; x-admin-token or Authorization: Bearer."),
        ("GET", "/mcp", "Free", "application/json", "MCP endpoint description (GET with Accept: text/event-stream returns 405)."),
        ("POST", "/mcp", "Free", "application/json", "MCP JSON-RPC 2.0 initialize, tools/list, tools/call including gpu_catalog, preview_verdict, replay_example, quote_challenge, rackcite_fixing, rackcite_live."),
        ("GET", "/assets/logo-mark.png", "Free", "image/png", "Embedded nav mark asset with public cache headers."),
        ("GET", "/assets/logo-owner.png", "Free", "image/png", "Embedded full logo asset with public cache headers."),
        ("GET", "/assets/banner.jpg", "Free", "image/jpeg", "Embedded banner image used in the landing card and og:image."),
        ("GET", "/assets/three.module.min.js", "Free", "text/javascript", "Vendored Three.js 0.170.0 module for the landing hero WebGL rack (lazy-loaded, reduced-motion safe)."),
    ];
    let endpoint_rows: String = endpoints
        .iter()
        .map(|(method, path, access, format, desc)| {
            format!(
                "<tr><td data-label=\"Method\" class=\"mono\">{method}</td><td data-label=\"Path\" class=\"mono wrap-anywhere\"><code>{path}</code></td><td data-label=\"Access\">{access}</td><td data-label=\"Response\">{format}</td><td data-label=\"Description\">{desc}</td></tr>",
                method = esc(method),
                path = esc(path),
                access = esc(access),
                format = esc(format),
                desc = esc(desc),
            )
        })
        .collect();

    let error_rows = [
        ("400", "invalid_parameters", "Query validation failed on /api/preview, /api/quote, /console, or /partials/preview (gpu not in catalog, variant not allowed for that gpu, bad hours/billing, or duplicate parameter). Message lists allowed GPUs or allowed variants for the chosen GPU. Quote rejects before 402 payment."),
        ("400", "invalid_payment_signature", "/api/quote PAYMENT-SIGNATURE header was missing/oversized for decoding, not valid base64, not JSON, or not an object."),
        ("402", "Payment required (body field error)", "Unpaid or denied /api/quote. Carries base64 PAYMENT-REQUIRED header and matching JSON body (x402Version 2, scheme exact, two accepts entries: Monad eip155:143 first and Base eip155:8453 second, amount 20000, same payTo). Facilitator verify/settle failure also fails closed with 402 and no quote data."),
        ("400", "unsupported_network", "PAYMENT-SIGNATURE payload named a network other than eip155:143 (Monad primary) or eip155:8453 (Base second), or omitted the network. No verify/settle attempted."),
        ("400", "payment_requirements_mismatch", "PAYMENT-SIGNATURE payload network/asset/amount/payTo/scheme did not match the selected rail requirements. No verify/settle attempted."),
        ("409", "payment_replay_detected", "PAYMENT-SIGNATURE payload was already recorded on the same network (network-scoped idempotency key). No settlement attempted."),
        ("401", "unauthorized", "POST /admin/refresh-snapshot with wrong token, or invalid login credentials (HTML form with a generic message)."),
        ("401", "invalid_api_key", "Invalid or revoked API key presented via X-API-Key or Authorization: Bearer rc_... on /api/preview, /api/quote, or /partials/preview. JSON body {error:\"invalid_api_key\", message:\"Invalid or revoked API key\"}."),
        ("403", "csrf_rejected", "POST form missing or invalid CSRF token (_csrf field plus rackcite_csrf cookie for anonymous forms, or session-bound token when logged in)."),
        ("429", "rate_limited", "Login, signup, or waitlist rate limit exceeded (in-memory per-instance counter, resets on restart)."),
        ("503", "admin_not_configured", "POST /admin/refresh-snapshot called when SNAPSHOT_ADMIN_TOKEN is not configured on the server."),
        ("503", "no_fresh_live_rows", "Paid GET /api/quote refused because no live-api price row fresher than 60 minutes exists. The payment signature was verified (non-charging) but settlement was never called, so charged:false and settlementAttempted:false; free /api/preview still shows labelled curated rows when available."),
        ("404", "not_found", "Unknown route; JSON body {error:\"not_found\", message:\"Route not found\"}."),
        ("400", "invalid_email", "POST /api/waitlist rejected the email address (server-side validation)."),
        ("400", "invalid_context", "POST /api/waitlist rejected a gpu/variant/provider context field (invalid characters or too long)."),
        ("500", "waitlist_unavailable", "POST /api/waitlist could not append the waitlist record to WAITLIST_FILE."),
        ("500", "verdict_accuracy_unavailable", "GET /api/verdict-accuracy could not read VERDICT_ACCURACY_FILE."),
        ("500", "receipts_unavailable", "Receipt store could not be read on /receipts or /api/receipts (JSON returns this code; HTML Accept renders a 500 error page)."),
    ]
    .into_iter()
    .map(|(code, name, desc)| format!(
        "<tr><td data-label=\"Status\" class=\"mono\">{code}</td><td data-label=\"Error code\"><code>{name}</code></td><td data-label=\"Meaning\">{desc}</td></tr>",
        code = code, name = esc(name), desc = desc
    ))
    .collect::<String>();

    let metrics = &accuracy["baseline"]["metrics"];
    let baseline = &accuracy["baseline"];

    let (gpu_count, variant_count) = catalog::catalog_count();
    let gpu_allowed = catalog::gpu_list().join(", ");
    let mut distinct_variants: Vec<&str> = Vec::new();
    for entry in catalog::CATALOG {
        if !distinct_variants.contains(&entry.variant) {
            distinct_variants.push(entry.variant);
        }
    }
    let variant_allowed = distinct_variants.join(", ");
    let mut per_gpu_rows = String::new();
    for g in catalog::gpu_list() {
        let variants = catalog::variants_for(g);
        let list = variants
            .iter()
            .map(|v| v.variant)
            .collect::<Vec<_>>()
            .join(", ");
        let default_v = variants.first().map(|v| v.variant).unwrap_or("");
        per_gpu_rows.push_str(&format!(
            "<tr><td data-label=\"GPU\"><code>{gpu}</code></td><td data-label=\"Allowed variants\" class=\"mono\">{list}</td><td data-label=\"Default variant\"><code>{default_v}</code></td></tr>",
            gpu = esc(g),
            list = esc(&list),
            default_v = esc(default_v),
        ));
    }

    let content = format!(
        r##"<div class="docs-layout">
<aside class="docs-sidebar" aria-label="Documentation navigation">
  <div class="docs-search"><span aria-hidden="true">⌕</span><input id="docs-search" type="search" placeholder="Search docs…" aria-label="Search documentation" autocomplete="off"><kbd aria-hidden="true">/</kbd><button type="button" class="docs-search-clear" id="docs-search-clear" aria-label="Clear documentation search" hidden>Clear</button></div>
  <p class="docs-no-results" id="docs-no-results" role="status" hidden>No sections match your search. Use <strong>Clear</strong> in the search box to show all sections.</p>
  <nav class="docs-nav" aria-label="Documentation sections">
    <p class="docs-nav-group">Getting Started</p>
    <a href="#overview" data-search="overview introduction guide agent">Overview</a>
    <a href="#curl" data-search="quick start curl terminal replay preview">Quick Start (curl)</a>
    <a href="#x402-flow" data-search="x402 payment 402 usdc monad sign settle facilitator">x402 Payment Flow</a>
    <a href="#accounts-auth" data-search="login signup logout session csrf rate limit api key dashboard">Accounts, Login &amp; API Keys</a>
    <p class="docs-nav-group">API Reference</p>
    <a href="#endpoints" data-search="endpoint reference routes api quote preview replay receipts status health openapi">Endpoint Reference</a>
    <a href="#parameters" data-search="parameters validation gpu hours variant billing">Parameters &amp; Validation</a>
    <a href="#errors" data-search="error codes 400 402 401 404 500 invalid">Error Codes</a>
    <p class="docs-nav-group">Market &amp; SDK</p>
    <a href="#live-fixing" data-search="live feed ticker polling fixing hash chain history sparkline">Live Feed &amp; Fixings</a>
    <a href="#sdks-mcp" data-search="typescript python sdk client mcp tools library">SDKs &amp; MCP Tools</a>
    <p class="docs-nav-group">Methodology</p>
    <a href="#comparability" data-search="comparable ranking rejected variant billing passage hash sha256">Comparable-Only Ranking</a>
    <a href="#freshness" data-search="freshness snapshot provenance checkedat gateway refresh">Freshness &amp; Provenance</a>
    <a href="#accuracy-honesty" data-search="accuracy model fortytwo zai baseline honesty">Accuracy Honesty</a>
    <p class="docs-nav-group">Operations</p>
    <a href="#receipts-negotiation" data-search="receipts html json settlement ledger">Receipts</a>
    <a href="#configuration-status" data-search="configuration status rpc inference analytics">Configuration Status</a>
    <a href="#testnet-proof" data-search="testnet proof settlement transaction explorer">Testnet Proof</a>
    <p class="docs-nav-group">Machine-Readable</p>
    <a href="/openapi.json" data-search="openapi json spec machine">OpenAPI 3.1 JSON ↗</a>
    <a href="/api/replay" data-search="replay free example json">Free Replay JSON ↗</a>
    <a href="/api/catalog" data-search="catalog gpu variants providers">GPU Catalog JSON ↗</a>
    <a href="/status" data-search="status json health">Live Status JSON ↗</a>
  </nav>
  <p class="docs-side-note mono">0.02 USDC · Monad eip155:143 primary<br>Base eip155:8453 second · x402 v2 exact</p>
</aside>
<div class="docs-main">
<section class="page-head docs-hero" id="overview">
  <span class="eyebrow">Documentation</span>
  <h1>RackCite API &amp; agent guide</h1>
  <p class="lead">Sourced comparable GPU rental quotes across {gpu_count} catalog GPU models ({variant_count} variants) paid per request via x402 on Monad mainnet (eip155:143, primary rail) or Base mainnet (eip155:8453, second rail). Machine-readable OpenAPI 3.1: <a class="text-link" href="/openapi.json">/openapi.json</a>; GPU catalog JSON: <a class="text-link" href="/api/catalog">/api/catalog</a>.</p>
  <div class="cta-row"><a class="btn btn-primary" href="/console">Public console (no login)</a><a class="btn btn-secondary" href="/dashboard">Account dashboard</a><a class="btn btn-ghost" href="/fixing">Fixing history</a></div>
  <p class="muted small-note">Contact: <a class="text-link" href="mailto:{contact_email}">{contact_email}</a> · <a class="text-link" href="{contact_url}">{contact_url}</a> · same contact in <a class="text-link" href="/openapi.json">/openapi.json</a> and <a class="text-link" href="/.well-known/x402">/.well-known/x402</a>.</p>
</section>

<section class="section-block" id="x402-flow" aria-labelledby="flow-title">
  <div class="section-heading"><div><span class="eyebrow">Payment protocol</span><h2 id="flow-title">x402 v2 exact flow</h2></div><span class="monad-badge mono">Monad eip155:143 primary · Base eip155:8453 second</span></div>
  <div class="prose-panel panel">
    <p>Paid endpoint: <code>GET /api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand</code>. Price is <strong>0.02 USDC</strong> (<code>{price_atomic}</code> atomic units, 6 decimals), scheme <code>exact</code>, offered on two rails with the same EVM <code>payTo</code>. <strong>Monad mainnet <code>eip155:143</code> is primary:</strong> USDC asset <code>0x754704Bc059F8C67012fEd69BC8A327a5aafb603</code>, EIP-712 domain <code>name: "USDC"</code>, <code>version: "2"</code>. <strong>Base mainnet <code>eip155:8453</code> is the second rail:</strong> USDC asset <code>0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913</code>, EIP-712 domain <code>name: "USD Coin"</code>, <code>version: "2"</code>. maxTimeoutSeconds 300.</p>
    <ol class="doc-steps">
      <li><strong>Unpaid request:</strong> receive HTTP <code>402</code> with base64 <code>PAYMENT-REQUIRED</code> header and a matching JSON body containing <code>x402Version: 2</code> and exactly two <code>accepts</code> entries: Monad <code>eip155:143</code> first, Base <code>eip155:8453</code> second.</li>
      <li><strong>Sign:</strong> build and sign the EIP-712 USDC payment payload with an x402 client, then retry with header <code>PAYMENT-SIGNATURE: base64(JSON.stringify(paymentPayload))</code> (legacy <code>X-PAYMENT</code> is accepted as a fallback). Payloads must be <code>x402Version: 2</code> with a well-typed <code>accepted</code> object and exact authorization; non-string/missing fields and a wrong Base EIP-712 name are rejected with <code>400</code> before any facilitator call.</li>
      <li><strong>Verify and settle:</strong> RackCite routes by the payment payload's network, rejects unsupported networks and mismatched asset/amount/payTo before any facilitator call, then posts <code>x402Version: 2</code>, <code>paymentPayload</code>, and the selected rail's <code>paymentRequirements</code> to that network's facilitator <code>/verify</code> and <code>/settle</code> endpoints. It fails closed on either rail: any verify/settle failure, timeout, or non-success returns another <code>402</code> (with <code>Cache-Control: no-store</code>) and never returns paid quotes. The network-scoped replay key is reserved atomically before settlement: a settled or in-flight duplicate returns <code>409 payment_replay_detected</code> with no second settlement; a definitive clean settle failure releases the reservation so the same payload can retry; a <code>settlement_pending</code>, timeout, or 5xx keeps a pending/unknown record and an identical-body retry re-submits the identical payload directly to <code>/settle</code> (without a second <code>/verify</code>) to reconcile instead of returning 409. Facilitator calls use <code>FACILITATOR_TIMEOUT_SECS</code> (default 120s).</li>
      <li><strong>Settled response:</strong> returns the comparison JSON plus a <code>receipt</code> object recording the settled <code>network</code> and <code>txHash</code>, and the base64 <code>PAYMENT-RESPONSE</code> header carries the facilitator settle result with the selected <code>network</code> (added as fallback if omitted). The pre-settle reservation is updated in place to <code>settled</code>, so no orphan <code>settlement_attempted</code> row is left behind. No Base settlement is claimed until one is actually recorded.</li>
    </ol>
  </div>
</section>

<section class="section-block" id="accounts-auth" aria-labelledby="accounts-auth-title">
  <div class="section-heading"><div><span class="eyebrow">Accounts &amp; API keys</span><h2 id="accounts-auth-title">Sessions, CSRF, API keys &amp; rate limits</h2></div></div>
  <div class="prose-panel panel">
    <ul>
      <li><strong>Account dashboard vs public console:</strong> <code>/console</code> is the free public preview console and needs no login. <code>/dashboard</code> is private to your account: unauthenticated requests receive <code>303 Location: /login?next=/dashboard</code>. Navigation shows <code>Login</code> / <code>Sign up</code> or your account email plus a CSRF-protected <code>Logout</code> form.</li>
      <li><strong>Passwords &amp; sessions:</strong> signup validates email shape and password length &gt;= 10 characters. Passwords are hashed with Argon2id. Sessions last 7 days; cookie <code>rackcite_session</code> carries a random 32-byte token with <code>HttpOnly</code>, <code>SameSite=Lax</code>, <code>Path=/</code>, and <code>Secure</code> when the request arrives over HTTPS (<code>x-forwarded-proto: https</code>). Only SHA-256 of the session token is stored. Wrong password and unknown email return the identical message <code>Invalid email or password.</code> with HTTP 401, and unknown-email verification still runs a dummy Argon2 check. Logout deletes the server-side session.</li>
      <li><strong>CSRF:</strong> every POST form includes hidden <code>_csrf</code>. Logged-in tokens are bound to the session row server-side; anonymous login/signup forms use a double-submit cookie <code>rackcite_csrf</code> (HttpOnly, SameSite=Lax) plus the hidden field, compared in constant time. Missing or mismatched tokens return HTTP 403.</li>
      <li><strong>Rate limits (honest limitation):</strong> login allows 10 failed attempts per email+IP key in 15 minutes before returning HTTP 429 with a generic message; signup is also rate-limited per IP. The client IP is the first valid <code>X-Forwarded-For</code> hop only when the socket peer is a private/loopback proxy (such as Traefik on the same host or Docker network); direct public peers use their socket IP, so clients cannot choose a fresh limiter key. Counters are held <strong>in memory per process</strong> (not shared across instances and reset on restart).</li>
      <li><strong>API keys:</strong> created from <code>/dashboard</code> with a display name. The full plaintext <code>rc_live_...</code> key is shown <strong>once</strong> in the creation response page and only its SHA-256 hash and prefix are stored. Revoke from the dashboard (requires confirmation checkbox); revoked keys immediately return 401. Never store or log keys in plaintext.</li>
      <li><strong>API key &amp; session attribution:</strong> send <code>X-API-Key: rc_live_...</code> or <code>Authorization: Bearer rc_live_...</code> on <code>GET /api/preview</code> or <code>GET /api/quote</code>. A presented invalid or revoked key returns HTTP 401 <code>invalid_api_key</code>. A valid key or session cookie attributes preview runs, quote challenges, paid quotes, and (for paid quotes) settlement receipt IDs to your account. <strong>API keys and sessions never bypass x402 payment:</strong> unpaid <code>/api/quote</code> always returns HTTP 402 (0.02 USDC on Monad <code>eip155:143</code> primary or Base <code>eip155:8453</code> second rail), and requests with no credentials work exactly as before.</li>
      <li><strong>Account receipts:</strong> global <code>/receipts</code> is unchanged. Your dashboard filters the receipt store to receipt IDs linked to paid quotes made with your session or API key. Until a paid mainnet settlement occurs, it honestly shows no mainnet receipts yet.</li>
    </ul>
  </div>
</section>

<section class="section-block" id="endpoints" aria-labelledby="endpoints-title">
  <div class="section-heading"><div><span class="eyebrow">All routes</span><h2 id="endpoints-title">Endpoint reference</h2></div></div>
  <div class="panel table-panel"><table class="data-table docs-table"><thead><tr><th>Method</th><th>Path</th><th>Access</th><th>Response</th><th>Description</th></tr></thead><tbody>{endpoint_rows}</tbody></table></div>
</section>

<section class="section-block" id="curl" aria-labelledby="curl-title">
  <div class="section-heading"><div><span class="eyebrow">Terminal</span><h2 id="curl-title">curl examples</h2></div></div>
  <div class="curl-grid">
    {curl_preview}
    {curl_replay}
    {curl_402}
    {curl_receipts}
    {curl_status}
    {curl_accuracy}
  </div>
</section>

<section class="section-block" id="parameters" aria-labelledby="params-title">
  <div class="section-heading"><div><span class="eyebrow">Request validation</span><h2 id="params-title">Parameters &amp; validation</h2></div></div>
  <div class="panel table-panel"><table class="data-table"><thead><tr><th>Parameter</th><th>Allowed values</th><th>Default</th><th>Validation rules</th></tr></thead><tbody>
    <tr><td data-label="Parameter"><code>gpu</code></td><td data-label="Allowed values"><code>{gpu_allowed}</code> (case-insensitive)</td><td data-label="Default"><code>H100</code></td><td data-label="Validation rules">Any value outside the {gpu_count} catalog GPUs → 400 <code>invalid_parameters</code> listing allowed GPUs. Normalized via uppercase key with spaces, hyphens, and underscores stripped (e.g. <code>rtx-4090</code> → <code>RTX4090</code>).</td></tr>
    <tr><td data-label="Parameter"><code>hours</code></td><td data-label="Allowed values">Integer 1..=8760</td><td data-label="Default"><code>168</code></td><td data-label="Validation rules">ASCII digits only, non-empty, 1 through 8760 inclusive; 0, negatives, decimals, 9000, and non-numbers → 400.</td></tr>
    <tr><td data-label="Parameter"><code>variant</code></td><td data-label="Allowed values">Per-GPU variants from catalog (all distinct variants: <code>{variant_allowed}</code>)</td><td data-label="Default">First catalog variant for the GPU (<code>H100</code> → <code>SXM</code>, <code>A100</code> → <code>PCIe-80GB</code>)</td><td data-label="Validation rules">Must belong to the selected GPU's variants (same space/hyphen/underscore-normalized matching, e.g. <code>sxm-80gb</code> → <code>SXM-80GB</code>). Mismatch such as <code>gpu=RTX4090&amp;variant=SXM</code> → 400 listing allowed variants for that GPU.</td></tr>
    <tr><td data-label="Parameter"><code>billing</code></td><td data-label="Allowed values">on-demand</td><td data-label="Default"><code>on-demand</code></td><td data-label="Validation rules">Spot/reserved quotes are not sourced comparably yet, so spot/reserved/other values → 400 before payment. Never charge for an empty comparison.</td></tr>
  </tbody></table></div>
  <p class="muted">Duplicate occurrences of any recognized parameter (<code>gpu</code>, <code>hours</code>, <code>variant</code>, <code>billing</code>) return 400. Unknown query parameters are ignored. <code>/dashboard</code> and <code>/partials/preview</code> apply identical validation and both return HTTP 400 with a rendered friendly error panel/fragment when invalid (rather than a 200 page containing an error).</p>
  <details class="evidence-details"><summary>Per-GPU allowed variants and defaults ({gpu_count} GPUs, {variant_count} variants)</summary>
    <div class="panel table-panel"><table class="data-table"><thead><tr><th>GPU</th><th>Allowed variants</th><th>Default variant</th></tr></thead><tbody>{per_gpu_rows}</tbody></table></div>
  </details>
</section>

<section class="section-block" id="errors" aria-labelledby="errors-title">
  <div class="section-heading"><div><span class="eyebrow">Failure modes</span><h2 id="errors-title">Error codes</h2></div></div>
  <div class="panel table-panel"><table class="data-table"><thead><tr><th>Status</th><th>Error code</th><th>Meaning</th></tr></thead><tbody>{error_rows}</tbody></table></div>
</section>

<section class="section-block" id="comparability" aria-labelledby="comp-title">
  <div class="section-heading"><div><span class="eyebrow">Ranking rules</span><h2 id="comp-title">Comparable-only ranking, passages &amp; snapshotHash</h2></div></div>
  <div class="prose-panel panel">
    <p><strong>Comparable-only rule:</strong> only rows for the requested GPU with matching <code>variant</code> and <code>billing</code> and a finite positive price enter <code>quotes</code>, sorted by total price, hourly price, then provider. Matching-GPU rows that fail variant, billing, or price checks appear in <code>rejectedQuotes</code> with <code>comparable: false</code> and a <code>rejectionReasons</code> string array, and are explained in <code>notes</code>. They are never ranked or mixed into <code>quotes</code>, even when cheaper. Rows for other GPU models are ignored and counted in <code>notes</code>.</p>
    <p>Every accepted and rejected comparison row from <code>/api/quote</code> and <code>/api/replay</code> carries <code>sourcePassage</code>, <code>sourcePassageKind</code> (<code>provider-page</code>, <code>live-api-field</code>, or <code>curated-snapshot</code>), <code>snapshotHash</code>, and <code>snapshotHashAlgorithm: "sha256"</code>. Provider-page rows carry verbatim provider text; live-api-field rows carry exact GraphQL field references; curated rows lacking a stored passage receive a clearly labelled synthesized summary with kind <code>curated-snapshot</code>.</p>
    <p>Canonical hash input (UTF-8, <code>|</code>-separated in exact order, where <code>priceCents</code> is rounded integer cents):</p>
    <pre class="canonical-pre"><code>provider|gpu|variant|billing|priceCents|sourceUrl|checkedAt|sourceType|sourcePassageKind|sourcePassage</code></pre>
    <p><code>priceCents</code> is <code>round(pricePerHourUsd * 100)</code>. Recompute lowercase hex SHA-256 over those exact bytes to verify a row. Gateway-refreshed rows use <code>sourceType: "gateway-evidence"</code> and include <code>evidenceId</code> and <code>requestId</code> when supplied. Free <code>/api/preview</code> returns <code>limited: true</code> with the real cheapest comparable verdict and a single-row <code>quotes</code> array containing only <code>provider</code>, <code>pricePerHourUsd</code>, <code>totalUsd</code>, <code>checkedAt</code>, <code>sourceType</code>, and <code>comparable</code> — <code>sourceUrl</code>, <code>sourcePassage</code>, and <code>snapshotHash</code> are omitted (locked), not faked, and other providers' prices are never returned. Paid <code>GET /api/quote</code> (0.02 USDC via x402 on <code>eip155:143</code>) unlocks the full sourced comparison with hashes.</p>
  </div>
</section>

<section class="section-block" id="freshness" aria-labelledby="fresh-title">
  <div class="section-heading"><div><span class="eyebrow">Data provenance</span><h2 id="fresh-title">Freshness &amp; snapshot semantics</h2></div></div>
  <div class="prose-panel panel">
    <p><code>/api/replay</code> is fixed and deterministic: generatedAt <code>2026-12-24T00:00:00Z</code>, checked 2026-12-24, 168 hours of H100 SXM on-demand. It makes no network calls and is explicitly <strong>not a live quote</strong>.</p>
    <p><strong>Provider methodology (comparable-only, never invent a price):</strong></p>
    <ul>
      <li><strong>RunPod live GraphQL</strong> (<code>https://api.runpod.io/graphql</code>, 5s timeout) runs for every catalog variant with a <code>runpod_id</code> mapping. It emits <code>RunPod Secure</code> only when <code>secureCloud == true &amp;&amp; securePrice &gt; 0</code> and <code>RunPod Community</code> only when <code>communityCloud == true &amp;&amp; communityPrice &gt; 0</code> — placeholder prices on disabled cloud tiers are never emitted. Passages cite <code>gpuTypes[id="..."]</code> fields with <code>sourceType: live-api</code>, <code>sourcePassageKind: live-api-field</code>. On failure it fails soft to gateway-refreshed or curated RunPod rows.</li>
      <li><strong>Vast.ai live bundles API</strong> (<code>https://console.vast.ai/api/v0/bundles/?q=...</code>, no API key, 5s timeout) runs for every catalog variant with a <code>vast_name</code> mapping. The query asks for <code>verified=true</code>, <code>rentable=true</code>, <code>num_gpus=1</code>, the exact <code>gpu_name</code>, ordered by <code>dph_total</code> ascending. RackCite then keeps only offers whose <code>gpu_ram</code> (MB) is within <strong>92%..108%</strong> of <code>memory_gb * 1024</code> — rejecting modded 48GB RTX 4090s and wrong-memory A100 SXM4 listings — and picks the cheapest passing offer at its exact <code>dph_total</code>. The passage is <code>offers[id=...].dph_total = ...</code>. This is the cheapest verified 1x GPU marketplace listing at check time (marketplace host varies), <strong>not a typical rate</strong>.</li>
      <li><strong>Hyperstack curated snapshots</strong> come from direct provider pages (<code>https://www.hyperstack.cloud/gpu-pricing</code> and per-GPU pages; <code>sourceType: curated</code>, <code>sourcePassageKind: provider-page</code>): 1x on-demand per-GPU USD/hour rows for H100 SXM, H100 PCIe, H200 SXM, A100 SXM-80GB, A100 PCIe-80GB, L40, RTXA4000, RTXA6000, and RTXPRO6000 Server-96GB, each with a verbatim provider-page passage and its own <code>sourceUrl</code>. Hyperstack has no live API fetch here.</li>
      <li><strong>Shadeform curated snapshots</strong> come from the public marketplace API <code>https://api.shadeform.ai/v1/instances/types</code> (<code>sourceType: curated</code>, <code>sourcePassageKind: live-api-field</code>): the cheapest available <code>on_demand</code> 1x GPU instance type per exact catalog variant (<code>hourly_price</code> in cents/hr; passage records cloud, instance type, <code>configuration.num_gpus = 1</code>, GPU type, VRAM, interconnect, and availability). Shadeform is a marketplace, so its price reflects the underlying cloud's price; rows are comparable-only exact variant mappings and never divide multi-GPU node prices. Shadeform has no request-time live fetch here — these are point-in-time curated snapshots.</li>
      <li><strong>Lambda curated snapshots</strong> come from <code>https://lambda.com/pricing</code> (<code>sourceType: curated</code>, <code>sourcePassageKind: provider-page</code>): existing H100 SXM $4.89 / PCIe $3.79 rows, plus 1x GPU rows checked 2026-12-24T13:50:00Z for B200 SXM ($7.99), GH200 standard ($2.59), A100 SXM-40GB ($1.99), A100 PCIe-40GB ($1.99), A10 standard ($1.29), RTXA6000 standard ($1.09), and QuadroRTX6000 standard ($0.69). Lambda has no live API fetch here — these are point-in-time curated snapshots (and gateway-refreshed H100 SXM evidence when configured). Research-gateway refreshed rows overlay on <code>provider + gpu + variant + billing</code>; live RunPod and live Vast.ai rows also replace only matching <code>provider + gpu + variant + billing</code> rows. Their <code>checkedAt</code> and the gateway fields in <code>/status</code> (<code>refreshIntervalSecs</code>, <code>lastUpdatedAt</code>, <code>attempts</code>) report when content was pulled. Failed fetches are fail-soft and keep previous/curated rows. Totals cover GPU time only and exclude storage, egress, and taxes.</li>
      <li><strong>Curated-only models / variants:</strong> variants with neither <code>runpod_id</code> nor <code>vast_name</code> (<code>GH200 standard</code>, <code>A10 standard</code>, <code>A100 PCIe-40GB</code>) are curated-only (Lambda, plus Shadeform for GH200 standard and A10 standard). Variants with no matching live or sourced curated row return an empty ranked <code>quotes</code> array (<code>cheapestProvider: null</code>) rather than an invented price. Prices are never fabricated from catalog memory or GPU names.</li>
    </ul>
    <p><strong>Per-provider freshness:</strong> <code>/status</code> includes an additive <code>providers</code> object (also rendered on <a class="text-link" href="/">/</a>, <a class="text-link" href="/accuracy">/accuracy</a>, and below) with <code>sourceType</code> (<code>live-api</code> when a request-time live fetch exists, else <code>curated</code>), <code>liveFetch</code>, <code>rowCount</code>, <code>curatedRowCount</code>, <code>variantCount</code>, <code>newestCheckedAt</code>, <code>oldestCheckedAt</code>, <code>labelledCuratedCount</code> (curated rows older than 7 days still included and labelled), <code>excludedCount</code> (rows excluded by the freshness SLA), and <code>freshnessState</code>, derived at request time from <code>data/quotes.json</code> metadata and catalog live mappings — never hardcoded counts or dates. Per-provider verdict accuracy lives in <code>/api/verdict-accuracy</code> <code>byProvider</code> and is shown with n on <a class="text-link" href="/accuracy">/accuracy</a>.</p>
    {provider_freshness_rows}
    <p><strong>Freshness SLA and <code>freshness</code> field semantics:</strong> every preview verdict/row and paid quote row carries <code>freshness: {{"status", "ageSeconds", "thresholdSeconds", "sourceType", "checkedAt", "checkedDate"}}</code> (curated rows also carry <code>maxAgeSeconds</code>). <code>sourceType</code> is <code>live-api</code> for stored <code>live-api</code>/<code>gateway-evidence</code> rows and <code>curated</code> otherwise. Live-api rows with <code>ageSeconds &lt;= 3600</code> are <code>fresh</code>; older live-api rows are <code>stale</code> and excluded from ranking and verdict (they appear only in <code>rejectedQuotes</code> with the stale reason). Curated rows have <code>status: "curated"</code> and <code>thresholdSeconds: 604800</code> (7 days): rows older than 7 days stay included but are labelled curated with their <code>checkedDate</code> shown in the preview badge; curated rows older than 30 days (<code>maxAgeSeconds: 2592000</code>) are excluded entirely. If a paid <code>/api/quote</code> request has no fresh live-api row, RackCite explicitly refuses with HTTP 503 <code>no_fresh_live_rows</code> (<code>charged:false</code>, <code>settlementAttempted:false</code>). The facilitator signature verify step runs before the refusal, but settlement is never called, so no payment is charged. The free preview still returns labelled curated data when available.</p>
    <p>Live links: replay <a class="text-link" href="https://rackcite.sieralabs.com/api/replay">https://rackcite.sieralabs.com/api/replay</a>, unpaid mainnet quote challenge <a class="text-link mono wrap-anywhere" href="https://rackcite.sieralabs.com/api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand">https://rackcite.sieralabs.com/api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand</a> (unpaid GET returns HTTP 402 x402 on Monad mainnet eip155:143 primary or Base mainnet eip155:8453 second rail for 0.02 USDC; no mainnet payment claimed), receipts <a class="text-link" href="https://rackcite.sieralabs.com/receipts">https://rackcite.sieralabs.com/receipts</a>.</p>
  </div>
</section>

<section class="section-block" id="live-fixing" aria-labelledby="live-fixing-title">
  <div class="section-heading"><div><span class="eyebrow">Live board &amp; fixings</span><h2 id="live-fixing-title">Live feed, polling &amp; hash-chained fixings</h2></div></div>
  <div class="prose-panel panel">
    <p><code>GET /api/live/feed</code> returns <code>{{"generatedAt", "ticker", "counters", "activity", "fixing", "fixingAvailable", "fixingError", "fixingSparkline", "notes"}}</code>. <code>fixingAvailable: false</code> plus <code>fixingError</code> marks a storage read failure distinctly from an empty history (<code>fixingAvailable: true</code>, <code>fixing: null</code>). <code>ticker[]</code> lists real cheapest comparable verdicts (provider, hourly price, 168h total, checkedAt, and <code>deltaVsPrevFixingPct</code> versus the latest recorded fixing — <code>null</code> when no prior fixing row exists) for top catalog variants. <code>counters</code> reports catalog model/variant counts (39 / 50) and aggregates comparable quote counts, distinct providers, and rejected counts across those ticker variants. <code>activity[]</code> contains only real events (preview, quote-challenge, settled receipt, recorded fixing) with kind, gpu, variant and time — no email or IP — and is an empty array when none exist. Prices come from the same comparison engine and are never invented.</p>
    <p><strong>Why 15s polling instead of SSE:</strong> browsers behind reverse proxies such as Traefik handle short polling requests with fewer idle-connection timeout and sticky-session pitfalls. Clients poll <code>/api/live/feed</code> every 15 seconds only while the tab is visible and the board is on screen (IntersectionObserver). Server-side compare results are cached up to 60s so polling does not hammer RunPod or Vast.ai. CSS ticker motion pauses on hover/focus, offscreen/hidden tabs, and is disabled under <code>prefers-reduced-motion</code>. The landing hero Three.js scene listens for a <code>rackcite:feed-tick</code> event to briefly pulse lights/LED accents unless reduced motion is enabled.</p>
    <p><strong>Fixings:</strong> on startup (when none exist or the latest is at least one interval old) and every <code>FIXING_INTERVAL_SECS</code> (default 3600, clamped to minimum 60 seconds), the server snapshots the real cheapest comparable row for every catalog variant (all 50 attempted; variants with no comparable quote at fixing time are absent from that entry and are never invented or carried forward) into <code>FIXING_FILE</code> (default <code>data/fixing.json</code>, i.e. <code>/app/data/fixing.json</code> in Docker). Full-catalog fixings began with the first snapshot recorded after the full-catalog release; earlier entries cover only the 6 top variants. The exact first full-catalog entry time is derived from stored entries as <code>scope.firstFullScopeEntryAt</code> on <code>/api/fixing</code> and <code>/api/fixing/history</code> (and shown on <code>/fixing</code>); no history is backfilled. Entries older than 500 are dropped as a sliding window; retained entries still verify internally (each <code>prevHash</code> links to the prior hash). Each entry is <code>{{"id", "recordedAt", "rows", "prevHash", "hash"}}</code> with <code>hash = sha256_hex(prevHash + canonicalRows + recordedAt)</code>, where <code>prevHash</code> is the previous entry's hash (64 zeros for genesis) and <code>canonicalRows</code> is rows sorted by gpu/variant/provider joined as <code>gpu|variant|provider|priceCents|totalCents|checkedAt</code> separated by <code>;</code>. API responses add derived <code>variantCount</code>, <code>catalogVariantCount</code>, <code>absentVariantCount</code>, <code>fullScope</code> per entry and a <code>scope</code> summary without changing stored fields or hashes. <code>GET /api/fixing</code> returns the latest entry plus <code>chainValid</code> and <code>scope</code>, and <code>GET /api/fixing/history?limit=</code> (1..=500, default 50) returns dated rows.</p>
  </div>
</section>

<section class="section-block" id="sdks-mcp" aria-labelledby="sdks-mcp-title">
  <div class="section-heading"><div><span class="eyebrow">Client libraries</span><h2 id="sdks-mcp-title">SDKs &amp; MCP tools</h2></div></div>
  <div class="prose-panel panel">
    <ul>
      <li><strong>TypeScript client</strong> (<code>clients/typescript/</code>): typed <code>RackCiteClient</code> with <code>catalog()</code>, <code>preview()</code>, <code>fixing()</code>, <code>fixingHistory()</code>, <code>liveFeed()</code>, and <code>quote()</code>. Unpaid <code>quote()</code> returns a typed 402 challenge object (parsed JSON plus decoded <code>PAYMENT-REQUIRED</code> header). Signing and settling x402 payments is done with an x402 client of your choice — the SDK never pretends to pay.</li>
      <li><strong>Python client</strong> (<code>clients/python/rackcite_client.py</code>): standard-library-only (<code>urllib.request</code>) <code>RackCiteClient</code> with <code>catalog</code>, <code>preview</code>, <code>fixing</code>, <code>fixing_history</code>, <code>live_feed</code>, and <code>quote</code> (returns parsed 402 challenge including base64-decoded header when unpaid). Optional <code>api_key</code> header support.</li>
      <li><strong>MCP (<code>POST /mcp</code> JSON-RPC 2.0):</strong> tools <code>gpu_catalog</code>, <code>preview_verdict</code>, <code>replay_example</code>, <code>quote_challenge</code>, plus <code>rackcite_fixing</code> (latest fixing + chain status) and <code>rackcite_live</code> (live market feed). <code>GET /mcp</code> returns endpoint info JSON (or 405 when <code>Accept: text/event-stream</code> is requested).</li>
    </ul>
  </div>
</section>

<section class="section-block" id="receipts-negotiation" aria-labelledby="receipts-doc-title">
  <div class="section-heading"><div><span class="eyebrow">Content negotiation</span><h2 id="receipts-doc-title">Receipts: HTML vs JSON</h2></div></div>
  <div class="prose-panel panel">
    <ul>
      <li><code>GET /receipts</code> returns HTML only when the <code>Accept</code> header contains <code>text/html</code> AND does <strong>not</strong> contain <code>application/json</code>. Otherwise it returns the unchanged JSON object <code>{{"receipts": [...]}}</code> (curl’s default <code>Accept: */*</code> gets JSON).</li>
      <li><code>/receipts?format=json</code> forces JSON and <code>/receipts?format=html</code> forces HTML regardless of <code>Accept</code>.</li>
      <li><code>GET /api/receipts</code> always returns JSON (<code>{{"receipts": [...]}}</code>) and ignores content negotiation.</li>
      <li>Each <code>Receipt</code> has <code>id</code>, <code>txHash</code> (empty string until assigned), <code>payer</code> (string or null), <code>amount</code> (atomic units string), <code>network</code>, <code>asset</code>, <code>resource</code>, <code>settledAt</code>, and <code>status</code>. Status values include <code>settled</code>, transient <code>settlement_attempted</code> only while a settlement is in flight, <code>settlement_unknown:&lt;attemptId&gt;</code>, and <code>settlement_pending:&lt;attemptId&gt;</code> for reconciliation; the reservation is updated in place to <code>settled</code> or released on a clean definitive failure.</li>
      <li>Receipts storage is file-backed (<code>RECEIPTS_FILE</code>) and single-writer. Read failures return HTTP 500 <code>receipts_unavailable</code>.</li>
    </ul>
  </div>
</section>

<section class="section-block" id="accuracy-honesty" aria-labelledby="acc-doc-title">
  <div class="section-heading"><div><span class="eyebrow">Measurement integrity</span><h2 id="acc-doc-title">Accuracy honesty</h2></div></div>
  <div class="prose-panel panel">
    <p><code>/api/accuracy</code> scores a <strong>deterministic string parser</strong> (<code>{method}</code>) against {cases} human-transcribed template cases. Current baseline overall field accuracy is <code>{overall}</code>, case exact match <code>{exact}</code>, and <code>isModelAccuracy: {is_model}</code>. These fixed-template scores do not measure LLM quality.</p>
    <p>Two independent model passes exist in <code>src/inference.rs</code>: Fortytwo (extractor, <code>FORTYTWO_API_KEY</code>) and Z.ai (exception transcriber, <code>ZAI_API_KEY</code>). An OpenAI-compatible inference provider can also run both passes independently, env-gated by <code>INFERENCE_API_KEY</code> (with <code>INFERENCE_BASE_URL</code>, <code>INFERENCE_MODEL</code>, <code>INFERENCE_PROVIDER</code>). Pass 2 never sees pass 1 output and neither is a fallback for the other. Model fields report <code>status: "pending-approval"</code> when a key is unset (<code>configured</code> when a key exists) and <strong><code>modelAccuracy</code> stays <code>null</code></strong> until real model outputs are scored. Model accuracy is never fabricated, and inference passes are not wired into <code>/api/quote</code> prices.</p>
  </div>
</section>

<section class="section-block" id="configuration-status" aria-labelledby="configuration-doc-title">
  <div class="section-heading"><div><span class="eyebrow">Configuration status</span><h2 id="configuration-doc-title">Configuration status honesty</h2></div></div>
  <div class="prose-panel panel">
    <p><code>/status</code> reports environment variable presence (plus the additive <code>providers</code> freshness object derived at request time from <code>data/quotes.json</code>). Status labels: <code>configured</code> (variable present), <code>public-fallback</code> (QuickNode/Alchemy unset; public RPC used), <code>pending-approval</code> (Chainstack/Fortytwo/Z.ai key or URL unset), and <code>pending-key</code> (PostHog or unconfigured research gateway key missing). Status endpoints never return env values, API keys, or admin tokens. They do not probe live endpoints and do not prove third-party approval, credits, balances, or active integrations.</p>
  </div>
</section>

<section class="panel testnet-card" id="testnet-proof" aria-labelledby="doc-testnet-title">
  <div class="testnet-badge-row"><span class="badge badge-violet">TESTNET-ONLY PROOF</span><span class="mono">eip155:10143 · 0.02 USDC</span></div>
  <h2 id="doc-testnet-title">Testnet settlement proof — not mainnet</h2>
  <p>Testnet only (Monad testnet <code>eip155:10143</code>): one x402 exact settle of <strong>0.02 USDC</strong> proved the paid flow end to end — tx hash <code class="wrap-anywhere">{tx}</code>, receipt <code class="wrap-anywhere">{receipt_id}</code>. <strong>This is not a mainnet payment.</strong></p>
  <p class="muted"><a class="text-link" href="{explorer}" target="_blank" rel="noopener noreferrer">MonadVision testnet explorer ↗</a> · Mainnet receipts URL: <a class="text-link" href="https://rackcite.sieralabs.com/receipts">https://rackcite.sieralabs.com/receipts</a> (see also <a class="text-link" href="/receipts">/receipts</a>). No mainnet payment or settlement is claimed on this page.</p>
</section>
</div>
</div>"##,
        price_atomic = esc(price_atomic),
        endpoint_rows = endpoint_rows,
        gpu_count = gpu_count,
        variant_count = variant_count,
        gpu_allowed = esc(&gpu_allowed),
        variant_allowed = esc(&variant_allowed),
        per_gpu_rows = per_gpu_rows,
        curl_preview = code_block("Free limited preview (real cheapest verdict)", "curl -s 'https://rackcite.sieralabs.com/api/preview?gpu=H100&hours=168&variant=SXM&billing=on-demand'"),
        curl_replay = code_block("Free deterministic replay (/api/replay)", "curl -s https://rackcite.sieralabs.com/api/replay"),
        curl_402 = code_block("Unpaid quote → 402 + PAYMENT-REQUIRED", "curl -i -s 'https://rackcite.sieralabs.com/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand'\n\n# Paid retry with an x402 client-signed payload:\n# curl -i -s -H \"PAYMENT-SIGNATURE: $PAYMENT_SIGNATURE\" 'https://rackcite.sieralabs.com/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand'"),
        curl_receipts = code_block("Receipts JSON (curl Accept gets JSON)", "curl -s https://rackcite.sieralabs.com/receipts\ncurl -s https://rackcite.sieralabs.com/api/receipts\n# Force HTML / JSON explicitly:\ncurl -s 'https://rackcite.sieralabs.com/receipts?format=html'"),
        curl_status = code_block("Integration & gateway status", "curl -s https://rackcite.sieralabs.com/status"),
        curl_accuracy = code_block("Accuracy report", "curl -s https://rackcite.sieralabs.com/api/accuracy"),
        error_rows = error_rows,
        method = esc(str_at(baseline, "method")),
        cases = metrics.get("caseCount").and_then(Value::as_u64).unwrap_or(0),
        overall = esc(&metrics["overallFieldAccuracy"].to_string()),
        exact = esc(&metrics["caseExactMatchRate"].to_string()),
        is_model = baseline["isModelAccuracy"].as_bool().unwrap_or(false),
        tx = TESTNET_TX,
        receipt_id = TESTNET_RECEIPT_ID,
        contact_email = crate::CONTACT_EMAIL,
        contact_url = crate::CONTACT_URL,
        explorer = TESTNET_EXPLORER_URL,
        provider_freshness_rows = provider_freshness_rows,
    );

    layout_with_viewer(
        "API Documentation — RackCite",
        "/docs",
        "RackCite x402 v2 payment flow, endpoint reference, validation, snapshot hashes, live feed, fixings, accounts and honest accuracy semantics.",
        "docs-page",
        &content,
        viewer,
    )
}

fn delta_chip(pct: Option<f64>) -> String {
    match pct {
        Some(d) if d > 0.0 => format!("<span class=\"delta-chip delta-up\" title=\"Change vs latest recorded fixing\">▲ +{d:.2}%</span>"),
        Some(d) if d < 0.0 => format!("<span class=\"delta-chip delta-down\" title=\"Change vs latest recorded fixing\">▼ {d:.2}%</span>"),
        Some(d) => format!("<span class=\"delta-chip\" title=\"Change vs latest recorded fixing\">{d:.2}%</span>"),
        None => "<span class=\"delta-chip delta-none\" title=\"No previous fixing recorded for this variant yet\">vs fixing: —</span>".to_string(),
    }
}

fn sparkline_svg(points: &[(String, f64)], label: &str) -> String {
    let w = 560.0;
    let h = 140.0;
    let pad_x = 14.0;
    let pad_y = 18.0;
    let mut body = String::new();
    if points.is_empty() {
        body.push_str("<text x=\"16\" y=\"74\" fill=\"#9CA5B3\" font-size=\"13\" font-family=\"monospace\">No fixing points yet — recorded on server schedule</text>");
    } else if points.len() == 1 {
        body.push_str(&format!(
            "<circle cx=\"280\" cy=\"70\" r=\"5\" fill=\"#22D3EE\" /><text x=\"292\" y=\"74\" fill=\"#C8D4E3\" font-size=\"12\" font-family=\"monospace\">${:.2}/h (1 point)</text>",
            points[0].1
        ));
    } else {
        let mut min_p = f64::INFINITY;
        let mut max_p = f64::NEG_INFINITY;
        for (_, p) in points {
            min_p = min_p.min(*p);
            max_p = max_p.max(*p);
        }
        if (max_p - min_p).abs() < 1e-9 {
            max_p += 0.05;
            min_p -= 0.05;
        }
        let span_x = w - 2.0 * pad_x;
        let span_y = h - 2.0 * pad_y;
        let n = points.len() as f64;
        let coords: Vec<String> = points
            .iter()
            .enumerate()
            .map(|(i, (_, p))| {
                let x = pad_x + (i as f64) * span_x / (n - 1.0);
                let y = pad_y + (max_p - *p) / (max_p - min_p) * span_y;
                format!("{x:.1},{y:.1}")
            })
            .collect();
        let last = coords.last().cloned().unwrap_or_default();
        let (lx, ly) = last.split_once(',').unwrap_or(("546", "70"));
        let gid: u32 = label.bytes().fold(2166136261u32, |acc, b| {
            acc.wrapping_mul(16777619) ^ b as u32
        });
        let gid = format!("sparkGrad{gid:x}");
        let area_pts = format!("14,126 {} 546,126", coords.join(" "));
        body.push_str(&format!(
            "<defs><linearGradient id=\"{gid}\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0%\" stop-color=\"#22D3EE\" stop-opacity=\".26\"/><stop offset=\"100%\" stop-color=\"#22D3EE\" stop-opacity=\"0\"/></linearGradient></defs><line x1=\"14\" x2=\"546\" y1=\"70\" y2=\"70\" stroke=\"rgba(148,163,184,.12)\" stroke-dasharray=\"3 5\"/><polygon points=\"{area}\" fill=\"url(#{gid})\"/><polyline points=\"{pts}\" fill=\"none\" stroke=\"#22D3EE\" stroke-width=\"2.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\" /><circle cx=\"{lx}\" cy=\"{ly}\" r=\"4.5\" fill=\"#34D399\" /><text x=\"{lx2}\" y=\"14\" fill=\"#8C9CB0\" font-size=\"11\" font-family=\"monospace\" text-anchor=\"end\">${max_p:.2}/h</text><text x=\"{lx2}\" y=\"134\" fill=\"#8C9CB0\" font-size=\"11\" font-family=\"monospace\" text-anchor=\"end\">${min_p:.2}/h</text>",
            gid = gid,
            area = area_pts,
            pts = coords.join(" "),
            lx2 = 546,
            max_p = max_p,
            min_p = min_p,
        ));
    }
    format!(
        "<svg class=\"sparkline-svg\" viewBox=\"0 0 560 140\" width=\"100%\" role=\"img\" aria-label=\"{label}\">{body}</svg>",
        label = esc(label)
    )
}

fn sparkline_points_from_feed(feed: &Value) -> Vec<(String, f64)> {
    feed.get("fixingSparkline")
        .and_then(|s| s.get("points"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    Some((
                        p.get("recordedAt")?.as_str()?.to_string(),
                        p.get("pricePerHourUsd")?.as_f64()?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn sparkline_caption(points: &[(String, f64)], first_recorded: Option<&str>) -> String {
    if points.is_empty() {
        return "No H100 SXM fixing points recorded yet. The sparkline starts as soon as a fixing with an H100 SXM quote is stored; past dates are never backfilled.".to_string();
    }
    let first = first_recorded
        .or_else(|| points.first().map(|p| p.0.as_str()))
        .unwrap_or("first fixing");
    if points.len() == 1 {
        format!(
            "History begins {first} — 1 H100 SXM fixing recorded so far (single point). The trend line draws after the next fixing."
        )
    } else {
        format!(
            "History begins {first} — showing {} recorded H100 SXM fixing points.",
            points.len()
        )
    }
}

fn activity_row_html(ev: &Value) -> String {
    let kind = str_at(ev, "kind");
    let label = match kind {
        "preview" => "Preview",
        "quote-challenge" => "402 challenge",
        "receipt" => "Receipt",
        "fixing" => "Fixing",
        other => other,
    };
    let gpu = str_at(ev, "gpu");
    let variant = str_at(ev, "variant");
    let detail = if !gpu.is_empty() {
        format!("{gpu} {variant}").trim_end().to_string()
    } else {
        match kind {
            "fixing" => "Fixing snapshot recorded".to_string(),
            "receipt" => "Settled x402 payment recorded".to_string(),
            other => other.to_string(),
        }
    };
    let at = str_at(ev, "at");
    format!(
        "<li class=\"activity-row\"><span class=\"badge mono\">{label}</span><span class=\"activity-desc\">{detail}</span><time class=\"mono muted small-note\" datetime=\"{at_attr}\">{at}</time></li>",
        label = esc(label),
        detail = esc(&detail),
        at_attr = esc(at),
        at = esc(at),
    )
}

pub(crate) fn live_board_section(feed: &Value) -> String {
    let ticker_items = feed
        .get("ticker")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|r| {
                    let gpu = str_at(r, "gpu");
                    let variant = str_at(r, "variant");
                    let provider = str_at(r, "provider");
                    let price = r.get("pricePerHourUsd").and_then(Value::as_f64);
                    let price_html = price
                        .map(|p| format!("${p:.2}/h"))
                        .unwrap_or_else(|| "—".to_string());
                    let pct = r.get("deltaVsPrevFixingPct").and_then(Value::as_f64);
                    format!(
                        "<span class=\"ticker-item\"><strong class=\"mono\">{gpu} {variant}</strong><span class=\"mono lime-text\">{price_html}</span><span class=\"muted\">{provider}</span>{delta}</span>",
                        gpu = esc(gpu),
                        variant = esc(variant),
                        price_html = esc(&price_html),
                        provider = esc(provider),
                        delta = delta_chip(pct),
                    )
                })
                .collect::<String>()
        })
        .unwrap_or_default();
    let ticker_inner = if ticker_items.is_empty() {
        "<div class=\"ticker-group\"><span class=\"ticker-item muted\">Live comparable verdicts load from /api/live/feed</span></div>".to_string()
    } else {
        format!(
            "<div class=\"ticker-group\">{ticker_items}</div><div class=\"ticker-group\" aria-hidden=\"true\">{ticker_items}</div>"
        )
    };

    let counters = &feed["counters"];
    let c = |key: &str| counters.get(key).and_then(Value::as_u64).unwrap_or(0);
    let (gm, gv) = catalog::catalog_count();
    let cm = if counters.get("catalogModels").is_some() {
        c("catalogModels")
    } else {
        gm as u64
    };
    let cv = if counters.get("catalogVariants").is_some() {
        c("catalogVariants")
    } else {
        gv as u64
    };

    let points = sparkline_points_from_feed(feed);
    let first_rec = feed
        .get("fixingSparkline")
        .and_then(|s| s.get("historyBeginsAt"))
        .and_then(Value::as_str);
    let fixing_unavailable = feed.get("fixingAvailable").and_then(Value::as_bool) == Some(false);
    let caption = if fixing_unavailable {
        "Fixing history is unavailable right now (storage read error). This is an error state, not an empty history.".to_string()
    } else {
        sparkline_caption(&points, first_rec)
    };
    let spark_svg = if fixing_unavailable {
        "<div class=\"empty-state error-state\" role=\"status\"><strong>Fixing history unavailable</strong><p>Stored fixing history could not be read. This is an error state, not an empty history; retry shortly.</p></div>".to_string()
    } else {
        sparkline_svg(
            &points,
            "H100 SXM cheapest hourly price across recorded fixings",
        )
    };

    let activity_html = feed
        .get("activity")
        .and_then(Value::as_array)
        .map(|items| {
            if items.is_empty() {
                "<li class=\"activity-empty muted\" data-activity-empty>No public activity recorded yet. Real preview runs, quote challenges, receipts and fixings appear here — never demo events.</li>".to_string()
            } else {
                items.iter().map(activity_row_html).collect::<String>()
            }
        })
        .unwrap_or_else(|| {
            "<li class=\"activity-empty muted\" data-activity-empty>No public activity recorded yet. Real preview runs, quote challenges, receipts and fixings appear here — never demo events.</li>".to_string()
        });

    let generated_at = str_at(feed, "generatedAt");
    let latest_fixing_text = if fixing_unavailable {
        "Latest fixing: unavailable — fixing store could not be read".to_string()
    } else {
        feed.get("fixing")
            .and_then(|f| f.get("recordedAt"))
            .and_then(Value::as_str)
            .map(|s| format!("Latest fixing: {s}"))
            .unwrap_or_else(|| "Latest fixing: none recorded yet".to_string())
    };

    format!(
        r##"<section class="live-board panel" data-live-board data-generated-at="{gen_attr}" aria-labelledby="live-board-title">
  <div class="live-board-head">
    <div><span class="eyebrow eyebrow-lime">Live market board</span><h2 id="live-board-title">Live comparable floor, straight from the quote engine</h2></div>
    <div class="live-meta"><span class="live-dot" aria-hidden="true"></span><span data-live-clock>--:--:-- UTC</span><span data-live-age>syncing…</span><a class="text-link" href="/api/live/feed">/api/live/feed</a></div>
  </div>
  <div class="ticker-tape" role="region" aria-label="Live cheapest verdict ticker">
    <div class="ticker-track" data-ticker-track>{ticker_inner}</div>
  </div>
  <div class="live-counters">
    <div class="mini-stat live-counter"><span>Catalog GPU models</span><strong class="mono" data-count-up data-counter="catalogModels">{cm}</strong></div>
    <div class="mini-stat live-counter"><span>Catalog variants</span><strong class="mono" data-count-up data-counter="catalogVariants">{cv}</strong></div>
    <div class="mini-stat live-counter"><span>Comparable quotes (ticker set)</span><strong class="mono" data-count-up data-counter="comparableQuotes">{cc}</strong></div>
    <div class="mini-stat live-counter"><span>Providers (ticker set)</span><strong class="mono" data-count-up data-counter="providers">{pr}</strong></div>
    <div class="mini-stat live-counter"><span>Rejected rows (ticker set)</span><strong class="mono" data-count-up data-counter="rejected">{rj}</strong></div>
  </div>
  <div class="live-grid">
    <div class="live-subpanel">
      <div class="section-heading"><div><span class="eyebrow">Fixing sparkline · H100 SXM</span></div><a class="text-link" href="/fixing">Fixing history</a></div>
      <div data-sparkline-wrap>{spark_svg}</div>
      <p class="muted small-note sparkline-note" data-sparkline-note>{caption}</p>
      <p class="muted small-note mono" data-latest-fixing>{latest_fixing}</p>
    </div>
    <div class="live-subpanel">
      <div class="section-heading"><div><span class="eyebrow">Activity feed</span></div><span class="badge mono">real events only</span></div>
      <ul class="activity-list" data-activity-list>{activity_html}</ul>
    </div>
  </div>
</section>"##,
        gen_attr = esc(generated_at),
        ticker_inner = ticker_inner,
        cm = cm,
        cv = cv,
        cc = c("comparableQuotes"),
        pr = c("providers"),
        rj = c("rejected"),
        spark_svg = spark_svg,
        caption = esc(&caption),
        latest_fixing = esc(&latest_fixing_text),
        activity_html = activity_html,
    )
}

pub(crate) struct AuthFormSpec<'a> {
    pub is_signup: bool,
    pub csrf_token: &'a str,
    pub error: Option<&'a str>,
    pub email_value: &'a str,
    pub next: &'a str,
    pub viewer: Option<&'a PageViewer>,
}

pub(crate) fn auth_form_page(spec: &AuthFormSpec) -> String {
    let (title_h1, lead, submit_label, action, min_len_attr, autocomplete) = if spec.is_signup {
        (
            "Create your RackCite account",
            "Track preview and quote-challenge usage, manage API keys, watch GPU variants against target prices, and find account receipts in one place. Free to create.",
            "Sign up",
            "/signup",
            " minlength=\"10\" maxlength=\"1024\"",
            "new-password",
        )
    } else {
        (
            "Log in to RackCite",
            "Open your account dashboard with API keys, watchlist, quote history, and linked receipts. You can also use the public console without logging in.",
            "Log in",
            "/login",
            " maxlength=\"1024\"",
            "current-password",
        )
    };
    let error_html = spec
        .error
        .map(|msg| {
            format!(
                "<div class=\"form-error-banner\" role=\"alert\">{}</div>",
                esc(msg)
            )
        })
        .unwrap_or_default();
    let switch_html = if spec.is_signup {
        "<p class=\"muted auth-switch\">Already have an account? <a class=\"text-link\" href=\"/login\">Log in</a></p>"
    } else {
        "<p class=\"muted auth-switch\">New to RackCite? <a class=\"text-link\" href=\"/signup\">Sign up</a></p>"
    };
    let content = format!(
        r##"<div class="auth-wrap">
<section class="panel auth-panel" aria-labelledby="auth-title">
  <span class="eyebrow">{eyebrow}</span>
  <h1 id="auth-title">{h1}</h1>
  <p class="lead">{lead}</p>
  {error_html}
  <form method="post" action="{action}" class="auth-form">
    <input type="hidden" name="_csrf" value="{csrf}">
    <input type="hidden" name="next" value="{next}">
    <label class="field"><span>Email address</span><input type="email" name="email" required autocomplete="email" maxlength="254" value="{email}" placeholder="you@example.com"></label>
    <div class="field"><label class="pw-label" for="auth-password">Password</label><div class="pw-input-row"><input id="auth-password" type="password" name="password" required{min_len_attr} autocomplete="{autocomplete}"><button type="button" class="pw-toggle js-only" data-pw-toggle aria-label="Show password" aria-pressed="false">Show</button></div><small>{pw_help}</small></div>
    <button type="submit" class="btn btn-primary auth-submit">{submit_label}</button>
  </form>
  {switch_html}
  <div class="auth-assurance" aria-label="Account security">
    <div><strong class="mono">Argon2id</strong><span>Password hashing</span></div>
    <div><strong class="mono">HttpOnly</strong><span>SameSite=Lax cookie</span></div>
    <div><strong class="mono">7 days</strong><span>Session lifetime</span></div>
  </div>
  <p class="muted small-note">Passwords are stored only as Argon2id hashes. Sessions use an HttpOnly SameSite=Lax cookie and last 7 days. Prefer no login? Use the <a class="text-link" href="/console">public preview console</a>.</p>
</section>
</div>"##,
        h1 = title_h1,
        eyebrow = if spec.is_signup {
            "Create account"
        } else {
            "Welcome back"
        },
        lead = lead,
        error_html = error_html,
        action = action,
        csrf = esc(spec.csrf_token),
        next = esc(spec.next),
        email = esc(spec.email_value),
        min_len_attr = min_len_attr,
        autocomplete = autocomplete,
        pw_help = if spec.is_signup {
            "At least 10 characters."
        } else {
            "Your account password."
        },
        submit_label = submit_label,
        switch_html = switch_html,
    );
    let h1_plain = title_h1;
    layout_with_viewer(
        &format!("{h1_plain} — RackCite"),
        "",
        if spec.is_signup {
            "Create a RackCite account for API keys, watchlists and quote history."
        } else {
            "Log in to your RackCite account dashboard."
        },
        "auth-page",
        &content,
        spec.viewer,
    )
}

pub(crate) struct WatchlistRow {
    pub item: crate::accounts::WatchlistItem,
    pub cheapest_provider: Option<String>,
    pub price_per_hour_usd: Option<f64>,
}

pub(crate) struct AccountPageData {
    pub user: crate::accounts::User,
    pub csrf_token: String,
    pub usage: crate::accounts::UsageCounters,
    pub api_keys: Vec<crate::accounts::ApiKey>,
    pub watchlist: Vec<WatchlistRow>,
    pub history: Vec<crate::accounts::QuoteHistoryEntry>,
    pub receipts: Vec<Receipt>,
    pub receipts_unavailable: bool,
    pub created_key: Option<String>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub live_feed: Value,
}

pub(crate) fn account_dashboard_page(data: &AccountPageData) -> String {
    let viewer = PageViewer {
        email: data.user.email.clone(),
        csrf_token: data.csrf_token.clone(),
    };
    let member_since = data.user.created_at_rfc3339();
    let member_date = short_prefix(&member_since, 10).to_string();

    let default_gpu = "H100";
    let default_variant = catalog::default_variant(default_gpu)
        .map(|v| v.variant)
        .unwrap_or("SXM");
    let mut gpu_options = String::new();
    for g in catalog::gpu_list() {
        let variants = catalog::variants_for(g);
        let variant_list = variants
            .iter()
            .map(|v| v.variant)
            .collect::<Vec<_>>()
            .join(",");
        let default_v = catalog::default_variant(g).map(|v| v.variant).unwrap_or("");
        let sel = if g == default_gpu { " selected" } else { "" };
        gpu_options.push_str(&format!(
            "<option value=\"{g}\" data-variants=\"{vars}\" data-default=\"{def}\"{sel}>{g}</option>",
            g = esc(g),
            vars = esc(&variant_list),
            def = esc(default_v),
            sel = sel,
        ));
    }
    let mut initial_variant_options = String::new();
    for v in catalog::variants_for(default_gpu) {
        initial_variant_options.push_str(&format!(
            "<option value=\"{variant}\"></option>",
            variant = esc(v.variant)
        ));
    }

    let key_banner = data.created_key.as_ref().map(|k| format!(
        r##"<div class="panel key-reveal-panel" role="status">
  <strong>Copy your new API key now — it is shown ONCE and never stored in plaintext.</strong>
  <div class="code-block"><div class="code-head"><span>Full API key</span><button type="button" class="copy-btn js-only" aria-label="Copy API key">Copy</button></div><pre><code>{key}</code></pre></div>
  <p class="muted small-note">Use header <code>X-API-Key: &lt;key&gt;</code> or <code>Authorization: Bearer &lt;key&gt;</code> on <code>/api/preview</code> and <code>/api/quote</code>. A key links usage to your account and never bypasses x402 payment.</p>
</div>"##, key = esc(k))).unwrap_or_default();

    let notice_html = data
        .notice
        .as_ref()
        .map(|m| {
            format!(
                "<div class=\"form-success-banner\" role=\"status\">{}</div>",
                esc(m)
            )
        })
        .unwrap_or_default();
    let error_html = data
        .error
        .as_ref()
        .map(|m| {
            format!(
                "<div class=\"form-error-banner\" role=\"alert\">{}</div>",
                esc(m)
            )
        })
        .unwrap_or_default();

    let mut key_rows = String::new();
    for k in &data.api_keys {
        let status_html = if k.revoked() {
            "<span class=\"status-pill\">revoked</span>".to_string()
        } else {
            status_pill("configured")
        };
        let last_used = k.last_used_rfc3339().unwrap_or_else(|| "Never".to_string());
        let action_cell = if k.revoked() {
            "<span class=\"muted\">Revoked</span>".to_string()
        } else {
            format!(
                "<form method=\"post\" action=\"/dashboard/api-keys/revoke\" class=\"revoke-form\"><input type=\"hidden\" name=\"_csrf\" value=\"{csrf}\"><input type=\"hidden\" name=\"key_id\" value=\"{kid}\"><label class=\"confirm-check\"><input type=\"checkbox\" name=\"confirm\" value=\"yes\" required> Confirm</label><button type=\"submit\" class=\"btn btn-secondary\">Revoke</button></form>",
                csrf = esc(&data.csrf_token),
                kid = esc(&k.id),
            )
        };
        key_rows.push_str(&format!(
            "<tr><td data-label=\"Prefix\" class=\"mono wrap-anywhere\"><code class=\"key-chip\">{prefix}…</code></td><td data-label=\"Name\" class=\"wrap-anywhere\">{name}</td><td data-label=\"Created\" class=\"mono small-mono wrap-anywhere\">{created}</td><td data-label=\"Last used\" class=\"mono small-mono wrap-anywhere\">{last_used}</td><td data-label=\"Status\">{status_html}</td><td data-label=\"Action\" class=\"action-cell\">{action_cell}</td></tr>",
            prefix = esc(&k.prefix),
            name = esc(&k.name),
            created = esc(&k.created_at_rfc3339()),
            last_used = esc(&last_used),
            status_html = status_html,
            action_cell = action_cell,
        ));
    }
    let keys_table = if key_rows.is_empty() {
        "<div class=\"empty-state\"><strong>No API keys yet</strong><p>Create a named key above. Plaintext keys are never stored on the server.</p></div>".to_string()
    } else {
        format!("<div class=\"panel table-panel\"><table class=\"data-table\"><thead><tr><th>Prefix</th><th>Name</th><th>Created</th><th>Last used</th><th>Status</th><th>Action</th></tr></thead><tbody>{key_rows}</tbody></table></div>")
    };

    let mut wl_rows = String::new();
    for row in &data.watchlist {
        let item = &row.item;
        let current_html = match (row.price_per_hour_usd, row.cheapest_provider.as_deref()) {
            (Some(p), Some(prov)) => format!(
                "<span class=\"wl-current\"><span class=\"mono\">${p:.2}/h</span><span class=\"muted wl-prov\">{}</span></span>",
                esc(prov)
            ),
            _ => "<span class=\"muted\">No comparable quote right now</span>".to_string(),
        };
        let delta_html = match row.price_per_hour_usd {
            Some(p) => {
                let diff_cents = ((p - item.target_price_usd) * 100.0).round() as i64;
                if diff_cents > 0 {
                    format!("+${:.2}/h above target", diff_cents as f64 / 100.0)
                } else if diff_cents < 0 {
                    format!("-${:.2}/h below target", (-diff_cents) as f64 / 100.0)
                } else {
                    "At target".to_string()
                }
            }
            None => "—".to_string(),
        };
        let delta_cls = match row.price_per_hour_usd {
            Some(p) => {
                let cents = ((p - item.target_price_usd) * 100.0).round() as i64;
                if cents < 0 { "delta-up" } else if cents > 0 { "delta-down" } else { "delta-none" }
            }
            None => "delta-none",
        };
        let delta_chip = format!("<span class=\"delta-chip {cls}\">{delta}</span>", cls = delta_cls, delta = esc(&delta_html));
        wl_rows.push_str(&format!(
            "<tr><td data-label=\"GPU\" class=\"mono\">{gpu}</td><td data-label=\"Variant\" class=\"mono\">{variant}</td><td data-label=\"Target $/h\" class=\"mono\">${target:.2}</td><td data-label=\"Current cheapest\">{current}</td><td data-label=\"Vs target\">{delta_chip}</td><td data-label=\"Remove\"><form method=\"post\" action=\"/dashboard/watchlist/remove\" class=\"inline-action-form\"><input type=\"hidden\" name=\"_csrf\" value=\"{csrf}\"><input type=\"hidden\" name=\"item_id\" value=\"{iid}\"><button type=\"submit\" class=\"btn btn-secondary\">Remove</button></form></td></tr>",
            gpu = esc(&item.gpu),
            variant = esc(&item.variant),
            target = item.target_price_usd,
            current = current_html,
            delta_chip = delta_chip,
            csrf = esc(&data.csrf_token),
            iid = esc(&item.id),
        ));
    }
    let wl_table = if wl_rows.is_empty() {
        "<div class=\"empty-state\"><strong>Your watchlist is empty</strong><p>Add a GPU, variant, and target USD/hour above. Current cheapest prices are pulled from the real comparison engine.</p></div>".to_string()
    } else {
        format!("<div class=\"panel table-panel\"><table class=\"data-table\"><thead><tr><th>GPU</th><th>Variant</th><th>Target $/h</th><th>Current cheapest</th><th>Vs target</th><th>Remove</th></tr></thead><tbody>{wl_rows}</tbody></table></div>")
    };

    let mut wl_waitlist_forms = String::new();
    if data.watchlist.is_empty() {
        wl_waitlist_forms.push_str(&format!(
            "<form class=\"waitlist-form\" method=\"post\" action=\"/api/waitlist\" data-waitlist-form novalidate><input type=\"hidden\" name=\"email\" value=\"{email}\"><input type=\"hidden\" name=\"intent\" value=\"price_alert\"><button type=\"submit\" class=\"btn btn-secondary\" data-label-default=\"Join alert waitlist\">Join alert waitlist</button><p class=\"waitlist-status muted small-note\" role=\"status\" aria-live=\"polite\">Alerts are not live yet — joining only records your interest.</p></form>",
            email = esc(&data.user.email)
        ));
    } else {
        for row in &data.watchlist {
            let item = &row.item;
            wl_waitlist_forms.push_str(&format!(
                "<form class=\"waitlist-form inline-waitlist-form\" method=\"post\" action=\"/api/waitlist\" data-waitlist-form novalidate><input type=\"hidden\" name=\"email\" value=\"{email}\"><input type=\"hidden\" name=\"intent\" value=\"price_alert\"><input type=\"hidden\" name=\"gpu\" value=\"{gpu}\"><input type=\"hidden\" name=\"variant\" value=\"{variant}\"><button type=\"submit\" class=\"btn btn-secondary\" data-label-default=\"Join alert waitlist\">Join alert waitlist · {gpu} {variant}</button><span class=\"waitlist-status muted small-note\" role=\"status\" aria-live=\"polite\">Alerts are not live yet — joining only records your interest.</span></form>",
                email = esc(&data.user.email),
                gpu = esc(&item.gpu),
                variant = esc(&item.variant),
            ));
        }
    }

    let mut hist_rows = String::new();
    for h in data.history.iter().take(100) {
        let prov_price = match (h.cheapest_provider.as_deref(), h.price_per_hour_usd) {
            (Some(p), Some(price)) => format!("{p} at ${price:.2}/h"),
            (Some(p), None) => p.to_string(),
            _ => "—".to_string(),
        };
        hist_rows.push_str(&format!(
            "<tr><td data-label=\"Time\" class=\"mono small-mono wrap-anywhere\">{time}</td><td data-label=\"GPU / variant / hours\" class=\"mono\">{gpu} · {variant} · {hours}h</td><td data-label=\"Kind\" class=\"mono\">{kind}</td><td data-label=\"Cheapest verdict\">{prov_price}</td></tr>",
            time = esc(&h.recorded_at),
            gpu = esc(&h.gpu),
            variant = esc(&h.variant),
            hours = h.hours,
            kind = esc(&h.kind),
            prov_price = esc(&prov_price),
        ));
    }
    let hist_table = if hist_rows.is_empty() {
        "<div class=\"empty-state\"><strong>No quote activity recorded for this account yet</strong><p>Previews, unpaid 402 quote challenges, and settled paid quotes made with your session or API key appear here.</p></div>".to_string()
    } else {
        format!("<div class=\"panel table-panel\"><table class=\"data-table\"><thead><tr><th>Time</th><th>GPU / variant / hours</th><th>Kind</th><th>Cheapest provider &amp; price</th></tr></thead><tbody>{hist_rows}</tbody></table></div>")
    };

    let rcpt_rows: String = data.receipts.iter().map(|r| format!(
        "<tr><td data-label=\"Status\">{status}</td><td data-label=\"ID\" class=\"mono small-mono wrap-anywhere\">{id}</td><td data-label=\"txHash\" class=\"mono small-mono wrap-anywhere\">{tx}</td><td data-label=\"settledAt\" class=\"mono small-mono wrap-anywhere\">{at}</td></tr>",
        status = status_pill(&r.status),
        id = esc(&r.id),
        tx = esc(if r.tx_hash.is_empty() { "Not assigned yet" } else { &r.tx_hash }),
        at = esc(&r.settled_at),
    )).collect();
    let rcpt_html = if data.receipts_unavailable {
        "<div class=\"empty-state mainnet-empty\"><strong>Receipt history temporarily unavailable</strong><p>The receipt store could not be read, so this page cannot confirm whether paid quotes are linked to your account. Reload in a moment or check the <a class=\"text-link\" href=\"/receipts\">global receipts ledger</a>.</p></div>".to_string()
    } else if rcpt_rows.is_empty() {
        "<div class=\"empty-state mainnet-empty\"><strong>No mainnet receipts yet for this account</strong><p>No paid mainnet quote has been linked to your account yet. Once an x402 payment settles on a request using your session or API key, its receipt is linked here. <a class=\"text-link\" href=\"/receipts\">Global receipts ledger</a>.</p></div>".to_string()
    } else {
        format!("<div class=\"panel table-panel\"><table class=\"data-table\"><thead><tr><th>Status</th><th>ID</th><th>txHash</th><th>settledAt</th></tr></thead><tbody>{rcpt_rows}</tbody></table></div>")
    };

    let initial = data
        .user
        .email
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "U".to_string());
    let live_board = live_board_section(&data.live_feed);
    let content = format!(
        r##"<section class="page-head dash-head">
  <div class="dash-head-row">
    <div>
      <span class="eyebrow">Account dashboard · authenticated</span>
      <h1>Your RackCite account</h1>
      <p class="lead">Signed in as <strong class="mono">{email}</strong> · member since <span class="mono">{member_date}</span>. Use the <a class="text-link" href="/console">public console</a> for one-off free previews without login.</p>
    </div>
    <div class="dash-head-side">
      <span class="dash-avatar mono" aria-hidden="true">{initial}</span>
      <div class="dash-quick-links"><a class="btn btn-secondary" href="/console">Open console</a><a class="btn btn-ghost" href="/docs">API docs</a></div>
    </div>
  </div>
</section>

<div class="dashboard-alerts">{notice_html}{error_html}</div>
{key_banner}

<div class="dash-usage-block">
<section class="metric-strip receipt-stats account-counters" aria-label="Account usage counters">
  <div class="panel mini-stat"><span>Preview runs attributed</span><strong class="mono">{uc_preview}</strong><small>Free previews</small></div>
  <div class="panel mini-stat"><span>Quote challenges (402) attributed</span><strong class="mono">{uc_chal}</strong><small>Unpaid 402 calls</small></div>
  <div class="panel mini-stat"><span>Paid quotes settled</span><strong class="mono">{uc_paid}</strong><small>Settled on-chain</small></div>
</section>
<p class="muted small-note">Counters update when you call <code>/api/preview</code>, <code>/partials/preview</code>, or <code>/api/quote</code> with your session cookie or API key, or run the console preview while logged in. Payment is still required via x402 for <code>/api/quote</code>.</p>
</div>

<section class="section-block" aria-labelledby="keys-title">
  <div class="section-heading"><div><span class="eyebrow">Programmatic access</span><h2 id="keys-title">API keys</h2></div><span class="badge mono">only SHA-256 stored</span></div>
  <form method="post" action="/dashboard/api-keys" class="panel key-create-form">
    <input type="hidden" name="_csrf" value="{csrf}">
    <div class="form-grid key-create-grid">
      <label class="field"><span>Key name</span><input type="text" name="name" maxlength="64" required placeholder="e.g. research-agent"><small>1 to 64 characters, shown in your dashboard only</small></label>
    </div>
    <div class="form-actions"><button type="submit" class="btn btn-primary">Create API key</button></div>
  </form>
  {keys_table}
</section>

<section class="section-block" aria-labelledby="wl-title">
  <div class="section-heading"><div><span class="eyebrow">Target prices</span><h2 id="wl-title">GPU watchlist</h2></div><span class="badge mono">validated against catalog</span></div>
  <form method="post" action="/dashboard/watchlist" class="panel key-create-form">
    <input type="hidden" name="_csrf" value="{csrf}">
    <div class="form-grid">
      <label class="field"><span>GPU model</span><select name="gpu" data-watchlist-gpu>{gpu_options}</select></label>
      <label class="field"><span>Variant</span><input type="text" name="variant" list="watchlist-variants" value="{default_variant}" required><datalist id="watchlist-variants">{variant_options}</datalist><small data-variant-hint>Variant valid for the chosen GPU (default for H100 is SXM; changing GPU updates valid variants)</small></label>
      <label class="field"><span>Target price (USD/hour)</span><input type="number" name="target_price" min="0.01" max="100000" step="0.01" value="2.50" required><small>Must be greater than 0</small></label>
    </div>
    <div class="form-actions"><button type="submit" class="btn btn-primary">Add to watchlist</button><span class="muted form-note">Current cheapest and delta refresh each time you load this page.</span></div>
  </form>
  {wl_table}
  <div class="panel waitlist-panel">
    <strong>Price alerts are not live yet</strong>
    <p class="muted small-note">Join the alert waitlist for your watchlist items. Joining only records your interest — no emails are sent until alerts launch.</p>
    {wl_waitlist_forms}
  </div>
</section>

<section class="section-block" aria-labelledby="hist-title">
  <div class="section-heading"><div><span class="eyebrow">Recent activity</span><h2 id="hist-title">Quote history</h2></div><span class="badge mono">last 100 shown</span></div>
  {hist_table}
</section>

<section class="section-block" aria-labelledby="acct-rcpt-title">
  <div class="section-heading"><div><span class="eyebrow">Settlement ledger</span><h2 id="acct-rcpt-title">Your receipts</h2></div><a class="text-link" href="/receipts">Global receipts</a></div>
  {rcpt_html}
</section>

{live_board}"##,
        email = esc(&data.user.email),
        member_date = esc(&member_date),
        initial = esc(&initial),
        notice_html = notice_html,
        error_html = error_html,
        key_banner = key_banner,
        uc_preview = data.usage.preview_count,
        uc_chal = data.usage.quote_challenge_count,
        uc_paid = data.usage.quote_paid_count,
        csrf = esc(&data.csrf_token),
        gpu_options = gpu_options,
        default_variant = esc(default_variant),
        variant_options = initial_variant_options,
        keys_table = keys_table,
        wl_table = wl_table,
        wl_waitlist_forms = wl_waitlist_forms,
        hist_table = hist_table,
        rcpt_html = rcpt_html,
        live_board = live_board,
    );

    layout_with_viewer(
        "Account dashboard — RackCite",
        "/dashboard",
        "Authenticated RackCite account dashboard with API keys, GPU watchlist, usage counters, quote history, and linked receipts.",
        "account-dashboard-page",
        &content,
        Some(&viewer),
    )
}

pub(crate) fn fixing_error_page(interval_secs: u64, viewer: Option<&PageViewer>) -> String {
    let content = format!(
        r##"<section class="page-head">
  <span class="eyebrow">Fixing history · storage error</span>
  <h1>Fixing history unavailable</h1>
  <p class="lead">The stored fixing history could not be read. This is an error state, not an empty history: no fixing rows are inferred or invented.</p>
</section>
<section class="panel error-panel" role="alert">
  <div class="error-icon mono">500</div>
  <div><span class="eyebrow">fixing_unavailable</span><h2>Fixing store read failed</h2>
  <p class="muted">RackCite could not read <code>FIXING_FILE</code>. No chain validity or history start date is claimed while the store is unreadable. Retry shortly; JSON clients receive HTTP 500 <code>fixing_unavailable</code> from <a href="/api/fixing">/api/fixing</a> and <a href="/api/fixing/history">/api/fixing/history</a>.</p>
  <p class="muted small-note">Configured snapshot interval: {interval}s.</p></div>
</section>"##,
        interval = interval_secs
    );
    layout_with_viewer(
        "Fixing history unavailable — RackCite",
        "/fixing",
        "The fixing history store could not be read.",
        "fixing-page",
        &content,
        viewer,
    )
}

pub(crate) fn fixing_page(
    entries: &[crate::fixing::FixingEntry],
    chain_valid: bool,
    interval_secs: u64,
    viewer: Option<&PageViewer>,
    _live_feed: &Value,
) -> String {
    use crate::fixing::MAX_FIXING_ENTRIES;
    let catalog_variants = crate::catalog::CATALOG.len();
    let scope = crate::fixing::scope_summary(entries);
    let first_full_scope = scope
        .get("firstFullScopeEntryAt")
        .and_then(Value::as_str)
        .map(str::to_string);
    let entries_before_full = scope
        .get("entriesBeforeFullScope")
        .and_then(Value::as_u64)
        .unwrap_or(entries.len() as u64);
    let scope_copy = match &first_full_scope {
        Some(at) if entries_before_full == 0 => format!(
            "All stored entries use full-catalog scope since {at} (all {catalog_variants} catalog variants attempted per snapshot)."
        ),
        Some(at) => format!(
            "Full-catalog fixings since {at}; earlier {entries_before_full} entries cover the 6 top variants only. No history is backfilled."
        ),
        None => format!(
            "Full-catalog fixings begin with the first snapshot recorded after this release; earlier {entries_before_full} entries cover the 6 top variants only. No history is backfilled."
        ),
    };
    let latest_scope_text = match (
        scope.get("latestVariantCount").and_then(Value::as_u64),
        scope.get("latestAbsentVariantCount").and_then(Value::as_u64),
        scope.get("latestCoveragePct").and_then(Value::as_f64),
    ) {
        (Some(priced), Some(absent), Some(pct)) => format!(
            "Latest entry priced {priced} of {catalog_variants} catalog variants ({pct:.1}% coverage); {absent} absent because no comparable quote existed at fixing time."
        ),
        _ => "No fixing snapshot stored yet; scope will be recorded with the first entry.".to_string(),
    };
    let chain_pill = if entries.is_empty() {
        "<span class=\"badge mono\">no entries yet</span>".to_string()
    } else if chain_valid {
        "<span class=\"status-pill status-positive\">hash chain verified</span>".to_string()
    } else {
        "<span class=\"status-pill status-danger\">chain mismatch</span>".to_string()
    };
    let latest_time = entries
        .last()
        .map(|e| e.recorded_at.clone())
        .unwrap_or_else(|| "None yet".to_string());
    let first_date = entries
        .first()
        .map(|e| e.recorded_at.clone())
        .unwrap_or_else(|| "today (pending first snapshot)".to_string());
    let points: Vec<(String, f64)> = entries
        .iter()
        .rev()
        .take(60)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .filter_map(|e| {
            e.rows
                .iter()
                .find(|r| r.gpu == "H100" && r.variant == "SXM")
                .map(|r| (e.recorded_at.clone(), r.price_per_hour_usd))
        })
        .collect();
    let caption = sparkline_caption(&points, entries.first().map(|e| e.recorded_at.as_str()));
    let spark = sparkline_svg(&points, "H100 SXM fixing price history");

    let latest_rows: String = entries.last().map(|e| e.rows.iter().map(|r| format!(
        "<tr><td data-label=\"GPU\" class=\"mono\">{gpu}</td><td data-label=\"Variant\" class=\"mono\">{variant}</td><td data-label=\"Cheapest provider\">{prov}</td><td data-label=\"$/h\" class=\"price-cell mono\">${price:.2}<small>/h</small></td><td data-label=\"Total 168h\" class=\"mono\">${total:.2}</td><td data-label=\"checkedAt\" class=\"mono small-mono wrap-anywhere\">{checked}</td></tr>",
        gpu = esc(&r.gpu), variant = esc(&r.variant), prov = esc(&r.provider), price = r.price_per_hour_usd, total = r.total_168h, checked = esc(&r.checked_at),
    )).collect()).unwrap_or_default();
    let latest_table = if latest_rows.is_empty() {
        "<div class=\"empty-state\"><strong>No fixing snapshot stored yet</strong><p>The server records a fixing on startup when no snapshot exists and then on the configured interval. Only real comparable quotes are stored.</p></div>".to_string()
    } else {
        format!("<div class=\"panel table-panel latest-fixing-panel\"><table class=\"data-table\"><thead><tr><th>GPU</th><th>Variant</th><th>Cheapest provider</th><th>$/h</th><th>Total 168h</th><th>checkedAt</th></tr></thead><tbody>{latest_rows}</tbody></table></div>")
    };

    let dated_rows: String = entries.iter().rev().take(50).map(|e| format!(
        "<tr><td data-label=\"recordedAt\" class=\"mono small-mono wrap-anywhere\">{at}</td><td data-label=\"Variants priced\" class=\"mono\">{n} / {catalog} ({scope})</td><td data-label=\"hash\">{h}</td><td data-label=\"prevHash\">{ph}</td><td data-label=\"id\" class=\"mono small-mono wrap-anywhere\">{id}</td></tr>",
        at = esc(&e.recorded_at), n = crate::fixing::entry_variant_count(e), catalog = catalog_variants,
        scope = if crate::fixing::entry_is_full_scope(e) { "full-catalog" } else { "6 top variants" },
        h = hash_html(&e.hash), ph = hash_html(&e.prev_hash), id = esc(&e.id),
    )).collect();
    let history_table = if dated_rows.is_empty() {
        "<p class=\"muted\">No dated fixing snapshots are stored yet.</p>".to_string()
    } else {
        format!("<div class=\"panel table-panel\"><table class=\"data-table\"><thead><tr><th>recordedAt (UTC)</th><th>Variants priced</th><th>hash</th><th>prevHash</th><th>Entry ID</th></tr></thead><tbody>{dated_rows}</tbody></table></div>")
    };

    // Flattened dated rows across the latest 25 fixings for full row-level audit.
    let mut flat_rows = String::new();
    for e in entries.iter().rev().take(25) {
        for r in &e.rows {
            flat_rows.push_str(&format!(
                "<tr><td data-label=\"recordedAt\" class=\"mono small-mono wrap-anywhere\">{at}</td><td data-label=\"GPU\" class=\"mono\">{gpu}</td><td data-label=\"Variant\" class=\"mono\">{variant}</td><td data-label=\"Provider\">{prov}</td><td data-label=\"$/h\" class=\"mono\">${price:.2}</td><td data-label=\"Total 168h\" class=\"mono\">${total:.2}</td></tr>",
                at = esc(&e.recorded_at), gpu = esc(&r.gpu), variant = esc(&r.variant), prov = esc(&r.provider), price = r.price_per_hour_usd, total = r.total_168h,
            ));
        }
    }
    let flat_table = if flat_rows.is_empty() {
        String::new()
    } else {
        format!("<details class=\"evidence-details\"><summary>Dated price rows from recent fixings (latest {shown} entries)</summary><div class=\"panel table-panel\"><table class=\"data-table\"><thead><tr><th>recordedAt</th><th>GPU</th><th>Variant</th><th>Provider</th><th>$/h</th><th>Total 168h</th></tr></thead><tbody>{flat_rows}</tbody></table></div></details>", shown = entries.len().min(25))
    };

    let content = format!(
        r##"<section class="page-head fixing-head">
  <span class="eyebrow">Fixing history · SHA-256 chain</span>
  <h1>Hash-chained comparable fixings</h1>
  <p class="lead">Periodic snapshots of the real cheapest comparable on-demand quote for every catalog variant. Each entry hashes its canonical rows with the previous hash and its recording time. Variants with no comparable quote at fixing time are absent from that entry — never invented and never carried forward silently. History begins {first_date} — earlier fixings are never backfilled or invented.</p>
  <p class="muted small-note">{scope_copy}</p>
  <div class="cta-row"><a class="btn btn-primary" href="/api/fixing">Latest fixing JSON</a><a class="btn btn-secondary" href="/api/fixing/history">History JSON</a><a class="btn btn-ghost" href="/console">Try console</a></div>
</section>

<div class="dash-usage-block">
<section class="metric-strip fixing-stats" aria-label="Fixing summary">
  <div class="panel mini-stat stat-time"><span>Latest fixing (UTC)</span><strong class="mono small-mono wrap-anywhere">{latest_time}</strong></div>
  <div class="panel mini-stat"><span>Chain status</span><div>{chain_pill}</div></div>
  <div class="panel mini-stat"><span>Stored entries (cap {max_entries})</span><strong class="mono">{count}</strong></div>
  <div class="panel mini-stat"><span>Catalog variants</span><strong class="mono">{catalog_variants}</strong></div>
</section>
<p class="muted small-note">Snapshot interval: {interval}s (minimum clamp 60s, env <code>FIXING_INTERVAL_SECS</code>). Storage: <code>FIXING_FILE</code> (atomic rename writes, up to {max_entries} entries retained as a sliding window; entries beyond the cap are dropped oldest-first and retained entries still verify internally). {latest_scope_text}</p>
</div>

<section class="section-block" aria-labelledby="fix-spark-title">
  <div class="section-heading"><div><span class="eyebrow">H100 SXM trend</span><h2 id="fix-spark-title">Fixing sparkline</h2></div><span class="mono muted">hourly USD</span></div>
  <div class="panel fixing-spark-panel">{spark}<p class="muted small-note">{caption}</p></div>
</section>

<section class="section-block" aria-labelledby="fix-latest-title">
  <div class="section-heading"><div><span class="eyebrow">Latest snapshot rows</span><h2 id="fix-latest-title">Cheapest comparable verdicts in latest fixing</h2></div><span class="badge mono">{latest_time}</span></div>
  {latest_table}
</section>

<section class="section-block" aria-labelledby="fix-hist-title">
  <div class="section-heading"><div><span class="eyebrow">Dated rows</span><h2 id="fix-hist-title">Recorded fixing snapshots</h2></div><span class="mono muted">hash / prevHash truncated</span></div>
  {history_table}
  {flat_table}
</section>"##,
        first_date = esc(&first_date),
        scope_copy = esc(&scope_copy),
        catalog_variants = catalog_variants,
        latest_scope_text = esc(&latest_scope_text),
        latest_time = esc(&latest_time),
        chain_pill = chain_pill,
        max_entries = MAX_FIXING_ENTRIES,
        count = entries.len(),
        interval = interval_secs,
        spark = spark,
        caption = esc(&caption),
        latest_table = latest_table,
        history_table = history_table,
        flat_table = flat_table,
    );
    layout_with_viewer(
        "Fixing history — RackCite",
        "/fixing",
        "Hash-chained dated fixing snapshots of real cheapest comparable GPU quotes, with sparkline and SHA-256 chain verification.",
        "fixing-page",
        &content,
        viewer,
    )
}

const CSS: &str = r#"
:root {
  color-scheme: dark;
  /* RackCite Tier-1 GPU Compute Palette: Deep Carbon Titanium + Thermal Cyan + Emerald */
  --char-950: #070a0f;
  --char-900: #0c1119;
  --char-850: #111824;
  --char-800: #161f2e;
  --char-750: #1c2738;
  --cream-50: #f4f7fb;
  --cream-300: #c8d4e3;
  --cream-500: #8c9cb0;
  --cream-700: #6b7d94;
  --ember-500: #22d3ee;
  --ember-400: #38bdf8;
  --ember-300: #7dd3fc;
  --ember-600: #0891b2;
  --sage-500: #34d399;
  --sage-soft: rgba(52, 211, 153, .13);
  --sage-line: rgba(52, 211, 153, .38);
  --clay-500: #f87171;
  --blue: #60a5fa;

  /* Mapped to existing RackCite semantic tokens */
  --bg: #070a0f;
  --bg-deep: #04070b;
  --bg-raised: #0c1119;
  --panel: rgba(12, 17, 25, .92);
  --panel-solid: #0c1119;
  --panel-raised: #111824;
  --glass: rgba(8, 12, 19, .95);
  --line: rgba(148, 163, 184, .13);
  --line-strong: rgba(148, 163, 184, .24);
  --text: #f4f7fb;
  --text-soft: #c8d4e3;
  --muted: #8c9cb0;
  --dim: #6b7d94;
  --lime: #22d3ee;
  --lime-bright: #38bdf8;
  --lime-soft: rgba(34, 211, 238, .12);
  --lime-line: rgba(34, 211, 238, .42);
  --violet: #a78bfa;
  --violet-soft: rgba(139, 92, 246, .13);
  --violet-line: rgba(167, 139, 250, .35);
  --danger: #f87171;
  --danger-soft: rgba(248, 113, 113, .12);
  --amber: #fbbf24;
  --disp: "Bricolage Grotesque", Inter, ui-sans-serif, system-ui, sans-serif;
  --sans: "Inter", ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  --mono: "JetBrains Mono", ui-monospace, "SFMono-Regular", Menlo, Monaco, Consolas, monospace;
  --r-xs: 8px;
  --r-sm: 12px;
  --r-md: 18px;
  --r-lg: 24px;
  --r-pill: 999px;
  --radius: var(--r-md);
  --s-1: 4px;
  --s-2: 8px;
  --s-3: 12px;
  --s-4: 16px;
  --s-5: 20px;
  --s-6: 24px;
  --s-8: 32px;
  --s-10: 40px;
  --s-12: 48px;
  --s-16: 64px;
  --shadow-panel: 0 1px 0 rgba(255,255,255,.045) inset, 0 28px 70px -40px rgba(0,0,0,.9);
  --shadow-pop: 0 24px 64px -20px rgba(0,0,0,.78);
  --glow-lime: 0 0 40px -8px rgba(163,230,53,.22);
  --panel-pad: 28px;
  --container: 1280px;
}
*, *::before, *::after { box-sizing: border-box; }
[hidden] { display: none !important; }
html { background: var(--bg); scroll-behavior: smooth; -webkit-text-size-adjust: 100%; }
body {
  margin: 0;
  max-width: 100%;
  overflow-x: clip;
  background:
    radial-gradient(1100px 620px at 86% -6%, rgba(131, 110, 249, .13), transparent 64%),
    radial-gradient(960px 580px at 8% 2%, rgba(163, 230, 53, .085), transparent 62%),
    linear-gradient(180deg, #050608 0%, #06080B 42%, #040507 100%);
  color: var(--text);
  font-family: var(--sans);
  font-size: 15.5px;
  line-height: 1.62;
  -webkit-font-smoothing: antialiased;
  text-rendering: optimizeLegibility;
}
body::before {
  content: "";
  position: fixed;
  inset: 0;
  z-index: -1;
  pointer-events: none;
  background-image:
    linear-gradient(rgba(255,255,255,.022) 1px, transparent 1px),
    linear-gradient(90deg, rgba(255,255,255,.022) 1px, transparent 1px);
  background-size: 64px 64px;
  -webkit-mask-image: radial-gradient(80% 52% at 50% 0%, #000 20%, transparent 95%);
  mask-image: radial-gradient(80% 52% at 50% 0%, #000 20%, transparent 95%);
}
img { max-width: 100%; height: auto; display: block; }
a { color: inherit; text-decoration: none; }
p a, li a, dd a { color: var(--lime-bright); text-decoration: underline; text-underline-offset: 3px; text-decoration-color: rgba(163,230,53,.45); }
a.text-link, a.btn, .nav-links a, .brand, .nav-login, .table-link { text-decoration: none; }
a.text-link:hover, .table-link:hover, .nav-links a:hover, .nav-login:hover { color: var(--lime-bright); }
p a.text-link, li a.text-link, dd a.text-link, .hero-link-row a, .prose-panel p a.text-link, .prose-panel li a.text-link, .lead a.text-link {
  display: inline-flex;
  align-items: center;
  min-height: 44px;
  padding-block: 8px;
  margin-block: -8px;
  text-decoration: none;
}
.hero-link-row a, .prose-panel p a.text-link, .prose-panel li a.text-link, .lead a.text-link {
  text-decoration: underline;
  text-decoration-color: rgba(163,230,53,.4);
  text-underline-offset: 4px;
}
h1, h2, h3 { margin: 0 0 .55em; font-weight: 740; letter-spacing: -.035em; line-height: 1.08; color: var(--text); }
h1 { font-size: clamp(2.35rem, 4.6vw, 4rem); letter-spacing: -.048em; max-width: 16ch; }
.page-head h1 { font-size: clamp(2.2rem, 4.6vw, 4rem); max-width: 20ch; }
h2 { font-size: clamp(1.5rem, 2.7vw, 2.3rem); letter-spacing: -.035em; }
h3 { font-size: 1.12rem; letter-spacing: -.02em; line-height: 1.25; }
p { margin: 0 0 1em; }
code, pre, .mono { font-family: var(--mono); font-variant-numeric: tabular-nums; font-feature-settings: "tnum" 1, "zero" 1; }
code { font-size: .89em; color: #DFE6F2; overflow-wrap: anywhere; word-break: break-word; }
p code, li code, td code, dd code { background: rgba(255,255,255,.055); border: 1px solid var(--line); border-radius: 6px; padding: .1em .38em; }
pre code { background: none; border: 0; padding: 0; color: #E4EBF5; font-size: .86rem; }
pre { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; word-break: break-word; }
.wrap-anywhere { overflow-wrap: anywhere; word-break: break-word; }
.muted { color: var(--muted); }
.small-note { font-size: .85rem; line-height: 1.55; }
.lime-text, .lime { color: var(--lime); }
.container { width: min(var(--container), calc(100% - clamp(40px, 5.4vw, 80px))); margin-inline: auto; }
.main-stack { display: grid; gap: clamp(60px, 7vw, 96px); padding-block: 26px 96px; scroll-margin-top: 112px; }
.main-stack > *, .section-block, .panel, .docs-main, .hero-copy { min-width: 0; }
.skip-link { position: absolute; left: -9999px; top: 0; background: var(--lime); color: #070A04; padding: 10px 16px; font-weight: 700; z-index: 100; border-radius: var(--r-xs); }
.skip-link:focus { left: 16px; top: 16px; }
:focus-visible { outline: 2px solid var(--lime); outline-offset: 3px; border-radius: 8px; }
::selection { background: rgba(163,230,53,.28); color: #fff; }

/* Floating glass navigation */
.site-header { position: sticky; top: 12px; z-index: 50; background: transparent; border: 0; pointer-events: none; }
.nav-inner {
  min-height: 70px;
  display: flex;
  flex-wrap: nowrap;
  align-items: center;
  justify-content: space-between;
  gap: 14px;
  padding: 8px 10px 8px 16px;
  border: 1px solid rgba(255,255,255,.11);
  border-radius: 22px;
  background: rgba(10, 12, 17, .80);
  backdrop-filter: blur(22px) saturate(145%);
  -webkit-backdrop-filter: blur(22px) saturate(145%);
  box-shadow: 0 20px 56px -24px rgba(0,0,0,.88), inset 0 1px 0 rgba(255,255,255,.06);
  pointer-events: auto;
}
.brand { display: inline-flex; align-items: center; gap: 11px; min-height: 44px; font-weight: 780; letter-spacing: -.035em; font-size: 1.16rem; flex-shrink: 0; }
.logo-tile { width: 40px; height: 40px; border-radius: 11px; background: #fff; display: grid; place-items: center; box-shadow: 0 0 0 1px rgba(255,255,255,.16), 0 8px 22px -10px rgba(163,230,53,.35); flex-shrink: 0; }
.logo-tile img { width: 29px; height: 24px; object-fit: contain; }
.brand-name { line-height: 1; }
.nav-links { display: flex; align-items: center; flex-wrap: nowrap; gap: 2px; min-width: 0; }
.nav-links a {
  min-height: 44px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 0 11px;
  border-radius: var(--r-pill);
  color: var(--muted);
  font-size: .87rem;
  font-weight: 560;
  white-space: nowrap;
  border: 1px solid transparent;
  transition: color .18s ease, background .18s ease, border-color .18s ease;
}
.nav-links a:hover { color: var(--text); background: rgba(255,255,255,.055); }
.nav-links a[aria-current="page"] { color: var(--lime-bright); background: var(--lime-soft); border-color: rgba(163,230,53,.24); }
.nav-actions { display: flex; align-items: center; gap: 8px; flex-shrink: 0; margin-left: auto; }
.nav-login { min-height: 44px; display: inline-flex; align-items: center; padding: 0 13px; border-radius: var(--r-pill); color: var(--text-soft); font-size: .88rem; font-weight: 600; transition: color .18s ease, background .18s ease; }
.nav-login:hover { background: rgba(255,255,255,.05); }
.nav-email { max-width: 180px; height: 44px; min-height: 44px; display: block; line-height: 44px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-family: var(--mono); font-size: .78rem; color: var(--muted); padding: 0 10px; }
.nav-email:hover { color: var(--lime); }
.nav-logout-form { display: inline-flex; margin: 0; flex-shrink: 0; }
.nav-logout-btn { min-height: 44px; display: inline-flex; align-items: center; justify-content: center; padding: 0 14px; border-radius: var(--r-pill); border: 1px solid var(--line-strong); background: rgba(255,255,255,.035); color: var(--text-soft); font: 600 .84rem var(--sans); cursor: pointer; transition: border-color .18s ease, color .18s ease; }
.nav-logout-btn:hover { color: var(--lime); border-color: var(--lime-line); }
/* Legacy compatibility selectors retained for stable tests and viewer email truncation. */
.nav-links a.nav-email { display: block; line-height: 44px; max-width: 180px; min-width: 0; flex: 0 1 auto; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
@media (max-width: 1100px) {
  .nav-links a.nav-email { display: none; }
  .nav-actions .nav-email { display: none; }
}

/* Buttons & pills */
.btn {
  min-height: 46px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 10px 20px;
  border-radius: var(--r-pill);
  font-weight: 680;
  font-size: .92rem;
  letter-spacing: -.01em;
  border: 1px solid transparent;
  cursor: pointer;
  font-family: var(--sans);
  text-align: center;
  white-space: nowrap;
  transition: transform .18s cubic-bezier(.2,.8,.2,1), background .18s ease, border-color .18s ease, box-shadow .18s ease, color .18s ease;
}
.btn:hover { transform: translateY(-2px); }
.btn:active { transform: translateY(0); }
.btn-primary { background: var(--lime); color: #0A0F04; box-shadow: 0 10px 30px -14px rgba(163,230,53,.65); }
.btn-primary:hover { background: var(--lime-bright); box-shadow: 0 14px 34px -12px rgba(163,230,53,.5); color: #0A0F04; }
.btn-secondary { background: rgba(255,255,255,.055); color: var(--text); border-color: rgba(255,255,255,.15); }
.btn-secondary:hover { border-color: var(--lime-line); background: rgba(163,230,53,.08); }
.btn-ghost { background: rgba(8,10,14,.4); color: var(--text-soft); border-color: var(--line); }
.btn-ghost:hover { background: rgba(255,255,255,.04); border-color: var(--line-strong); color: var(--text); }
.btn-compact { min-height: 44px; padding: 8px 15px; font-size: .84rem; flex-shrink: 0; }
.btn:disabled { opacity: .68; cursor: wait; transform: none; }
.btn.is-loading::before { content: ""; width: 14px; height: 14px; border: 2px solid rgba(11,16,6,.28); border-top-color: #0B1006; border-radius: 50%; animation: spin .75s linear infinite; flex-shrink: 0; }
@keyframes spin { to { transform: rotate(360deg); } }
.nav-cta { min-height: 44px; padding: 8px 18px; font-size: .86rem; }
.cta-row { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; }
.text-link { display: inline-flex; align-items: center; justify-content: center; min-height: 44px; min-width: 44px; color: var(--lime-bright); font-weight: 600; font-size: .88rem; }
.text-link:hover { text-decoration: underline; text-underline-offset: 4px; }
.eyebrow { display: inline-block; font-family: var(--mono); font-size: .74rem; font-weight: 600; letter-spacing: .13em; text-transform: uppercase; color: var(--muted); margin-bottom: 12px; }
.eyebrow-lime { color: var(--lime); }
.eyebrow-row { display: flex; align-items: center; flex-wrap: wrap; gap: 10px; margin-bottom: 24px; }
.eyebrow-row .eyebrow { margin-bottom: 0; display: inline-flex; align-items: center; gap: 8px; color: var(--text-soft); }
.pulse-dot { width: 7px; height: 7px; border-radius: 50%; background: var(--lime); box-shadow: 0 0 12px rgba(163,230,53,.8); display: inline-block; flex-shrink: 0; }
.monad-badge { display: inline-flex; align-items: center; gap: 6px; width: fit-content; max-width: 100%; background: var(--violet-soft); color: #D0C7FF; border: 1px solid var(--violet-line); padding: 5px 11px; border-radius: var(--r-pill); font-size: .73rem; font-weight: 600; }
.badge { display: inline-flex; align-items: center; width: fit-content; max-width: 100%; border: 1px solid var(--line-strong); border-radius: var(--r-pill); padding: 4px 11px; font-size: .75rem; line-height: 1.4; color: var(--text-soft); background: rgba(255,255,255,.04); }
.badge-lime { color: var(--lime); border-color: var(--lime-line); background: var(--lime-soft); }
.badge-violet { color: #D0C7FF; border-color: var(--violet-line); background: var(--violet-soft); letter-spacing: .06em; font-weight: 700; }
.freshness-badge { font-weight: 600; }
.freshness-fresh { color: var(--lime); border-color: var(--lime-line); background: var(--lime-soft); }
.freshness-curated { color: #D0C7FF; border-color: var(--violet-line); background: var(--violet-soft); }
.freshness-stale { color: var(--amber); border-color: rgba(252,211,77,.42); background: rgba(252,211,77,.09); }
.freshness-row { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; margin: 8px 0 4px; }
.mini-badge { display: inline-flex; font-family: var(--mono); font-size: .66rem; text-transform: uppercase; letter-spacing: .06em; color: var(--lime); background: var(--lime-soft); border: 1px solid var(--lime-line); padding: 2px 8px; border-radius: var(--r-pill); width: fit-content; }
.status-pill { display: inline-flex; align-items: center; gap: 6px; width: fit-content; max-width: 100%; padding: 4px 10px; border-radius: var(--r-pill); font-family: var(--mono); font-size: .72rem; font-weight: 600; border: 1px solid var(--line-strong); background: rgba(255,255,255,.04); color: var(--text-soft); white-space: nowrap; overflow-wrap: anywhere; }
.status-pill::before { content: ""; width: 6px; height: 6px; border-radius: 50%; background: currentColor; flex-shrink: 0; }
.status-positive { color: var(--lime); border-color: var(--lime-line); background: var(--lime-soft); }
.status-pending { color: var(--amber); border-color: rgba(252,211,77,.25); background: rgba(252,211,77,.07); }
.status-fallback { color: #B8D0FF; border-color: rgba(184,208,255,.25); background: rgba(184,208,255,.07); }
.status-warn { color: #FDBA74; border-color: rgba(253,186,116,.25); background: rgba(253,186,116,.07); }
.status-danger { color: var(--danger); border-color: rgba(252,165,165,.28); background: var(--danger-soft); }

/* Glass surfaces */
.panel {
  background: linear-gradient(180deg, rgba(255,255,255,.026), rgba(255,255,255,0) 45%), var(--panel);
  border: 1px solid var(--line);
  border-radius: var(--r-md);
  padding: var(--panel-pad);
  box-shadow: var(--shadow-panel);
}
.section-block { display: grid; gap: 22px; min-width: 0; scroll-margin-top: 112px; }
.section-heading { display: flex; justify-content: space-between; align-items: flex-end; flex-wrap: wrap; gap: 14px 24px; }
.section-heading h2 { margin-bottom: 0; }
.section-heading .eyebrow { margin-bottom: 8px; }
.section-note { margin: 0; color: var(--muted); font-family: var(--mono); font-size: .82rem; }

/* Landing hero */
.hero-zone { position: relative; }
.hero { position: relative; display: grid; grid-template-columns: minmax(0, 1.1fr) minmax(0, .9fr); gap: clamp(26px, 3.2vw, 48px); align-items: stretch; padding-top: clamp(20px, 3vw, 38px); }
.hero-copy { display: flex; flex-direction: column; align-items: flex-start; padding-bottom: 72px; }
.hero h1 { font-size: clamp(2.75rem, 4vw, 4.25rem); line-height: 1.03; letter-spacing: -.055em; max-width: 100%; margin: 0 0 20px; font-weight: 790; }
.hero h1 .lime-text { background: linear-gradient(100deg, #D9F99D 0%, #A3E635 48%, #B8F55A 100%); -webkit-background-clip: text; background-clip: text; color: transparent; }
.hero-wedge { font-size: clamp(1rem, 1.18vw, 1.09rem); line-height: 1.58; color: var(--text-soft); max-width: 58ch; margin: 0 0 12px; }
.hero-link-row { display: flex; flex-wrap: wrap; gap: 4px 18px; margin: -4px 0 16px; }
.hero-link-row a { min-height: 44px; display: inline-flex; align-items: center; gap: 5px; color: var(--muted); font-family: var(--mono); font-size: .78rem; transition: color .18s ease; }
.hero-link-row a:hover { color: var(--lime-bright); }
.hero .cta-row { margin-bottom: 26px; gap: 10px; }
.hero .cta-row .btn { min-height: 48px; padding-inline: 18px; font-size: .92rem; }
.hero-microcopy { color: var(--muted); font-size: .84rem; margin: auto 0 0; max-width: 60ch; padding-top: 20px; }
.hero-stats { display: flex; flex-wrap: wrap; align-items: stretch; gap: 0; margin-bottom: 4px; border-top: 1px solid var(--line); padding-top: 20px; width: 100%; max-width: 620px; }
.hero-stat { display: flex; flex-direction: column; gap: 2px; padding: 0 22px; border-left: 1px solid var(--line); }
.hero-stat:first-child { padding-left: 0; border-left: 0; }
.hero-stat strong { font-family: var(--mono); font-size: 1.28rem; letter-spacing: -.03em; color: var(--text); font-variant-numeric: tabular-nums; }
.hero-stat span { font-size: .75rem; color: var(--muted); }

.hero-stage {
  position: relative;
  min-height: 560px;
  border: 1px solid rgba(255,255,255,.13);
  border-radius: var(--r-lg);
  overflow: hidden;
  isolation: isolate;
  background:
    radial-gradient(500px 340px at 76% 22%, rgba(131,110,249,.26), transparent 68%),
    radial-gradient(480px 340px at 16% 84%, rgba(163,230,53,.18), transparent 65%),
    linear-gradient(155deg, #101521 0%, #080B11 52%, #05070A 100%);
  box-shadow: 0 40px 100px -40px rgba(0,0,0,.95), 0 0 80px -40px rgba(131,110,249,.35), inset 0 1px 0 rgba(255,255,255,.08);
}
.hero-stage::before { content: ""; position: absolute; inset: 0; z-index: 0; background: linear-gradient(rgba(255,255,255,.045) 1px, transparent 1px), linear-gradient(90deg, rgba(255,255,255,.045) 1px, transparent 1px); background-size: 38px 38px; -webkit-mask-image: radial-gradient(78% 78% at 50% 48%, #000 20%, transparent 100%); mask-image: radial-gradient(78% 78% at 50% 48%, #000 20%, transparent 100%); }
.hero-stage::after { content: ""; position: absolute; inset: auto 10% -12% 10%; height: 32%; z-index: 0; background: radial-gradient(50% 50% at 50% 50%, rgba(163,230,53,.24), rgba(131,110,249,.12) 55%, transparent 80%); filter: blur(20px); pointer-events: none; }
.stage-hud { position: absolute; z-index: 4; top: 18px; left: 20px; right: 20px; display: flex; justify-content: space-between; align-items: center; gap: 10px; font-size: .67rem; letter-spacing: .09em; color: var(--muted); pointer-events: none; }
.stage-live { display: inline-flex; align-items: center; gap: 7px; color: var(--lime); }
.stage-live i { width: 6px; height: 6px; border-radius: 50%; background: var(--lime); box-shadow: 0 0 10px rgba(163,230,53,.9); }
.stage-foot { position: absolute; z-index: 4; bottom: 78px; left: 22px; display: flex; flex-direction: column; gap: 3px; font-size: .65rem; letter-spacing: .1em; color: rgba(220,228,240,.55); pointer-events: none; }
.hero-canvas { position: absolute; inset: 0; z-index: 2; opacity: 0; transition: opacity .9s ease; }
.hero-canvas canvas { display: block; width: 100%; height: 100%; }
.hero-stage.is-live .hero-canvas { opacity: 1; }
.hero-fallback { position: absolute; z-index: 1; left: 50%; top: 49%; width: min(60%, 310px); transform: translate(-50%,-50%) perspective(700px) rotateY(-18deg) rotateX(4deg); display: grid; gap: 11px; transition: opacity .6s ease; }
.hero-fallback span { height: 36px; border-radius: 8px; border: 1px solid rgba(255,255,255,.14); background: linear-gradient(90deg, rgba(163,230,53,.65) 0 28%, rgba(255,255,255,.05) 28% 100%), linear-gradient(180deg, #1A2130, #0B0F17); box-shadow: 0 14px 28px rgba(0,0,0,.5); animation: rack-pulse 2.6s ease-in-out infinite; }
.hero-fallback span:nth-child(even) { background: linear-gradient(90deg, rgba(131,110,249,.7) 0 28%, rgba(255,255,255,.05) 28% 100%), linear-gradient(180deg, #1A2130, #0B0F17); animation-delay: .35s; }
.hero-stage.is-live .hero-fallback { opacity: 0; }
@keyframes rack-pulse { 0%, 100% { filter: brightness(1); } 50% { filter: brightness(1.28); } }
.hero-chip { position: absolute; z-index: 5; font-size: .72rem; letter-spacing: .02em; color: var(--text); background: rgba(10,13,19,.78); border: 1px solid rgba(255,255,255,.16); border-radius: var(--r-pill); padding: 7px 13px; backdrop-filter: blur(12px); box-shadow: 0 12px 30px rgba(0,0,0,.5); animation: chip-float 5.5s ease-in-out infinite; white-space: nowrap; }
.hero-chip-a { top: 54px; left: 20px; color: var(--lime-bright); border-color: var(--lime-line); }
.hero-chip-b { top: 54px; right: 20px; animation-delay: 1.2s; }
.hero-chip-c { bottom: 24px; right: 20px; color: #D5CCFF; border-color: var(--violet-line); animation-delay: 2.1s; }
@keyframes chip-float { 0%, 100% { transform: translateY(0); } 50% { transform: translateY(-5px); } }
.hero-copy > * { animation: rise .55s cubic-bezier(.22,.8,.3,1) both; }
.hero-copy > *:nth-child(2) { animation-delay: .06s; }
.hero-copy > *:nth-child(3) { animation-delay: .12s; }
.hero-copy > *:nth-child(4) { animation-delay: .18s; }
.hero-copy > *:nth-child(5) { animation-delay: .24s; }
.hero-copy > *:nth-child(6) { animation-delay: .3s; }
@keyframes rise { from { opacity: 0; transform: translateY(12px); } to { opacity: 1; transform: translateY(0); } }

/* Overlapping glass verdict */
.hero-zone > .verdict-card { position: relative; z-index: 6; width: calc(100% - 56px); margin: -56px auto 0; }
.verdict-card {
  border-color: rgba(163,230,53,.26);
  background:
    radial-gradient(560px 240px at 8% 0%, rgba(163,230,53,.12), transparent 70%),
    linear-gradient(180deg, rgba(21,27,34,.95), rgba(11,14,20,.96));
  backdrop-filter: blur(20px);
  -webkit-backdrop-filter: blur(20px);
  box-shadow: 0 34px 90px -32px rgba(0,0,0,.95), 0 0 0 1px rgba(163,230,53,.06), inset 0 1px 0 rgba(255,255,255,.08);
  padding: clamp(22px, 3vw, 34px);
}
.verdict-top, .preview-head, .section-heading, .perk-head, .form-head, .evidence-head, .testnet-badge-row { display: flex; justify-content: space-between; align-items: flex-start; flex-wrap: wrap; gap: 14px; }
.verdict-top h2 { margin-bottom: 0; font-size: clamp(1.35rem, 2.3vw, 2rem); max-width: 30ch; }
.verdict-top .eyebrow { margin-bottom: 8px; }
.snapshot-label { margin: 10px 0 0; color: var(--muted); font-family: var(--mono); font-size: .8rem; }
.verdict-metrics { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 18px; margin-block: 22px; }
.metric { background: rgba(5,7,10,.56); border: 1px solid var(--line); border-radius: var(--r-sm); padding: 20px; display: flex; flex-direction: column; min-width: 0; }
.verdict-card .verdict-metrics { gap: 0; border-block: 1px solid var(--line); margin-block: 20px; }
.verdict-card .metric { background: transparent; border: 0; border-radius: 0; border-right: 1px solid var(--line); padding: 22px 26px; }
.verdict-card .metric:first-child { padding-left: 0; }
.verdict-card .metric:last-child { border-right: 0; }
.metric-label { color: var(--muted); font-size: .82rem; font-weight: 560; margin-bottom: 8px; }
.metric-value { font-size: clamp(2rem, 3.4vw, 2.85rem); line-height: 1.05; letter-spacing: -.045em; font-variant-numeric: tabular-nums; }
.metric-value small, .price-cell small, .evidence-price small { font-size: .42em; color: var(--muted); font-weight: 500; margin-left: 3px; letter-spacing: 0; }
.metric-sub { color: var(--muted); font-size: .8rem; margin-top: 10px; overflow-wrap: anywhere; }
.verdict-verbatim { font-size: 1.02rem; color: var(--text-soft); max-width: 92ch; margin: 0 0 18px; line-height: 1.6; }
.verdict-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 10px; margin-top: 8px; }

/* Live market board + ticker */
.live-board { padding: var(--panel-pad); overflow: hidden; display: grid; gap: 22px; position: relative; background: linear-gradient(180deg, rgba(255,255,255,.03), transparent 30%), rgba(12,15,21,.9); }
.live-board-head { display: flex; align-items: flex-end; justify-content: space-between; flex-wrap: wrap; gap: 12px 24px; }
.live-board-head h2 { margin: 2px 0 0; font-size: clamp(1.3rem, 2.2vw, 1.85rem); max-width: 34ch; }
.live-board-head .eyebrow { margin-bottom: 6px; }
.live-meta { display: flex; align-items: center; flex-wrap: wrap; gap: 6px 14px; font-family: var(--mono); font-variant-numeric: tabular-nums; font-size: .78rem; color: var(--muted); }
.live-meta .text-link { min-height: 44px; }
.live-dot { width: 8px; height: 8px; border-radius: 50%; background: var(--lime); box-shadow: 0 0 12px rgba(163,230,53,.75); flex-shrink: 0; }
.ticker-tape { position: relative; overflow: hidden; width: calc(100% + 2 * var(--panel-pad)); margin-inline: calc(-1 * var(--panel-pad)); max-width: calc(100% + 2 * var(--panel-pad)); border-block: 1px solid var(--line); background: rgba(5,7,10,.92); padding-block: 10px; contain: layout paint; }
.ticker-tape::before, .ticker-tape::after { content: ""; position: absolute; top: 0; bottom: 0; width: 64px; z-index: 2; pointer-events: none; }
.ticker-tape::before { left: 0; background: linear-gradient(90deg, #05070A, transparent); }
.ticker-tape::after { right: 0; background: linear-gradient(-90deg, #05070A, transparent); }
.ticker-track { display: flex; align-items: center; width: max-content; max-width: none; will-change: transform; }
.ticker-group { display: inline-flex; align-items: center; gap: 10px; padding-right: 10px; flex-shrink: 0; }
.ticker-item { display: inline-flex; align-items: center; flex-wrap: nowrap; gap: 10px; min-height: 44px; padding: 8px 14px; border-radius: var(--r-pill); background: rgba(255,255,255,.035); border: 1px solid var(--line); white-space: nowrap; font-size: .85rem; }
.ticker-item strong { color: var(--text); letter-spacing: -.01em; }
.ticker-item .lime-text { font-weight: 700; font-size: .92rem; }
.delta-chip { display: inline-flex; align-items: center; min-height: 26px; padding: 2px 9px; border-radius: var(--r-pill); font-family: var(--mono); font-size: .71rem; font-weight: 600; border: 1px solid var(--line-strong); color: var(--muted); background: rgba(255,255,255,.03); white-space: nowrap; font-variant-numeric: tabular-nums; }
.delta-up { color: var(--lime); border-color: var(--lime-line); background: var(--lime-soft); }
.delta-down { color: #D0C7FF; border-color: var(--violet-line); background: var(--violet-soft); }
.delta-none { color: var(--muted); }
.live-counters { display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 12px; }
.live-counter { padding: 16px 18px; border: 1px solid var(--line); border-radius: var(--r-sm); background: rgba(255,255,255,.022); transition: border-color .2s ease, background .2s ease; }
.live-counter:hover { border-color: var(--line-strong); background: rgba(255,255,255,.04); }
.live-counter strong { font-size: 1.85rem; letter-spacing: -.04em; color: var(--text); font-variant-numeric: tabular-nums; font-family: var(--mono); }
.live-grid { display: grid; grid-template-columns: minmax(0, 1.15fr) minmax(0, .85fr); gap: 18px; }
.live-subpanel { min-width: 0; border: 1px solid var(--line); border-radius: var(--r-sm); padding: 20px; background: rgba(6,8,12,.62); }
.live-subpanel .section-heading { margin-bottom: 12px; }
.live-subpanel .section-heading h2, .live-subpanel .section-heading h3 { margin: 0; }
.sparkline-svg { display: block; max-width: 100%; height: auto; background: linear-gradient(180deg, rgba(163,230,53,.04), rgba(13,16,22,.85)); border: 1px solid var(--line); border-radius: var(--r-sm); margin-top: 6px; overflow: visible; }
.sparkline-svg polyline { filter: drop-shadow(0 0 8px rgba(163,230,53,.38)); }
.sparkline-note { margin-top: 12px; margin-bottom: 4px; }
.activity-list { list-style: none; margin: 0; padding: 0; display: grid; max-height: 310px; overflow-y: auto; scrollbar-width: thin; }
.activity-row { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 12px; padding: 11px 0; border-bottom: 1px solid var(--line); }
.activity-row:last-child { border-bottom: 0; }
.activity-desc { flex: 1 1 130px; min-width: 0; overflow-wrap: anywhere; font-size: .9rem; color: var(--text-soft); }
.activity-empty { padding: 16px 0; font-size: .9rem; line-height: 1.6; }
.num-flash { animation: num-pop .75s ease-out; }
@keyframes num-pop { 0% { color: var(--lime-bright); transform: translateY(-3px); } 100% { color: inherit; transform: translateY(0); } }

/* Data tables: premium desktop, card rows on mobile */
.table-panel { padding: 0; overflow-x: auto; max-width: 100%; border-radius: var(--r-md); }
.data-table { width: 100%; border-collapse: collapse; text-align: left; table-layout: auto; }
.data-table th { font-family: var(--mono); font-weight: 600; font-size: .71rem; text-transform: uppercase; letter-spacing: .09em; color: var(--muted); background: #0E1219; padding: 14px 18px; border-bottom: 1px solid var(--line-strong); white-space: nowrap; }
.data-table td { padding: 17px 18px; border-bottom: 1px solid var(--line); vertical-align: middle; font-size: .9rem; min-width: 0; color: var(--text-soft); }
.data-table tbody tr:last-child td { border-bottom: 0; }
.data-table tbody tr { transition: background .16s ease; }
.data-table tbody tr:hover { background: rgba(255,255,255,.032); }
.data-table .winner-row { background: linear-gradient(90deg, rgba(163,230,53,.10), rgba(163,230,53,.02)); }
.data-table .winner-row:hover { background: rgba(163,230,53,.09); }
.data-table .winner-row td:first-child { box-shadow: 3px 0 0 var(--lime) inset; }
.provider-cell { display: flex; flex-direction: column; align-items: flex-start; gap: 4px; color: var(--text); }
.price-cell { color: var(--lime-bright); font-weight: 700; font-size: 1.24rem !important; white-space: nowrap; letter-spacing: -.03em; }
.small-mono { font-size: .78rem !important; overflow-wrap: anywhere; word-break: break-word; color: var(--muted); }
.hash { font-size: .8rem; color: #C8D2E2; overflow-wrap: anywhere; background: rgba(131,110,249,.08); border: 1px solid rgba(131,110,249,.18); border-radius: 6px; padding: 2px 7px; width: fit-content; }
.table-link { display: inline-flex; align-items: center; min-height: 44px; color: var(--text-soft); font-size: .8rem; text-decoration: underline; text-decoration-color: rgba(255,255,255,.22); text-underline-offset: 4px; }
.rejected-table td { color: var(--muted); }
.rejected-table .price-cell, .rejected-table td:nth-child(4) { color: #B9C3D2; }
.reason-list { margin: 0; padding: 0; list-style: none; display: flex; flex-wrap: wrap; gap: 6px; max-width: 360px; }
.reason-list code { display: inline-block; color: #FECACA; background: rgba(252,165,165,.07); border: 1px solid rgba(252,165,165,.2); border-radius: var(--r-pill); padding: 3px 9px; font-size: .73rem; line-height: 1.4; }
@media (min-width: 761px) {
  .table-panel { max-height: 680px; overflow: auto; scrollbar-width: thin; }
  .data-table thead th { position: sticky; top: 0; z-index: 3; box-shadow: 0 1px 0 var(--line-strong); }
  .docs-main .table-panel { max-height: none; }
}

.chip-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(136px, 1fr)); gap: 9px; }
.chip-grid .badge { min-height: 44px; width: 100%; justify-content: center; padding: 8px 12px; font-size: .78rem; font-weight: 600; text-align: center; color: var(--text-soft); border-radius: var(--r-sm); transition: transform .16s ease, border-color .16s ease, color .16s ease, background .16s ease; }
.chip-grid .badge:hover { transform: translateY(-2px); color: var(--lime-bright); border-color: var(--lime-line); background: var(--lime-soft); }

.evidence-details { border: 1px solid var(--line); border-radius: var(--r-sm); background: rgba(13,16,23,.72); padding: 0 20px; }
.evidence-details summary { min-height: 52px; display: flex; align-items: center; cursor: pointer; font-weight: 600; font-size: .9rem; color: var(--text-soft); }
.evidence-details summary:hover { color: var(--lime-bright); }
.passage-list { list-style: none; margin: 0 0 20px; padding: 0; display: grid; gap: 12px; }
.passage-list li { border-top: 1px solid var(--line); padding-top: 14px; }
.passage-list .badge { margin-left: 8px; }
.passage-text { margin: 8px 0; color: var(--text-soft); }
.plain-list { display: block; margin-top: 6px; }
.plain-list li { margin-bottom: 8px; }
.block-hash { display: block; color: var(--muted); overflow-wrap: anywhere; word-break: break-all; font-size: .74rem; }
.empty-state { border: 1px dashed var(--line-strong); border-radius: var(--r-sm); padding: 26px; background: rgba(13,16,23,.65); }
.empty-state strong { font-size: 1.08rem; display: block; margin-bottom: 8px; color: var(--text); }
.empty-state p { margin: 0; color: var(--muted); }
.evidence-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 280px), 1fr)); gap: 16px; }
.evidence-card { background: var(--panel); border: 1px solid var(--line); border-radius: var(--r-md); padding: 22px; min-width: 0; box-shadow: var(--shadow-panel); transition: transform .2s ease, border-color .2s ease; }
.evidence-card:hover { transform: translateY(-3px); border-color: var(--line-strong); }
.evidence-price { font-size: 2.1rem; font-weight: 750; color: var(--lime); margin: 16px 0 4px; letter-spacing: -.04em; }
.evidence-caveat { color: var(--text-soft); font-size: .88rem; }
.evidence-source { margin-top: 8px; }
.mini-meta { margin: 16px 0 6px; display: grid; gap: 9px; font-size: .78rem; }
.mini-meta div { display: flex; justify-content: space-between; gap: 12px; flex-wrap: wrap; border-top: 1px solid var(--line); padding-top: 9px; }
.mini-meta dt { color: var(--muted); }
.mini-meta dd { margin: 0; overflow-wrap: anywhere; text-align: right; }

.proof-strip { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); border: 1px solid var(--line); border-radius: var(--r-md); background: var(--panel); overflow: hidden; box-shadow: var(--shadow-panel); }
.proof-item { padding: 24px 26px; border-right: 1px solid var(--line); display: flex; flex-direction: column; align-items: flex-start; gap: 6px; min-width: 0; }
.proof-item:last-child { border-right: 0; }
.proof-label { font-family: var(--mono); font-size: .7rem; text-transform: uppercase; letter-spacing: .12em; color: var(--muted); }
.proof-item strong { font-size: 1.25rem; letter-spacing: -.02em; }
.proof-item small { color: var(--muted); }
.split-feature { display: grid; grid-template-columns: minmax(0, 1.08fr) minmax(0, .92fr); gap: 22px; align-items: stretch; }
.banner-card { padding: 12px; display: flex; flex-direction: column; gap: 12px; margin: 0; }
.banner-card img { border-radius: var(--r-sm); border: 1px solid rgba(255,255,255,.12); background: #fff; width: 100%; height: auto; display: block; }
.banner-card figcaption { padding: 2px 10px 8px; color: var(--muted); font-size: .84rem; }
.curl-card { display: flex; flex-direction: column; gap: 14px; }
.code-block { border: 1px solid var(--line-strong); border-radius: var(--r-sm); background: #06080C; overflow: hidden; min-width: 0; box-shadow: inset 0 1px 0 rgba(255,255,255,.03); }
.code-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 6px 8px 6px 14px; border-bottom: 1px solid var(--line); font-size: .75rem; font-family: var(--mono); color: var(--muted); background: rgba(255,255,255,.03); }
.code-block pre { padding: 16px; line-height: 1.6; }
.copy-btn { min-height: 44px; padding: 4px 14px; border-radius: var(--r-xs); border: 1px solid var(--line-strong); background: rgba(255,255,255,.05); color: var(--text); font: 600 .78rem var(--sans); cursor: pointer; transition: border-color .16s ease, color .16s ease; }
.copy-btn:hover { border-color: var(--lime-line); color: var(--lime-bright); }
.js-only { display: none !important; }
html.js .js-only { display: inline-flex !important; }

.steps-grid { list-style: none; padding: 0; margin: 0; display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 16px; }
.step-card { position: relative; overflow: hidden; transition: transform .22s cubic-bezier(.2,.8,.2,1), border-color .2s ease, background .2s ease; }
.step-card:hover { transform: translateY(-5px); border-color: rgba(163,230,53,.32); }
.step-num { color: var(--lime); font-size: .78rem; font-weight: 700; letter-spacing: .1em; display: block; margin-bottom: 24px; }
.step-card h3 { font-size: 1.18rem; margin-bottom: 12px; }
.step-card p { color: var(--muted); font-size: .9rem; margin: 0 0 10px; }
.step-card p code { display: inline; }

.why-monad-card { display: grid; grid-template-columns: minmax(0, 1.05fr) minmax(0, .95fr); gap: 32px; align-items: center; padding: clamp(28px, 4vw, 48px); border-color: var(--violet-line); background: radial-gradient(600px 320px at 0% 50%, rgba(163,230,53,.08), transparent 65%), radial-gradient(560px 360px at 100% 50%, rgba(131,110,249,.16), transparent 70%), var(--panel-solid); }
.why-monad-copy h2 { font-size: clamp(1.8rem, 3.2vw, 2.8rem); max-width: 15ch; margin-bottom: 16px; }
.why-monad-copy p { margin: 0; max-width: 54ch; }
.why-monad-grid { display: grid; gap: 12px; }
.why-point { display: grid; grid-template-columns: 130px 1fr; gap: 2px 16px; align-items: center; padding: 16px 20px; border: 1px solid var(--line); border-radius: var(--r-sm); background: rgba(5,7,10,.55); }
.why-point .why-k { grid-row: span 2; font-size: 1.05rem; font-weight: 700; color: var(--lime-bright); }
.why-point strong { font-size: .95rem; color: var(--text); }
.why-point small { font-size: .78rem; color: var(--muted); }

.pricing-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 20px; align-items: stretch; }
.pricing-card { display: flex; flex-direction: column; gap: 14px; min-width: 0; position: relative; transition: transform .22s ease, border-color .2s ease, box-shadow .22s ease; }
.pricing-card:hover { transform: translateY(-4px); border-color: var(--line-strong); }
.pricing-card h3 { margin: 0; font-size: 1.35rem; }
.pricing-card ul { margin: 0 0 10px; padding-left: 20px; color: var(--text-soft); display: grid; gap: 8px; font-size: .92rem; }
.pricing-card > .cta-row, .pricing-card > form { margin-top: auto; }
.pricing-price { font-size: clamp(2.1rem, 3.4vw, 3rem); font-weight: 760; color: var(--lime-bright); margin: 2px 0; letter-spacing: -.045em; line-height: 1.1; }
.pricing-price small { font-size: .85rem; color: var(--muted); font-weight: 500; letter-spacing: 0; }
.pricing-featured { border-color: rgba(163,230,53,.45); background: radial-gradient(400px 220px at 20% 0%, rgba(163,230,53,.15), transparent 70%), linear-gradient(180deg, rgba(23,29,34,.96), rgba(12,15,21,.96)); box-shadow: var(--glow-lime), var(--shadow-panel); }

.page-head { padding-top: 18px; }
.page-head .lead { margin-bottom: 20px; }
.page-head > .eyebrow { color: var(--lime); }
.lead { color: var(--text-soft); font-size: clamp(1.04rem, 1.5vw, 1.18rem); line-height: 1.65; max-width: 72ch; }

/* Forms */
.console-form { display: grid; gap: 22px; }
.form-head h2 { margin-bottom: 0; }
.form-head .eyebrow { margin-bottom: 6px; }
.form-grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 16px; }
.field { display: flex; flex-direction: column; gap: 8px; min-width: 0; font-weight: 600; font-size: .9rem; color: var(--text); }
.field select, .field input {
  width: 100%;
  min-height: 50px;
  background: rgba(5,7,11,.86);
  border: 1px solid rgba(255,255,255,.16);
  color: var(--text);
  border-radius: var(--r-sm);
  padding: 11px 14px;
  font-size: 1rem;
  font-family: var(--sans);
  transition: border-color .16s ease, box-shadow .16s ease, background .16s ease;
}
.field select:focus, .field input:focus { border-color: var(--lime); box-shadow: 0 0 0 4px rgba(163,230,53,.13); outline: none; background: #070A10; }
.field input[aria-invalid="true"] { border-color: var(--danger); box-shadow: 0 0 0 4px rgba(252,165,165,.12); }
.field small { color: var(--muted); font-weight: 400; font-size: .79rem; line-height: 1.48; }
.field-error { margin: 0; color: var(--danger); font-size: .82rem; font-weight: 600; line-height: 1.45; }
.billing-static { min-height: 50px; display: flex; align-items: center; padding: 8px 12px; background: rgba(255,255,255,.025); border: 1px dashed var(--line-strong); border-radius: var(--r-sm); }
.billing-badge { font-size: .82rem; padding: 4px 13px; color: var(--text); background: rgba(255,255,255,.06); }
.form-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 14px; }
.form-note { font-size: .86rem; color: var(--muted); }
.preview-status { flex: 1 0 100%; margin: 0; padding: 12px 16px; border-radius: var(--r-sm); border: 1px solid var(--lime-line); background: var(--lime-soft); color: #E3F8C8; font-size: .9rem; font-weight: 600; }
.preview-status:empty { display: none; }
.preview-status.is-error { border-color: rgba(252,165,165,.35); background: var(--danger-soft); color: var(--danger); }
.preview-result { min-width: 0; transition: opacity .2s ease; }
.preview-result.is-updating { opacity: .6; }
.preview-stack { display: grid; gap: 20px; }
.preview-panel { display: grid; gap: 18px; }
.preview-panel h3 { font-size: 1.4rem; margin-bottom: 0; }
.honesty-note { background: rgba(163,230,53,.06); border: 1px solid var(--lime-line); border-radius: var(--r-sm); padding: 16px 18px; color: #E0EBD8; font-size: .9rem; }
.block-note { display: block; font-size: .75rem; color: var(--muted); margin-top: 4px; }
.paid-panel { display: grid; grid-template-columns: minmax(0, 1.15fr) minmax(0, .85fr); gap: 28px; border-color: var(--lime-line); background: radial-gradient(500px 260px at 0% 50%, rgba(163,230,53,.10), transparent 70%), var(--panel); }
.paid-panel h3 { font-size: 1.65rem; margin-bottom: 10px; }
.paid-terms { display: flex; flex-wrap: wrap; gap: 24px; margin-top: 20px; }
.paid-terms div { display: flex; flex-direction: column; gap: 4px; }
.paid-terms span:first-child { color: var(--muted); font-size: .78rem; }
.paid-terms strong { font-size: 1.1rem; }
.paid-actions { display: flex; flex-direction: column; align-items: flex-start; justify-content: center; }
.paid-actions .btn { width: 100%; white-space: normal; }
.link-row { display: flex; flex-wrap: wrap; gap: 4px 16px; }
.status-chip-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; }
.status-chip { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; padding: 14px 16px; border: 1px solid var(--line); border-radius: var(--r-sm); background: var(--panel); }
.chip-env { display: block; font-size: .7rem; color: var(--muted); margin-top: 2px; overflow-wrap: anywhere; }

.error-panel { display: flex; align-items: flex-start; gap: 20px; border-color: rgba(252,165,165,.38); background: linear-gradient(120deg, rgba(252,165,165,.09), transparent 55%), var(--panel); }
.error-icon { flex-shrink: 0; padding: 9px 12px; border-radius: var(--r-sm); background: rgba(252,165,165,.12); color: var(--danger); font-weight: 700; font-size: 1.05rem; }
.error-panel h2, .error-panel h1 { font-size: 1.55rem; }
.error-message { color: #FFE4E4; font-size: 1.05rem; font-weight: 600; }

.metric-strip { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 16px; }
.mini-stat { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
.mini-stat span { color: var(--muted); font-size: .83rem; }
.mini-stat strong { font-size: 2.15rem; line-height: 1.15; letter-spacing: -.04em; color: var(--lime-bright); font-variant-numeric: tabular-nums; }
.mainnet-empty strong { font-size: 1.25rem; }
.testnet-card { border-color: var(--violet-line); background: radial-gradient(500px 260px at 0% 0%, rgba(131,110,249,.15), transparent 65%), var(--panel); }
.testnet-warning { color: #E5DFFF; font-size: 1rem; margin: 14px 0 8px; }
.testnet-card h2 { margin-top: 16px; }
.proof-dl { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; margin: 20px 0; }
.proof-dl div { background: rgba(5,7,10,.6); border: 1px solid var(--line); padding: 14px 16px; border-radius: var(--r-sm); min-width: 0; }
.proof-dl dt { color: var(--muted); font-size: .78rem; margin-bottom: 6px; }
.proof-dl dd { margin: 0; font-size: .86rem; }

/* Hidden integrations route inherits system tokens */
.perk-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 16px; }
.perk-card { display: flex; flex-direction: column; gap: 12px; }
.perk-card h2 { font-size: 1.2rem; margin: 0; }
.perk-role { color: var(--text-soft); font-size: .9rem; margin: 0; flex: 1; }
.perk-meta { margin: 0; display: grid; gap: 9px; }
.perk-meta div { display: flex; justify-content: space-between; align-items: baseline; flex-wrap: wrap; gap: 8px; border-top: 1px solid var(--line); padding-top: 10px; }
.perk-meta dt { color: var(--muted); font-size: .8rem; }
.perk-meta dd { margin: 0; overflow-wrap: anywhere; }
.honesty-banner { border: 1px solid var(--violet-line); background: rgba(131,110,249,.09); border-radius: var(--r-sm); padding: 16px 18px; color: #E3DEFF; font-size: .9rem; margin-top: 18px; }
.gateway-card h3 { margin-top: 24px; }
.attempt-list { list-style: none; margin: 12px 0 0; padding: 0; display: grid; gap: 10px; }
.attempt-list li { border: 1px solid var(--line); background: rgba(5,7,10,.5); border-radius: var(--r-sm); padding: 14px 16px; }
.attempt-head { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
.attempt-ids { font-size: .8rem; margin-top: 6px; }
.attempt-error { color: #FECACA; font-size: .76rem; margin-top: 6px; }
.accuracy-flags { display: flex; flex-direction: column; gap: 6px; background: rgba(5,7,10,.6); padding: 14px 16px; border-radius: var(--r-sm); border: 1px solid var(--line); font-size: .8rem; margin-bottom: 12px; }

/* Pricing + waitlist */
.waitlist-form { display: flex; flex-wrap: wrap; gap: 12px; align-items: flex-end; }
.waitlist-form .field { flex: 1 1 220px; min-width: 0; }
.waitlist-form .form-actions { margin: 0; }
.waitlist-status { min-height: 1.4em; margin: 6px 0 0; flex: 0 0 auto; width: 100%; overflow-wrap: anywhere; }
.waitlist-status.is-success { color: var(--lime-bright); }
.waitlist-status.is-error { color: var(--danger); }
.waitlist-status.is-loading { color: var(--text-soft); }
.inline-waitlist-form { align-items: center; margin: 8px 0; }
.waitlist-panel { margin-top: 14px; display: flex; flex-direction: column; gap: 8px; }

/* Docs */
.docs-hero h1 { max-width: none; }
.docs-layout { display: grid; grid-template-columns: 268px minmax(0, 1fr); gap: clamp(28px, 4vw, 52px); align-items: start; }
.docs-sidebar { position: sticky; top: 98px; display: grid; gap: 12px; max-height: calc(100vh - 118px); overflow-y: auto; padding-right: 6px; scrollbar-width: thin; min-width: 0; }
.docs-search { display: flex; align-items: center; gap: 8px; width: 100%; max-width: 100%; min-width: 0; border: 1px solid var(--line-strong); background: rgba(13,16,23,.92); border-radius: var(--r-sm); padding: 0 8px 0 14px; min-height: 50px; color: var(--muted); }
.docs-search input { flex: 1 1 0; width: 100%; min-width: 0; align-self: stretch; min-height: 48px; background: transparent; border: 0; outline: 0; color: var(--text); font: inherit; font-size: 1rem; }
.docs-search input::-webkit-search-cancel-button { -webkit-appearance: none; appearance: none; }
.docs-search kbd { flex-shrink: 0; margin-right: 4px; border: 1px solid var(--line-strong); border-radius: 6px; padding: 1px 7px; font-family: var(--mono); font-size: .72rem; color: var(--muted); }
.docs-search-clear { flex-shrink: 0; min-width: 44px; min-height: 44px; padding: 0 12px; border: 1px solid var(--lime-line); border-radius: var(--r-xs); background: var(--lime-soft); color: var(--lime); font: 600 .8rem var(--sans); cursor: pointer; }
.docs-search-clear:hover { background: rgba(163,230,53,.18); }
.docs-search:focus-within { border-color: var(--lime-line); box-shadow: 0 0 0 3px rgba(163,230,53,.1); }
.docs-no-results { margin: 0; padding: 12px 14px; border: 1px solid rgba(252,165,165,.22); border-radius: var(--r-sm); background: var(--danger-soft); font-size: .86rem; color: #F8D7D7; }
.docs-no-results strong { color: var(--lime); }
.docs-nav { display: grid; gap: 3px; min-width: 0; padding: 14px; border: 1px solid var(--line); border-radius: var(--r-md); background: rgba(12,15,21,.72); }
.docs-nav-group { margin: 14px 0 4px; font-family: var(--mono); font-size: .68rem; letter-spacing: .12em; text-transform: uppercase; color: var(--dim); }
.docs-nav-group:first-child { margin-top: 2px; }
.docs-nav a { display: flex; align-items: center; min-height: 44px; padding: 8px 12px; border-left: 2px solid transparent; border-radius: 0 var(--r-xs) var(--r-xs) 0; color: var(--text-soft); font-size: .9rem; text-decoration: none; transition: color .15s ease, background .15s ease, border-color .15s ease; }
.docs-nav a:hover { background: rgba(255,255,255,.045); color: var(--text); }
.docs-nav a.active { border-left-color: var(--lime); background: var(--lime-soft); color: var(--lime-bright); font-weight: 600; }
.docs-side-note { border: 1px solid var(--line); border-radius: var(--r-sm); background: rgba(131,110,249,.06); padding: 12px 14px; font-size: .73rem; color: var(--muted); line-height: 1.7; }
.docs-main { display: grid; gap: 52px; min-width: 0; }
.docs-main section { scroll-margin-top: 108px; }
.prose-panel p, .prose-panel li { color: var(--text-soft); line-height: 1.72; }
.prose-panel ul, .doc-steps { padding-left: 22px; display: grid; gap: 12px; margin-bottom: 0; }
.doc-steps { margin-top: 14px; }
.canonical-pre { background: #06080C; border: 1px solid var(--line-strong); padding: 18px; border-radius: var(--r-sm); margin-bottom: 18px; }
.curl-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; }
.docs-table td:nth-child(2) { min-width: 240px; white-space: nowrap; }
.docs-table td:nth-child(2) code { white-space: nowrap; }
.docs-table td:nth-child(5) { min-width: 260px; }
.docs-main .table-panel { position: relative; }

/* Auth & dashboard */
.auth-wrap { max-width: 560px; margin-inline: auto; width: 100%; padding-block: 12px 24px; }
.auth-panel { position: relative; padding: clamp(26px, 4vw, 42px); border-radius: var(--r-lg); background: radial-gradient(440px 220px at 0% 0%, rgba(163,230,53,.09), transparent 70%), linear-gradient(180deg, rgba(20,25,34,.94), rgba(11,14,20,.96)); backdrop-filter: blur(20px); -webkit-backdrop-filter: blur(20px); box-shadow: var(--shadow-pop); }
.auth-panel h1 { font-size: clamp(2rem, 4vw, 2.75rem); max-width: none; margin-bottom: 14px; }
.auth-panel .lead { font-size: 1rem; }
.auth-form { display: grid; gap: 18px; margin-block: 24px 20px; }
.field > span { font-weight: 600; font-size: .9rem; }
.auth-submit { width: 100%; min-height: 50px; font-size: .98rem; }
.auth-switch { margin: 14px 0; color: var(--muted); }
.form-error-banner, .form-success-banner { border-radius: var(--r-sm); padding: 13px 16px; margin-bottom: 16px; border: 1px solid rgba(252,165,165,.42); background: var(--danger-soft); color: #FECACA; overflow-wrap: anywhere; font-weight: 550; }
.form-success-banner { border-color: var(--lime-line); background: var(--lime-soft); color: #D9F99D; }
.dashboard-alerts { display: grid; gap: 10px; }
.dashboard-alerts:empty { display: none; }
.key-create-form { padding: 22px; margin-bottom: 18px; display: grid; gap: 16px; }
.key-create-grid { grid-template-columns: minmax(0, 1fr); max-width: 480px; }
.key-reveal-panel { padding: 24px; border-color: var(--lime-line); background: linear-gradient(135deg, rgba(163,230,53,.10), var(--panel)); display: grid; gap: 14px; }
.revoke-form { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; margin: 0; }
.inline-action-form { margin: 0; }
.confirm-check { min-height: 44px; display: inline-flex; align-items: center; gap: 8px; font-size: .84rem; color: var(--muted); cursor: pointer; }
.confirm-check input[type="checkbox"] { width: 18px; height: 18px; margin: 0; accent-color: var(--lime); }

/* Console terminal + GPU quick select */
.console-head { padding-top: 18px; max-width: 960px; }
.console-head h1 { font-size: clamp(2.15rem, 3.7vw, 3.35rem); max-width: 23ch; margin-bottom: 16px; }
.console-head .lead { font-size: clamp(1rem, 1.25vw, 1.12rem); margin-bottom: 0; }
.console-workspace { display: grid; gap: 20px; min-width: 0; }
.gpu-strip { display: grid; gap: 12px; padding: 18px 22px; border: 1px solid var(--line); border-radius: var(--r-md); background: rgba(11,14,20,.78); backdrop-filter: blur(14px); -webkit-backdrop-filter: blur(14px); min-width: 0; }
.gpu-strip-head { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px 16px; }
.gpu-strip-head .eyebrow { margin: 0; color: var(--muted); }
.gpu-strip-head .small-note { margin: 0; font-size: .76rem; }
.gpu-chip-grid { display: grid; grid-template-columns: repeat(8, minmax(0, 1fr)); gap: 8px; min-width: 0; }
.gpu-chip { display: flex; flex-direction: column; align-items: flex-start; justify-content: center; gap: 2px; min-height: 52px; min-width: 0; padding: 8px 11px; border: 1px solid var(--line); border-radius: var(--r-sm); background: rgba(255,255,255,.025); color: var(--text-soft); text-decoration: none; transition: transform .16s ease, border-color .16s ease, background .16s ease, color .16s ease; }
.gpu-chip:hover { transform: translateY(-2px); border-color: var(--lime-line); background: rgba(163,230,53,.06); color: var(--text); }
.gpu-chip.is-active { border-color: var(--lime); background: linear-gradient(145deg, rgba(163,230,53,.16), rgba(163,230,53,.05)); color: var(--lime-bright); box-shadow: 0 0 0 1px rgba(163,230,53,.2), 0 10px 26px -16px rgba(163,230,53,.45); }
.gpu-chip-name { font-size: .84rem; font-weight: 700; letter-spacing: -.01em; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 100%; }
.gpu-chip-sub { font-size: .65rem; color: var(--muted); }
.gpu-chip.is-active .gpu-chip-sub { color: rgba(217,249,157,.78); }
.console-form { border-radius: var(--r-lg); padding: clamp(20px, 2.6vw, 30px); background: linear-gradient(180deg, rgba(17,22,30,.94), rgba(10,13,19,.96)); border-color: rgba(255,255,255,.12); }
.console-form-head { align-items: center; }
.term-head-right { display: inline-flex; align-items: center; gap: 12px; }
.term-dots { display: inline-flex; gap: 5px; }
.term-dots i { width: 8px; height: 8px; border-radius: 50%; background: rgba(255,255,255,.16); }
.term-dots i:first-child { background: var(--lime); box-shadow: 0 0 8px rgba(163,230,53,.5); }
.term-dots i:nth-child(2) { background: var(--violet); }
.preview-panel { border-radius: var(--r-lg); padding: clamp(22px, 2.8vw, 32px); background: radial-gradient(620px 260px at 4% 0%, rgba(163,230,53,.10), transparent 68%), linear-gradient(180deg, rgba(16,21,29,.95), rgba(9,12,18,.97)); border-color: rgba(163,230,53,.2); box-shadow: var(--shadow-panel), 0 0 60px -34px rgba(163,230,53,.35); }
.preview-panel h2 { font-size: clamp(1.35rem, 2.4vw, 1.95rem); letter-spacing: -.03em; }
.preview-metrics { gap: 16px; }
.preview-panel .metric { background: rgba(4,6,10,.68); border: 1px solid rgba(255,255,255,.09); border-radius: var(--r-md); padding: 22px; transition: border-color .2s ease, transform .2s ease; }
.preview-panel .metric:hover { border-color: var(--lime-line); transform: translateY(-2px); }
.preview-panel .metric-value { font-size: clamp(2.1rem, 3.3vw, 3.1rem); }
.preview-panel .mini-stat { background: rgba(255,255,255,.025); border: 1px solid var(--line); border-radius: var(--r-sm); padding: 16px 18px; }
.preview-panel .mini-stat strong { font-size: 1.7rem; }
.preview-panel .mini-meta { background: rgba(4,6,10,.5); border: 1px solid var(--line); border-radius: var(--r-sm); padding: 8px 16px; }
.preview-panel .mini-meta div:first-child { border-top: 0; }
.paid-panel { border-radius: var(--r-lg); }

.locked-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; margin: 4px 0 0; }
.locked-grid li { margin: 0; padding: 12px 14px; border: 1px solid var(--line); border-radius: var(--r-sm); background: rgba(5,7,10,.55); min-height: 0; }
.dash-usage-block { display: grid; gap: 14px; min-width: 0; }
.dash-usage-block > .small-note { margin: 0; line-height: 1.6; }
.wl-current { display: inline-flex; align-items: baseline; justify-content: flex-end; flex-wrap: wrap; gap: 4px 8px; }

/* Auth */
.auth-wrap { max-width: 580px; padding-block: 22px 36px; }
.pw-label { font-weight: 600; font-size: .9rem; color: var(--text); }
.pw-input-row { position: relative; display: block; }
.pw-input-row input { padding-right: 78px; }
.pw-toggle { position: absolute; right: 5px; top: 50%; transform: translateY(-50%); min-width: 62px; min-height: 44px; padding: 0 12px; border: 1px solid var(--line); border-radius: 9px; background: rgba(255,255,255,.04); color: var(--text-soft); font: 600 .8rem var(--mono); cursor: pointer; transition: color .15s ease, border-color .15s ease, background .15s ease; }
.pw-toggle:hover { color: var(--lime-bright); border-color: var(--lime-line); background: var(--lime-soft); }
.auth-submit { min-height: 52px; font-size: 1rem; }
.auth-assurance { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 10px; margin-top: 22px; padding-top: 20px; border-top: 1px solid var(--line); }
.auth-assurance div { display: flex; flex-direction: column; gap: 3px; padding: 12px 14px; border: 1px solid var(--line); border-radius: var(--r-sm); background: rgba(5,7,11,.5); min-width: 0; }
.auth-assurance strong { font-size: .88rem; color: var(--lime-bright); letter-spacing: -.01em; }
.auth-assurance span { font-size: .7rem; color: var(--muted); line-height: 1.35; }
.auth-panel .small-note { line-height: 1.65; margin-top: 14px; }
.auth-panel .small-note a.text-link { display: inline; min-height: 0; min-width: 0; }

/* Dashboard */
.dash-head { max-width: none; }
.dash-head-row { display: flex; align-items: center; justify-content: space-between; gap: 24px; flex-wrap: wrap; }
.dash-head h1 { margin-bottom: 14px; }
.dash-head .lead { margin-bottom: 0; font-size: 1rem; }
.dash-head-side { display: flex; align-items: center; gap: 16px; }
.dash-avatar { width: 54px; height: 54px; border-radius: 16px; display: grid; place-items: center; font-size: 1.35rem; font-weight: 700; color: #0B0F14; background: linear-gradient(135deg, var(--lime), #D9F99D); box-shadow: 0 0 30px -8px rgba(163,230,53,.55); flex-shrink: 0; }
.dash-quick-links { display: flex; flex-wrap: wrap; gap: 8px; }
.account-counters { gap: 18px; }
.account-counters .mini-stat { padding: 24px 26px; border-radius: var(--r-md); background: radial-gradient(280px 140px at 0% 0%, rgba(163,230,53,.08), transparent 70%), rgba(14,18,25,.9); border-color: rgba(255,255,255,.11); }
.account-counters .mini-stat:nth-child(2) { background: radial-gradient(280px 140px at 0% 0%, rgba(131,110,249,.12), transparent 70%), rgba(14,18,25,.9); }
.account-counters .mini-stat strong { font-size: clamp(2.2rem, 3.6vw, 3rem); color: var(--text); }
.account-counters .mini-stat small { color: var(--muted); font-size: .78rem; font-family: var(--mono); }
.key-chip { display: inline-block; max-width: 100%; padding: 5px 10px; border-radius: 8px; background: rgba(131,110,249,.11); border: 1px solid var(--violet-line); color: #DDD5FF; font-family: var(--mono); font-size: .8rem; overflow-wrap: anywhere; }
.key-create-form .btn { min-height: 48px; }

/* Ledger, fixing, pricing, accuracy, docs polish */
.ledger-head h1, .fixing-head h1, .pricing-head h1 { font-size: clamp(2.1rem, 3.55vw, 3.3rem); max-width: 24ch; margin-bottom: 16px; }
.fixing-head .lead, .ledger-head .lead, .pricing-head .lead { font-size: clamp(1rem, 1.25vw, 1.1rem); }
.fixing-head > .small-note { margin-bottom: 0; max-width: 84ch; }

.pricing-featured { border-color: rgba(131,110,249,.45); background: radial-gradient(420px 240px at 50% 0%, rgba(131,110,249,.16), transparent 72%), linear-gradient(180deg, rgba(19,22,33,.95), rgba(11,14,20,.97)); box-shadow: var(--shadow-panel), 0 24px 70px -38px rgba(131,110,249,.6); }
.pricing-featured .pricing-price { color: var(--lime-bright); }
.pricing-badge-row { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
.pricing-top-tag { font-size: .66rem; letter-spacing: .1em; color: var(--muted); }
.pricing-faq-list { margin: 0; list-style: none; padding-left: 0; }
.locked-grid { list-style: none; padding-left: 0; }
.pricing-faq-list li { margin: 0; padding: 14px 0; border-top: 1px solid var(--line); line-height: 1.7; color: var(--text-soft); }
.pricing-faq-list li:first-child { border-top: 0; padding-top: 2px; }
.pricing-faq-list li:last-child { padding-bottom: 2px; }
.pricing-faq-list code { overflow-wrap: anywhere; word-break: break-word; }

.fixing-stats { grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 16px; }
.fixing-stats .mini-stat { padding: 20px 22px; border-radius: var(--r-md); justify-content: flex-start; min-height: 124px; }
.fixing-stats .mini-stat strong { font-size: 2.2rem; }
.fixing-stats .mini-stat.stat-time strong { font-size: 1.02rem; line-height: 1.4; letter-spacing: -.02em; color: var(--lime-bright); margin-top: 4px; }
.fixing-spark-panel { display: grid; gap: 14px; padding: clamp(18px, 2.4vw, 26px); }
.fixing-spark-panel .sparkline-svg { margin-top: 0; }
.fixing-spark-panel .small-note { margin: 0; line-height: 1.6; }

.accuracy-stats { grid-template-columns: repeat(5, minmax(0, 1fr)); }
.accuracy-stats .mini-stat strong { font-size: 1.75rem; }

.data-table .hash { display: inline-block; padding: 4px 9px; border-radius: 7px; background: rgba(131,110,249,.10); border: 1px solid rgba(131,110,249,.28); color: #DCD3FF; font-size: .78rem; line-height: 1.3; }
.tx-chip { display: inline-block; max-width: 230px; padding: 5px 10px; border-radius: 8px; background: rgba(163,230,53,.06); border: 1px solid rgba(163,230,53,.18); color: #D9F99D; font-size: .75rem; line-height: 1.4; overflow-wrap: anywhere; word-break: break-all; }
.amount-cell { font-weight: 700; color: var(--text); }

/* Footer */
.mobile-verdict { display: none; }
.site-footer { border-top: 1px solid var(--line); padding-block: 52px 36px; background: linear-gradient(180deg, rgba(8,10,14,.6), #030405); position: relative; }
.footer-inner { display: grid; grid-template-columns: minmax(0, 1.2fr) minmax(0, 1fr); gap: 32px; align-items: start; }
.footer-brand { display: flex; align-items: flex-start; gap: 16px; max-width: 580px; }
.footer-brand strong { font-size: 1.1rem; letter-spacing: -.02em; }
.footer-brand p { margin: 6px 0 0; font-size: .88rem; line-height: 1.65; }
.footer-logo-tile { width: 50px; height: 50px; background: #fff; border-radius: 13px; padding: 6px; flex-shrink: 0; display: grid; place-items: center; box-shadow: 0 0 0 1px rgba(255,255,255,.12); }
.footer-logo-tile img { width: 38px; height: 31px; object-fit: contain; }
.footer-links { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 6px 12px; }
.footer-links a { min-height: 44px; display: inline-flex; align-items: center; padding-inline: 6px; color: var(--muted); font-size: .86rem; transition: color .16s ease; }
.footer-links a:hover { color: var(--lime-bright); }
.footer-bottom { display: flex; justify-content: space-between; flex-wrap: wrap; gap: 12px; margin-top: 32px; padding-top: 20px; border-top: 1px solid var(--line); font-size: .76rem; color: var(--dim); }

/* Motion */
.reveal-init { opacity: 1; transform: none; }
.reveal-in { opacity: 1; transform: translateY(0); transition: opacity .68s cubic-bezier(.22,.8,.3,1), transform .68s cubic-bezier(.22,.8,.3,1); }
@media (prefers-reduced-motion: no-preference) {
  .ticker-track { animation: ticker-scroll 52s linear infinite; }
  .ticker-tape:hover .ticker-track, .ticker-tape:focus-within .ticker-track, .live-board.is-offscreen .ticker-track { animation-play-state: paused; }
  .live-dot, .pulse-dot { animation: live-dot-pulse 2.2s ease-in-out infinite; }
  .live-board.is-offscreen .live-dot { animation-play-state: paused; }
  .hero-stage.tick-flash { box-shadow: 0 0 0 1px var(--lime-line), 0 0 70px -10px rgba(163,230,53,.32); }
}
@keyframes ticker-scroll { from { transform: translate3d(0,0,0); } to { transform: translate3d(-50%,0,0); } }
@keyframes live-dot-pulse { 0%, 100% { opacity: 1; } 50% { opacity: .45; } }
@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after { animation: none !important; transition: none !important; scroll-behavior: auto !important; }
  .reveal-init { opacity: 1 !important; transform: none !important; }
  .ticker-tape { overflow-x: auto; }
  .ticker-track { animation: none !important; transform: none !important; }
}

/* Responsive */
@media (max-width: 1180px) and (min-width: 861px) {
  .nav-links a { padding: 0 8px; font-size: .82rem; }
  .nav-inner { gap: 8px; padding-left: 12px; }
}
@media (max-width: 980px) {
  .hero { grid-template-columns: minmax(0, 1fr); }
  .hero-copy { padding-bottom: 8px; }
  .hero-stage { min-height: 430px; }
  .hero-zone > .verdict-card { width: 100%; margin-top: -36px; }
  .form-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .steps-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .pricing-grid, .perk-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .pricing-grid > .pricing-card:last-child:nth-child(odd) { grid-column: 1 / -1; }
  .split-feature, .paid-panel, .why-monad-card { grid-template-columns: minmax(0, 1fr); }
  .proof-strip { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .proof-item:nth-child(2) { border-right: 0; }
  .proof-item:nth-child(-n+2) { border-bottom: 1px solid var(--line); }
  .status-chip-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .live-counters { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .live-grid { grid-template-columns: minmax(0, 1fr); }
  .footer-inner { grid-template-columns: minmax(0, 1fr); }
  .footer-links { justify-content: flex-start; }
}
@media (max-width: 860px) {
  .site-header { top: 8px; }
  .nav-inner { flex-wrap: wrap; border-radius: 22px; padding: 8px 10px 6px; gap: 4px 8px; }
  .brand { margin-right: auto; }
  .nav-actions { margin-left: 0; gap: 4px; }
  .nav-links { order: 3; flex: 1 0 100%; width: 100%; display: flex; flex-wrap: nowrap; gap: 4px; overflow-x: auto; padding: 6px 6px 2px 0; border-top: 1px solid var(--line); scrollbar-width: none; -webkit-overflow-scrolling: touch; -webkit-mask-image: linear-gradient(90deg, #000 88%, transparent 100%); mask-image: linear-gradient(90deg, #000 88%, transparent 100%); }
  .nav-links::-webkit-scrollbar { display: none; }
  .nav-links a { flex: 0 0 auto; min-height: 44px; padding: 0 13px; font-size: .85rem; border-radius: var(--r-pill); background: rgba(255,255,255,.03); border-color: rgba(255,255,255,.06); }
  .nav-links a[aria-current="page"] { background: var(--lime-soft); border-color: var(--lime-line); color: var(--lime-bright); }
  .docs-layout { grid-template-columns: minmax(0, 1fr); gap: 24px; }
  .docs-sidebar { position: static; max-height: none; overflow: visible; min-width: 0; }
  .docs-nav { display: flex; flex-wrap: nowrap; gap: 8px; max-width: 100%; overflow-x: auto; padding: 8px; scrollbar-width: none; border-radius: var(--r-pill); -webkit-mask-image: linear-gradient(90deg, #000 90%, transparent 100%); mask-image: linear-gradient(90deg, #000 90%, transparent 100%); }
  .docs-nav::-webkit-scrollbar { display: none; }
  .docs-nav-group, .docs-side-note { display: none; }
  .docs-nav a { flex: 0 0 auto; display: inline-flex; align-items: center; min-height: 44px; border: 1px solid var(--line); border-radius: var(--r-pill); padding: 8px 14px; font-size: .86rem; white-space: nowrap; background: rgba(255,255,255,.03); }
  .docs-nav a.active { border-color: var(--lime-line); background: var(--lime-soft); color: var(--lime-bright); }
  .docs-main section { scroll-margin-top: 156px; }
}
@media (max-width: 760px) {
  :root { --panel-pad: 18px; }
  .container { width: calc(100% - 28px); }
  .main-stack { padding-block: 16px 68px; gap: 48px; scroll-margin-top: 152px; }
  body.landing-page { padding-bottom: calc(96px + env(safe-area-inset-bottom, 0px)); }
  h1, .page-head h1 { font-size: clamp(2.05rem, 9vw, 2.55rem); line-height: 1.06; letter-spacing: -.045em; max-width: 17ch; }
  h2 { font-size: 1.48rem; line-height: 1.16; }
  .lead { font-size: 1rem; line-height: 1.62; }
  .page-head { padding-top: 8px; }
  .nav-cta { min-height: 44px; padding-inline: 14px; font-size: .84rem; }
  .nav-login { padding-inline: 10px; font-size: .84rem; }
  .hero { padding-top: 12px; gap: 22px; }
  .hero-copy { padding-bottom: 4px; }
  .hero h1 { font-size: clamp(1.65rem, 7.4vw, 2.2rem); line-height: 1.06; letter-spacing: -.05em; max-width: 100%; margin-bottom: 18px; }
  .eyebrow-row { margin-bottom: 16px; gap: 8px; }
  .eyebrow { font-size: .63rem; letter-spacing: .1em; }
  .monad-badge { font-size: .7rem; }
  .hero-wedge { font-size: 1rem; line-height: 1.6; margin-bottom: 14px; }
  .hero-link-row { margin: -2px 0 18px; gap: 2px 14px; }
  .hero .cta-row { margin-bottom: 24px; gap: 10px; }
  .hero-stats { gap: 14px 0; padding-top: 16px; }
  .hero-stat { padding: 0 14px; }
  .hero-stat strong { font-size: 1.08rem; }
  .hero-stat span { font-size: .68rem; }
  .hero-microcopy { font-size: .8rem; padding-top: 16px; }
  .hero-stage { min-height: 350px; border-radius: 20px; }
  .stage-hud { top: 12px; left: 14px; right: 14px; font-size: .58rem; }
  .stage-foot { display: none; }
  .hero-chip { font-size: .65rem; padding: 6px 10px; }
  .hero-chip-a { top: 44px; left: 12px; }
  .hero-chip-b { top: 44px; right: 12px; }
  .hero-chip-c { bottom: 14px; right: 12px; }
  .hero-zone > .verdict-card { width: 100%; margin-top: 0; }
  .verdict-card { border-radius: var(--r-md); }
  .verdict-top h2 { font-size: 1.35rem; }
  .verdict-metrics { grid-template-columns: minmax(0, 1fr); gap: 0; }
  .verdict-card .metric, .verdict-card .metric:first-child { border-right: 0; border-bottom: 1px solid var(--line); padding: 16px 0; }
  .verdict-card .metric:last-child { border-bottom: 0; }
  .metric { padding: 16px; }
  .metric-value { font-size: 2.05rem; }
  .section-block { gap: 16px; }
  .panel { border-radius: 16px; }
  .table-panel { padding: 0; border: 0; background: transparent; overflow: visible; max-height: none !important; box-shadow: none; }
  .data-table, .data-table tbody, .data-table tr, .data-table td { display: block; width: 100%; max-width: 100%; min-width: 0; }
  .data-table thead { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); clip-path: inset(50%); white-space: nowrap; }
  .data-table tbody { display: grid; grid-template-columns: minmax(0, 1fr); gap: 12px; min-width: 0; }
  .data-table tr { min-width: 0; border: 1px solid var(--line); border-radius: 14px; background: var(--panel-solid); padding: 8px 14px; box-shadow: var(--shadow-panel); }
  .data-table .winner-row { border-color: var(--lime-line); background: rgba(163,230,53,.06); }
  .data-table td { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 6px 12px; text-align: right; padding: 10px 0; border-bottom: 1px solid var(--line); min-width: 0; font-size: .88rem; overflow-wrap: anywhere; word-break: break-word; }
  .data-table .winner-row td:first-child { box-shadow: none; }
  .data-table td:last-child { border-bottom: 0; }
  .data-table td::before { content: attr(data-label); flex: 0 0 34%; max-width: 36%; text-align: left; color: var(--muted); font-family: var(--mono); font-size: .67rem; text-transform: uppercase; letter-spacing: .05em; font-weight: 600; white-space: normal; overflow-wrap: break-word; line-height: 1.35; }
  .data-table td > * { min-width: 0; max-width: 100%; }
  .data-table td code { white-space: normal; overflow-wrap: anywhere; word-break: break-word; }
  .data-table td.reasons-cell { flex-direction: column; align-items: stretch; text-align: left; gap: 10px; }
  .data-table td.reasons-cell::before { flex-basis: auto; max-width: 100%; }
  .provider-cell { align-items: flex-end; max-width: 62%; text-align: right; }
  .price-cell { white-space: normal; }
  .reason-list { justify-content: flex-end; }
  .reasons-cell .reason-list { width: 100%; justify-content: flex-start; }
  .table-link { justify-content: flex-end; }
  .docs-table td:nth-child(2) { min-width: 0; white-space: normal; }
  .docs-table td:nth-child(2) code { white-space: normal; }
  .docs-table td:nth-child(5) { min-width: 0; }
  .verdict-metrics, .metric-strip, .proof-dl, .form-grid, .perk-grid, .curl-grid, .status-chip-grid { grid-template-columns: minmax(0, 1fr); }
  .metric-strip.receipt-stats, .metric-strip.account-counters { grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; }
  .metric-strip.receipt-stats .mini-stat, .metric-strip.account-counters .mini-stat { padding: 14px 10px; gap: 6px; }
  .metric-strip.receipt-stats .mini-stat span, .metric-strip.account-counters .mini-stat span { font-size: .7rem; line-height: 1.35; }
  .metric-strip.receipt-stats .mini-stat strong, .metric-strip.account-counters .mini-stat strong { font-size: 1.55rem; }
  .metric-strip.fixing-stats { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; }
  .metric-strip.fixing-stats .mini-stat { padding: 14px 12px; min-height: 0; gap: 8px; }
  .fixing-stats .mini-stat strong { font-size: 1.6rem; }
  .fixing-stats .mini-stat.stat-time strong { font-size: .86rem; }
  .metric-strip.accuracy-stats { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
  .metric-strip.accuracy-stats > :last-child:nth-child(odd) { grid-column: 1 / -1; }
  .accuracy-stats .mini-stat strong { font-size: 1.45rem; }
  .tx-chip { max-width: 62%; text-align: right; }
  .pricing-page .pricing-featured { order: -1; }
  .chip-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
  .chip-grid .badge { min-height: 44px; font-size: .74rem; padding: 6px 8px; }
  .proof-strip { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .proof-item { border-right: 1px solid var(--line); border-bottom: 1px solid var(--line); padding: 16px; }
  .proof-item:nth-child(2n) { border-right: 0; }
  .proof-item:nth-last-child(-n+2) { border-bottom: 0; }
  .proof-item strong { font-size: 1rem; }
  .steps-grid, .pricing-grid { grid-template-columns: minmax(0, 1fr); }
  .pricing-grid > .pricing-card:last-child:nth-child(odd) { grid-column: auto; }
  .why-point { grid-template-columns: minmax(0, 1fr); gap: 4px; }
  .why-point .why-k { grid-row: auto; }
  .docs-main { gap: 40px; }
  .docs-main section { scroll-margin-top: 152px; }
  .form-actions .btn { width: 100%; }
  .paid-actions .btn { white-space: normal; }
  .error-panel { flex-direction: column; gap: 12px; }
  .footer-links { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); width: 100%; gap: 2px 12px; }
  .footer-links a { min-height: 44px; padding: 0; }
  .footer-bottom { flex-direction: column; }
  .live-board-head { align-items: flex-start; }
  .live-meta { font-size: .74rem; gap: 4px 10px; }
  .live-counters { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
  .live-counter { padding: 12px; }
  .live-counter strong { font-size: 1.45rem; }
  .live-counter span { font-size: .74rem; line-height: 1.35; }
  .live-subpanel { padding: 14px; }
  .ticker-item { font-size: .8rem; gap: 8px; padding: 7px 11px; }
  .activity-row { gap: 6px 8px; }
  .activity-row time { flex-basis: 100%; font-size: .72rem !important; }
  .revoke-form .btn, .revoke-form .confirm-check { width: 100%; }
  .gpu-strip { padding: 14px; border-radius: 16px; }
  .gpu-chip-grid { grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 8px; }
  .gpu-chip { align-items: center; padding: 8px 4px; min-height: 54px; text-align: center; }
  .gpu-chip-name { font-size: .72rem; }
  .gpu-chip-sub { font-size: .58rem; }
  .console-head h1 { font-size: clamp(1.85rem, 8.6vw, 2.35rem); max-width: 100%; }
  .preview-panel .metric { padding: 16px; }
  .preview-panel .metric-value { font-size: 2.05rem; }
  .auth-assurance { gap: 7px; }
  .auth-assurance div { padding: 10px 9px; }
  .auth-assurance strong { font-size: .8rem; }
  .auth-assurance span { font-size: .65rem; }
  .dash-head-side { width: 100%; justify-content: space-between; }
  .dash-quick-links { flex: 1 1 auto; justify-content: flex-end; }
  .dash-quick-links .btn { min-height: 44px; padding-inline: 14px; font-size: .85rem; }
  .account-counters .mini-stat { padding: 14px 10px; }
  .account-counters .mini-stat small { display: none; }
  .inline-action-form .btn { width: auto; min-width: 96px; }
  .locked-grid { grid-template-columns: minmax(0, 1fr); gap: 8px; }
  .data-table td.action-cell { flex-direction: column; align-items: stretch; text-align: left; gap: 8px; }
  .data-table td.action-cell::before { flex: none; max-width: 100%; }
  .action-cell .revoke-form { flex-direction: row; align-items: center; justify-content: space-between; flex-wrap: nowrap; width: 100%; }
  .action-cell .revoke-form .confirm-check { width: auto; }
  .action-cell .revoke-form .btn { width: auto; min-width: 120px; }
  .waitlist-form { flex-direction: column; flex-wrap: nowrap; align-items: stretch; }
  .waitlist-form .field { flex: 0 0 auto; width: 100%; }
  .accuracy-page .va-variant-panel, .accuracy-page .records-panel, .fixing-page .latest-fixing-panel { max-height: 72vh !important; overflow: auto !important; overscroll-behavior: contain; border: 1px solid var(--line); border-radius: 16px; background: rgba(11, 14, 20, .72); padding: 10px; scrollbar-width: thin; }
  .mobile-verdict {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    position: fixed;
    left: 12px;
    right: 12px;
    bottom: calc(10px + env(safe-area-inset-bottom, 0px));
    z-index: 35;
    background: rgba(12,15,21,.94);
    backdrop-filter: blur(18px);
    -webkit-backdrop-filter: blur(18px);
    border: 1px solid var(--lime-line);
    box-shadow: 0 18px 44px rgba(0,0,0,.65);
    border-radius: 18px;
    padding: 10px 12px 10px 16px;
  }
  html.js .mobile-verdict { opacity: 0; visibility: hidden; pointer-events: none; transform: translateY(14px); transition: opacity .2s ease, transform .2s ease; }
  html.js .mobile-verdict.is-visible { opacity: 1; visibility: visible; pointer-events: auto; transform: none; }
  .mobile-verdict-copy { display: flex; flex-direction: column; line-height: 1.3; min-width: 0; }
  .mobile-verdict-copy > span { font-size: .66rem; color: var(--muted); font-family: var(--mono); }
  .mobile-verdict-copy strong { font-size: .9rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mobile-verdict-copy small { font-size: .72rem; color: var(--text-soft); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
}
@media (max-width: 430px) {
  .btn { padding-inline: 16px; }
  .cta-row .btn { width: 100%; }
  .verdict-actions .btn { width: 100%; }
  .proof-strip { grid-template-columns: minmax(0, 1fr); }
  .proof-item, .proof-item:nth-child(2n) { border-right: 0; border-bottom: 1px solid var(--line); }
  .proof-item:last-child { border-bottom: 0; }
  .hero .cta-row .btn { width: 100%; }
  .brand-name { font-size: 1.08rem; }
}

/* ==================== TIER-1 (THE HOUSE) LAYER ==================== */
body {
  background-color: #070a0f;
  background-image:
    radial-gradient(1000px 520px at 50% -120px, rgba(34, 211, 238, .14), transparent 66%),
    radial-gradient(700px 420px at 85% 240px, rgba(52, 211, 153, .05), transparent 64%);
  color: var(--cream-50);
  font-family: var(--sans);
}
body::before {
  background-image:
    radial-gradient(rgba(148, 163, 184, .09) 1px, transparent 1px),
    none;
  background-size: 28px 28px;
}
h1, h2, h3, .brand-name, .hero-proof-value, .metric-value {
  font-family: var(--disp);
}
p a, li a, dd a {
  color: var(--ember-400);
  text-decoration-color: rgba(34, 211, 238, .45);
}
.sr-only {
  position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px;
  overflow: hidden; clip: rect(0,0,0,0); white-space: nowrap; border: 0;
}
.brand-dot { color: var(--ember-500); }
.ember-val { color: var(--ember-400) !important; }
.sage-val { color: var(--sage-500) !important; }
.eyebrow-ember { display: block; color: var(--ember-400); }
.badge-sage { color: var(--sage-500); border-color: var(--sage-line); background: var(--sage-soft); }
.text-link-inline {
  color: var(--cream-50); font-weight: 600; text-decoration: underline;
  text-decoration-color: rgba(34,211,238,.48); text-underline-offset: 3px;
}
.text-link-inline:hover { color: var(--ember-300); }

/* Primary button warm ember gradient + dark espresso ink */
.btn-primary {
  background: linear-gradient(180deg, var(--ember-500) 0%, var(--ember-600) 100%);
  color: #04131a;
  box-shadow: 0 8px 28px rgba(34, 211, 238, .28);
}
.btn-primary:hover {
  background: linear-gradient(180deg, #67e8f9 0%, #22d3ee 100%);
  color: #04131a;
  box-shadow: 0 12px 32px rgba(34, 211, 238, .38);
}
.btn-secondary {
  background: rgba(17, 24, 36, .92);
  border-color: var(--line-strong);
  color: var(--cream-50);
}
.btn-secondary:hover {
  border-color: var(--ember-500);
  background: rgba(34, 211, 238, .11);
  color: var(--ember-300);
}
.btn-ghost {
  background: transparent;
  border-color: var(--line);
  color: var(--cream-300);
}
.btn-ghost:hover {
  border-color: var(--line-strong);
  background: rgba(148, 163, 184, .09);
  color: var(--cream-50);
}
.skip-link { background: var(--ember-500); color: #04131a; }
:focus-visible { outline-color: var(--ember-500); }
::selection { background: rgba(34, 211, 238, .35); color: #fff; }

/* Full-width sticky glass header (The House) */
.site-header {
  position: sticky; top: 0; z-index: 50; width: 100%;
  background: rgba(7, 10, 15, .96);
  backdrop-filter: blur(16px);
  -webkit-backdrop-filter: blur(16px);
  border-bottom: 1px solid var(--line);
  pointer-events: auto;
}
.nav-inner {
  max-width: 1280px; width: 100%; margin: 0 auto;
  min-height: 68px; padding: 10px 24px;
  border: 0; border-radius: 0; background: transparent; box-shadow: none;
  backdrop-filter: none; -webkit-backdrop-filter: none;
  display: flex; align-items: center; justify-content: space-between; gap: 16px;
}
.logo-tile {
  width: 34px; height: 34px; border-radius: 9px;
  background: #f4f7fb; border: 1px solid rgba(34, 211, 238, .42);
  box-shadow: 0 0 18px rgba(34, 211, 238, .22);
}
.logo-tile img { width: 24px; height: 20px; }
.brand-name { font-size: 1.2rem; font-weight: 700; letter-spacing: -.03em; color: var(--cream-50); }
.nav-links { display: flex; align-items: center; gap: 4px 16px; }
.nav-links a {
  min-height: 40px; padding: 0 4px; border-radius: 0; border: 0; background: transparent;
  color: var(--cream-500); font-size: .85rem; font-weight: 500;
}
.nav-links a:hover, .nav-links a[aria-current="page"] {
  color: var(--cream-50); background: transparent; border-color: transparent;
}
.nav-links a[aria-current="page"] {
  color: var(--ember-400);
}
.nav-link-secondary { display: none !important; }

/* Docs mega-dropdown */
.nav-mega-wrap { position: relative; display: inline-flex; align-items: center; }
.nav-mega-trigger {
  display: inline-flex; align-items: center; gap: 5px; min-height: 40px; padding: 0 4px;
  border: 0; background: transparent; color: var(--cream-500); font: 500 .85rem var(--sans);
  cursor: pointer; white-space: nowrap; transition: color .15s ease;
}
.nav-mega-trigger:hover, .nav-mega-trigger.active, .nav-mega-wrap.open .nav-mega-trigger { color: var(--cream-50); }
.nav-mega-trigger svg { transition: transform .15s ease; }
.nav-mega-wrap.open .nav-mega-trigger svg { transform: rotate(180deg); }
.nav-mega-panel {
  display: none; position: absolute; top: calc(100% + 12px); left: 50%; transform: translateX(-50%);
  width: min(560px, calc(100vw - 32px)); grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 14px; padding: 16px; border-radius: 16px;
  border: 1px solid rgba(148, 163, 184, .24);
  background: #0c121c;
  backdrop-filter: blur(18px); -webkit-backdrop-filter: blur(18px);
  box-shadow: 0 24px 60px rgba(0, 0, 0, .82); z-index: 65;
}
.nav-mega-panel::before { content: ""; position: absolute; top: -14px; left: 0; right: 0; height: 14px; }
.nav-mega-wrap.open .nav-mega-panel { display: grid; }
.nav-mega-col { display: flex; flex-direction: column; gap: 4px; }
.nav-mega-label {
  font-family: var(--mono); font-size: .64rem; letter-spacing: .09em;
  text-transform: uppercase; color: var(--ember-400); padding: 2px 10px 6px;
}
.nav-mega-panel a {
  display: flex; flex-direction: column; align-items: flex-start; gap: 2px;
  padding: 9px 10px; border-radius: 10px; border: 1px solid transparent;
  white-space: normal; min-height: 0; text-align: left;
  transition: background .15s, border-color .15s;
}
.nav-mega-panel a:hover, .nav-mega-panel a[aria-current="page"] {
  background: rgba(34, 211, 238, .11); border-color: rgba(34, 211, 238, .35);
}
.nav-mega-panel a strong { color: var(--cream-50); font-size: .82rem; font-weight: 600; }
.nav-mega-panel a span { color: var(--cream-500); font-size: .72rem; line-height: 1.38; }

.data-badge {
  display: inline-flex; align-items: center; gap: 7px; padding: 7px 12px;
  border-radius: 999px; border: 1px solid var(--line); background: var(--char-900);
  color: var(--cream-300); font-family: var(--mono); font-size: .68rem; font-weight: 600;
  letter-spacing: .04em; text-transform: uppercase; white-space: nowrap;
  transition: border-color .14s, color .14s, background .14s;
}
.data-badge:hover, .data-badge[aria-current="page"] {
  border-color: var(--ember-500); background: var(--lime-soft); color: var(--cream-50);
}
.live-dot, .pulse-dot {
  background: var(--ember-500);
  box-shadow: 0 0 10px rgba(52, 211, 153, .9);
}
.nav-cta { min-height: 38px; padding: 7px 16px; font-size: .82rem; }
.nav-login { min-height: 38px; padding: 0 10px; font-size: .84rem; color: var(--cream-300); }
.nav-login:hover { color: var(--ember-300); background: transparent; }

/* Centered Editorial Hero (The House) */
.chainlens-hero {
  position: relative; text-align: center;
  padding: 28px 0 10px; overflow: hidden;
  border-radius: 24px;
}
.hero-three-stage {
  position: absolute; inset: -16px -40px 0 -40px; z-index: 0; pointer-events: none; overflow: hidden;
  min-height: 0; border: 0; border-radius: 0; background: transparent; box-shadow: none;
}
.hero-three-stage::before, .hero-three-stage::after, .hero-three-stage .hero-chip { display: none; }
.hero-three-stage .hero-canvas { position: absolute; inset: 0; opacity: 0; transition: opacity .8s ease; }
.chainlens-hero.is-live .hero-canvas { opacity: 1; }
.hero-radar-fallback { position: absolute; inset: 0; width: 100%; height: 100%; opacity: .9; transition: opacity .6s ease; }
.chainlens-hero.is-live .hero-radar-fallback { opacity: .28; }
.hero-vignette {
  position: absolute; inset: 0; z-index: 1; pointer-events: none;
  background:
    linear-gradient(to bottom, transparent 70%, var(--char-950) 100%),
    radial-gradient(ellipse 56% 68% at 50% 42%, rgba(7, 10, 15, .74) 0%, rgba(7, 10, 15, .28) 68%, transparent 100%);
}
.hero-foreground {
  position: relative; z-index: 2; max-width: 1020px; margin: 0 auto; padding: 0 12px;
}
.hero-live-pill {
  display: inline-flex; align-items: center; gap: 9px; padding: 6px 14px;
  border-radius: 999px; background: rgba(34, 211, 238, .11); border: 1px solid rgba(34, 211, 238, .38);
  color: var(--ember-400); font-family: var(--mono); font-size: .7rem; font-weight: 600;
  letter-spacing: .06em; text-transform: uppercase; margin-bottom: 14px; max-width: 100%;
}
.chainlens-hero h1 {
  font-family: var(--disp); font-size: clamp(2.45rem, 5.1vw, 4.15rem);
  font-weight: 800; letter-spacing: -.04em; line-height: 1.03;
  max-width: 100%; margin: 0 auto 14px; color: var(--cream-50);
}
.hero-static-line { display: block; }
.hero-cycle-wrap { display: grid; place-items: center; width: 100%; overflow: hidden; }
.hero-cycle-word {
  grid-area: 1 / 1; display: inline-block;
  background: linear-gradient(90deg, var(--ember-500) 0%, var(--ember-300) 55%, var(--ember-400) 100%);
  -webkit-background-clip: text; background-clip: text; -webkit-text-fill-color: transparent; color: transparent;
}
.hero-cycle-sizer { visibility: hidden; pointer-events: none; user-select: none; }
.hero-cycle-active { animation: heroWordIn .45s cubic-bezier(.22,1,.36,1); }
@keyframes heroWordIn { from { opacity: 0; transform: translateY(10px); } to { opacity: 1; transform: none; } }
.hero-subtitle {
  max-width: 680px; margin: 0 auto 20px; color: var(--cream-300);
  font-size: 1rem; line-height: 1.55;
}

/* Instant Quick-Quote Pill Bar */
.hero-trace-bar {
  display: flex; align-items: center; gap: 6px; max-width: 560px; margin: 0 auto;
  padding: 6px 6px 6px 18px; border-radius: 999px;
  background: var(--char-900); border: 1px solid var(--line-strong);
  box-shadow: 0 18px 48px -20px rgba(0,0,0,.85);
}
.hero-trace-bar:focus-within { border-color: var(--ember-500); box-shadow: 0 0 0 3px rgba(34,211,238,.18); }
.hero-trace-bar select, .hero-trace-bar input {
  background: transparent; border: 0; outline: 0; color: var(--cream-50);
  font-family: var(--mono); font-size: .88rem; font-weight: 600; min-height: 40px;
}
.hero-trace-bar select { flex: 1 1 auto; min-width: 110px; cursor: pointer; }
.hero-trace-bar select option { background: #0f172a; color: #f4f7fb; }
.hero-trace-bar input { width: 72px; text-align: right; }
.bar-divider { width: 1px; height: 22px; background: var(--line-strong); flex-shrink: 0; }
.bar-unit { font-size: .78rem; color: var(--cream-500); padding-right: 6px; }
.hero-bar-btn { min-height: 42px; padding: 8px 18px; font-size: .84rem; flex-shrink: 0; }

.hero-subactions {
  display: flex; flex-wrap: wrap; align-items: center; justify-content: center;
  gap: 8px 16px; margin-top: 14px; font-size: .78rem; color: var(--cream-500);
}
.hero-subactions a.text-action {
  color: var(--cream-50); font-weight: 600; border-bottom: 1px solid var(--lime-line); padding-bottom: 2px;
}
.hero-subactions a.text-action:hover { color: var(--ember-300); }

/* Above-the-Fold Verified Evidence Proof Card */
.hero-zone > .verdict-card, .hero-proof-card {
  width: 100%; margin: 22px auto 0; position: relative; overflow: hidden;
  padding: 18px 22px; text-align: left; border-radius: 18px;
  border: 1px solid rgba(34, 211, 238, .38);
  background: linear-gradient(180deg, rgba(34, 211, 238, .08) 0%, rgba(10, 15, 24, .96) 52%);
  box-shadow: 0 24px 60px -24px rgba(0, 0, 0, .88);
  display: grid; gap: 14px;
}
.hero-proof-scan {
  position: absolute; top: 0; left: 0; width: 42%; height: 2px; pointer-events: none;
  background: linear-gradient(90deg, transparent 0%, rgba(34,211,238,.9) 50%, rgba(52,211,153,.8) 82%, transparent 100%);
  animation: heroProofScan 4.8s ease-in-out infinite;
}
@keyframes heroProofScan { 0% { transform: translateX(-100%); } 100% { transform: translateX(340%); } }
.hero-proof-head { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px 16px; }
.hero-proof-badge {
  display: inline-flex; align-items: center; gap: 8px;
  font-family: var(--mono); font-size: .68rem; font-weight: 700;
  letter-spacing: .06em; color: var(--ember-300); text-transform: uppercase;
}
.hero-proof-bars { display: inline-flex; align-items: flex-end; gap: 2px; height: 12px; }
.hero-proof-bars i { display: block; width: 2.5px; border-radius: 2px; background: var(--ember-400); animation: barPulse 1.6s ease-in-out infinite; }
.hero-proof-bars i:nth-child(1) { height: 6px; }
.hero-proof-bars i:nth-child(2) { height: 12px; background: var(--sage-500); animation-delay: .25s; }
.hero-proof-bars i:nth-child(3) { height: 8px; animation-delay: .5s; }
@keyframes barPulse { 0%, 100% { transform: scaleY(.65); opacity: .7; } 50% { transform: scaleY(1); opacity: 1; } }
.hero-proof-link {
  font-family: var(--mono); font-size: .74rem; font-weight: 600; color: var(--cream-50);
  border-bottom: 1px solid var(--lime-line); padding-bottom: 1px;
}
.hero-proof-link:hover { color: var(--ember-300); }
.hero-proof-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; }
.hero-proof-cell {
  padding: 13px 15px; border-radius: 12px; border: 1px solid var(--line);
  background: var(--char-950); display: grid; gap: 4px; min-width: 0; align-content: start;
}
.hero-proof-label { font-size: .68rem; text-transform: uppercase; letter-spacing: .06em; color: var(--cream-500); }
.hero-proof-value {
  font-family: var(--disp); font-size: 1.55rem; font-weight: 800;
  letter-spacing: -.025em; color: var(--cream-50); line-height: 1.15;
}
.hero-proof-value small { font-size: .58em; color: var(--cream-500); font-weight: 500; margin-left: 2px; }
.hero-proof-sub { font-family: var(--mono); font-size: .71rem; color: var(--cream-300); line-height: 1.38; }
.hero-proof-footer {
  display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between;
  gap: 10px 18px; padding-top: 10px; border-top: 1px solid var(--line);
}
.hero-proof-disclosure { margin: 0; font-size: .76rem; line-height: 1.48; color: var(--cream-500); max-width: 68ch; }
.hero-proof-disclosure strong { color: var(--cream-300); }
.hero-proof-ctas { display: flex; gap: 8px; flex-wrap: wrap; }

/* Sponsors / Rails strip */
.sponsors-strip {
  display: flex; flex-wrap: wrap; align-items: center; justify-content: center;
  gap: 8px 10px; margin-top: 18px;
}
.sponsors-label {
  font-family: var(--mono); font-size: .66rem; font-weight: 600;
  letter-spacing: .1em; color: var(--cream-700); text-transform: uppercase; margin-right: 4px;
}
.sponsor-badge {
  display: inline-flex; align-items: center; gap: 7px; padding: 6px 12px;
  border-radius: 999px; background: var(--char-900); border: 1px solid var(--line);
  color: var(--cream-300); font-size: .74rem; font-weight: 600;
}
.sp-dot { width: 7px; height: 7px; border-radius: 50%; display: inline-block; }
.sp-dot.ember { background: var(--ember-500); }
.sp-dot.blue { background: var(--blue); }
.sp-dot.sage { background: var(--sage-500); }
.sp-dot.cream { background: var(--cream-300); }

/* Dark Agent & Discovery Card (replaces white neon-lime banner.jpg) */
.discovery-card { display: flex; flex-direction: column; gap: 12px; }
.discovery-card h2 { margin-bottom: 2px; font-size: clamp(1.45rem, 2.3vw, 1.95rem); }
.discovery-list { display: grid; gap: 9px; margin-top: auto; }
.discovery-row {
  display: flex; align-items: center; justify-content: space-between; gap: 12px;
  padding: 13px 16px; border-radius: 12px; background: var(--char-950);
  border: 1px solid var(--line); transition: border-color .16s ease, transform .16s ease;
}
.discovery-row:hover { border-color: var(--ember-500); transform: translateX(3px); }
.discovery-row > div { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.discovery-row strong { font-size: .92rem; color: var(--cream-50); }
.discovery-row span.mono { font-size: .74rem; color: var(--cream-500); }

/* Harmonize warm obsidian across ALL tables, boards, cards, and secondary pages */
.panel { background: var(--panel); border-color: var(--line); }
.live-board { background: var(--char-900); border-color: var(--line-strong); }
.live-subpanel { background: var(--char-950); }
.ticker-tape { background: var(--bg-deep); }
.ticker-tape::before { background: linear-gradient(90deg, var(--bg-deep), transparent); }
.ticker-tape::after { background: linear-gradient(-90deg, var(--bg-deep), transparent); }
.data-table th { background: var(--char-850); color: var(--cream-500); }
.data-table .winner-row { background: linear-gradient(90deg, rgba(34,211,238,.12), rgba(34,211,238,.02)); }
.data-table .winner-row td:first-child { box-shadow: 3px 0 0 var(--ember-500) inset; }
.data-table .hash { background: rgba(139,92,246,.12); border-color: rgba(167,139,250,.32); color: #e6ddf8; }
.price-cell { color: var(--ember-400); }
.evidence-price { color: var(--ember-400); }
.mini-badge { color: var(--sage-500); background: var(--sage-soft); border-color: var(--sage-line); }
.delta-up { color: var(--ember-400); border-color: var(--lime-line); background: var(--lime-soft); }
.delta-down { color: var(--sage-500); border-color: var(--sage-line); background: var(--sage-soft); }
.freshness-fresh { color: var(--sage-500); border-color: var(--sage-line); background: var(--sage-soft); }
.status-positive { color: var(--sage-500); border-color: var(--sage-line); background: var(--sage-soft); }
.tx-chip { background: var(--sage-soft); border-color: var(--sage-line); color: #a7f3d0; }
.sparkline-svg { background: linear-gradient(180deg, rgba(34,211,238,.06), rgba(7,10,15,.94)); }
.sparkline-svg polyline { filter: drop-shadow(0 0 8px rgba(34,211,238,.4)); }
.why-monad-card {
  border-color: var(--lime-line);
  background:
    radial-gradient(600px 320px at 0% 50%, rgba(34,211,238,.10), transparent 65%),
    radial-gradient(560px 360px at 100% 50%, rgba(52,211,153,.07), transparent 70%),
    var(--char-900);
}
.why-point { background: var(--char-950); }
.pricing-featured {
  border-color: rgba(34,211,238,.48);
  background:
    radial-gradient(420px 240px at 50% 0%, rgba(34,211,238,.18), transparent 72%),
    var(--char-900);
  box-shadow: 0 24px 70px -36px rgba(34,211,238,.28), var(--shadow-panel);
}
.console-form, .preview-panel, .gpu-strip, .auth-panel, .docs-nav, .docs-search {
  background: var(--char-900); border-color: var(--line-strong);
}
.preview-panel {
  border-color: rgba(34,211,238,.3);
  background: radial-gradient(620px 260px at 4% 0%, rgba(34,211,238,.10), transparent 68%), var(--char-900);
}
.code-block, .canonical-pre { background: var(--bg-deep); }
.field select, .field input { background: var(--char-950); border-color: var(--line-strong); }
.field select:focus, .field input:focus { border-color: var(--ember-500); box-shadow: 0 0 0 3px rgba(34,211,238,.18); background: var(--bg-deep); }
.site-footer { background: var(--bg-deep); border-top-color: var(--line); }
.footer-logo-tile { background: var(--cream-50); border: 1px solid rgba(34,211,238,.34); }
.dash-avatar { background: linear-gradient(135deg, var(--ember-500), var(--ember-300)); color: #04131a; }
.hero-gpu-leds {
  display: inline-grid; grid-template-columns: repeat(2, 5px); gap: 2.5px;
}
.hero-gpu-leds i {
  display: block; width: 5px; height: 5px; border-radius: 1.5px;
  background: var(--ember-500); box-shadow: 0 0 6px rgba(34,211,238,.7);
  animation: gpuLed 1.8s ease-in-out infinite;
}
.hero-gpu-leds i:nth-child(2) { background: var(--sage-500); box-shadow: 0 0 6px rgba(52,211,153,.7); animation-delay: .35s; }
.hero-gpu-leds i:nth-child(3) { animation-delay: .7s; }
.hero-gpu-leds i:nth-child(4) { background: var(--sage-500); animation-delay: 1.05s; }
@keyframes gpuLed { 0%, 100% { opacity: 1; } 50% { opacity: .38; } }
.live-dot, .pulse-dot { background: var(--sage-500); box-shadow: 0 0 10px rgba(52, 211, 153, .9); }
.pw-toggle {
  display: inline-flex; align-items: center; justify-content: center;
  height: 38px; min-height: 38px; line-height: 1; padding: 0 12px;
  border-radius: 8px; right: 6px;
}

/* Mobile Fixed Bottom Navigation Dock (The House — zero horizontal tab clipping!) */
.mobile-bottom-nav { display: none; }
@media (max-width: 860px) {
  .site-header { top: 0; }
  .nav-inner { padding: 10px 16px; min-height: 60px; flex-wrap: nowrap; }
  .nav-links { display: none !important; }
  .nav-actions { gap: 6px; margin-left: auto; }
  .nav-actions .data-badge { display: inline-flex; padding: 6px 10px; font-size: .64rem; }
  .nav-actions .data-badge .live-dot { display: none; }
  .nav-login { padding: 0 6px; font-size: .8rem; }
  .nav-cta { padding: 7px 12px; font-size: .78rem; }
  .hero-proof-grid { grid-template-columns: minmax(0, 1fr); }
  .hero-trace-bar { flex-wrap: wrap; border-radius: 18px; padding: 10px 12px; }
  .hero-trace-bar select { flex: 1 1 55%; }
  .hero-trace-bar input { width: 64px; }
  .bar-divider { display: none; }
  .hero-bar-btn { width: 100%; justify-content: center; }
  .mobile-verdict { display: none !important; }
  body { padding-bottom: calc(74px + env(safe-area-inset-bottom, 0px)); }
  .mobile-bottom-nav {
    display: grid; grid-template-columns: repeat(5, 1fr);
    position: fixed; left: 0; right: 0; bottom: 0; z-index: 60;
    padding: 8px 6px calc(8px + env(safe-area-inset-bottom, 0px));
    background: rgba(7, 10, 15, .96); backdrop-filter: blur(16px); -webkit-backdrop-filter: blur(16px);
    border-top: 1px solid var(--line-strong);
  }
  .mobile-bottom-item {
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 3px;
    padding: 6px 2px; border-radius: 10px; color: var(--cream-500);
    font-size: .68rem; font-weight: 600; text-decoration: none;
  }
  .mobile-bottom-item.active, .mobile-bottom-item:hover {
    color: var(--ember-400); background: rgba(34, 211, 238, .11);
  }
  .chainlens-hero { padding-top: 16px; }
  .chainlens-hero h1 { font-size: clamp(2rem, 8.6vw, 2.75rem); }
}
"#;

const JS: &str = r#"
document.documentElement.classList.add('js');
(function () {
  document.querySelectorAll('.copy-btn').forEach(function (btn) {
    btn.addEventListener('click', function () {
      var block = btn.closest('.code-block');
      var pre = block && block.querySelector('pre');
      if (!pre) return;
      var text = pre.innerText;
      var done = function () {
        var previous = btn.textContent;
        btn.textContent = 'Copied';
        setTimeout(function () { btn.textContent = previous || 'Copy'; }, 1400);
      };
      if (navigator.clipboard && window.isSecureContext) {
        navigator.clipboard.writeText(text).then(done).catch(function () {});
      } else {
        var area = document.createElement('textarea');
        area.value = text;
        area.setAttribute('readonly', '');
        area.style.position = 'fixed';
        area.style.opacity = '0';
        document.body.appendChild(area);
        area.select();
        try { document.execCommand('copy'); done(); } catch (_) {}
        document.body.removeChild(area);
      }
    });
  });

  document.querySelectorAll('[data-pw-toggle]').forEach(function (btn) {
    btn.addEventListener('click', function () {
      var input = btn.parentElement ? btn.parentElement.querySelector('input[name="password"]') : null;
      if (!input) return;
      var show = input.type === 'password';
      input.type = show ? 'text' : 'password';
      btn.textContent = show ? 'Hide' : 'Show';
      btn.setAttribute('aria-pressed', show ? 'true' : 'false');
      btn.setAttribute('aria-label', show ? 'Hide password' : 'Show password');
    });
  });

  document.querySelectorAll('form[data-preview-form]').forEach(function (form) {
    var target = document.getElementById('preview-result');
    var submit = form.querySelector('button[type="submit"]');
    var hoursInput = form.querySelector('input[name="hours"]');
    var hoursError = document.getElementById('hours-error');
    var statusEl = document.getElementById('preview-status');
    var gpuSelect = form.querySelector('[data-gpu-select]');

    function setStatus(message, isError) {
      if (!statusEl) return;
      statusEl.textContent = message || '';
      statusEl.classList.toggle('is-error', !!isError);
    }

    function setHoursError(message) {
      if (!hoursInput || !hoursError) return;
      if (message) {
        hoursError.textContent = message;
        hoursError.hidden = false;
        hoursInput.setAttribute('aria-invalid', 'true');
      } else {
        hoursError.textContent = '';
        hoursError.hidden = true;
        hoursInput.removeAttribute('aria-invalid');
      }
    }

    function validateHours() {
      if (!hoursInput) return true;
      var raw = hoursInput.value;
      var msg = '';
      if (!raw) {
        msg = 'Hours are required. Enter an integer between 1 and 8760 (inclusive).';
      } else if (!/^\d+$/.test(raw)) {
        msg = 'Hours must be a whole number between 1 and 8760 (inclusive).';
      } else {
        var n = Number(raw);
        if (!Number.isFinite(n) || n < 1 || n > 8760) {
          msg = 'Hours must be an integer between 1 and 8760 (inclusive); you entered ' + raw + '.';
        }
      }
      setHoursError(msg);
      return !msg;
    }

    var gpuChips = Array.prototype.slice.call(document.querySelectorAll('.gpu-chip-grid a.gpu-chip'));
    function syncChipHours() {
      if (!hoursInput || !gpuChips.length) return;
      var h = hoursInput.value;
      gpuChips.forEach(function (chip) {
        try {
          var u = new URL(chip.getAttribute('href'), window.location.origin);
          if (h && /^\d+$/.test(h)) { u.searchParams.set('hours', h); } else { u.searchParams.delete('hours'); }
          chip.setAttribute('href', u.pathname + u.search);
        } catch (_) {}
      });
    }

    if (hoursInput) {
      hoursInput.addEventListener('input', function () {
        if (hoursInput.getAttribute('aria-invalid') === 'true') validateHours();
        syncChipHours();
      });
      hoursInput.addEventListener('blur', function () {
        if (hoursInput.value !== '') validateHours();
      });
    }

    if (gpuSelect) {
      gpuSelect.addEventListener('change', function () {
        var params = new URLSearchParams(new FormData(form));
        params.set('gpu', gpuSelect.value);
        params.delete('variant');
        params.delete('action');
        window.location.assign((form.getAttribute('action') || '/console') + '?' + params.toString());
      });
    }

    form.addEventListener('submit', function (event) {
      event.preventDefault();
      if (!validateHours()) {
        setStatus('Preview not run: fix the Hours field (integer 1 to 8760 inclusive).', true);
        if (hoursInput) hoursInput.focus();
        return;
      }
      if (!target) { form.submit(); return; }
      var prevKeyEl = target.querySelector('[data-verdict-key]');
      var prevKey = prevKeyEl ? prevKeyEl.getAttribute('data-verdict-key') : null;
      var params = new URLSearchParams(new FormData(form));
      var query = params.toString();
      var actionPath = form.getAttribute('action') || '/console';
      var gpuVal = params.get('gpu') || 'H100';
      var variantVal = params.get('variant') || '';
      var hoursVal = params.get('hours') || '';

      target.setAttribute('aria-busy', 'true');
      target.classList.add('is-updating');
      if (submit) {
        submit.disabled = true;
        submit.setAttribute('aria-disabled', 'true');
        submit.classList.add('is-loading');
        submit.textContent = 'Running preview…';
      }
      setStatus('Running preview for ' + gpuVal + (variantVal ? ' ' + variantVal : '') + ' · ' + hoursVal + 'h…', false);

      fetch('/partials/preview?' + query, {
        headers: { 'Accept': 'text/html', 'X-Requested-With': 'fetch' },
        credentials: 'same-origin'
      }).then(function (res) {
        return res.text().then(function (html) { return { status: res.status, ok: res.ok, html: html }; });
      }).then(function (result) {
        target.innerHTML = result.html;
        if (window.history && history.replaceState) {
          history.replaceState(null, '', actionPath + '?' + query);
        }
        syncChipHours();
        if (result.status === 400) {
          setStatus('Preview parameters were rejected (HTTP 400) — see the error details below.', true);
        } else if (!result.ok) {
          setStatus('Preview request failed (HTTP ' + result.status + ') — please retry.', true);
        } else {
          var nextKeyEl = target.querySelector('[data-verdict-key]');
          var nextKey = nextKeyEl ? nextKeyEl.getAttribute('data-verdict-key') : null;
          if (prevKey && prevKey === nextKey) {
            setStatus('Preview refreshed — verdict is unchanged for ' + gpuVal + ' ' + variantVal + ' (' + hoursVal + 'h). The result below is up to date.', false);
          } else {
            setStatus('Preview updated for ' + gpuVal + ' ' + variantVal + ' (' + hoursVal + 'h) — fresh result shown below.', false);
          }
        }
      }).catch(function () {
        setStatus('Connection interrupted while refreshing — reloading the preview page…', true);
        window.location.assign(actionPath + '?' + query);
      }).finally(function () {
        target.setAttribute('aria-busy', 'false');
        target.classList.remove('is-updating');
        if (submit) {
          submit.disabled = false;
          submit.removeAttribute('aria-disabled');
          submit.classList.remove('is-loading');
          submit.textContent = submit.getAttribute('data-label-default') || 'Run free preview';
        }
      });
    });
  });

  (function initMegaMenu() {
    var wrap = document.querySelector('[data-mega-wrap]');
    if (!wrap) return;
    var btn = wrap.querySelector('[data-mega-trigger]');
    if (!btn) return;
    var pinned = false;
    function setOpen(open) {
      wrap.classList.toggle('open', open);
      btn.setAttribute('aria-expanded', open ? 'true' : 'false');
    }
    btn.addEventListener('click', function (e) {
      e.stopPropagation();
      pinned = !pinned;
      setOpen(pinned);
    });
    wrap.addEventListener('mouseenter', function () { setOpen(true); });
    wrap.addEventListener('mouseleave', function () {
      if (!pinned && !wrap.contains(document.activeElement)) setOpen(false);
    });
    wrap.addEventListener('focusout', function (e) {
      if (!pinned && (!e.relatedTarget || !wrap.contains(e.relatedTarget))) setOpen(false);
    });
    document.addEventListener('pointerdown', function (e) {
      if (!wrap.contains(e.target)) { pinned = false; setOpen(false); }
    });
    window.addEventListener('keydown', function (e) {
      if (e.key === 'Escape' && wrap.classList.contains('open')) {
        pinned = false; setOpen(false); btn.focus();
      }
    });
  })();

  (function initHeroCycle() {
    var wrap = document.querySelector('[data-hero-cycle]');
    if (!wrap) return;
    var items = Array.prototype.slice.call(wrap.querySelectorAll('[data-cycle-item]'));
    if (items.length < 2) return;
    if (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    var idx = 0;
    window.setInterval(function () {
      items[idx].hidden = true;
      items[idx].classList.remove('hero-cycle-active');
      idx = (idx + 1) % items.length;
      items[idx].hidden = false;
      void items[idx].offsetWidth;
      items[idx].classList.add('hero-cycle-active');
    }, 2800);
  })();

  (function initDocsSearch() {
    var q = document.getElementById('docs-search');
    if (!q) return;
    var clearBtn = document.getElementById('docs-search-clear');
    var kbd = q.parentElement ? q.parentElement.querySelector('kbd') : null;
    var links = Array.prototype.slice.call(document.querySelectorAll('.docs-nav a'));
    var groups = Array.prototype.slice.call(document.querySelectorAll('.docs-nav-group'));
    var secs = Array.prototype.slice.call(document.querySelectorAll('.docs-main section[id]'));
    var none = document.getElementById('docs-no-results');
    var nav = document.querySelector('.docs-nav');
    var sectionLinks = {};
    links.forEach(function (a) {
      var href = a.getAttribute('href') || '';
      if (href.charAt(0) === '#') sectionLinks[href.slice(1)] = a;
    });

    function apply() {
      var v = q.value.trim().toLowerCase();
      var hasQuery = q.value.length > 0;
      if (clearBtn) clearBtn.hidden = !hasQuery;
      if (kbd) kbd.hidden = hasQuery;
      var matched = 0;
      var secHit = {};
      secs.forEach(function (sec) {
        var link = sectionLinks[sec.id];
        var kw = link ? link.textContent + ' ' + (link.getAttribute('data-search') || '') : '';
        var hay = (sec.textContent + ' ' + kw).toLowerCase();
        var hit = !v || hay.indexOf(v) !== -1;
        sec.hidden = !hit;
        if (hit && v) {
          sec.style.transitionDelay = '0ms';
          sec.classList.remove('reveal-init');
          sec.classList.add('reveal-in');
        }
        secHit[sec.id] = hit;
        if (hit) matched++;
      });
      var visibleLinks = 0;
      links.forEach(function (a) {
        var href = a.getAttribute('href') || '';
        var hit;
        if (href.charAt(0) === '#') {
          hit = !!secHit[href.slice(1)];
        } else {
          hit = !v || (a.textContent + ' ' + (a.getAttribute('data-search') || '')).toLowerCase().indexOf(v) !== -1;
        }
        a.hidden = !hit;
        if (hit) visibleLinks++;
      });
      groups.forEach(function (g) {
        var n = g.nextElementSibling, show = false;
        while (n && !n.classList.contains('docs-nav-group')) {
          if (n.tagName === 'A' && !n.hidden) show = true;
          n = n.nextElementSibling;
        }
        g.hidden = !show;
      });
      if (none) none.hidden = !v || matched > 0;
      if (nav) nav.hidden = visibleLinks === 0;
    }

    q.addEventListener('input', apply);
    if (clearBtn) clearBtn.addEventListener('click', function () {
      q.value = '';
      apply();
      q.focus();
    });
    document.addEventListener('keydown', function (e) {
      var active = document.activeElement;
      var tag = active && active.tagName ? active.tagName : '';
      if (e.key === '/' && active !== q && !/INPUT|TEXTAREA|SELECT/.test(tag) && !(active && active.isContentEditable)) {
        e.preventDefault();
        q.focus();
      }
      if (e.key === 'Escape' && active === q) {
        q.value = '';
        apply();
        q.blur();
      }
    });
    apply();

    if ('IntersectionObserver' in window) {
      var io = new IntersectionObserver(function (es) {
        es.forEach(function (en) {
          if (en.isIntersecting) {
            links.forEach(function (a) {
              a.classList.toggle('active', a.getAttribute('href') === '#' + en.target.id);
            });
          }
        });
      }, { rootMargin: '-20% 0px -70% 0px' });
      secs.forEach(function (sec) { io.observe(sec); });
    }
  })();

  (function initMobileVerdictBar() {
    var bar = document.querySelector('.mobile-verdict');
    var hero = document.querySelector('.hero');
    if (!bar || !hero) return;
    var ticking = false;
    function overlapsBar(box, barLeft, barRight, barTop) {
      return !!box && box.width > 0 && box.height > 0 &&
        box.bottom > barTop && box.top < window.innerHeight &&
        box.right > barLeft && box.left < barRight;
    }
    function sync() {
      ticking = false;
      if (window.innerWidth > 760) {
        bar.classList.remove('is-visible');
        return;
      }
      var header = document.querySelector('.site-header');
      var headerBottom = header ? header.getBoundingClientRect().bottom : 0;
      var heroRect = hero.getBoundingClientRect();
      var pastHero = heroRect.bottom <= headerBottom + 12;
      var barRect = bar.getBoundingClientRect();
      var barHeight = bar.offsetHeight || barRect.height || 74;
      var bottomGap = parseFloat(window.getComputedStyle(bar).bottom) || 12;
      var barTop = window.innerHeight - barHeight - bottomGap;
      var barLeft = barRect.left > 0 ? barRect.left : 12;
      var barRight = barRect.width > 0 ? barRect.right : window.innerWidth - 12;
      var show = pastHero;
      if (show) {
        var controls = document.querySelectorAll('main a, main button, main input:not([type="hidden"]), main select, main summary, footer a, footer button');
        for (var i = 0; i < controls.length; i++) {
          if (bar.contains(controls[i])) continue;
          var st = window.getComputedStyle(controls[i]);
          if (st.display === 'none' || st.visibility === 'hidden') continue;
          if (overlapsBar(controls[i].getBoundingClientRect(), barLeft, barRight, barTop)) {
            show = false;
            break;
          }
        }
      }
      bar.classList.toggle('is-visible', show);
    }
    function schedule() {
      if (!ticking) {
        ticking = true;
        window.requestAnimationFrame(sync);
      }
    }
    window.addEventListener('scroll', schedule, { passive: true });
    window.addEventListener('resize', schedule, { passive: true });
    sync();
  })();

  // Premium scroll reveal: elements start visible without JS; only armed here.
  try {
    var reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (!reduced && 'IntersectionObserver' in window) {
      var revealEls = document.querySelectorAll('.verdict-card, .section-block, .proof-strip, .split-feature, .live-board, .why-monad-card');
      var io = new IntersectionObserver(function (entries) {
        entries.forEach(function (entry) {
          if (entry.isIntersecting) {
            entry.target.classList.add('reveal-in');
            entry.target.classList.remove('reveal-init');
            io.unobserve(entry.target);
          }
        });
      }, { threshold: 0.08, rootMargin: '0px 0px -6% 0px' });
      revealEls.forEach(function (el, i) {
        var rect = el.getBoundingClientRect();
        if (rect.top > window.innerHeight * 0.92) {
          el.style.transitionDelay = ((i % 3) * 60) + 'ms';
          el.classList.add('reveal-init');
          io.observe(el);
        }
      });
    }
  } catch (_) {}


  (function initWatchlistHelper() {
    var gpuSel = document.querySelector('[data-watchlist-gpu]');
    if (!gpuSel || !document.querySelector('.account-dashboard-page')) return;
    var variantInput = document.querySelector('form[action="/dashboard/watchlist"] input[name="variant"]');
    if (!variantInput) return;
    var datalist = document.getElementById('watchlist-variants');
    var hint = document.querySelector('[data-variant-hint]');
    function syncVariants() {
      var opt = gpuSel.options[gpuSel.selectedIndex];
      if (!opt) return;
      var variants = (opt.getAttribute('data-variants') || '').split(',').filter(Boolean);
      var def = opt.getAttribute('data-default') || '';
      if (datalist) {
        datalist.textContent = '';
        variants.forEach(function (v) {
          var o = document.createElement('option');
          o.value = v;
          datalist.appendChild(o);
        });
      }
      if (def) variantInput.value = def;
      if (hint) {
        hint.textContent = variants.length
          ? 'Valid variants for ' + gpuSel.value + ': ' + variants.join(', ') + ' (default ' + def + ')'
          : 'Choose a valid variant for this GPU';
      }
    }
    gpuSel.addEventListener('change', syncVariants);
    syncVariants();
  })();

  (function initWaitlistForms() {
    var forms = Array.prototype.slice.call(document.querySelectorAll('form[data-waitlist-form]'));
    if (!forms.length) return;
    forms.forEach(function (form) {
      form.addEventListener('submit', function (ev) {
        ev.preventDefault();
        var btn = form.querySelector('button[type="submit"]');
        var status = form.querySelector('.waitlist-status');
        var emailInput = form.querySelector('input[name="email"]');
        var email = emailInput ? emailInput.value.trim() : '';
        var label = btn ? (btn.getAttribute('data-label-default') || btn.textContent) : '';
        if (!email) {
          if (status) { status.textContent = 'Enter a valid email address.'; status.className = 'waitlist-status is-error'; }
          return;
        }
        var payload = { email: email, intent: 'price_alert' };
        ['gpu', 'variant', 'provider'].forEach(function (k) {
          var el = form.querySelector('[name="' + k + '"]');
          if (el && el.value.trim()) payload[k] = el.value.trim();
        });
        var editable = Array.prototype.slice.call(form.querySelectorAll('input:not([type="hidden"]), select')).filter(function (el) { return el !== btn; });
        function setEditable(disabled) {
          editable.forEach(function (el) { el.disabled = disabled; });
        }
        function resetOnChange() {
          if (btn && btn.disabled && btn.textContent !== 'Joining…') {
            btn.disabled = false;
            btn.textContent = label;
          }
          if (status) { status.textContent = 'No emails are sent today. Stored append-only with mode 0600; never publicly listed.'; status.className = 'waitlist-status muted small-note'; }
        }
        editable.forEach(function (el) {
          el.addEventListener('input', resetOnChange);
          el.addEventListener('change', resetOnChange);
        });
        setEditable(true);
        if (btn) { btn.disabled = true; btn.textContent = 'Joining…'; }
        if (status) { status.textContent = 'Submitting…'; status.className = 'waitlist-status is-loading'; }
        fetch('/api/waitlist', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(payload)
        }).then(function (r) {
          return r.json().catch(function () { return {}; }).then(function (j) { return { ok: r.ok, status: r.status, body: j }; });
        }).then(function (res) {
          setEditable(false);
          if (res.ok && res.body.ok) {
            if (status) { status.textContent = res.body.message || 'You are on the waitlist.'; status.className = 'waitlist-status is-success'; }
            if (btn) { btn.textContent = res.body.alreadyRegistered ? 'Already on waitlist' : 'Joined waitlist'; btn.disabled = true; }
          } else {
            if (status) { status.textContent = (res.body && res.body.message) || 'Could not join the waitlist. Please try again.'; status.className = 'waitlist-status is-error'; }
            if (btn) { btn.disabled = false; btn.textContent = label; }
          }
        }).catch(function () {
          setEditable(false);
          if (status) { status.textContent = 'Network error. Please try again.'; status.className = 'waitlist-status is-error'; }
          if (btn) { btn.disabled = false; btn.textContent = label; }
        });
      });
    });
  })();

  (function initLiveBoards() {
    var boards = Array.prototype.slice.call(document.querySelectorAll('[data-live-board]'));
    if (!boards.length) return;
    var reducedMotion = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    var inView = true;
    var counted = {};
    var fetching = false;
    var POLL_MS = 15000;

    function isoClock() {
      try { return new Date().toISOString().slice(11, 19) + ' UTC'; } catch (_) { return '--:--:-- UTC'; }
    }
    function syncMotionClass() {
      boards.forEach(function (b) {
        b.classList.toggle('is-offscreen', document.hidden || !inView);
      });
    }
    function tickClocks() {
      if (document.hidden) return;
      var now = Date.now();
      boards.forEach(function (b) {
        var clock = b.querySelector('[data-live-clock]');
        if (clock) clock.textContent = isoClock();
        var ageEl = b.querySelector('[data-live-age]');
        var gen = b.getAttribute('data-generated-at') || '';
        var t = Date.parse(gen);
        if (ageEl && isFinite(t)) {
          var sec = Math.max(0, Math.floor((now - t) / 1000));
          ageEl.textContent = 'updated ' + sec + 's ago';
        }
      });
      syncMotionClass();
    }

    function animateCounter(el, target) {
      if (typeof target !== 'number' || !isFinite(target)) return;
      var key = el.getAttribute('data-counter') || el.textContent;
      var prevText = el.textContent || '0';
      el.textContent = String(target);
      if (prevText !== String(target) && !reducedMotion) {
        el.classList.remove('num-flash');
        void el.offsetWidth;
        el.classList.add('num-flash');
      }
      if (reducedMotion || counted[key]) return;
      counted[key] = true;
      var from = parseInt(prevText, 10);
      if (!isFinite(from)) from = 0;
      var start = performance.now();
      function step(ts) {
        if (document.hidden) { el.textContent = String(target); return; }
        var p = Math.min(1, (ts - start) / 650);
        var eased = 1 - Math.pow(1 - p, 3);
        el.textContent = String(Math.round(from + (target - from) * eased));
        if (p < 1) window.requestAnimationFrame(step);
      }
      window.requestAnimationFrame(step);
    }

    function makeDelta(pct) {
      var span = document.createElement('span');
      span.className = 'delta-chip';
      span.title = 'Change vs latest recorded fixing';
      if (typeof pct !== 'number' || !isFinite(pct)) {
        span.classList.add('delta-none');
        span.title = 'No previous fixing recorded for this variant yet';
        span.textContent = 'vs fixing: —';
      } else if (pct > 0) {
        span.classList.add('delta-up');
        span.textContent = '▲ +' + pct.toFixed(2) + '%';
      } else if (pct < 0) {
        span.classList.add('delta-down');
        span.textContent = '▼ ' + pct.toFixed(2) + '%';
      } else {
        span.textContent = pct.toFixed(2) + '%';
      }
      return span;
    }

    function rebuildTicker(track, ticker) {
      if (!track || !Array.isArray(ticker)) return;
      var sig = JSON.stringify(ticker.map(function (r) { return [r.gpu, r.variant, r.provider, r.pricePerHourUsd, r.deltaVsPrevFixingPct]; }));
      if (track.getAttribute('data-sig') === sig) return;
      track.setAttribute('data-sig', sig);
      var groups = track.querySelectorAll('.ticker-group');
      if (!groups.length) return;
      var firstGroup = groups[0];
      firstGroup.textContent = '';
      for (var gi = 1; gi < groups.length; gi++) groups[gi].remove();
      if (!ticker.length) {
        var emptyItem = document.createElement('span');
        emptyItem.className = 'ticker-item muted';
        emptyItem.textContent = 'No comparable quotes right now — live verdicts load from /api/live/feed';
        firstGroup.appendChild(emptyItem);
        return;
      }
      ticker.forEach(function (r) {
        var item = document.createElement('span');
        item.className = 'ticker-item';
        var strong = document.createElement('strong');
        strong.className = 'mono';
        strong.textContent = String(r.gpu || '') + ' ' + String(r.variant || '');
        var price = document.createElement('span');
        price.className = 'mono lime-text';
        price.textContent = typeof r.pricePerHourUsd === 'number' ? '$' + r.pricePerHourUsd.toFixed(2) + '/h' : '—';
        var prov = document.createElement('span');
        prov.className = 'muted';
        prov.textContent = r.provider ? String(r.provider) : '';
        item.appendChild(strong);
        item.appendChild(price);
        item.appendChild(prov);
        item.appendChild(makeDelta(r.deltaVsPrevFixingPct));
        firstGroup.appendChild(item);
      });
      for (var i = 1; i < groups.length; i++) groups[i].remove();
      var clone = firstGroup.cloneNode(true);
      clone.setAttribute('aria-hidden', 'true');
      track.appendChild(clone);
    }

    function rebuildSparkline(wrap, svgData, unavailable) {
      if (!wrap) return;
      var pts = svgData && Array.isArray(svgData.points) ? svgData.points.filter(function (p) {
        return p && typeof p.pricePerHourUsd === 'number' && isFinite(p.pricePerHourUsd);
      }) : [];
      var sig = JSON.stringify([!!unavailable, pts.map(function (p) { return [p.recordedAt, p.pricePerHourUsd]; })]);
      if (wrap.getAttribute('data-sig') === sig) return;
      wrap.setAttribute('data-sig', sig);
      if (unavailable) {
        var box = document.createElement('div');
        box.className = 'empty-state error-state';
        box.setAttribute('role', 'status');
        var strong = document.createElement('strong');
        strong.textContent = 'Fixing history unavailable';
        var p = document.createElement('p');
        p.textContent = 'Stored fixing history could not be read. This is an error state, not an empty history; retry shortly.';
        box.appendChild(strong); box.appendChild(p);
        wrap.replaceChildren(box);
        return;
      }
      var ns = 'http://www.w3.org/2000/svg';
      var svg = document.createElementNS(ns, 'svg');
      svg.setAttribute('class', 'sparkline-svg');
      svg.setAttribute('viewBox', '0 0 560 140');
      svg.setAttribute('width', '100%');
      svg.setAttribute('role', 'img');
      svg.setAttribute('aria-label', 'H100 SXM cheapest hourly price across recorded fixings');
      if (pts.length === 0) {
        var t0 = document.createElementNS(ns, 'text');
        t0.setAttribute('x', '16'); t0.setAttribute('y', '74');
        t0.setAttribute('fill', '#9CA5B3'); t0.setAttribute('font-size', '13');
        t0.textContent = 'No fixing points yet — recorded on server schedule';
        svg.appendChild(t0);
      } else if (pts.length === 1) {
        var c1 = document.createElementNS(ns, 'circle');
        c1.setAttribute('cx', '280'); c1.setAttribute('cy', '70'); c1.setAttribute('r', '5'); c1.setAttribute('fill', '#22D3EE');
        var t1 = document.createElementNS(ns, 'text');
        t1.setAttribute('x', '292'); t1.setAttribute('y', '74'); t1.setAttribute('fill', '#D8DEE8'); t1.setAttribute('font-size', '12');
        t1.textContent = '$' + pts[0].pricePerHourUsd.toFixed(2) + '/h (1 point)';
        svg.appendChild(c1); svg.appendChild(t1);
      } else {
        var vals = pts.map(function (p) { return p.pricePerHourUsd; });
        var minP = Math.min.apply(null, vals), maxP = Math.max.apply(null, vals);
        if (Math.abs(maxP - minP) < 1e-9) { maxP += 0.05; minP -= 0.05; }
        var coords = pts.map(function (p, i) {
          var x = 14 + i * (532 / (pts.length - 1));
          var y = 18 + (maxP - p.pricePerHourUsd) / (maxP - minP) * 104;
          return x.toFixed(1) + ',' + y.toFixed(1);
        });
        var defs = document.createElementNS(ns, 'defs');
        var grad = document.createElementNS(ns, 'linearGradient');
        grad.setAttribute('id', 'sparkLiveGrad'); grad.setAttribute('x1', '0'); grad.setAttribute('y1', '0'); grad.setAttribute('x2', '0'); grad.setAttribute('y2', '1');
        var s1 = document.createElementNS(ns, 'stop'); s1.setAttribute('offset', '0%'); s1.setAttribute('stop-color', '#22D3EE'); s1.setAttribute('stop-opacity', '0.26');
        var s2 = document.createElementNS(ns, 'stop'); s2.setAttribute('offset', '100%'); s2.setAttribute('stop-color', '#22D3EE'); s2.setAttribute('stop-opacity', '0');
        grad.appendChild(s1); grad.appendChild(s2); defs.appendChild(grad); svg.appendChild(defs);
        var area = document.createElementNS(ns, 'polygon');
        area.setAttribute('points', '14,132 ' + coords.join(' ') + ' 546,132');
        area.setAttribute('fill', 'url(#sparkLiveGrad)');
        var poly = document.createElementNS(ns, 'polyline');
        poly.setAttribute('points', coords.join(' '));
        poly.setAttribute('fill', 'none'); poly.setAttribute('stroke', '#22D3EE'); poly.setAttribute('stroke-width', '2.5'); poly.setAttribute('stroke-linecap', 'round'); poly.setAttribute('stroke-linejoin', 'round');
        svg.appendChild(area); svg.appendChild(poly);
      }
      wrap.replaceChildren(svg);
    }

    function rebuildActivity(list, rows) {
      if (!list) return;
      var sig = JSON.stringify(Array.isArray(rows) ? rows.map(function (ev) { return [ev.kind, ev.gpu, ev.variant, ev.at]; }) : []);
      if (list.getAttribute('data-sig') === sig) return;
      list.setAttribute('data-sig', sig);
      list.textContent = '';
      if (!Array.isArray(rows) || !rows.length) {
        var empty = document.createElement('li');
        empty.className = 'activity-empty muted';
        empty.setAttribute('data-activity-empty', '');
        empty.textContent = 'No public activity recorded yet. Real preview runs, quote challenges, receipts and fixings appear here — never demo events.';
        list.appendChild(empty);
        return;
      }
      var labels = { 'preview': 'Preview', 'quote-challenge': '402 challenge', 'receipt': 'Receipt', 'fixing': 'Fixing' };
      rows.forEach(function (ev) {
        var kind = String(ev.kind || 'event');
        var li = document.createElement('li');
        li.className = 'activity-row';
        var badge = document.createElement('span');
        badge.className = 'badge mono';
        badge.textContent = labels[kind] || kind;
        var desc = document.createElement('span');
        desc.className = 'activity-desc';
        if (ev.gpu) desc.textContent = String(ev.gpu) + (ev.variant ? ' ' + ev.variant : '');
        else if (kind === 'fixing') desc.textContent = 'Fixing snapshot recorded';
        else if (kind === 'receipt') desc.textContent = 'Settled x402 payment recorded';
        else desc.textContent = kind;
        var time = document.createElement('time');
        time.className = 'mono muted small-note';
        var at = String(ev.at || '');
        time.setAttribute('datetime', at);
        time.textContent = at;
        li.appendChild(badge); li.appendChild(desc); li.appendChild(time);
        list.appendChild(li);
      });
    }

    function applyFeed(feed) {
      if (!feed || typeof feed !== 'object') return;
      var c = feed.counters || {};
      boards.forEach(function (b) {
        if (feed.generatedAt) b.setAttribute('data-generated-at', String(feed.generatedAt));
        b.querySelectorAll('[data-counter]').forEach(function (el) {
          animateCounter(el, c[el.getAttribute('data-counter')]);
        });
        var fixingUnavailable = feed.fixingAvailable === false;
        rebuildTicker(b.querySelector('[data-ticker-track]'), feed.ticker);
        rebuildSparkline(b.querySelector('[data-sparkline-wrap]'), feed.fixingSparkline, fixingUnavailable);
        var note = b.querySelector('[data-sparkline-note]');
        var spark = feed.fixingSparkline || {};
        var pts = Array.isArray(spark.points) ? spark.points : [];
        if (note) {
          if (fixingUnavailable) {
            note.textContent = 'Fixing history is unavailable right now (storage read error). This is an error state, not an empty history.';
          } else {
            var begins = spark.historyBeginsAt || (pts[0] && pts[0].recordedAt);
            if (!pts.length) note.textContent = 'No H100 SXM fixing points recorded yet. The sparkline starts as soon as a fixing with an H100 SXM quote is stored; past dates are never backfilled.';
            else if (pts.length === 1) note.textContent = 'History begins ' + (begins || 'first fixing') + ' — 1 H100 SXM fixing recorded so far (single point).';
            else note.textContent = 'History begins ' + (begins || 'first fixing') + ' — showing ' + pts.length + ' recorded H100 SXM fixing points.';
          }
        }
        var lf = b.querySelector('[data-latest-fixing]');
        if (lf) {
          if (fixingUnavailable) lf.textContent = 'Latest fixing: unavailable — fixing store could not be read';
          else lf.textContent = feed.fixing && feed.fixing.recordedAt ? 'Latest fixing: ' + feed.fixing.recordedAt : 'Latest fixing: none recorded yet';
        }
        rebuildActivity(b.querySelector('[data-activity-list]'), feed.activity);
      });
      var heroPill = document.querySelector('[data-hero-pill-text]');
      if (heroPill) {
        var gc = heroPill.getAttribute('data-gpu-count') || '39';
        var vc = heroPill.getAttribute('data-variant-count') || '50';
        var hPts = (feed.fixingSparkline && Array.isArray(feed.fixingSparkline.points)) ? feed.fixingSparkline.points.length : 0;
        if (feed.fixingAvailable === false) {
          heroPill.textContent = 'LIVE · ' + gc + ' GPU models (' + vc + ' variants) · fixings unavailable · Monad eip155:143';
        } else if (hPts === 1) {
          heroPill.textContent = 'LIVE · ' + gc + ' GPU models (' + vc + ' variants) · 1 H100 fixing · Monad eip155:143';
        } else if (hPts > 1) {
          heroPill.textContent = 'LIVE · ' + gc + ' GPU models (' + vc + ' variants) · ' + hPts + ' H100 fixings · Monad eip155:143';
        } else {
          heroPill.textContent = 'LIVE · ' + gc + ' GPU models (' + vc + ' variants) · Monad eip155:143';
        }
      }
      try { window.dispatchEvent(new CustomEvent('rackcite:feed-tick', { detail: { generatedAt: feed.generatedAt || '' } })); } catch (_) {}
    }

    function canRun() {
      return !document.hidden && inView && navigator.onLine !== false;
    }
    function refresh() {
      if (fetching || !canRun()) return;
      fetching = true;
      fetch('/api/live/feed', { headers: { 'Accept': 'application/json' }, credentials: 'same-origin', cache: 'no-store' })
        .then(function (r) { return r.ok ? r.json() : null; })
        .then(function (data) { if (data) applyFeed(data); })
        .catch(function () {})
        .then(function () { fetching = false; });
    }

    if ('IntersectionObserver' in window) {
      var visibleBoards = new Set();
      var io = new IntersectionObserver(function (entries) {
        entries.forEach(function (en) {
          if (en.isIntersecting) visibleBoards.add(en.target);
          else visibleBoards.delete(en.target);
        });
        inView = visibleBoards.size > 0;
        syncMotionClass();
      }, { threshold: 0.01 });
      boards.forEach(function (b) { io.observe(b); });
    }
    document.addEventListener('visibilitychange', function () {
      syncMotionClass();
      if (canRun()) refresh();
    });
    window.addEventListener('online', function () { if (canRun()) refresh(); });
    try {
      var rmQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
      if (rmQuery.addEventListener) rmQuery.addEventListener('change', function (e) { reducedMotion = e.matches; });
    } catch (_) {}
    tickClocks();
    window.setInterval(tickClocks, 1000);
    window.setInterval(refresh, POLL_MS);
  })();

})();
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixed_now() -> &'static str {
        "2026-12-24T12:00:00Z"
    }

    #[test]
    fn esc_escapes_html_and_attributes() {
        assert_eq!(
            esc(r#"<script>"x" & 'y'</script>"#),
            "&lt;script&gt;&quot;x&quot; &amp; &#39;y&#39;&lt;/script&gt;"
        );
        assert_eq!(esc("Plain — PCIe"), "Plain — PCIe");
        let malicious_hours = raw_form_value(Some("hours=%22%3E%3Csvg%3E"), "hours", "168");
        assert!(esc(&malicious_hours).contains("&quot;&gt;&lt;svg&gt;"));
    }

    #[test]
    fn landing_has_wedge_verdict_rejected_and_evidence_states() {
        let replay = crate::compare::replay_example();
        let empty_feed = json!({"generatedAt": fixed_now(), "ticker": [], "counters": {}, "activity": [], "fixing": null, "fixingSparkline": {"points": []}});
        let html = landing_page(&replay, &[], "20000", None, &empty_feed);
        assert!(html.contains("Know the cheapest"));
        assert!(html.contains("GPU quote before you rent."));
        assert!(html.contains("GPU rental intelligence for agents"));
        assert!(html.contains("H100, H200, B200, A100, RTX 4090"));
        assert!(html.contains("39 GPU models (50 variants)"));
        assert!(html.contains("href=\"/api/catalog\""));
        assert!(html.contains("href=\"/console?gpu=RTX4090\""));
        assert!(html.contains("href=\"/console?gpu=H200\""));
        assert!(html.contains("<div class=\"hero-chip hero-chip-a mono\">H100 · SXM</div>"));
        assert!(html.contains("Example snapshot · checked 2026-12-24 · not a live quote"));
        assert!(html.contains("Hyperstack"));
        assert!(html.contains("Provider freshness"));
        assert!(html.contains("Shadeform"));
        assert!(html.contains("live-api + curated fallback"));
        assert!(html.contains("data-label=\"Labelled (&gt;7d)\""));
        assert!(html.contains("$3.84"));
        assert!(html.contains("$645.12"));
        assert!(html.contains("$92.40"));
        assert!(html.contains("RunPod Secure"));
        assert!(html.contains("$737.52"));
        assert!(html.contains("variant PCIe != SXM"));
        assert!(html.contains("billing reserved != on-demand"));
        assert!(html.contains("rejectionReasons"));
        assert!(html.contains("No gateway snapshot rows stored yet"));
        assert!(html.contains("property=\"og:image\""));
        assert!(html.contains("data-label=\"$/h\""));
        assert!(html.contains("hero-stage"));
        assert!(html.contains("id=\"hero-canvas\""));
        assert!(html.contains("/assets/three.module.min.js?v=0.170.0"));
        assert!(html.contains("prefers-reduced-motion"));
        let verdict_pos = html.find("verdict-card").unwrap();
        let table_pos = html.find("id=\"compare-title\"").unwrap();
        assert!(verdict_pos < table_pos);

        let full_hash = replay["quotes"][0]["snapshotHash"].as_str().unwrap();
        assert!(html.contains(&full_hash[..12]));
        assert!(html.contains(&format!("title=\"{full_hash}\"")));

        let populated = vec![
            QuoteRow {
                provider: "Lambda".to_string(),
                gpu: "H100".to_string(),
                variant: "SXM".to_string(),
                billing: "on-demand".to_string(),
                price_per_hour_usd: 4.11,
                source_url: "https://lambda.com/pricing".to_string(),
                checked_at: "2026-12-24T10:00:00Z".to_string(),
                source_type: "gateway-evidence".to_string(),
                source_passage: String::new(),
                source_passage_kind: "provider-page".to_string(),
                evidence_id: Some("ev_lambda_fixture_123".to_string()),
                request_id: None,
            },
            QuoteRow {
                provider: "Vast.ai".to_string(),
                gpu: "H100".to_string(),
                variant: "SXM".to_string(),
                billing: "on-demand".to_string(),
                price_per_hour_usd: 2.67,
                source_url: "https://aliteq.com/vast-ai-pricing".to_string(),
                checked_at: "2026-12-24T10:00:00Z".to_string(),
                source_type: "gateway-evidence".to_string(),
                source_passage: String::new(),
                source_passage_kind: "provider-page".to_string(),
                evidence_id: Some("ev_vast_fixture_456".to_string()),
                request_id: None,
            },
        ];
        let with_evidence = landing_page(&replay, &populated, "20000", None, &empty_feed);
        assert!(with_evidence.contains("per-GPU price from the HGX H100 node row"));
        assert!(with_evidence.contains("typical marketplace rate"));
        assert!(with_evidence.contains("$4.11"));
        assert!(with_evidence.contains("$2.67"));
        assert!(with_evidence.contains("ev_lambda_fi"));
    }

    #[test]
    fn dashboard_renders_real_limited_verdict_and_handles_invalid_params() {
        let params = QuoteParams {
            gpu: "H100".to_string(),
            hours: 168,
            variant: "SXM".to_string(),
            billing: "on-demand".to_string(),
        };
        let comparison = json!({
            "gpu": "H100",
            "hours": 168,
            "variant": "SXM",
            "billing": "on-demand",
            "generatedAt": fixed_now(),
            "quotes": [
                {
                    "provider": "RealCheapProvider",
                    "gpu": "H100",
                    "variant": "SXM",
                    "billing": "on-demand",
                    "pricePerHourUsd": 2.31,
                    "totalUsd": 388.08,
                    "sourceUrl": "https://cheap.example/secret",
                    "checkedAt": "2026-12-24T11:59:00Z",
                    "sourceType": "live-api",
                    "sourcePassage": "REAL_SECRET_PASSAGE",
                    "sourcePassageKind": "live-api-field",
                    "snapshotHash": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "comparable": true
                },
                {
                    "provider": "OtherPricierProvider",
                    "gpu": "H100",
                    "variant": "SXM",
                    "billing": "on-demand",
                    "pricePerHourUsd": 5.17,
                    "totalUsd": 868.56,
                    "sourceUrl": "https://other.example/secret",
                    "checkedAt": "2026-12-24T11:58:00Z",
                    "sourceType": "curated",
                    "sourcePassage": "OTHER_SECRET_PASSAGE",
                    "sourcePassageKind": "provider-page",
                    "snapshotHash": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                    "comparable": true
                }
            ],
            "rejectedQuotes": [{
                "provider": "RejectedProvider",
                "pricePerHourUsd": 1.19,
                "comparable": false,
                "rejectionReasons": ["variant PCIe != SXM"]
            }],
            "savingsVsMostExpensiveUsd": 480.48,
            "cheapestProvider": "RealCheapProvider",
            "notes": ["OtherPricierProvider at 5.17"]
        });
        let preview = crate::preview_from_comparison(&comparison, &params);
        let partial = render_preview_result(&params, &preview, "20000");
        for expected in [
            "RealCheapProvider",
            "$2.31",
            "$388.08",
            "$480.48",
            "quoteCount",
            ">2</strong>",
            "rejectedCount",
            "2026-12-24T11:59:00Z",
            "live-api",
            "full ranking",
            "other provider prices",
            "sourceUrl",
            "sourcePassage",
            "snapshotHash",
            "rejectedQuotes detail",
            "href=\"/api/replay\"",
            "href=\"/api/preview?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand\"",
            "/api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand",
            "0.02 USDC",
            "20000 atomic",
            "eip155:143",
        ] {
            assert!(partial.contains(expected), "partial missing {expected}");
        }
        for forbidden in [
            "sample-provider",
            "Redacted",
            "redacted",
            "OtherPricierProvider",
            "5.17",
            "868.56",
            "RejectedProvider",
            "https://cheap.example/secret",
            "REAL_SECRET_PASSAGE",
            "aaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert!(
                !partial.contains(forbidden),
                "partial contains forbidden content {forbidden}"
            );
        }

        let pcie_params = QuoteParams {
            gpu: "H100".to_string(),
            hours: 24,
            variant: "PCIe".to_string(),
            billing: "on-demand".to_string(),
        };
        let mut pcie_comparison = comparison.clone();
        pcie_comparison["hours"] = json!(24);
        pcie_comparison["variant"] = json!("PCIe");
        let pcie_preview = crate::preview_from_comparison(&pcie_comparison, &pcie_params);
        let pcie = render_preview_result(&pcie_params, &pcie_preview, "20000");
        assert!(pcie.contains("hours=24&amp;variant=PCIe"));

        let mut empty_comparison = comparison.clone();
        empty_comparison["quotes"] = json!([]);
        let empty_preview = crate::preview_from_comparison(&empty_comparison, &params);
        let empty_html = render_preview_result(&params, &empty_preview, "20000");
        assert!(empty_html.contains("No comparable quote found"));
        assert!(empty_html.contains("(quoteCount)</span><strong class=\"mono\">0</strong>"));
        assert!(empty_html.contains("(rejectedCount)</span><strong class=\"mono\">1</strong>"));
        assert!(!empty_html.contains("$0.00"));
        assert!(empty_html.contains("0.02 USDC"));
        assert!(empty_html.contains("What stays locked"));

        let hours_err = crate::parse_quote_params(Some("hours=0")).unwrap_err();
        let (code, bad_partial) = render_preview_error(&hours_err);
        assert_eq!(code, StatusCode::BAD_REQUEST);
        assert!(
            bad_partial.contains("Parameter &#39;hours&#39; must be an integer between 1 and 8760")
        );

        let status = json!({});
        let spot_err = crate::parse_quote_params(Some("billing=spot")).unwrap_err();
        let empty_feed = json!({"generatedAt": fixed_now(), "ticker": [], "counters": {}, "activity": [], "fixing": null, "fixingSparkline": {"points": []}});
        let (dash_code, dash_html) = console_page(
            Some("billing=spot"),
            &status,
            render_preview_error(&spot_err),
            None,
            &empty_feed,
        );
        assert_eq!(dash_code, StatusCode::BAD_REQUEST);
        assert!(dash_html.contains("spot/reserved quotes are not sourced yet"));

        let a100_params = crate::parse_quote_params(Some("gpu=A100")).unwrap();
        let a100_preview = crate::preview_from_comparison(&comparison, &a100_params);
        let a100_frag = render_preview_result(&a100_params, &a100_preview, "20000");
        let (a100_code, a100_dash) = console_page(
            Some("gpu=A100"),
            &status,
            (StatusCode::OK, a100_frag.clone()),
            None,
            &empty_feed,
        );
        assert_eq!(a100_code, StatusCode::OK);
        assert!(a100_dash.contains("<option value=\"PCIe-80GB\" selected>PCIe-80GB</option>"));
        assert!(a100_dash.contains("<option value=\"A100\" selected>A100</option>"));
        assert!(a100_dash.contains("RealCheapProvider"));
        assert!(!a100_dash.to_lowercase().contains("redacted"));
        assert!(!a100_dash.contains("Load variants for selected GPU"));
        assert!(!a100_dash.contains("name=\"action\""));
        assert!(!a100_dash.contains("select name=\"billing\""));
        assert!(a100_dash.contains("<input type=\"hidden\" name=\"billing\" value=\"on-demand\">"));
        assert!(a100_dash.contains(">On-demand</span>"));
        assert!(a100_dash.contains("min=\"1\" max=\"8760\""));
        assert!(a100_dash.contains("id=\"hours-error\""));
        assert!(a100_dash.contains("aria-describedby=\"hours-help hours-error\""));
        assert!(a100_dash.contains("id=\"preview-status\""));
        assert!(partial.contains("data-verdict-key="));
        let invalid_hours_dash = console_page(
            Some("hours=0"),
            &status,
            render_preview_error("invalid hours"),
            None,
            &empty_feed,
        );
        assert!(invalid_hours_dash
            .1
            .contains("Hours must be an integer between 1 and 8760 (inclusive).</p>"));

        let mismatch_err = crate::parse_quote_params(Some("gpu=RTX4090&variant=SXM")).unwrap_err();
        let (mismatch_code, mismatch_html) = render_preview_error(&mismatch_err);
        assert_eq!(mismatch_code, StatusCode::BAD_REQUEST);
        assert!(mismatch_html.contains("allowed variants for RTX4090"));

        let xss_raw = Some("hours=%3Cscript%3Ealert(1)%3C/script%3E");
        let xss_err = crate::parse_quote_params(xss_raw).unwrap_err();
        let (_, xss_html) = console_page(
            xss_raw,
            &status,
            render_preview_error(&xss_err),
            None,
            &empty_feed,
        );
        assert!(!xss_html.contains("<script>alert(1)</script>"));
        assert!(xss_html.contains("&lt;script&gt;"));
    }

    #[test]
    fn perks_page_uses_fixture_status_strings_and_no_values() {
        let fixture = json!({
            "fortytwo": {"status": "pending-approval", "env": "FORTYTWO_API_KEY", "secret": "SHOULD_NOT_APPEAR"},
            "zai": {"status": "configured", "env": "ZAI_API_KEY"},
            "quicknode": {"status": "public-fallback", "env": "QUICKNODE_RPC_URL"},
            "chainstack": {"status": "pending-approval", "env": "CHAINSTACK_RPC_URL"},
            "alchemy": {"status": "public-fallback", "env": "ALCHEMY_RPC_URL"},
            "analytics": {"status": "pending-key", "env": "POSTHOG_API_KEY"},
            "researchGateway": {
                "configured": false,
                "refreshIntervalSecs": 21600,
                "lastUpdatedAt": "2026-12-24T11:00:00Z",
                "snapshotFileRows": 1,
                "attempts": [{
                    "provider": "Lambda", "ok": true, "evidenceId": "ev_fixture_perks_999",
                    "checkedAt": "2026-12-24T10:59:00Z", "sourceUrl": "https://lambda.com/pricing"
                }]
            }
        });
        let accuracy = crate::inference::accuracy_report_with_keys(None, None);
        let html = perks_page(&fixture, &accuracy, None);
        assert!(html.contains("pending-approval"));
        assert!(html.contains("public-fallback"));
        assert!(html.contains("pending-key"));
        assert!(html.contains("configured"));
        assert!(html.contains("21600 seconds"));
        assert!(html.contains("2026-12-24T11:00:00Z"));
        assert!(html.contains("ev_fixture_perks"));
        assert!(html.contains("No credits or active perks are claimed."));
        assert!(html.contains("modelAccuracy"));
        assert!(!html.contains("SHOULD_NOT_APPEAR"));
    }

    #[test]
    fn auth_dashboard_and_fixing_pages_escape_inputs_and_hide_secrets() {
        let auth = auth_form_page(&AuthFormSpec {
            is_signup: true,
            csrf_token: "tok123",
            error: Some("<script>x</script>"),
            email_value: "a@b.com",
            next: "/dashboard",
            viewer: None,
        });
        assert!(auth.contains("/signup"));
        assert!(auth.contains("tok123"));
        assert!(!auth.contains("<script>x</script>"));
        assert!(auth.contains("Console"));
        assert!(!auth.contains("href=\"/perks\""));

        let feed = json!({"generatedAt": fixed_now(), "ticker": [], "counters": {}, "activity": [], "fixing": null, "fixingAvailable": true, "fixingError": null, "fixingSparkline": {"points": []}});
        let html = account_dashboard_page(&AccountPageData {
            user: crate::accounts::User {
                id: "u1".into(),
                email: "u@example.com".into(),
                password_hash: "hash".into(),
                created_at: 1700000000,
            },
            csrf_token: "csrf".into(),
            usage: crate::accounts::UsageCounters::default(),
            api_keys: vec![],
            watchlist: vec![WatchlistRow {
                item: crate::accounts::WatchlistItem {
                    id: "w1".into(),
                    user_id: "u1".into(),
                    gpu: "H100".into(),
                    variant: "SXM".into(),
                    target_price_usd: 2.5,
                    created_at: 1700000000,
                },
                cheapest_provider: Some("<img src=x onerror=alert(1)>".into()),
                price_per_hour_usd: Some(2.25),
            }],
            history: vec![],
            receipts: vec![],
            receipts_unavailable: false,
            created_key: Some("rc_live_once".into()),
            notice: None,
            error: None,
            live_feed: feed.clone(),
        });
        assert!(html.contains("rc_live_once"));
        assert!(html.contains("shown ONCE"));
        assert!(html.contains("No mainnet receipts yet for this account"));

        let unavailable_html = account_dashboard_page(&AccountPageData {
            user: crate::accounts::User {
                id: "u1".into(),
                email: "u@example.com".into(),
                password_hash: "hash".into(),
                created_at: 1700000000,
            },
            csrf_token: "csrf".into(),
            usage: crate::accounts::UsageCounters::default(),
            api_keys: vec![],
            watchlist: vec![],
            history: vec![],
            receipts: vec![],
            receipts_unavailable: true,
            created_key: None,
            notice: None,
            error: None,
            live_feed: feed.clone(),
        });
        assert!(unavailable_html.contains("Receipt history temporarily unavailable"));
        assert!(!unavailable_html.contains("No mainnet receipts yet for this account"));
        assert!(!html.contains("href=\"/perks\""));
        // Member-since shows only the YYYY-MM-DD date, not the raw ISO timestamp.
        assert!(html.contains("member since <span class=\"mono\">2023-11-14</span>"));
        assert!(!html.contains("2023-11-14T"));
        // Watchlist provider is escaped, and defaults come from the catalog (H100 SXM, not MI300X).
        assert!(!html.contains("<img src=x onerror=alert(1)>"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(html.contains("<option value=\"H100\" data-variants=\"SXM,NVL,PCIe\" data-default=\"SXM\" selected>H100</option>"));
        assert!(html.contains("name=\"variant\" list=\"watchlist-variants\" value=\"SXM\""));
        assert!(html.contains("<option value=\"GH200\" data-variants=\"standard\" data-default=\"standard\">GH200</option>"));
        assert!(!html.contains("data-variants=\"OAM\" data-default=\"OAM\" selected"));

        let fix = fixing_page(&[], true, 3600, None, &feed);
        assert!(fix.contains("History begins"));
        assert!(fix.contains("no entries yet"));

        let err_fix = fixing_error_page(3600, None);
        assert!(err_fix.contains("Fixing history unavailable"));
        assert!(err_fix.contains("fixing_unavailable"));
        assert!(!err_fix.contains("no entries yet"));

        let unavailable_feed = json!({"generatedAt": fixed_now(), "ticker": [], "counters": {}, "activity": [], "fixing": null, "fixingAvailable": false, "fixingError": "read failed", "fixingSparkline": {"points": []}});
        let unavailable_board = live_board_section(&unavailable_feed);
        assert!(unavailable_board.contains("Fixing history unavailable"));
        assert!(unavailable_board.contains("unavailable — fixing store could not be read"));
        let ok_empty_board = live_board_section(&feed);
        assert!(ok_empty_board.contains("Latest fixing: none recorded yet"));
        assert!(!ok_empty_board.contains("Fixing history unavailable"));
    }

    #[test]
    fn docs_and_receipts_html_are_complete_and_honest() {
        let accuracy = crate::inference::accuracy_report_with_keys(None, None);
        let docs = docs_page(&accuracy, "20000", None);
        for expected in [
            TESTNET_TX,
            "This is not a mainnet payment.",
            "https://rackcite.sieralabs.com/receipts",
            "/api/replay",
            "priceCents",
            "/partials/preview",
            "/api/receipts",
            "/status",
            "invalid_payment_signature",
            "receipts_unavailable",
            "isModelAccuracy",
            "docs-sidebar",
            "docs-search",
            "Getting Started",
            "API Reference",
            "Methodology",
            "href=\"#comparability\"",
            "/api/catalog",
            "QuadroRTX6000",
            "PCIe-80GB",
            "communityCloud",
            "92%..108%",
            "Lambda curated snapshots",
            "Hyperstack curated snapshots",
            "Shadeform curated snapshots",
            "Per-provider freshness",
            "freshnessState",
            "data-label=\"Excluded (&gt;30d / stale)\"",
            "HTTP 401 <code>invalid_api_key</code>",
            "<td data-label=\"Error code\"><code>invalid_api_key</code></td>",
            "fixingAvailable",
        ] {
            assert!(docs.contains(expected), "docs missing {expected}");
        }
        assert!(docs.contains("pending-approval"));
        assert!(
            !docs.to_lowercase().contains("perks"),
            "docs must not surface perks publicly"
        );

        let page = receipts_page(&[], "20000", None);
        assert!(page.contains("No mainnet receipts yet"));
        assert!(page.contains("TESTNET-ONLY"));
        assert!(page.contains("This is not a mainnet payment."));
        assert!(page.contains(TESTNET_EXPLORER_URL));
        assert!(TESTNET_EXPLORER_URL.starts_with("https://testnet.monadvision.com/tx/"));
        assert!(!page.contains("monadexplorer"));
        assert!(page.contains("MonadVision testnet explorer"));
        assert!(!docs.contains("monadexplorer"));
        assert!(docs.contains("id=\"docs-search-clear\""));
        assert!(docs.contains("id=\"docs-no-results\""));
        assert!(CSS.contains("[hidden] { display: none !important; }"));
        // Long account email truncates and is hidden below 1100px while Logout stays visible.
        assert!(CSS.contains(".nav-links a.nav-email"));
        assert!(CSS.contains("text-overflow: ellipsis"));
        assert!(CSS.contains("@media (max-width: 1100px)"));
        assert!(CSS.contains(".nav-links a.nav-email { display: none; }"));
        assert!(JS.contains("visibleBoards"));
        assert!(JS.contains("fixingAvailable === false"));
        assert!(JS.contains("No comparable quotes right now"));
    }

    #[test]
    fn accuracy_page_shows_scope_provider_breakdown_and_provider_freshness() {
        let summary = json!({
            "snapshotCount": 3,
            "recheckCount": 1,
            "holdsCount": 1,
            "pendingSnapshotCount": 2,
            "resolvedSnapshotCount": 1,
            "intervalSecs": 3600,
            "chainValid": true,
            "accuracy": 1.0,
            "accuracyPct": 100.0,
            "smallSample": true,
            "historyBeginsAt": "2026-12-24T18:38:19Z",
            "scope": {
                "catalogVariantCount": 50,
                "scopeVariantCount": 50,
                "variantsWithSnapshots": 2,
                "variantsWithRechecks": 1,
                "firstFullScopeAt": "2026-12-24T21:00:00Z",
                "billing": "on-demand",
                "hours": 168
            },
            "byVariant": [
                {"gpu": "H100", "variant": "SXM", "snapshotCount": 2, "recheckCount": 1, "holdsCount": 1, "pendingCount": 1, "accuracy": 1.0, "accuracyPct": 100.0, "smallSample": true},
                {"gpu": "L40", "variant": "standard", "snapshotCount": 1, "recheckCount": 0, "holdsCount": 0, "pendingCount": 1, "accuracy": null, "accuracyPct": null, "smallSample": false}
            ],
            "byProvider": [
                {"provider": "Vast.ai", "quotedSnapshotCount": 2, "resolvedCount": 1, "holdsCount": 1, "recheckCheapestCount": 1, "accuracy": 1.0, "accuracyPct": 100.0, "smallSample": true, "insufficientSample": false},
                {"provider": "Shadeform", "quotedSnapshotCount": 1, "resolvedCount": 0, "holdsCount": 0, "recheckCheapestCount": 0, "accuracy": null, "accuracyPct": null, "smallSample": true, "insufficientSample": true}
            ],
            "records": []
        });
        let html = accuracy_page(&summary, None);
        assert!(html.contains("100.00% (n=1, small sample)"));
        assert!(html.contains("not enough resolved snapshots yet (n=0)"));
        assert!(html.contains("Per-provider accuracy"));
        assert!(html.contains("Provider freshness"));
        assert!(html.contains("Shadeform"));
        assert!(html.contains("Hyperstack"));
        assert!(html.contains("Full-catalog verdict accuracy covers all 50 catalog variants"));
        assert!(html.contains("Pending / resolved snapshots"));
    }

    #[test]
    fn premium_redesign_tokens_and_mobile_guards_present() {
        assert!(CSS.contains("#A3E635") || CSS.contains("--lime:"));
        assert!(CSS.contains("tabular-nums"));
        assert!(CSS.contains("@media (prefers-reduced-motion: reduce)"));
        assert!(CSS.contains(".hero-zone > .verdict-card"));
        assert!(CSS.contains(".pricing-featured"));
        assert!(CSS.contains(".waitlist-form { flex-direction: column; flex-wrap: nowrap;"));
    }

    #[test]
    fn console_gpu_chips_and_auth_toggle_render_safely() {
        let feed = json!({"generatedAt": fixed_now(), "ticker": [], "counters": {}, "activity": [], "fixing": null, "fixingSparkline": {"points": []}});
        let (code, html) = console_page(
            Some("gpu=H100&hours=168"),
            &json!({}),
            (StatusCode::OK, String::new()),
            None,
            &feed,
        );
        assert_eq!(code, StatusCode::OK);
        assert!(html.contains("class=\"gpu-chip is-active\""));
        assert!(html.contains("class=\"gpu-chip\""));
        assert!(html.contains("gpu-chip-grid"));
        assert!(!html.contains("href=\"/perks\""));

        let auth = auth_form_page(&AuthFormSpec {
            is_signup: false,
            csrf_token: "t",
            error: None,
            email_value: "",
            next: "/dashboard",
            viewer: None,
        });
        assert!(auth.contains("data-pw-toggle"));
        assert!(auth.contains("name=\"password\""));
        assert!(!auth.contains("href=\"/perks\""));
    }

    #[test]
    fn pr3_pricing_paid_tier_featured_and_docs_perks_free() {
        let pricing = pricing_page(None);
        assert!(pricing.contains("pricing-card pricing-featured"));
        assert!(pricing.contains("0.02 USDC"));
        assert!(!pricing.contains("href=\"/perks\""));
        let accuracy = crate::inference::accuracy_report_with_keys(None, None);
        let docs = docs_page(&accuracy, "20000", None);
        assert!(!docs.to_lowercase().contains("perks"));
        assert!(!docs.contains("Perk & gateway"));
        assert!(docs.contains("Integration &amp; gateway status") || docs.contains("Integration & gateway status"));
    }
}
