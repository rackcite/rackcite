//! Live market board feed, quote caching, and real activity ring.
//! Prices come only from `compare::compare_quotes` (live APIs + sourced curated
//! snapshots); nothing is invented. Clients poll every 15s; cached comparison
//! results (60s TTL) keep polling and multi-user boards from hammering providers.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::{Mutex, Semaphore};
use tokio::task::JoinSet;

use crate::catalog;
use crate::compare;
use crate::fixing::{verify_chain, FixingStore, TOP_VARIANTS};
use crate::receipts::ReceiptStore;
use crate::x402::rfc3339_now;

pub const QUOTE_CACHE_TTL_SECS: u64 = 60;
pub const LIVE_POLL_INTERVAL_SECS: u64 = 15;
pub const MAX_QUOTE_CACHE_ENTRIES: usize = 256;

#[derive(Clone)]
pub struct QuoteCache {
    inner: Arc<QuoteCacheInner>,
}

struct QuoteCacheInner {
    ttl: Duration,
    max_entries: usize,
    map: Mutex<HashMap<String, (Instant, Value)>>,
    inflight: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    permits: Semaphore,
}

impl Default for QuoteCache {
    fn default() -> Self {
        Self::new(Duration::from_secs(QUOTE_CACHE_TTL_SECS))
    }
}

impl QuoteCache {
    pub fn new(ttl: Duration) -> Self {
        Self::new_with_limit(ttl, MAX_QUOTE_CACHE_ENTRIES)
    }

    fn new_with_limit(ttl: Duration, max_entries: usize) -> Self {
        Self {
            inner: Arc::new(QuoteCacheInner {
                ttl,
                max_entries: max_entries.max(1),
                map: Mutex::new(HashMap::new()),
                inflight: Mutex::new(HashMap::new()),
                permits: Semaphore::new(6),
            }),
        }
    }

    async fn cached(&self, key: &str) -> Option<Value> {
        let mut map = self.inner.map.lock().await;
        let ttl = self.inner.ttl;
        let state = map
            .get(key)
            .map(|(at, value)| (at.elapsed() < ttl, value.clone()));
        match state {
            Some((true, value)) => Some(value),
            Some((false, _)) => {
                map.remove(key);
                None
            }
            None => None,
        }
    }

    async fn store_cached(&self, key: String, value: Value) {
        let mut map = self.inner.map.lock().await;
        let ttl = self.inner.ttl;
        // Expired entries are removed, never merely treated as misses.
        map.retain(|_, (at, _)| at.elapsed() < ttl);
        if let Some(entry) = map.get_mut(&key) {
            *entry = (Instant::now(), value);
            return;
        }
        while map.len() >= self.inner.max_entries {
            let oldest = map
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    map.remove(&k);
                }
                None => break,
            }
        }
        map.insert(key, (Instant::now(), value));
    }

    pub async fn compare(&self, gpu: &str, variant: &str, hours: u64) -> Value {
        self.compare_using(gpu, variant, hours, |g, h, v| async move {
            compare::compare_quotes(&g, h, &v, "on-demand").await
        })
        .await
    }

    /// Coalesces concurrent cache misses for the same key: one task runs the
    /// upstream comparison while other callers for that key wait on its lock
    /// and reuse the stored result. Unrelated keys proceed independently and
    /// still respect the shared `permits` semaphore. The cache key covers every
    /// input to `compare_quotes` and results contain no per-user/payer data.
    async fn compare_using<F, Fut>(&self, gpu: &str, variant: &str, hours: u64, fetch: F) -> Value
    where
        F: FnOnce(String, u64, String) -> Fut,
        Fut: std::future::Future<Output = Value>,
    {
        let key = format!("{gpu}|{variant}|{hours}|on-demand");
        if let Some(value) = self.cached(&key).await {
            return value;
        }
        let key_lock = {
            let mut locks = self.inner.inflight.lock().await;
            if locks.len() > self.inner.max_entries.saturating_mul(4) {
                locks.retain(|_, l| Arc::strong_count(l) > 1);
            }
            locks
                .entry(key.clone())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let guard = key_lock.lock().await;
        if let Some(value) = self.cached(&key).await {
            drop(guard);
            self.prune_inflight(&key, &key_lock).await;
            return value;
        }
        let _permit = self.inner.permits.acquire().await.ok();
        // Re-check after acquiring the permit: another task may have filled it.
        if let Some(value) = self.cached(&key).await {
            drop(guard);
            self.prune_inflight(&key, &key_lock).await;
            return value;
        }
        let value = fetch(gpu.to_string(), hours, variant.to_string()).await;
        self.store_cached(key.clone(), value.clone()).await;
        drop(guard);
        self.prune_inflight(&key, &key_lock).await;
        value
    }

    async fn prune_inflight(&self, key: &str, local: &Arc<Mutex<()>>) {
        let mut locks = self.inner.inflight.lock().await;
        // Only the map entry and our local Arc remain -> no queued waiters hold
        // this key lock, so removing the map entry is race-free.
        if Arc::strong_count(local) == 2 && locks.get(key).is_some_and(|m| Arc::ptr_eq(m, local)) {
            locks.remove(key);
        }
    }

    /// Compare several (gpu, variant) pairs for `hours` concurrently (bounded by
    /// the shared semaphore) and return results in input order.
    pub async fn compare_many(
        &self,
        pairs: &[(String, String)],
        hours: u64,
    ) -> Vec<(String, String, Value)> {
        let mut set = JoinSet::new();
        for (idx, (gpu, variant)) in pairs.iter().enumerate() {
            let cache = self.clone();
            let g = gpu.clone();
            let v = variant.clone();
            set.spawn(async move {
                let val = cache.compare(&g, &v, hours).await;
                (idx, g, v, val)
            });
        }
        let mut out: Vec<Option<(String, String, Value)>> = (0..pairs.len()).map(|_| None).collect();
        while let Some(Ok((idx, g, v, val))) = set.join_next().await {
            if idx < out.len() {
                out[idx] = Some((g, v, val));
            }
        }
        out.into_iter()
            .enumerate()
            .map(|(idx, item)| {
                item.unwrap_or_else(|| {
                    (pairs[idx].0.clone(), pairs[idx].1.clone(), json!({"quotes": [], "rejectedQuotes": []}))
                })
            })
            .collect()
    }
}

