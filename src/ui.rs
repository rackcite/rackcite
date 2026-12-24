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
// Hero GPU rack scene: lazy-loaded, fallback-safe, and motion-aware.
(() => {
  'use strict';
  const LIME = 0xA3E635, VIOLET = 0x836EF9, GRAPHITE = 0x11151C;
  function boot() {
    try {
      const target = document.getElementById('hero-canvas');
      const stage = target && target.closest('.hero-stage');
      if (!target || !stage) return;
      // Respect data-saver and low-memory devices; CSS fallback stays visible.
      const nav = window.navigator || {};
      const conn = nav.connection || nav.mozConnection || nav.webkitConnection;
      if ((conn && conn.saveData) || (typeof nav.deviceMemory === 'number' && nav.deviceMemory <= 2)) return;
      const motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
      const fineQuery = window.matchMedia('(pointer: fine)');
      const reduced = motionQuery.matches;
      const schedule = window.requestIdleCallback
        ? (cb) => window.requestIdleCallback(cb, { timeout: 1800 })
        : (cb) => window.setTimeout(cb, 120);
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
      const hasCanvas = target.tagName === 'CANVAS';
      renderer = new THREE.WebGLRenderer({
        canvas: hasCanvas ? target : undefined,
        antialias: true, alpha: true, powerPreference: 'high-performance'
      });
      if (!renderer.getContext() || renderer.getContext().isContextLost()) return;
      renderer.setClearColor(0x000000, 0);
      renderer.outputColorSpace = THREE.SRGBColorSpace;
      renderer.toneMapping = THREE.ACESFilmicToneMapping;
      renderer.toneMappingExposure = 1.15;
      if (!hasCanvas) {
        renderer.domElement.setAttribute('aria-hidden', 'true');
        target.appendChild(renderer.domElement);
      }
    } catch (_) { return; }
    const scene = new THREE.Scene();
    scene.fog = new THREE.Fog(GRAPHITE, 12, 26);
    const camera = new THREE.PerspectiveCamera(36, 1.5, 0.1, 60);
    camera.position.set(5.7, 3.5, 9.0);
    camera.lookAt(0, 0.05, 0);
    // Lighting tuned for dark anodized metal and neon accents.
    scene.add(new THREE.HemisphereLight(0xd8e4ff, GRAPHITE, 1.35));
    const keyLight = new THREE.DirectionalLight(0xffffff, 2.4);
    keyLight.position.set(5, 9, 7);
    const limeGlow = new THREE.PointLight(LIME, 14, 14);
    limeGlow.position.set(-4.5, 1.8, 4);
    const violetGlow = new THREE.PointLight(VIOLET, 16, 14);
    violetGlow.position.set(4.5, -1.2, 3.5);
    scene.add(keyLight, limeGlow, violetGlow);
    const tiltGroup = new THREE.Group(), rig = new THREE.Group();
    tiltGroup.add(rig);
    scene.add(tiltGroup);
    rig.rotation.set(0.08, -0.55, 0);
    const metalMat = new THREE.MeshStandardMaterial({ color: 0x18202E, metalness: 0.72, roughness: 0.32 });
    const darkMat = new THREE.MeshStandardMaterial({ color: 0x080b10, metalness: 0.5, roughness: 0.65 });
    const edgeMat = new THREE.LineBasicMaterial({ color: 0x3b4658, transparent: true, opacity: 0.55 });
    const limeMat = new THREE.MeshBasicMaterial({ color: LIME });
    const violetMat = new THREE.MeshBasicMaterial({ color: VIOLET });
    const bodyGeo = new THREE.BoxGeometry(3.2, 0.54, 2.1);
    const bodyEdges = new THREE.EdgesGeometry(bodyGeo);
    const stripGeo = new THREE.BoxGeometry(1.85, 0.026, 0.03);
    const ledGeo = new THREE.BoxGeometry(0.055, 0.055, 0.03);
    const ventGeo = new THREE.BoxGeometry(0.028, 0.28, 0.02);
    // Six stacked server slabs with emissive strips, status LEDs, and vents.
    for (let i = 0; i < 6; i++) {
      const slab = new THREE.Group();
      slab.position.y = (i - 2.5) * 0.7;
      slab.add(new THREE.Mesh(bodyGeo, metalMat), new THREE.LineSegments(bodyEdges, edgeMat));
      const strip = new THREE.Mesh(stripGeo, i % 2 === 0 ? limeMat : violetMat);
      strip.position.set(-0.42, 0.14, 1.06);
      slab.add(strip);
      for (let j = 0; j < 4; j++) {
        const led = new THREE.Mesh(ledGeo, j === 3 ? violetMat : limeMat);
        led.position.set(0.95 + j * 0.14, 0.14, 1.06);
        slab.add(led);
      }
      for (let v = 0; v < 11; v++) {
        const vent = new THREE.Mesh(ventGeo, darkMat);
        vent.position.set(-1.28 + v * 0.1, -0.1, 1.058);
        slab.add(vent);
      }
      rig.add(slab);
    }
    // Wireframe rack cage and corner uprights.
    const cageGeo = new THREE.BoxGeometry(3.72, 4.95, 2.62);
    rig.add(new THREE.LineSegments(new THREE.EdgesGeometry(cageGeo),
      new THREE.LineBasicMaterial({ color: VIOLET, transparent: true, opacity: 0.3 })));
    const postGeo = new THREE.BoxGeometry(0.035, 4.95, 0.035);
    const postMat = new THREE.MeshBasicMaterial({ color: 0x566275 });
    for (const x of [-1.86, 1.86]) for (const z of [-1.31, 1.31]) {
      const post = new THREE.Mesh(postGeo, postMat);
      post.position.set(x, 0, z);
      rig.add(post);
    }
    // Two thin orbital rings on tilted planes.
    const ringGroup = new THREE.Group();
    const ringA = new THREE.Mesh(new THREE.TorusGeometry(3.35, 0.011, 8, 180),
      new THREE.MeshBasicMaterial({ color: LIME, transparent: true, opacity: 0.72 }));
    ringA.rotation.set(1.18, 0.25, 0.2);
    const ringB = new THREE.Mesh(new THREE.TorusGeometry(3.85, 0.011, 8, 200),
      new THREE.MeshBasicMaterial({ color: VIOLET, transparent: true, opacity: 0.62 }));
    ringB.rotation.set(0.95, -0.55, -0.35);
    ringGroup.add(ringA, ringB);
    tiltGroup.add(ringGroup);
    // Ambient particle field, reduced on compact screens.
    const small = Math.min(window.innerWidth || 1200, stage.clientWidth || 1200) < 760;
    const count = small ? 220 : 560;
    const pos = new Float32Array(count * 3), col = new Float32Array(count * 3);
    const cLime = new THREE.Color(LIME), cViolet = new THREE.Color(VIOLET);
    for (let i = 0; i < count; i++) {
      const r = 3.4 + Math.random() * 5.5, theta = Math.random() * Math.PI * 2;
      pos[i * 3] = Math.cos(theta) * r;
      pos[i * 3 + 1] = (Math.random() - 0.5) * 8.5;
      pos[i * 3 + 2] = Math.sin(theta) * r - 1.5;
      const c = i % 3 === 0 ? cLime : cViolet;
      col[i * 3] = c.r; col[i * 3 + 1] = c.g; col[i * 3 + 2] = c.b;
    }
    const pGeo = new THREE.BufferGeometry();
    pGeo.setAttribute('position', new THREE.BufferAttribute(pos, 3));
    pGeo.setAttribute('color', new THREE.BufferAttribute(col, 3));
    const particles = new THREE.Points(pGeo, new THREE.PointsMaterial({
      size: 0.045, vertexColors: true, transparent: true, opacity: 0.78, depthWrite: false
    }));
    scene.add(particles);
    const grid = new THREE.GridHelper(24, 48, VIOLET, 0x232c3b);
    grid.position.y = -2.75;
    grid.material.transparent = true;
    grid.material.opacity = 0.26;
    grid.material.depthWrite = false;
    scene.add(grid);
    // Soft vertical scan beam sweeping across the front of the rack.
    const beamMat = new THREE.ShaderMaterial({
      transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, side: THREE.DoubleSide,
      uniforms: { uColor: { value: new THREE.Color(LIME) } },
      vertexShader: 'varying vec2 vUv; void main(){ vUv=uv; gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.0); }',
      fragmentShader: 'uniform vec3 uColor; varying vec2 vUv; void main(){ float x=1.0-abs(vUv.x*2.0-1.0); float y=smoothstep(0.0,0.18,vUv.y)*smoothstep(1.0,0.82,vUv.y); gl_FragColor=vec4(uColor,pow(x,3.0)*y*0.38); }'
    });
    const beam = new THREE.Mesh(new THREE.PlaneGeometry(1.5, 4.6), beamMat);
    beam.position.set(0, 0, 1.38);
    rig.add(beam);
    const sizeToStage = () => {
      try {
        const w = Math.max(1, stage.clientWidth || target.clientWidth || 800);
        const h = Math.max(1, stage.clientHeight || target.clientHeight || 600);
        renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, w < 760 ? 1.5 : 2));
        renderer.setSize(w, h, false);
        camera.aspect = w / h;
        camera.updateProjectionMatrix();
      } catch (_) {}
    };
    let curX = 0, curY = 0, tgtX = 0, tgtY = 0;
    const draw = (t, dt) => {
      if (!reducedMotion && onFinePointer) {
        const k = Math.min(1, dt * 4.5);
        curX += (tgtX - curX) * k; curY += (tgtY - curY) * k;
        tiltGroup.rotation.set(curY * 0.18, curX * 0.24, 0);
      }
      rig.position.y = Math.sin(t * 0.85) * 0.11;
      rig.rotation.y = -0.55 + Math.sin(t * 0.32) * 0.3;
      ringGroup.rotation.y = -t * 0.16;
      ringGroup.rotation.z = Math.sin(t * 0.3) * 0.12;
      particles.rotation.y = t * 0.025;
      beam.position.x = Math.sin(t * 0.75) * 1.75;
      beamMat.uniforms.uColor.value.lerpColors(cLime, cViolet, 0.5 + 0.5 * Math.cos(t * 0.75));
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
    const canvasEl = renderer.domElement;
    canvasEl.addEventListener('webglcontextlost', (e) => {
      try {
        e.preventDefault();
        contextLost = true; stopLoop();
        stage.classList.remove('is-live');
      } catch (_) {}
    });
    canvasEl.addEventListener('webglcontextrestored', () => {
      try {
        contextLost = false; sizeToStage(); draw(elapsed, 0);
        stage.classList.add('is-live'); syncLoop();
      } catch (_) {}
    });
    try {
      new ResizeObserver(() => {
        sizeToStage();
        if (reducedMotion) { try { renderer.render(scene, camera); } catch (_) {} }
      }).observe(stage);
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
      window.addEventListener('blur', () => { tgtX = tgtY = 0; });
      if (motionQuery.addEventListener) motionQuery.addEventListener('change', (e) => {
        reducedMotion = e.matches;
        if (reducedMotion) { tiltGroup.rotation.set(0, 0, 0); draw(elapsed, 0); }
        syncLoop();
      });
      if (fineQuery.addEventListener) fineQuery.addEventListener('change', (e) => {
        onFinePointer = e.matches && !reducedMotion;
        if (!onFinePointer) { tgtX = tgtY = 0; tiltGroup.rotation.set(0, 0, 0); }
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

fn layout(title: &str, active: &str, description: &str, body_class: &str, content: &str) -> String {
    let nav = [
        ("/dashboard", "Dashboard"),
        ("/receipts", "Receipts"),
        ("/docs", "Docs"),
    ]
    .into_iter()
    .map(|(href, label)| {
        let current = if active == href {
            " aria-current=\"page\""
        } else {
            ""
        };
        format!(
            "<a href=\"{href}\"{current}>{label}</a>",
            href = href,
            current = current,
            label = label
        )
    })
    .collect::<String>();

    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="description" content="{description}">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{description}">
<meta property="og:type" content="website">
<meta property="og:image" content="https://rackcite.sieralabs.com/assets/banner.jpg">
<meta name="twitter:card" content="summary_large_image">
<meta name="theme-color" content="#050607">
<link rel="icon" type="image/png" href="/assets/logo-mark.png">
<title>{title}</title>
<style>{css}</style>
</head>
<body class="{body_class}">
<a class="skip-link" href="#main">Skip to content</a>
<header class="site-header">
  <div class="container nav-inner">
    <a class="brand" href="/" aria-label="RackCite home">
      <span class="logo-tile"><img src="/assets/logo-mark.png" alt="" width="32" height="28"></span>
      <span class="brand-name">RackCite</span>
    </a>
    <nav class="nav-links" aria-label="Primary">{nav}</nav>
    <a class="btn btn-primary nav-cta" href="/api/replay">Free replay</a>
  </div>
</header>
<main id="main" class="container main-stack">
{content}
</main>
<footer class="site-footer">
  <div class="container footer-inner">
    <div class="footer-brand">
      <span class="footer-logo-tile"><img src="/assets/logo-mark.png" alt="RackCite logo"></span>
      <div><strong>RackCite</strong><p class="muted">Sourced comparable GPU quotes across the full catalog. Every price cited, paid per query via x402 on Monad.</p></div>
    </div>
    <div class="footer-links">
      <a href="/status">Status JSON</a>
      <a href="/openapi.json">OpenAPI</a>
      <a href="/api/receipts">Receipts JSON</a>
      <a href="/api/accuracy">Accuracy JSON</a>
    </div>
  </div>
</footer>
<script>{js}</script>
</body>
</html>"##,
        title = esc(title),
        description = esc(description),
        body_class = esc(body_class),
        css = CSS,
        js = JS,
        content = content
    )
}

pub(crate) fn landing_page(
    replay: &Value,
    snapshot_rows: &[QuoteRow],
    price_atomic: &str,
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
                r##"<article class="panel verdict-card" aria-labelledby="verdict-title">
  <div class="verdict-top">
    <div><span class="eyebrow eyebrow-lime">Cheapest comparable quote</span><h2 id="verdict-title">{winner} leads for {gpu} {variant} · {billing}</h2></div>
    <span class="badge badge-lime">Verdict</span>
  </div>
  <p class="snapshot-label">Example snapshot · checked {date} · not a live quote</p>
  <div class="verdict-metrics">
    <div class="metric"><span class="metric-label">Hourly rate</span><strong class="metric-value lime mono">{rate}<small>/h</small></strong><span class="metric-sub">{winner}</span></div>
    <div class="metric"><span class="metric-label">Total for {hours} hours</span><strong class="metric-value mono">{total}</strong><span class="metric-sub">{variant} · {billing}</span></div>
    <div class="metric"><span class="metric-label">Saves vs {runner}</span><strong class="metric-value lime mono">{savings}</strong><span class="metric-sub">vs {runner_total} ({runner})</span></div>
  </div>
  <p class="verdict-verbatim">{verbatim}</p>
  <div class="verdict-actions">
    <a class="btn btn-primary" href="/dashboard">Open preview console</a>
    <a class="btn btn-secondary" href="/api/replay">Inspect replay JSON</a>
    <a class="text-link" href="{quote_href}">Paid quote challenge (unpaid GET → 402)</a>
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
    let catalog_chips: String = catalog::gpu_list()
        .into_iter()
        .map(|g| {
            format!(
                "<a class=\"badge mono\" href=\"/dashboard?gpu={gpu}\">{label}</a>",
                gpu = esc(g),
                label = esc(g)
            )
        })
        .collect();

    let content = format!(
        r##"
<section class="hero">
  <div class="hero-copy">
    <div class="eyebrow-row"><span class="eyebrow">GPU rental intelligence for agents</span><span class="monad-badge mono">Monad · eip155:143</span></div>
    <h1>Know the cheapest <span class="lime-text">comparable</span> GPU quote before you rent.</h1>
    <p class="hero-wedge">Before an agent rents an H100, H200, B200, A100, RTX 4090, or any of the {gpu_count} GPU models ({variant_count} variants) in the RackCite catalog, it tells you which comparable quote is cheapest right now — same variant, same billing mode, every row sourced and timestamped — for 0.02 USDC via x402 on Monad. Explore the <a class="text-link" href="/api/catalog">full catalog JSON</a> or the <a class="text-link" href="/dashboard">preview console</a>.</p>
    <div class="cta-row">
      <a class="btn btn-primary" href="/dashboard">Preview console</a>
      <a class="btn btn-secondary" href="/api/replay">Free replay JSON</a>
      <a class="btn btn-ghost" href="{quote_href_esc}">Paid quote (0.02 USDC)</a>
    </div>
    <p class="hero-microcopy">No wallet connection on this site. Paid access runs over HTTP <code>402</code> with x402 v2 <code>exact</code>; unpaid calls receive payment requirements only.</p>
  </div>
  <div class="hero-stage" aria-hidden="true">
    <div class="hero-canvas" id="hero-canvas"></div>
    <div class="hero-fallback"><span></span><span></span><span></span><span></span><span></span><span></span></div>
    <div class="hero-chip hero-chip-a mono">H100 · SXM</div>
    <div class="hero-chip hero-chip-b mono">every row cited</div>
    <div class="hero-chip hero-chip-c mono">0.02 USDC / query</div>
  </div>
</section>
<script type="module">{hero_js}</script>

{verdict_body}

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
    <li class="panel step-card"><span class="step-num mono">03 · PAY</span><h3>Pay the 402</h3><p><code>GET /api/quote → 402 → 0.02 USDC</code></p><p class="muted">x402 v2 exact on Monad. No account, no API key.</p></li>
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
  <div class="section-heading"><div><span class="eyebrow">Price ladder</span><h2 id="pricing-title">Free verdict. Cited ranking per query.</h2></div></div>
  <ol class="steps-grid">
    <li class="panel step-card"><span class="step-num mono">FREE</span><h3>Preview verdict</h3><p class="price-cell mono">$0</p><p class="muted">Real cheapest comparable provider, $/h, total, savings. Ranking and sources locked.</p></li>
    <li class="panel step-card"><span class="step-num mono">PAID</span><h3>Full cited ranking</h3><p class="price-cell mono">0.02 USDC</p><p class="muted">Every comparable + rejected row, sourceUrl, sourcePassage, snapshotHash, receipt.</p></li>
    <li class="panel step-card"><span class="step-num mono">LATER</span><h3>History + alerts</h3><p class="price-cell mono">not live</p><p class="muted">Dated fixings and price-drop alerts are planned, not sold today.</p></li>
  </ol>
  <p class="muted"><strong>Why Monad:</strong> sub-second finality makes per-call x402 settlement feel like an ordinary API round trip, and agents pay in the same USDC used across Monad DeFi — no account or API key on either side.</p>
</section>

<section class="section-block" aria-labelledby="catalog-title">
  <div class="section-heading"><div><span class="eyebrow">GPU catalog</span><h2 id="catalog-title">{gpu_count} GPU models · {variant_count} variants</h2></div><a class="text-link mono" href="/api/catalog">/api/catalog</a></div>
  <p class="muted">Live RunPod and Vast.ai pricing where mapped, plus curated Lambda 1x GPU snapshots. Every comparison stays comparable-only: exact variant and billing match, sourced and timestamped. Pick a model to open it in the console.</p>
  <div class="panel">
    <div class="chip-grid">{catalog_chips}</div>
  </div>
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
  <figure class="panel banner-card">
    <img src="/assets/banner.jpg" alt="Cheapest H100 Rentals, Every Price Cited — x402 0.02 USDC per query" width="1600" height="900">
    <figcaption>One price per sourced query. Every accepted row cites its provider passage, source URL, timestamp, and recomputable SHA-256 hash.</figcaption>
  </figure>
  <div class="panel curl-card">
    <span class="eyebrow">Try it from your terminal</span>
    <h2>Free replay first. Paid data on 402.</h2>
    {curl_replay}
    {curl_challenge}
    <div class="cta-row">
      <a class="btn btn-secondary" href="/dashboard">Preview console</a>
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
    );

    layout(
        "RackCite — Cheapest comparable GPU quotes, cited",
        "",
        "Before an agent rents a GPU, RackCite compares only matching GPU variant and billing quotes — every row sourced, timestamped, and settled via x402 on Monad.",
        "landing-page",
        &content,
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

/// Pure full-page dashboard renderer around an already-rendered preview fragment.
pub(crate) fn dashboard_page(
    raw_query: Option<&str>,
    status: &Value,
    fragment: (StatusCode, String),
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
    let form = format!(
        r##"<form class="panel console-form" method="get" action="/dashboard" data-preview-form novalidate>
  <div class="form-head"><div><span class="eyebrow">Limited preview console</span><h2>Shape your quote request</h2></div><span class="badge mono">GET /dashboard</span></div>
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

    let content = format!(
        r##"<section class="page-head">
  <span class="eyebrow">Dashboard</span>
  <h1>Real cheapest verdict. Other prices and sources locked.</h1>
  <p class="lead">The free preview runs the same comparison engine as paid <code>/api/quote</code> and shows the real cheapest comparable quote for your exact GPU, variant, hours, and billing — hourly rate, total, and savings. Full ranking, other provider prices, source URLs, passages, and hashes stay locked until x402 settlement.</p>
</section>
{form}
<div id="preview-result" class="preview-result" aria-live="polite">{fragment_html}</div>
<section class="section-block" aria-labelledby="dash-status-title">
  <div class="section-heading"><div><span class="eyebrow">Runtime configuration</span><h2 id="dash-status-title">Provider status</h2></div><a class="text-link" href="/status">Status JSON</a></div>
  <div class="status-chip-grid">{chips}</div>
  <p class="muted small-note">Statuses come from <code>combined_status_json()</code> environment presence only. They do not prove credits, live RPC health, or active third-party integrations.</p>
</section>"##,
        form = form,
        fragment_html = fragment_html,
        chips = render_status_summary(status),
    );

    (
        code,
        layout(
            "Dashboard — RackCite preview console",
            "/dashboard",
            "Run a free limited GPU quote preview showing the real cheapest comparable verdict across the catalog, and open an unpaid x402 402 challenge.",
            "dashboard-page",
            &content,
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
        format!(
            r##"<section class="panel preview-panel" data-verdict-key="{verdict_key}" aria-labelledby="preview-heading">
    <div class="preview-head">
      <div><span class="eyebrow eyebrow-lime">Free limited preview · Real cheapest verdict</span><h2 id="preview-heading">{cheapest} leads for {gpu} {variant} · {billing}</h2></div>
      <span class="badge mono">{gpu} · {variant} · {hours}h · {billing}</span>
    </div>
    <p class="snapshot-label">Comparison result from the real quote engine — only the cheapest comparable row is shown in the free preview.</p>
    <div class="verdict-metrics">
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
    <p class="muted">The free preview is limited to the real cheapest comparable verdict above. These items require paid <code>GET /api/quote</code> (0.02 USDC via x402 on <code>eip155:143</code>):</p>
    <ul class="passage-list plain-list">{locked_items}</ul>
  </section>

  <aside class="paid-panel panel" aria-labelledby="paid-title">
    <div class="paid-main">
      <span class="eyebrow">Unlock exact sourced prices</span>
      <h3 id="paid-title">Paid comparison via x402</h3>
      <p>Get live/current sourced comparable rows, exact passages, verifiable hashes, and a settlement receipt. This page never connects a wallet or initiates payment.</p>
      <div class="paid-terms">
        <div><span>Price</span><strong class="mono lime-text">0.02 USDC</strong></div>
        <div><span>Atomic amount</span><strong class="mono">{price_atomic} atomic</strong></div>
        <div><span>Network</span><strong class="mono">eip155:143</strong> <span class="monad-badge">Monad</span></div>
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

pub(crate) fn receipts_page(receipts: &[Receipt], _price_atomic: &str) -> String {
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
                "<span class=\"mono wrap-anywhere\">{}</span>",
                esc(&r.tx_hash)
            )
        };
        rows.push_str(&format!(
            r##"<tr>
  <td data-label="Status">{status}</td>
  <td data-label="ID" class="mono small-mono wrap-anywhere">{id}</td>
  <td data-label="txHash">{tx}</td>
  <td data-label="Payer">{payer}</td>
  <td data-label="Amount" class="mono">{amount}</td>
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
        r##"<section class="page-head">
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

    layout(
        "Receipts — RackCite settlement ledger",
        "/receipts",
        "Mainnet x402 settlement receipts and attempts, plus a clearly labelled Monad testnet-only proof.",
        "receipts-page",
        &content,
    )
}

pub(crate) fn receipts_error_page() -> String {
    layout(
        "Receipts unavailable — RackCite",
        "/receipts",
        "The receipts store could not be read.",
        "receipts-page",
        "<section class=\"panel error-panel\" role=\"alert\"><div class=\"error-icon mono\">500</div><div><span class=\"eyebrow\">receipts_unavailable</span><h1>Receipts store unavailable</h1><p class=\"muted\">RackCite could not read the receipts store. No receipt or payment status is inferred from this error. JSON clients also receive HTTP 500 <code>receipts_unavailable</code> from <a href=\"/api/receipts\">/api/receipts</a>.</p></div></section>",
    )
}

pub(crate) fn perks_page(status: &Value, accuracy: &Value) -> String {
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
  </div>
  <p class="muted small-note">Model accuracy stays <code>null</code> until real model outputs are scored. Without keys, pass status is <code>pending-approval</code> (a configured key only changes the label to <code>configured</code> until outputs are measured). Inference passes are not wired into quote pricing.</p>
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
    );

    layout(
        "Perks & integrations — RackCite",
        "/perks",
        "Honest environment-presence status for RPC, inference, analytics, and research-gateway integrations.",
        "perks-page",
        &content,
    )
}

pub(crate) fn docs_page(accuracy: &Value, price_atomic: &str) -> String {
    let endpoints = [
        ("GET", "/", "Free", "text/html", "Premium landing page with replay verdict, comparable/rejected tables, gateway evidence, and 402 explainer."),
        ("GET", "/dashboard", "Free", "text/html", "Limited preview console form (fixed on-demand billing, inline hours validation, GPU change preserving hours) and server-rendered real cheapest verdict with locked ranking/sources and paid panel (HTTP 400 with rendered error panel on invalid parameters)."),
        ("GET", "/partials/preview", "Free", "text/html fragment", "Limited preview verdict fragment for progressive enhancement: real cheapest comparable verdict, locked items list, and paid panel; HTTP 200 on valid params, HTTP 400 with error fragment on invalid params."),
        ("GET", "/receipts", "Free", "text/html or application/json", "Content-negotiated receipts page or unchanged {receipts:[...]} JSON; ?format=html / ?format=json override Accept."),
        ("GET", "/api/receipts", "Free", "application/json", "Always returns {receipts:[...]} JSON (or 500 receipts_unavailable), regardless of Accept."),        ("GET", "/docs", "Free", "text/html", "This human-readable HTML API and UI documentation."),
        ("GET", "/openapi.json", "Free", "application/json", "OpenAPI 3.1 machine-readable specification."),
        ("GET", "/api/preview", "Free", "application/json", "Free limited preview JSON (limited: true): real cheapest comparable verdict and cheapest row only (provider, pricePerHourUsd, totalUsd, checkedAt, sourceType, comparable); full ranking, other provider prices, and source details locked."),
        ("GET", "/api/catalog", "Free", "application/json", "GPU and variant catalog ({gpus:[{gpu,variants:[{variant,memoryGb,liveProviders,curatedProviders}]}],count,variantCount,notes}); liveProviders lists live RunPod/Vast.ai mappings, curatedProviders lists sourced snapshot providers per gpu+variant, Lambda is curated-snapshot only where listed."),
        ("GET", "/api/replay", "Free", "application/json", "Deterministic 168h H100 SXM on-demand example snapshot checked 2026-12-24 with exact passages, hashes, rejectedQuotes, and proof links."),
        ("GET", "/api/quote", "0.02 USDC x402", "application/json", "Paid comparison; unpaid GET returns HTTP 402 + PAYMENT-REQUIRED. Settled responses include receipt and PAYMENT-RESPONSE."),
        ("GET", "/status", "Free", "application/json", "combined_status_json(): perk keys plus inference, analytics, and researchGateway (env presence only)."),
        ("GET", "/api/accuracy", "Free", "application/json", "Live accuracy_report(): deterministic baseline metrics and model status with modelAccuracy null until measured."),
        ("GET", "/health", "Free", "application/json", "Liveness check {\"ok\":true,\"service\":\"rackcite\"}."),
        ("POST", "/admin/refresh-snapshot", "Admin token", "application/json", "Manual fail-soft refresh of Lambda SXM and Vast.ai typical rows; x-admin-token or Authorization: Bearer."),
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
        ("400", "invalid_parameters", "Query validation failed on /api/preview, /api/quote, /dashboard, or /partials/preview (gpu not in catalog, variant not allowed for that gpu, bad hours/billing, or duplicate parameter). Message lists allowed GPUs or allowed variants for the chosen GPU. Quote rejects before 402 payment."),
        ("400", "invalid_payment_signature", "/api/quote PAYMENT-SIGNATURE header was missing/oversized for decoding, not valid base64, not JSON, or not an object."),
        ("402", "Payment required (body field error)", "Unpaid or denied /api/quote. Carries base64 PAYMENT-REQUIRED header and matching JSON body (x402Version 2, scheme exact, network eip155:143, amount 20000). Facilitator verify/settle failure also fails closed with 402 and no quote data."),
        ("401", "unauthorized", "POST /admin/refresh-snapshot called with missing or wrong x-admin-token / Bearer token."),
        ("503", "admin_not_configured", "POST /admin/refresh-snapshot called when SNAPSHOT_ADMIN_TOKEN is not configured on the server."),
        ("404", "not_found", "Unknown route; JSON body {error:\"not_found\", message:\"Route not found\"}."),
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
    <p class="docs-nav-group">API Reference</p>
    <a href="#endpoints" data-search="endpoint reference routes api quote preview replay receipts status health openapi">Endpoint Reference</a>
    <a href="#parameters" data-search="parameters validation gpu hours variant billing">Parameters &amp; Validation</a>
    <a href="#errors" data-search="error codes 400 402 401 404 500 invalid">Error Codes</a>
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
  <p class="docs-side-note mono">0.02 USDC · Monad eip155:143<br>x402 v2 · scheme exact</p>
</aside>
<div class="docs-main">
<section class="page-head docs-hero" id="overview">
  <span class="eyebrow">Documentation</span>
  <h1>RackCite API &amp; agent guide</h1>
  <p class="lead">Sourced comparable GPU rental quotes across {gpu_count} catalog GPU models ({variant_count} variants) paid per request via x402 on Monad mainnet. Machine-readable OpenAPI 3.1: <a class="text-link" href="/openapi.json">/openapi.json</a>; GPU catalog JSON: <a class="text-link" href="/api/catalog">/api/catalog</a>.</p>
  <div class="cta-row"><a class="btn btn-primary" href="/api/replay">Free /api/replay</a><a class="btn btn-secondary" href="/dashboard">Dashboard</a></div>
</section>

<section class="section-block" id="x402-flow" aria-labelledby="flow-title">
  <div class="section-heading"><div><span class="eyebrow">Payment protocol</span><h2 id="flow-title">x402 v2 exact flow</h2></div><span class="monad-badge mono">Monad eip155:143</span></div>
  <div class="prose-panel panel">
    <p>Paid endpoint: <code>GET /api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand</code>. Price is <strong>0.02 USDC</strong> (<code>{price_atomic}</code> atomic units, 6 decimals) on Monad mainnet <code>eip155:143</code>, scheme <code>exact</code>. USDC asset <code>0x754704Bc059F8C67012fEd69BC8A327a5aafb603</code>, EIP-712 domain <code>name: "USDC"</code>, <code>version: "2"</code>, maxTimeoutSeconds 300.</p>
    <ol class="doc-steps">
      <li><strong>Unpaid request:</strong> receive HTTP <code>402</code> with base64 <code>PAYMENT-REQUIRED</code> header and a matching JSON body containing <code>x402Version: 2</code> and <code>accepts</code> requirements.</li>
      <li><strong>Sign:</strong> build and sign the EIP-712 USDC payment payload with an x402 client, then retry with header <code>PAYMENT-SIGNATURE: base64(JSON.stringify(paymentPayload))</code>.</li>
      <li><strong>Verify and settle:</strong> RackCite posts <code>x402Version: 2</code>, <code>paymentPayload</code>, and <code>paymentRequirements</code> to the facilitator <code>/verify</code> and <code>/settle</code> endpoints. It fails closed: any verify/settle failure or non-success returns another <code>402</code> and never returns paid quotes.</li>
      <li><strong>Settled response:</strong> returns the comparison JSON plus a <code>receipt</code> object, and the base64 <code>PAYMENT-RESPONSE</code> header carries the facilitator settle result. Before settling, a <code>settlement_attempted</code> record is persisted so ambiguous timeouts can be reconciled.</li>
    </ol>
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
      <li><strong>Lambda curated snapshots</strong> come from <code>https://lambda.com/pricing</code> (<code>sourceType: curated</code>, <code>sourcePassageKind: provider-page</code>): existing H100 SXM $4.89 / PCIe $3.79 rows, plus 1x GPU rows checked 2026-12-24T13:50:00Z for B200 SXM ($7.99), GH200 standard ($2.59), A100 SXM-40GB ($1.99), A100 PCIe-40GB ($1.99), A10 standard ($1.29), RTXA6000 standard ($1.09), and QuadroRTX6000 standard ($0.69). Lambda has no live API fetch here — these are point-in-time curated snapshots (and gateway-refreshed H100 SXM evidence when configured). Research-gateway refreshed rows overlay on <code>provider + gpu + variant + billing</code>; live RunPod and live Vast.ai rows also replace only matching <code>provider + gpu + variant + billing</code> rows. Their <code>checkedAt</code> and the gateway fields in <code>/status</code> (<code>refreshIntervalSecs</code>, <code>lastUpdatedAt</code>, <code>attempts</code>) report when content was pulled. Failed fetches are fail-soft and keep previous/curated rows. Totals cover GPU time only and exclude storage, egress, and taxes.</li>
      <li><strong>Curated-only models / variants:</strong> variants with neither <code>runpod_id</code> nor <code>vast_name</code> (<code>GH200 standard</code>, <code>A10 standard</code>, <code>A100 PCIe-40GB</code>) are curated-only (Lambda snapshot rows above). Variants with no matching live or sourced curated row return an empty ranked <code>quotes</code> array (<code>cheapestProvider: null</code>) rather than an invented price. Prices are never fabricated from catalog memory or GPU names.</li>
    </ul>
    <p>Live links: replay <a class="text-link" href="https://rackcite.sieralabs.com/api/replay">https://rackcite.sieralabs.com/api/replay</a>, unpaid mainnet quote challenge <a class="text-link mono wrap-anywhere" href="https://rackcite.sieralabs.com/api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand">https://rackcite.sieralabs.com/api/quote?gpu=H100&amp;hours=168&amp;variant=SXM&amp;billing=on-demand</a> (unpaid GET returns HTTP 402 x402 on Monad mainnet eip155:143 for 0.02 USDC; no mainnet payment claimed), receipts <a class="text-link" href="https://rackcite.sieralabs.com/receipts">https://rackcite.sieralabs.com/receipts</a>.</p>
  </div>
</section>

<section class="section-block" id="receipts-negotiation" aria-labelledby="receipts-doc-title">
  <div class="section-heading"><div><span class="eyebrow">Content negotiation</span><h2 id="receipts-doc-title">Receipts: HTML vs JSON</h2></div></div>
  <div class="prose-panel panel">
    <ul>
      <li><code>GET /receipts</code> returns HTML only when the <code>Accept</code> header contains <code>text/html</code> AND does <strong>not</strong> contain <code>application/json</code>. Otherwise it returns the unchanged JSON object <code>{{"receipts": [...]}}</code> (curl’s default <code>Accept: */*</code> gets JSON).</li>
      <li><code>/receipts?format=json</code> forces JSON and <code>/receipts?format=html</code> forces HTML regardless of <code>Accept</code>.</li>
      <li><code>GET /api/receipts</code> always returns JSON (<code>{{"receipts": [...]}}</code>) and ignores content negotiation.</li>
      <li>Each <code>Receipt</code> has <code>id</code>, <code>txHash</code> (empty string until assigned), <code>payer</code> (string or null), <code>amount</code> (atomic units string), <code>network</code>, <code>asset</code>, <code>resource</code>, <code>settledAt</code>, and <code>status</code>. Status values include <code>settled</code>, <code>settlement_attempted</code>, <code>settlement_unknown:&lt;attemptId&gt;</code>, and <code>settlement_pending:&lt;attemptId&gt;</code> for reconciliation.</li>
      <li>Receipts storage is file-backed (<code>RECEIPTS_FILE</code>) and single-writer. Read failures return HTTP 500 <code>receipts_unavailable</code>.</li>
    </ul>
  </div>
</section>

<section class="section-block" id="accuracy-honesty" aria-labelledby="acc-doc-title">
  <div class="section-heading"><div><span class="eyebrow">Measurement integrity</span><h2 id="acc-doc-title">Accuracy honesty</h2></div></div>
  <div class="prose-panel panel">
    <p><code>/api/accuracy</code> scores a <strong>deterministic string parser</strong> (<code>{method}</code>) against {cases} human-transcribed template cases. Current baseline overall field accuracy is <code>{overall}</code>, case exact match <code>{exact}</code>, and <code>isModelAccuracy: {is_model}</code>. These fixed-template scores do not measure LLM quality.</p>
    <p>Two independent model passes exist in <code>src/inference.rs</code>: Fortytwo (extractor, <code>FORTYTWO_API_KEY</code>) and Z.ai (exception transcriber, <code>ZAI_API_KEY</code>). Pass 2 never sees pass 1 output and neither is a fallback for the other. Model fields currently report <code>status: "pending-approval"</code> when a key is unset (<code>configured</code> when a key exists) and <strong><code>modelAccuracy</code> stays <code>null</code></strong> until real model outputs are scored. Model accuracy is never fabricated, and inference passes are not wired into <code>/api/quote</code> prices.</p>
  </div>
</section>

<section class="section-block" id="configuration-status" aria-labelledby="configuration-doc-title">
  <div class="section-heading"><div><span class="eyebrow">Configuration status</span><h2 id="configuration-doc-title">Configuration status honesty</h2></div></div>
  <div class="prose-panel panel">
    <p><code>/status</code> reports environment variable presence only. Status labels: <code>configured</code> (variable present), <code>public-fallback</code> (QuickNode/Alchemy unset; public RPC used), <code>pending-approval</code> (Chainstack/Fortytwo/Z.ai key or URL unset), and <code>pending-key</code> (PostHog or unconfigured research gateway key missing). Status endpoints never return env values, API keys, or admin tokens. They do not probe live endpoints and do not prove third-party approval, credits, balances, or active integrations.</p>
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
        curl_status = code_block("Perk & gateway status", "curl -s https://rackcite.sieralabs.com/status"),
        curl_accuracy = code_block("Accuracy report", "curl -s https://rackcite.sieralabs.com/api/accuracy"),
        error_rows = error_rows,
        method = esc(str_at(baseline, "method")),
        cases = metrics.get("caseCount").and_then(Value::as_u64).unwrap_or(0),
        overall = esc(&metrics["overallFieldAccuracy"].to_string()),
        exact = esc(&metrics["caseExactMatchRate"].to_string()),
        is_model = baseline["isModelAccuracy"].as_bool().unwrap_or(false),
        tx = TESTNET_TX,
        receipt_id = TESTNET_RECEIPT_ID,
        explorer = TESTNET_EXPLORER_URL,
    );

    layout(
        "API Documentation — RackCite",
        "/docs",
        "RackCite x402 v2 payment flow, endpoint reference, validation, snapshot hashes, receipts negotiation, and honest accuracy/perk semantics.",
        "docs-page",
        &content,
    )
}

const CSS: &str = r#"
:root {
  color-scheme: dark;
  --bg: #050607;
  --panel: #0D0F12;
  --panel-raised: #12151B;
  --line: rgba(255, 255, 255, .09);
  --line-strong: rgba(255, 255, 255, .17);
  --text: #F3F5F8;
  --muted: #9CA5B3;
  --dim: #707988;
  --lime: #A3E635;
  --lime-soft: rgba(163, 230, 53, .10);
  --lime-line: rgba(163, 230, 53, .28);
  --violet: #836EF9;
  --violet-soft: rgba(131, 110, 249, .15);
  --danger: #FCA5A5;
  --amber: #FBBF24;
  --sans: Inter, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  --mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", monospace;
  --radius: 16px;
}
*, *::before, *::after { box-sizing: border-box; }
[hidden] { display: none !important; }
html { background: var(--bg); overflow-x: clip; scroll-behavior: smooth; }
body {
  margin: 0;
  background:
    radial-gradient(900px 480px at 78% -8%, rgba(131, 110, 249, .10), transparent 65%),
    radial-gradient(780px 460px at 12% 0%, rgba(163, 230, 53, .07), transparent 62%),
    var(--bg);
  color: var(--text);
  font-family: var(--sans);
  font-size: 15px;
  line-height: 1.6;
  max-width: 100%;
  overflow-x: clip;
  -webkit-font-smoothing: antialiased;
}
img { max-width: 100%; height: auto; display: block; }
a { color: inherit; text-decoration: none; }
p a, li a, dd a { color: var(--lime); text-decoration: underline; text-underline-offset: 3px; }
a.text-link, a.btn, .nav-links a, .brand { text-decoration: none; }
.hero-wedge .text-link, .lead .text-link, .prose-panel p .text-link, .prose-panel li .text-link, .step-card p a, .testnet-card p .text-link, .rejected-table p a { display: inline; min-height: 0; font-weight: 600; text-decoration: underline; text-underline-offset: 3px; }
.hero-wedge .text-link:hover, .lead .text-link:hover, .prose-panel .text-link:hover, .testnet-card p .text-link:hover { text-decoration: underline; }
a.text-link:hover, .nav-links a:hover { color: var(--lime); }
h1, h2, h3 { margin: 0 0 .5em; font-weight: 700; letter-spacing: -.025em; line-height: 1.12; }
h1 { font-size: clamp(2.15rem, 5vw, 4.15rem); letter-spacing: -.045em; max-width: 15ch; }
.page-head h1 { font-size: clamp(2rem, 4.3vw, 3.35rem); max-width: 19ch; }
h2 { font-size: clamp(1.35rem, 2.4vw, 1.85rem); }
h3 { font-size: 1.05rem; }
p { margin: 0 0 1em; }
code, pre, .mono { font-family: var(--mono); font-variant-numeric: tabular-nums; }
code { font-size: .9em; color: #D8DEE9; }
p code, li code, td code, dd code { background: rgba(255,255,255,.05); border: 1px solid var(--line); border-radius: 5px; padding: .08em .35em; }
pre code { background: none; border: 0; padding: 0; color: #DCE4EE; font-size: .85rem; }
pre { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; word-break: break-word; }
.wrap-anywhere { overflow-wrap: anywhere; word-break: break-word; }
.muted { color: var(--muted); }
.small-note { font-size: .84rem; }
.lime-text, .lime { color: var(--lime); }
.container { width: min(1180px, calc(100% - 40px)); margin-inline: auto; }
.main-stack { display: grid; gap: 48px; padding-block: 34px 72px; scroll-margin-top: 96px; }
.main-stack > *, .section-block, .panel { min-width: 0; }
.skip-link { position: absolute; left: -9999px; top: 0; background: var(--lime); color: #090B0E; padding: 10px 16px; font-weight: 700; z-index: 100; }
.skip-link:focus { left: 12px; top: 12px; }
:focus-visible { outline: 2px solid var(--lime); outline-offset: 3px; border-radius: 6px; }

.site-header { position: sticky; top: 0; z-index: 40; background: rgba(5, 6, 7, .86); backdrop-filter: blur(16px); border-bottom: 1px solid var(--line); }
.nav-inner { min-height: 72px; display: flex; align-items: center; justify-content: space-between; gap: 16px; flex-wrap: wrap; padding-block: 8px; }
.brand { display: inline-flex; align-items: center; gap: 11px; min-height: 44px; font-weight: 750; letter-spacing: -.02em; font-size: 1.1rem; flex-shrink: 0; }
.logo-tile { width: 42px; height: 42px; border-radius: 11px; background: #fff; display: grid; place-items: center; box-shadow: 0 0 0 1px rgba(255,255,255,.14); flex-shrink: 0; }
.logo-tile img { width: 30px; height: 27px; object-fit: contain; }
.nav-links { display: flex; align-items: center; flex-wrap: wrap; gap: 2px; }
.nav-links a { min-height: 44px; display: inline-flex; align-items: center; padding: 0 13px; border-radius: 9px; color: var(--muted); font-size: .92rem; transition: color .16s ease, background .16s ease; }
.nav-links a:hover, .nav-links a[aria-current="page"] { color: var(--text); background: rgba(255,255,255,.05); }
.btn { min-height: 44px; display: inline-flex; align-items: center; justify-content: center; gap: 8px; padding: 10px 18px; border-radius: 10px; font-weight: 650; font-size: .92rem; border: 1px solid transparent; cursor: pointer; transition: transform .16s ease, background .16s ease, border-color .16s ease; font-family: var(--sans); text-align: center; }
.btn:hover { transform: translateY(-1px); }
.btn-primary { background: var(--lime); color: #0B1006; }
.btn-primary:hover { background: #B6F09C; }
.btn-secondary { background: var(--panel-raised); color: var(--text); border-color: var(--line-strong); }
.btn-secondary:hover { border-color: rgba(163,230,53,.45); }
.btn-ghost { background: transparent; color: var(--text); border-color: var(--line); }
.btn-ghost:hover { background: rgba(255,255,255,.04); border-color: var(--line-strong); }
.btn-compact { padding: 8px 13px; font-size: .84rem; flex-shrink: 0; }
.btn:disabled { opacity: .72; cursor: wait; transform: none; }
.btn.is-loading::before { content: ""; width: 14px; height: 14px; border: 2px solid rgba(11,16,6,.28); border-top-color: #0B1006; border-radius: 50%; animation: spin .75s linear infinite; flex-shrink: 0; }
@keyframes spin { to { transform: rotate(360deg); } }
.nav-cta { min-height: 44px; padding-block: 7px; }

.hero { padding-top: 18px; display: grid; grid-template-columns: minmax(0, 1.04fr) minmax(340px, .96fr); gap: clamp(24px, 4vw, 48px); align-items: center; }
.eyebrow-row { display: flex; align-items: center; flex-wrap: wrap; gap: 10px; margin-bottom: 22px; }
.eyebrow { display: inline-block; font-family: var(--mono); font-size: .72rem; letter-spacing: .12em; text-transform: uppercase; color: var(--muted); margin-bottom: 10px; }
.eyebrow-lime { color: var(--lime); }
.monad-badge { display: inline-flex; align-items: center; gap: 6px; width: fit-content; background: var(--violet-soft); color: #C4B8FF; border: 1px solid rgba(131,110,249,.36); padding: 4px 10px; border-radius: 999px; font-size: .75rem; font-weight: 600; }
.hero h1 { max-width: 17ch; margin-bottom: 24px; }
.hero-wedge { font-size: clamp(1.04rem, 1.8vw, 1.24rem); line-height: 1.58; color: #D2D8E2; max-width: 880px; margin-bottom: 28px; }
.cta-row { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
.hero-microcopy { color: var(--muted); font-size: .86rem; margin-top: 18px; max-width: 760px; }
.hero-copy > * { animation: rise .55s cubic-bezier(.22,.8,.3,1) both; }
.hero-copy > *:nth-child(2) { animation-delay: .07s; }
.hero-copy > *:nth-child(3) { animation-delay: .14s; }
.hero-copy > *:nth-child(4) { animation-delay: .21s; }
.hero-copy > *:nth-child(5) { animation-delay: .28s; }
.hero-stage { position: relative; min-height: 440px; border: 1px solid var(--line-strong); border-radius: 20px; overflow: hidden; isolation: isolate;
  background:
    radial-gradient(520px 320px at 72% 18%, rgba(131,110,249,.20), transparent 65%),
    radial-gradient(460px 300px at 18% 88%, rgba(163,230,53,.13), transparent 62%),
    linear-gradient(160deg, #0D1016 0%, #07090C 58%, #050607 100%);
  box-shadow: 0 30px 80px rgba(0,0,0,.5), inset 0 1px 0 rgba(255,255,255,.06);
  animation: rise .65s cubic-bezier(.22,.8,.3,1) .12s both; }
.hero-stage::before { content: ""; position: absolute; inset: 0; z-index: 0;
  background:
    linear-gradient(rgba(255,255,255,.045) 1px, transparent 1px),
    linear-gradient(90deg, rgba(255,255,255,.045) 1px, transparent 1px);
  background-size: 44px 44px;
  -webkit-mask-image: radial-gradient(75% 75% at 50% 45%, #000 30%, transparent 100%);
  mask-image: radial-gradient(75% 75% at 50% 45%, #000 30%, transparent 100%); }
.hero-canvas { position: absolute; inset: 0; z-index: 1; opacity: 0; transition: opacity .9s ease; }
.hero-canvas canvas { display: block; width: 100%; height: 100%; }
.hero-stage.is-live .hero-canvas { opacity: 1; }
.hero-fallback { position: absolute; z-index: 1; left: 50%; top: 50%; width: min(62%, 320px); transform: translate(-50%,-50%) perspective(700px) rotateY(-18deg) rotateX(4deg); display: grid; gap: 9px; transition: opacity .6s ease; }
.hero-fallback span { height: 34px; border-radius: 7px; border: 1px solid rgba(255,255,255,.13);
  background: linear-gradient(90deg, rgba(163,230,53,.55) 0 34%, rgba(255,255,255,.05) 34% 100%), linear-gradient(180deg, #171C25, #0B0E13);
  box-shadow: 0 10px 24px rgba(0,0,0,.45); animation: rack-pulse 2.6s ease-in-out infinite; }
.hero-fallback span:nth-child(even) { background: linear-gradient(90deg, rgba(131,110,249,.6) 0 34%, rgba(255,255,255,.05) 34% 100%), linear-gradient(180deg, #171C25, #0B0E13); animation-delay: .35s; }
.hero-fallback span:nth-child(3) { animation-delay: .7s; }
.hero-stage.is-live .hero-fallback { opacity: 0; }
@keyframes rack-pulse { 0%, 100% { filter: brightness(1); } 50% { filter: brightness(1.35); } }
.hero-chip { position: absolute; z-index: 2; font-size: .72rem; letter-spacing: .04em; color: #DCE4EE;
  background: rgba(9,11,14,.72); border: 1px solid rgba(255,255,255,.16); border-radius: 999px;
  padding: 6px 12px; backdrop-filter: blur(8px); box-shadow: 0 10px 26px rgba(0,0,0,.45);
  animation: chip-float 5.5s ease-in-out infinite; white-space: nowrap; }
.hero-chip-a { top: 18px; left: 18px; color: var(--lime); border-color: var(--lime-line); }
.hero-chip-b { top: 18px; right: 18px; animation-delay: 1.2s; }
.hero-chip-c { bottom: 18px; right: 18px; color: #CFC5FF; border-color: rgba(131,110,249,.45); animation-delay: 2.1s; }
@keyframes chip-float { 0%, 100% { transform: translateY(0); } 50% { transform: translateY(-6px); } }
.reveal-init { opacity: 0; transform: translateY(16px); }
.reveal-in { opacity: 1; transform: none; transition: opacity .65s ease, transform .65s cubic-bezier(.22,.8,.3,1); }


.panel { background: var(--panel); border: 1px solid var(--line); border-radius: var(--radius); padding: 24px; }
.verdict-card { border-color: var(--lime-line); background: linear-gradient(135deg, rgba(163,230,53,.075), rgba(13,15,18,.96) 48%), var(--panel); animation: rise .45s ease-out both; }
.verdict-top, .section-heading, .preview-head, .perk-head, .form-head, .evidence-head, .testnet-badge-row { display: flex; justify-content: space-between; align-items: flex-start; flex-wrap: wrap; gap: 14px; }
.verdict-top h2 { margin-bottom: 0; font-size: clamp(1.3rem, 2.4vw, 1.85rem); }
.badge { display: inline-flex; align-items: center; border: 1px solid var(--line-strong); border-radius: 999px; padding: 4px 11px; font-size: .75rem; color: #CBD3DF; background: rgba(255,255,255,.035); }
.chip-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(142px, 1fr)); gap: 8px; }
.chip-grid .badge { min-height: 44px; justify-content: center; padding: 6px 10px; font-size: .74rem; text-align: center; transition: border-color .16s ease, color .16s ease, background .16s ease; }
.chip-grid .badge:hover { color: var(--lime); border-color: var(--lime-line); background: var(--lime-soft); }
.badge-lime { color: var(--lime); border-color: var(--lime-line); background: var(--lime-soft); }
.badge-violet { color: #CFC5FF; border-color: rgba(131,110,249,.42); background: var(--violet-soft); letter-spacing: .08em; font-weight: 700; }
.mini-badge { display: inline-flex; font-size: .68rem; color: var(--lime); background: var(--lime-soft); border: 1px solid var(--lime-line); padding: 2px 7px; border-radius: 6px; margin-top: 6px; width: fit-content; }
.snapshot-label { margin-top: 12px; color: var(--muted); font-family: var(--mono); font-size: .8rem; }
.verdict-metrics { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 14px; margin-block: 20px; }
.metric { background: rgba(5,6,7,.58); border: 1px solid var(--line); border-radius: 12px; padding: 18px; display: flex; flex-direction: column; min-width: 0; }
.metric-label { color: var(--muted); font-size: .8rem; margin-bottom: 6px; }
.metric-value { font-size: clamp(1.7rem, 3.4vw, 2.45rem); line-height: 1.15; letter-spacing: -.03em; }
.metric-value small, .price-cell small, .evidence-price small { font-size: .42em; color: var(--muted); font-weight: 500; margin-left: 3px; }
.metric-sub { color: var(--muted); font-size: .78rem; margin-top: 8px; overflow-wrap: anywhere; }
.verdict-verbatim { font-size: 1.02rem; color: #E4E9F1; max-width: 900px; }
.verdict-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 10px; margin-top: 18px; }

.section-block { display: grid; gap: 16px; }
.section-heading { align-items: flex-end; }
.section-heading h2 { margin-bottom: 0; }
.section-note { margin: 0; color: var(--muted); font-family: var(--mono); font-size: .82rem; }
.muted-section { opacity: .92; }
.muted-panel { background: #0A0C0F; }
.table-panel { padding: 0; overflow-x: auto; max-width: 100%; }
.flush-table { background: rgba(5,6,7,.4); border: 1px solid var(--line); border-radius: 12px; }
.data-table { width: 100%; border-collapse: collapse; text-align: left; table-layout: auto; }
.data-table th { font-family: var(--mono); font-weight: 600; font-size: .7rem; text-transform: uppercase; letter-spacing: .08em; color: var(--muted); background: rgba(255,255,255,.025); padding: 13px 14px; border-bottom: 1px solid var(--line); white-space: nowrap; }
.data-table td { padding: 15px 14px; border-bottom: 1px solid var(--line); vertical-align: middle; font-size: .88rem; min-width: 0; }
.data-table tbody tr:last-child td { border-bottom: 0; }
.data-table tbody tr { transition: background .15s ease; }
.data-table tbody tr:hover { background: rgba(255,255,255,.025); }
.data-table .winner-row { background: rgba(163,230,53,.045); }
.data-table .winner-row:hover { background: rgba(163,230,53,.075); }
.provider-cell { display: flex; flex-direction: column; align-items: flex-start; }
.price-cell { color: var(--lime); font-weight: 700; font-size: 1.28rem !important; white-space: nowrap; }
.small-mono { font-size: .78rem !important; overflow-wrap: anywhere; word-break: break-word; }
.hash { font-size: .8rem; color: #C6CEDB; overflow-wrap: anywhere; }
.table-link { display: inline-flex; align-items: center; min-height: 44px; color: #D5DCE8; text-decoration: underline; text-decoration-color: rgba(255,255,255,.22); text-underline-offset: 4px; }
.table-link:hover { color: var(--lime); }
.rejected-table td { color: #B5BCC8; }
.rejected-table .price-cell, .rejected-table td:nth-child(4) { color: #AEB7C4; }
.reason-list { margin: 0; padding-left: 18px; display: grid; gap: 4px; }
.reason-list code { color: #E4B7B7; background: rgba(252,165,165,.06); border-color: rgba(252,165,165,.16); overflow-wrap: anywhere; }
.text-link { display: inline-flex; align-items: center; min-height: 44px; color: var(--lime); font-weight: 600; font-size: .88rem; }
.text-link:hover { text-decoration: underline; text-underline-offset: 4px; }

.evidence-details { border: 1px solid var(--line); border-radius: 12px; background: rgba(13,15,18,.65); padding: 0 18px; }
.evidence-details summary { min-height: 48px; display: flex; align-items: center; cursor: pointer; font-weight: 600; font-size: .88rem; color: #CBD3DF; }
.passage-list { list-style: none; margin: 0 0 18px; padding: 0; display: grid; gap: 12px; }
.passage-list li { border-top: 1px solid var(--line); padding-top: 12px; }
.passage-list .badge { margin-left: 8px; }
.passage-text { margin: 6px 0; color: #D8DEE8; }
.plain-list { display: block; margin-top: 4px; }
.plain-list li { margin-bottom: 6px; }
.block-hash { display: block; color: var(--muted); overflow-wrap: anywhere; word-break: break-all; font-size: .74rem; }

.empty-state { border: 1px dashed var(--line-strong); border-radius: 14px; padding: 24px; background: rgba(13,15,18,.7); }
.empty-state strong { font-size: 1.05rem; display: block; margin-bottom: 6px; }
.empty-state p { margin: 0; color: var(--muted); }
.evidence-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 270px), 1fr)); gap: 14px; }
.evidence-card { background: var(--panel); border: 1px solid var(--line); border-radius: 14px; padding: 20px; min-width: 0; }
.evidence-card .badge { font-size: .68rem; }
.evidence-price { font-size: 2rem; font-weight: 700; color: var(--lime); margin: 14px 0 4px; letter-spacing: -.03em; }
.evidence-caveat { color: #D3DAE5; font-size: .88rem; }
.mini-meta { margin: 14px 0 6px; display: grid; gap: 8px; font-size: .78rem; }
.mini-meta div { display: flex; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
.mini-meta dt { color: var(--muted); }
.mini-meta dd { margin: 0; overflow-wrap: anywhere; text-align: right; }

.proof-strip { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); border: 1px solid var(--line); border-radius: var(--radius); background: var(--panel); overflow: hidden; }
.proof-item { padding: 20px; border-right: 1px solid var(--line); display: flex; flex-direction: column; align-items: flex-start; gap: 4px; min-width: 0; }
.proof-item:last-child { border-right: 0; }
.proof-label { font-family: var(--mono); font-size: .7rem; text-transform: uppercase; letter-spacing: .1em; color: var(--muted); }
.proof-item strong { font-size: 1.12rem; }
.proof-item small { color: var(--muted); }
.split-feature { display: grid; grid-template-columns: minmax(0, 1.08fr) minmax(0, .92fr); gap: 18px; align-items: stretch; }
.banner-card { padding: 10px; display: flex; flex-direction: column; gap: 10px; margin: 0; }
.banner-card img { border-radius: 11px; border: 1px solid rgba(255,255,255,.12); background: #fff; width: 100%; height: auto; display: block; }
.banner-card figcaption { padding: 4px 8px 6px; color: var(--muted); font-size: .82rem; }
.curl-card { display: flex; flex-direction: column; gap: 12px; }
.code-block { border: 1px solid var(--line); border-radius: 11px; background: #07090C; overflow: hidden; min-width: 0; }
.code-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 8px 12px; border-bottom: 1px solid var(--line); font-size: .75rem; color: var(--muted); background: rgba(255,255,255,.025); }
.code-block pre { padding: 14px; }
.copy-btn { min-height: 44px; margin: -6px 0; padding: 4px 12px; border-radius: 8px; border: 1px solid var(--line-strong); background: rgba(255,255,255,.05); color: var(--text); font: inherit; cursor: pointer; }
.copy-btn:hover { border-color: var(--lime); color: var(--lime); }
.js-only { display: none !important; }
html.js .js-only { display: inline-flex !important; }

.steps-grid { list-style: none; padding: 0; margin: 0; display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 14px; }
.step-card { position: relative; }
.step-num { color: var(--lime); font-size: .82rem; display: block; margin-bottom: 18px; }
.step-card p { color: var(--muted); font-size: .88rem; margin: 0; }

.page-head { padding-top: 8px; }
.lead { color: #C6CEDB; font-size: 1.08rem; max-width: 860px; }
.console-form { display: grid; gap: 20px; }
.form-head h2 { margin-bottom: 0; }
.form-grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 14px; }
.field { display: flex; flex-direction: column; gap: 7px; min-width: 0; font-weight: 600; font-size: .88rem; }
.field select, .field input { width: 100%; min-height: 46px; background: #07090C; border: 1px solid var(--line-strong); color: var(--text); border-radius: 9px; padding: 9px 12px; font-size: .95rem; font-family: var(--sans); }
.field input.mono { font-family: var(--mono); }
.field select:focus, .field input:focus { border-color: var(--lime); }
.field input[aria-invalid="true"] { border-color: var(--danger); box-shadow: 0 0 0 3px rgba(252,165,165,.12); }
.field small { color: var(--muted); font-weight: 400; font-size: .76rem; line-height: 1.4; }
.field-error { margin: 0; color: var(--danger); font-size: .8rem; font-weight: 600; line-height: 1.4; }
.billing-static { min-height: 46px; display: flex; align-items: center; padding: 8px 12px; background: rgba(255,255,255,.03); border: 1px dashed var(--line-strong); border-radius: 9px; }
.billing-badge { font-size: .82rem; padding: 4px 12px; color: var(--text); background: rgba(255,255,255,.06); }
.form-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 14px; }
.form-note { font-size: .84rem; }
.preview-status { flex: 1 0 100%; margin: 0; padding: 10px 14px; border-radius: 10px; border: 1px solid var(--lime-line); background: var(--lime-soft); color: #DDF5C4; font-size: .88rem; font-weight: 600; }
.preview-status:empty { display: none; }
.preview-status.is-error { border-color: rgba(252,165,165,.35); background: rgba(252,165,165,.08); color: var(--danger); }
.preview-result { min-width: 0; transition: opacity .2s ease; }
.preview-result.is-updating { opacity: .62; }
.preview-stack { display: grid; gap: 18px; }
.preview-head h2 { margin-bottom: 0; }
.preview-panel { display: grid; gap: 16px; }
.honesty-note { background: rgba(163,230,53,.055); border: 1px solid var(--lime-line); border-radius: 11px; padding: 14px 16px; color: #DCE5D4; font-size: .88rem; }
.block-note { display: block; font-size: .74rem; color: var(--muted); margin-top: 4px; }
.preview-meta { color: var(--muted); font-size: .76rem; overflow-wrap: anywhere; }
.paid-panel { display: grid; grid-template-columns: minmax(0, 1.2fr) minmax(0, .8fr); gap: 24px; border-color: var(--lime-line); background: linear-gradient(120deg, rgba(163,230,53,.07), transparent 60%), var(--panel); }
.paid-panel h3 { font-size: 1.5rem; }
.paid-terms { display: flex; flex-wrap: wrap; gap: 20px; margin-top: 16px; }
.paid-terms div { display: flex; flex-direction: column; gap: 3px; }
.paid-terms span:first-child { color: var(--muted); font-size: .76rem; }
.paid-terms strong { font-size: 1.02rem; }
.paid-actions { display: flex; flex-direction: column; align-items: flex-start; justify-content: center; }
.paid-actions .btn { width: 100%; }
.link-row { display: flex; flex-wrap: wrap; gap: 4px 16px; }
.status-chip-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 10px; }
.status-chip { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; padding: 12px 14px; border: 1px solid var(--line); border-radius: 11px; background: var(--panel); }
.chip-env { display: block; font-size: .7rem; color: var(--muted); margin-top: 2px; overflow-wrap: anywhere; }

.status-pill { display: inline-flex; align-items: center; gap: 6px; width: fit-content; max-width: 100%; padding: 4px 10px; border-radius: 999px; font-family: var(--mono); font-size: .72rem; font-weight: 600; border: 1px solid var(--line-strong); background: rgba(255,255,255,.04); color: #D4DBE6; white-space: nowrap; overflow-wrap: anywhere; }
.status-pill::before { content: ""; width: 6px; height: 6px; border-radius: 50%; background: currentColor; flex-shrink: 0; }
.status-positive { color: var(--lime); border-color: var(--lime-line); background: var(--lime-soft); }
.status-pending { color: #FCD34D; border-color: rgba(252,211,77,.25); background: rgba(252,211,77,.07); }
.status-fallback { color: #AFC8FF; border-color: rgba(175,200,255,.25); background: rgba(175,200,255,.07); }
.status-warn { color: #FDBA74; border-color: rgba(253,186,116,.25); background: rgba(253,186,116,.07); }
.status-danger { color: var(--danger); border-color: rgba(252,165,165,.28); background: rgba(252,165,165,.07); }

.error-panel { display: flex; align-items: flex-start; gap: 18px; border-color: rgba(252,165,165,.35); background: linear-gradient(120deg, rgba(252,165,165,.07), transparent 55%), var(--panel); }
.error-icon { flex-shrink: 0; padding: 8px 11px; border-radius: 10px; background: rgba(252,165,165,.11); color: var(--danger); font-weight: 700; }
.error-panel h2, .error-panel h1 { font-size: 1.5rem; }
.error-message { color: #FFE4E4; font-size: 1.04rem; font-weight: 600; }

.metric-strip { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 14px; }
.mini-stat { display: flex; flex-direction: column; gap: 4px; }
.mini-stat span { color: var(--muted); font-size: .82rem; }
.mini-stat strong { font-size: 2rem; color: var(--lime); }
.mainnet-empty strong { font-size: 1.25rem; }
.testnet-card { border-color: rgba(131,110,249,.38); background: linear-gradient(135deg, rgba(131,110,249,.10), transparent 55%), var(--panel); }
.testnet-warning { color: #DED8FF; font-size: 1rem; margin-top: 12px; }
.testnet-card h2 { margin-top: 14px; }
.proof-dl { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; margin: 18px 0; }
.proof-dl div { background: rgba(5,6,7,.55); border: 1px solid var(--line); padding: 12px 14px; border-radius: 10px; min-width: 0; }
.proof-dl dt { color: var(--muted); font-size: .76rem; margin-bottom: 4px; }
.proof-dl dd { margin: 0; font-size: .84rem; }

.perk-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 14px; }
.perk-card { display: flex; flex-direction: column; gap: 12px; }
.perk-card h2 { font-size: 1.2rem; margin: 0; }
.perk-role { color: #C8D0DC; font-size: .9rem; margin: 0; flex: 1; }
.perk-meta { margin: 0; display: grid; gap: 9px; }
.perk-meta div { display: flex; justify-content: space-between; align-items: baseline; flex-wrap: wrap; gap: 8px; border-top: 1px solid var(--line); padding-top: 10px; }
.perk-meta dt { color: var(--muted); font-size: .8rem; }
.perk-meta dd { margin: 0; overflow-wrap: anywhere; }
.honesty-banner { border: 1px solid rgba(131,110,249,.32); background: rgba(131,110,249,.08); border-radius: 12px; padding: 16px 18px; color: #DCD7F7; font-size: .9rem; margin-top: 18px; }
.gateway-card h3 { margin-top: 22px; }
.attempt-list { list-style: none; margin: 12px 0 0; padding: 0; display: grid; gap: 10px; }
.attempt-list li { border: 1px solid var(--line); background: rgba(5,6,7,.45); border-radius: 10px; padding: 12px 14px; }
.attempt-head { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
.attempt-ids { font-size: .8rem; margin-top: 6px; }
.attempt-error { color: #F7C6C6; font-size: .75rem; margin-top: 6px; }
.accuracy-flags { display: flex; flex-direction: column; gap: 6px; background: rgba(5,6,7,.55); padding: 12px 14px; border-radius: 10px; border: 1px solid var(--line); font-size: .8rem; margin-bottom: 12px; }

.docs-hero h1 { max-width: none; }
/* GitBook-style docs layout (sidebar + search + structured sections) */
.docs-layout { display: grid; grid-template-columns: 264px minmax(0, 1fr); gap: 40px; align-items: start; }
.docs-sidebar { position: sticky; top: 88px; display: grid; gap: 12px; max-height: calc(100vh - 108px); overflow-y: auto; padding-right: 4px; scrollbar-width: thin; min-width: 0; }
.docs-search { display: flex; align-items: center; gap: 8px; width: 100%; max-width: 100%; min-width: 0; border: 1px solid var(--line); background: var(--panel); border-radius: 10px; padding: 0 6px 0 12px; min-height: 48px; color: var(--muted); }
.docs-search input { flex: 1 1 0; width: 100%; min-width: 0; align-self: stretch; min-height: 46px; background: transparent; border: 0; outline: 0; color: var(--text, #EDF2F7); font: inherit; font-size: .9rem; }
.docs-search input::-webkit-search-cancel-button { -webkit-appearance: none; appearance: none; }
.docs-search kbd { flex-shrink: 0; margin-right: 4px; border: 1px solid var(--line); border-radius: 5px; padding: 1px 6px; font-size: .72rem; color: var(--muted); }
.docs-search-clear { flex-shrink: 0; min-width: 44px; min-height: 44px; padding: 0 10px; border: 1px solid var(--lime-line); border-radius: 8px; background: var(--lime-soft); color: var(--lime); font: 600 .8rem var(--sans); cursor: pointer; }
.docs-search-clear:hover { background: rgba(163,230,53,.18); }
.docs-search:focus-within { border-color: var(--lime-line, rgba(163,230,53,.45)); }
.docs-no-results { margin: 0; padding: 10px 12px; border: 1px solid rgba(252,165,165,.22); border-radius: 10px; background: rgba(252,165,165,.06); font-size: .85rem; color: #F3D4D4; }
.docs-no-results strong { color: var(--lime); }
.docs-nav { display: grid; gap: 2px; min-width: 0; }
.docs-nav-group { margin: 16px 0 6px; font-family: var(--mono); font-size: .68rem; letter-spacing: .12em; text-transform: uppercase; color: var(--muted); }
.docs-nav-group:first-child { margin-top: 0; }
.docs-nav a { display: flex; align-items: center; min-height: 44px; padding: 8px 12px; border-left: 2px solid transparent; border-radius: 0 8px 8px 0; color: #CBD3DF; font-size: .92rem; text-decoration: none; }
.docs-nav a:hover { background: rgba(255,255,255,.04); color: #fff; }
.docs-nav a.active { border-left-color: var(--lime); background: rgba(163,230,53,.07); color: var(--lime); font-weight: 600; }
.docs-side-note { border-top: 1px solid var(--line); padding-top: 12px; font-size: .72rem; color: var(--muted); line-height: 1.7; }
.docs-main { display: grid; gap: 44px; min-width: 0; }
.docs-main section { scroll-margin-top: 96px; }
@media (max-width: 980px) {
  .docs-layout { grid-template-columns: minmax(0, 1fr); gap: 24px; }
  .docs-sidebar { position: static; max-height: none; overflow: visible; min-width: 0; }
  .docs-nav { display: flex; flex-wrap: nowrap; gap: 8px; max-width: 100%; overflow-x: auto; padding: 2px 0 8px; scrollbar-width: thin; }
  .docs-nav-group { display: none; }
  .docs-nav a { flex: 0 0 auto; display: inline-flex; align-items: center; min-height: 44px; border: 1px solid var(--line); border-radius: 999px; padding: 8px 14px; font-size: .86rem; white-space: nowrap; background: rgba(255,255,255,.025); }
  .docs-nav a.active { border-color: var(--lime-line, rgba(163,230,53,.45)); background: var(--lime-soft); color: var(--lime); }
  .docs-side-note { display: none; }
}

.prose-panel p, .prose-panel li { color: #CBD3DF; }
.prose-panel ul, .doc-steps { padding-left: 22px; display: grid; gap: 10px; margin-bottom: 0; }
.doc-steps { margin-top: 12px; }
.canonical-pre { background: #07090C; border: 1px solid var(--line); padding: 16px; border-radius: 10px; margin-bottom: 16px; }
.curl-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 14px; }
.docs-table td:nth-child(5) { min-width: 240px; }

.mobile-verdict { display: none; }
.site-footer { border-top: 1px solid var(--line); padding-block: 28px 36px; background: #040506; }
.footer-inner { display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: 20px; }
.footer-brand { display: flex; align-items: center; gap: 14px; max-width: 640px; }
.footer-brand p { margin: 3px 0 0; font-size: .8rem; }
.footer-logo-tile { width: 58px; height: 58px; background: #fff; border-radius: 12px; padding: 5px; flex-shrink: 0; display: grid; place-items: center; }
.footer-logo-tile img { width: 48px; height: 48px; object-fit: contain; border-radius: 6px; }
.footer-links { display: flex; flex-wrap: wrap; gap: 4px 16px; }
.footer-links a { min-height: 44px; display: inline-flex; align-items: center; color: var(--muted); font-size: .82rem; }
.footer-links a:hover { color: var(--lime); }

@keyframes rise { from { opacity: 0; transform: translateY(8px); } to { opacity: 1; transform: translateY(0); } }
.hero { animation: rise .4s ease-out both; }

@media (max-width: 980px) {
  .hero { grid-template-columns: minmax(0, 1fr); }
  .hero-stage { min-height: 340px; }
  .form-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .steps-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .perk-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .split-feature, .paid-panel { grid-template-columns: minmax(0, 1fr); }
  .proof-strip { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .proof-item:nth-child(2) { border-right: 0; }
  .proof-item:nth-child(-n+2) { border-bottom: 1px solid var(--line); }
  .status-chip-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
}

@media (max-width: 760px) {
  .container { width: min(100% - 24px, 1180px); }
  .main-stack { padding-block: 20px 56px; gap: 32px; scroll-margin-top: 120px; }
  body.landing-page { padding-bottom: calc(96px + env(safe-area-inset-bottom, 0px)); }
  h1 { font-size: clamp(2rem, 8.4vw, 2.3rem); line-height: 1.1; }
  .page-head h1 { font-size: clamp(1.9rem, 8vw, 2.2rem); line-height: 1.14; }
  .page-head { padding-top: 4px; }
  .lead { font-size: 1rem; line-height: 1.6; }
  .nav-inner { justify-content: flex-start; gap: 6px 12px; padding-block: 8px; }
  .brand { margin-right: auto; }
  .nav-links { order: 3; width: 100%; display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 6px; }
  .nav-links a { justify-content: center; min-height: 44px; padding: 0 6px; font-size: .86rem; border: 1px solid var(--line); border-radius: 10px; background: rgba(255,255,255,.03); }
  .nav-links a:hover, .nav-links a[aria-current="page"] { color: var(--lime); background: var(--lime-soft); border-color: var(--lime-line); }
  .nav-cta { min-height: 44px; padding-inline: 12px; }
  .hero { padding-top: 8px; gap: 22px; }
  .hero h1 { max-width: none; margin-bottom: 16px; letter-spacing: -.04em; }
  .eyebrow-row { margin-bottom: 14px; gap: 8px; }
  .hero-wedge { font-size: 1rem; line-height: 1.6; margin-bottom: 20px; }
  .hero-microcopy { font-size: .82rem; margin-top: 14px; }
  .hero-stage { min-height: 268px; border-radius: 16px; }
  .hero-chip { font-size: .65rem; padding: 5px 9px; }
  .hero-chip-a { top: 10px; left: 10px; }
  .hero-chip-b { top: 10px; right: 10px; }
  .hero-chip-c { bottom: 10px; right: 10px; }
  .section-block { gap: 14px; }
  .panel { padding: 18px; border-radius: 13px; }
  .table-panel { padding: 0; border: 0; background: transparent; overflow: visible; }
  .flush-table { border: 0; background: transparent; }
  .data-table, .data-table tbody, .data-table tr, .data-table td { display: block; width: 100%; max-width: 100%; min-width: 0; }
  .data-table thead { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); clip-path: inset(50%); white-space: nowrap; }
  .data-table tbody { display: grid; grid-template-columns: minmax(0, 1fr); gap: 12px; min-width: 0; }
  .data-table tr { min-width: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--panel); padding: 8px 14px; }
  .data-table .winner-row { border-color: var(--lime-line); background: rgba(163,230,53,.05); }
  .data-table td { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 6px 12px; text-align: right; padding: 10px 0; border-bottom: 1px solid var(--line); min-width: 0; font-size: .88rem; overflow-wrap: anywhere; word-break: break-word; }
  .data-table td:last-child { border-bottom: 0; }
  .data-table td::before { content: attr(data-label); flex: 0 0 36%; max-width: 38%; text-align: left; color: var(--muted); font-family: var(--mono); font-size: .68rem; text-transform: uppercase; letter-spacing: .06em; font-weight: 500; white-space: normal; overflow-wrap: break-word; line-height: 1.35; }
  .data-table td > * { min-width: 0; max-width: 100%; }
  .data-table td code { white-space: normal; overflow-wrap: anywhere; word-break: break-word; }
  .data-table td.reasons-cell { flex-direction: column; align-items: stretch; text-align: left; gap: 8px; }
  .data-table td.reasons-cell::before { flex-basis: auto; max-width: 100%; }
  .provider-cell { align-items: flex-end; max-width: 60%; }
  .price-cell { white-space: normal; }
  .reason-list { text-align: left; padding-left: 18px; max-width: 100%; }
  .reasons-cell .reason-list { width: 100%; }
  .table-link { justify-content: flex-end; }
  .verdict-metrics, .metric-strip, .proof-dl, .form-grid, .perk-grid, .curl-grid, .status-chip-grid { grid-template-columns: minmax(0, 1fr); }
  .metric-strip.receipt-stats { grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; }
  .metric-strip.receipt-stats .mini-stat { padding: 12px 10px; gap: 6px; }
  .metric-strip.receipt-stats .mini-stat span { font-size: .74rem; line-height: 1.35; }
  .metric-strip.receipt-stats .mini-stat strong { font-size: 1.6rem; }
  .chip-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
  .chip-grid .badge { min-height: 44px; font-size: .74rem; padding: 6px 8px; }
  .proof-strip { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .proof-item { border-right: 1px solid var(--line); border-bottom: 1px solid var(--line); padding: 14px; }
  .proof-item:nth-child(2n) { border-right: 0; }
  .proof-item:nth-last-child(-n+2) { border-bottom: 0; }
  .steps-grid { grid-template-columns: minmax(0, 1fr); }
  .docs-table td:nth-child(5) { min-width: 0; }
  .docs-main { gap: 32px; }
  .docs-main section { scroll-margin-top: 120px; }
  .form-actions .btn { width: 100%; }
  .error-panel { flex-direction: column; gap: 10px; }
  .footer-inner { flex-direction: column; align-items: flex-start; gap: 16px; }
  .footer-brand { align-items: flex-start; }
  .footer-links { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); width: 100%; gap: 4px 12px; }
  .footer-links a { min-height: 44px; padding: 0 4px; }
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
    background: rgba(13,15,18,.96);
    backdrop-filter: blur(14px);
    border: 1px solid var(--lime-line);
    box-shadow: 0 14px 40px rgba(0,0,0,.55);
    border-radius: 14px;
    padding: 10px 12px;
  }
  html.js .mobile-verdict { opacity: 0; visibility: hidden; pointer-events: none; transform: translateY(14px); transition: opacity .2s ease, transform .2s ease; }
  html.js .mobile-verdict.is-visible { opacity: 1; visibility: visible; pointer-events: auto; transform: none; }
  .mobile-verdict-copy { display: flex; flex-direction: column; line-height: 1.3; min-width: 0; }
  .mobile-verdict-copy > span { font-size: .65rem; color: var(--muted); font-family: var(--mono); }
  .mobile-verdict-copy strong { font-size: .9rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mobile-verdict-copy small { font-size: .72rem; color: #C8D2DF; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
}
@media (max-width: 430px) {
  .btn { padding-inline: 14px; }
  .cta-row .btn { width: 100%; }
  .verdict-actions .btn { width: 100%; }
  .proof-strip { grid-template-columns: minmax(0, 1fr); }
  .proof-item, .proof-item:nth-child(2n) { border-right: 0; border-bottom: 1px solid var(--line); }
  .proof-item:last-child { border-bottom: 0; }
}

@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after { animation: none !important; transition: none !important; scroll-behavior: auto !important; }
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

    if (hoursInput) {
      hoursInput.addEventListener('input', function () {
        if (hoursInput.getAttribute('aria-invalid') === 'true') validateHours();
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
        window.location.assign('/dashboard?' + params.toString());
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
          history.replaceState(null, '', '/dashboard?' + query);
        }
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
        window.location.assign('/dashboard?' + query);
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
      var revealEls = document.querySelectorAll('.verdict-card, .section-block, .proof-strip, .split-feature');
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
        let html = landing_page(&replay, &[], "20000");
        assert!(html.contains("Know the cheapest"));
        assert!(html.contains("GPU quote before you rent."));
        assert!(html.contains("GPU rental intelligence for agents"));
        assert!(html.contains("H100, H200, B200, A100, RTX 4090"));
        assert!(html.contains("39 GPU models (50 variants)"));
        assert!(html.contains("href=\"/api/catalog\""));
        assert!(html.contains("href=\"/dashboard?gpu=RTX4090\""));
        assert!(html.contains("href=\"/dashboard?gpu=H200\""));
        assert!(html.contains("<div class=\"hero-chip hero-chip-a mono\">H100 · SXM</div>"));
        assert!(html.contains("Example snapshot · checked 2026-12-24 · not a live quote"));
        assert!(html.contains("Hyperstack"));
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
        let with_evidence = landing_page(&replay, &populated, "20000");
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
        let (dash_code, dash_html) = dashboard_page(
            Some("billing=spot"),
            &status,
            render_preview_error(&spot_err),
        );
        assert_eq!(dash_code, StatusCode::BAD_REQUEST);
        assert!(dash_html.contains("spot/reserved quotes are not sourced yet"));

        let a100_params = crate::parse_quote_params(Some("gpu=A100")).unwrap();
        let a100_preview = crate::preview_from_comparison(&comparison, &a100_params);
        let a100_frag = render_preview_result(&a100_params, &a100_preview, "20000");
        let (a100_code, a100_dash) = dashboard_page(
            Some("gpu=A100"),
            &status,
            (StatusCode::OK, a100_frag.clone()),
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
        let invalid_hours_dash = dashboard_page(
            Some("hours=0"),
            &status,
            render_preview_error("invalid hours"),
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
        let (_, xss_html) = dashboard_page(xss_raw, &status, render_preview_error(&xss_err));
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
        let html = perks_page(&fixture, &accuracy);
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
    fn docs_and_receipts_html_are_complete_and_honest() {
        let accuracy = crate::inference::accuracy_report_with_keys(None, None);
        let docs = docs_page(&accuracy, "20000");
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
        ] {
            assert!(docs.contains(expected), "docs missing {expected}");
        }
        assert!(docs.contains("pending-approval"));
        assert!(!docs.to_lowercase().contains("perks"), "docs must not surface perks publicly");

        let page = receipts_page(&[], "20000");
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
    }
}