#[derive(Clone)]
pub struct ActivityLog {
    inner: Arc<Mutex<VecDeque<Value>>>,
}

impl Default for ActivityLog {
    fn default() -> Self {
        Self::new(200)
    }
}

impl ActivityLog {
    pub fn new(cap: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(VecDeque::with_capacity(cap.min(1000)))),
        }
    }

    /// Records a public-safe event: kind, gpu, variant, timestamp only — never
    /// email, IP, user id, or API key prefix.
    pub async fn record(&self, kind: &str, gpu: Option<&str>, variant: Option<&str>) {
        let mut q = self.inner.lock().await;
        q.push_back(json!({
            "kind": kind,
            "gpu": gpu,
            "variant": variant,
            "at": rfc3339_now(),
            "source": "session",
        }));
        while q.len() > 200 {
            q.pop_front();
        }
    }

    pub async fn recent(&self) -> Vec<Value> {
        self.inner.lock().await.iter().rev().cloned().collect()
    }
}

/// Full-catalog fixing rows: one row per catalog variant that yields a
/// comparable quote at fixing time. Variants with no comparable quote are
/// absent (never invented, never carried forward silently).
pub async fn compute_fixing_rows(cache: &QuoteCache) -> Vec<crate::fixing::FixingRow> {
    let pairs = crate::fixing::fixing_scope_pairs();
    let results = cache.compare_many(&pairs, 168).await;
    fixing_rows_from_comparisons(&results)
}

/// Pure row builder for tests: skips variants without a comparable quote.
pub fn fixing_rows_from_comparisons(
    results: &[(String, String, Value)],
) -> Vec<crate::fixing::FixingRow> {
    let mut rows = Vec::new();
    for (gpu, variant, comp) in results {
        if let Some(first) = comp.get("quotes").and_then(Value::as_array).and_then(|q| q.first()) {
            let provider = first.get("provider").and_then(Value::as_str).unwrap_or("");
            let price = first.get("pricePerHourUsd").and_then(Value::as_f64);
            if !provider.is_empty() {
                if let Some(p) = price.filter(|x| x.is_finite() && *x > 0.0) {
                    rows.push(crate::fixing::FixingRow {
                        gpu: gpu.clone(),
                        variant: variant.clone(),
                        provider: provider.to_string(),
                        price_per_hour_usd: p,
                        total_168h: first
                            .get("totalUsd")
                            .and_then(Value::as_f64)
                            .unwrap_or(p * 168.0),
                        checked_at: first
                            .get("checkedAt")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    });
                }
            }
        }
    }
    rows
}

pub async fn build_live_feed(
    cache: &QuoteCache,
    fixing_store: &FixingStore,
    receipts_store: &ReceiptStore,
    activity: &ActivityLog,
) -> Value {
    let pairs: Vec<(String, String)> = TOP_VARIANTS
        .iter()
        .map(|(g, v)| (g.to_string(), v.to_string()))
        .collect();
    let comparisons = cache.compare_many(&pairs, 168).await;

    let (fixings, fixing_available, fixing_error) = match fixing_store.list().await {
        Ok(entries) => (entries, true, None),
        Err(err) => (Vec::new(), false, Some(err)),
    };
    let latest_fixing = fixings.last();
    let chain_valid = fixing_available && verify_chain(&fixings);

    let mut ticker = Vec::new();
    let mut comparable_quotes = 0u64;
    let mut rejected = 0u64;
    let mut providers = HashSet::new();

    for (gpu, variant, comp) in &comparisons {
        let quotes = comp.get("quotes").and_then(Value::as_array);
        let quote_count = quotes.map(Vec::len).unwrap_or(0) as u64;
        let rejected_count = comp
            .get("rejectedQuotes")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0) as u64;
        comparable_quotes += quote_count;
        rejected += rejected_count;
        if let Some(rows) = quotes {
            for row in rows {
                if let Some(p) = row.get("provider").and_then(Value::as_str) {
                    providers.insert(p.to_string());
                }
            }
        }
        let Some(first) = quotes.and_then(|q| q.first()) else {
            continue;
        };
        let price = first.get("pricePerHourUsd").and_then(Value::as_f64);
        let prev_price = latest_fixing.and_then(|entry| {
            entry
                .rows
                .iter()
                .find(|r| r.gpu == *gpu && r.variant == *variant)
                .map(|r| r.price_per_hour_usd)
        });
        let delta_pct = match (price, prev_price) {
            (Some(cur), Some(prev)) if prev > 0.0 && cur.is_finite() => {
                Some(((cur - prev) / prev * 10_000.0).round() / 100.0)
            }
            _ => None,
        };
        ticker.push(json!({
            "gpu": gpu,
            "variant": variant,
            "provider": first.get("provider").cloned().unwrap_or(Value::Null),
            "pricePerHourUsd": price,
            "total168h": first.get("totalUsd").cloned().unwrap_or(Value::Null),
            "checkedAt": first.get("checkedAt").cloned().unwrap_or(Value::Null),
            "freshness": first.get("freshness").cloned().unwrap_or(Value::Null),
            "deltaVsPrevFixingPct": delta_pct,
        }));
    }

    // Activity: real recent session events + persisted settled receipts + persisted fixings.
    let mut activity_rows = activity.recent().await;
    if let Ok(receipts) = receipts_store.list().await {
        for r in receipts.iter().filter(|r| r.status == "settled") {
            activity_rows.push(json!({
                "kind": "receipt",
                "gpu": Value::Null,
                "variant": Value::Null,
                "at": r.settled_at,
                "source": "receipt-store",
            }));
        }
    }
    for entry in fixings.iter().rev().take(10) {
        activity_rows.push(json!({
            "kind": "fixing",
            "gpu": Value::Null,
            "variant": Value::Null,
            "at": entry.recorded_at,
            "source": "fixing-history",
        }));
    }
    activity_rows.sort_by(|a, b| {
        b.get("at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .cmp(a.get("at").and_then(Value::as_str).unwrap_or(""))
    });
    activity_rows.truncate(25);

    // H100 SXM sparkline series from real fixings (up to last 60).
    let spark_points: Vec<Value> = fixings
        .iter()
        .rev()
        .take(60)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .filter_map(|entry| {
            entry
                .rows
                .iter()
                .find(|r| r.gpu == "H100" && r.variant == "SXM")
                .map(|row| {
                    json!({
                        "recordedAt": entry.recorded_at,
                        "pricePerHourUsd": row.price_per_hour_usd,
                    })
                })
        })
        .collect();

    let fixing_summary = latest_fixing.map(|entry| {
        json!({
            "id": entry.id,
            "recordedAt": entry.recorded_at,
            "hash": entry.hash,
            "prevHash": entry.prev_hash,
            "rowCount": entry.rows.len(),
            "entryCount": fixings.len(),
            "chainValid": chain_valid,
        })
    });

    let (catalog_models, catalog_variants) = catalog::catalog_count();
    json!({
        "generatedAt": rfc3339_now(),
        "pollIntervalSecs": LIVE_POLL_INTERVAL_SECS,
        "ticker": ticker,
        "counters": {
            "catalogModels": catalog_models,
            "catalogVariants": catalog_variants,
            "comparableQuotes": comparable_quotes,
            "providers": providers.len(),
            "rejected": rejected,
        },
        "activity": activity_rows,
        "fixing": fixing_summary,
        "fixingAvailable": fixing_available,
        "fixingError": fixing_error,
        "fixingSparkline": {
            "gpu": "H100",
            "variant": "SXM",
            "points": spark_points,
            "historyBeginsAt": fixings.first().map(|e| e.recorded_at.clone()),
        },
        "notes": [
            "Ticker prices are real cheapest comparable on-demand verdicts for the shown gpu+variant; compare results cached up to 60s and live RunPod/Vast.ai checks fail soft to sourced snapshots.",
            "comparableQuotes, providers and rejected aggregate the ticker variants listed above; catalogModels and catalogVariants cover the full catalog.",
            "deltaVsPrevFixingPct compares current hourly rate against the latest recorded fixing (null until a prior fixing exists for that variant).",
            "Polling (every 15s while visible and on screen) is used instead of SSE so proxies such as Traefik never hold idle streaming connections.",
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::receipts::ReceiptStore;

    #[tokio::test]
    async fn quote_cache_evicts_expired_and_respects_capacity() {
        let cache = QuoteCache::new_with_limit(Duration::from_millis(30), 2);
        cache
            .store_cached("a".into(), json!({"quotes": [], "rejectedQuotes": []}))
            .await;
        assert!(cache.cached("a").await.is_some());
        tokio::time::sleep(Duration::from_millis(45)).await;
        assert!(cache.cached("a").await.is_none());
        assert!(cache.inner.map.lock().await.is_empty(), "expired entry must be removed");

        cache.store_cached("b".into(), json!({"n": 1})).await;
        cache.store_cached("c".into(), json!({"n": 2})).await;
        cache.store_cached("d".into(), json!({"n": 3})).await;
        let map = cache.inner.map.lock().await;
        assert_eq!(map.len(), 2);
        assert!(!map.contains_key("b"), "oldest entry should be evicted");
        assert!(map.contains_key("c") && map.contains_key("d"));
        drop(map);
        assert!(cache.cached("c").await.is_some());
    }

    #[tokio::test]
    async fn quote_cache_replaces_existing_key_at_capacity_without_eviction() {
        let cache = QuoteCache::new_with_limit(Duration::from_secs(60), 2);
        cache.store_cached("a".into(), json!({"n": 1})).await;
        cache.store_cached("b".into(), json!({"n": 2})).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        cache.store_cached("a".into(), json!({"n": 3})).await;
        let map = cache.inner.map.lock().await;
        assert_eq!(map.len(), 2, "replacement must keep the cache at capacity");
        assert_eq!(map.get("a").map(|(_, v)| v.clone()), Some(json!({"n": 3})));
        assert!(map.contains_key("b"), "unrelated entry must not be evicted");
    }

    #[tokio::test]
    async fn quote_cache_coalesces_same_key_misses_and_isolates_different_keys() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cache = QuoteCache::new(Duration::from_secs(60));
        let fetches_a = Arc::new(AtomicUsize::new(0));
        let fetches_b = Arc::new(AtomicUsize::new(0));
        let mut set = JoinSet::new();

        for i in 0..16 {
            let cache = cache.clone();
            let fetches_a = fetches_a.clone();
            let fetches_b = fetches_b.clone();
            set.spawn(async move {
                if i % 4 == 0 {
                    // Concurrent different key must not be blocked by key A.
                    cache.compare_using("H200", "SXM", 24, move |_, _, _| {
                        let fetches_b = fetches_b.clone();
                        async move {
                            fetches_b.fetch_add(1, Ordering::SeqCst);
                            tokio::time::sleep(Duration::from_millis(30)).await;
                            json!({"key": "b"})
                        }
                    }).await
                } else {
                    cache.compare_using("H100", "SXM", 168, move |_, _, _| {
                        let fetches_a = fetches_a.clone();
                        async move {
                            fetches_a.fetch_add(1, Ordering::SeqCst);
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            json!({"key": "a"})
                        }
                    }).await
                }
            });
        }
        while let Some(Ok(val)) = set.join_next().await {
            assert!(val["key"] == "a" || val["key"] == "b");
        }
        assert_eq!(fetches_a.load(Ordering::SeqCst), 1, "same-key miss must fetch once");
        assert_eq!(fetches_b.load(Ordering::SeqCst), 1, "different-key miss must fetch once");
        assert!(cache.inner.inflight.lock().await.is_empty(), "idle in-flight locks pruned");
    }

    #[test]
    fn fixing_rows_skip_variants_without_comparable_quotes_and_never_invent() {
        let results = vec![
            (
                "H100".to_string(),
                "SXM".to_string(),
                json!({"quotes": [{"provider": "RunPod Community", "pricePerHourUsd": 2.69, "totalUsd": 451.92, "checkedAt": "2026-12-25T00:00:00Z"}]}),
            ),
            ("GH200".to_string(), "standard".to_string(), json!({"quotes": []})),
            ("A10".to_string(), "standard".to_string(), json!({"quotes": [], "rejectedQuotes": []})),
            (
                "L40".to_string(),
                "standard".to_string(),
                json!({"quotes": [{"provider": "Hyperstack", "pricePerHourUsd": 1.0, "totalUsd": 168.0, "checkedAt": "2026-12-25T00:00:00Z"}]}),
            ),
        ];
        let rows = fixing_rows_from_comparisons(&results);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].gpu, "H100");
        assert_eq!(rows[1].gpu, "L40");
        assert!(rows.iter().all(|r| r.provider != "GH200" && r.provider != "A10"));
    }

    #[tokio::test]
    #[ignore = "hits live RunPod and Vast.ai public APIs; run manually for full-catalog sweep load measurement"]
    async fn measure_full_catalog_sweep_load() {
        crate::compare::reset_live_call_counters();
        let cache = QuoteCache::new(Duration::from_secs(60));
        let started = Instant::now();
        let rows = compute_fixing_rows(&cache).await;
        let first_ms = started.elapsed().as_millis();
        let runpod = crate::compare::live_runpod_calls();
        let vast = crate::compare::live_vast_calls();
        let started_cached = Instant::now();
        let rows_cached = compute_fixing_rows(&cache).await;
        let cached_ms = started_cached.elapsed().as_millis();
        let runpod_cached = crate::compare::live_runpod_calls();
        let vast_cached = crate::compare::live_vast_calls();
        println!(
            "full_catalog_sweep pairs=50 rows={} wall_ms={} runpod_calls={} vast_calls={} total_upstream_calls={} cached_wall_ms={} cached_extra_upstream_calls={}",
            rows.len(),
            first_ms,
            runpod,
            vast,
            runpod + vast,
            cached_ms,
            (runpod_cached + vast_cached) - (runpod + vast)
        );
        assert_eq!(crate::fixing::fixing_scope_pairs().len(), 50);
        assert!(runpod <= 46, "runpod calls {runpod}");
        assert!(vast <= 34, "vast calls {vast}");
        assert!(!rows.is_empty());
        assert_eq!(rows.len(), rows_cached.len());
        assert_eq!(runpod_cached, runpod, "second sweep within 60s TTL must reuse cache");
        assert_eq!(vast_cached, vast, "second sweep within 60s TTL must reuse cache");
    }

    #[tokio::test]
    async fn live_feed_marks_unreadable_fixing_history_as_unavailable() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rackcite-live-test-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cache = QuoteCache::new(Duration::from_secs(60));
        {
            let mut map = cache.inner.map.lock().await;
            for (gpu, variant) in TOP_VARIANTS {
                map.insert(
                    format!("{gpu}|{variant}|168|on-demand"),
                    (Instant::now(), json!({"quotes": [], "rejectedQuotes": []})),
                );
            }
        }
        let receipts = ReceiptStore::new(dir.join("receipts.json"));
        let activity = ActivityLog::default();

        let ok_store = FixingStore::new(dir.join("missing-fixing.json"));
        let ok_feed = build_live_feed(&cache, &ok_store, &receipts, &activity).await;
        assert_eq!(ok_feed["fixingAvailable"], true);
        assert!(ok_feed["fixingError"].is_null());
        assert!(ok_feed["fixing"].is_null());

        let bad_path = dir.join("bad-fixing.json");
        std::fs::write(&bad_path, "{broken").unwrap();
        let bad_store = FixingStore::new(&bad_path);
        let bad_feed = build_live_feed(&cache, &bad_store, &receipts, &activity).await;
        assert_eq!(bad_feed["fixingAvailable"], false);
        assert!(bad_feed["fixingError"].as_str().is_some());
        assert!(bad_feed["fixing"].is_null());
        assert!(bad_feed["fixingSparkline"]["points"].as_array().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
