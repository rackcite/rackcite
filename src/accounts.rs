//! Account, session, API key, CSRF, watchlist, and rate-limit storage.
//! Secrets at rest: only Argon2 password hashes, SHA-256 session token hashes,
//! and SHA-256 API key hashes. Plaintext passwords, session tokens, and API
//! keys are never persisted or logged.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::catalog;
use crate::receipts::new_receipt_id;
use crate::x402::rfc3339_from_unix;

pub const SESSION_COOKIE: &str = "rackcite_session";
pub const CSRF_COOKIE: &str = "rackcite_csrf";
pub const SESSION_TTL_SECS: i64 = 7 * 24 * 60 * 60;
const MAX_HISTORY_PER_USER: usize = 200;
const MAX_WATCHLIST_PER_USER: usize = 50;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct User {
    pub id: String,
    pub email: String,
    pub password_hash: String,
    pub created_at: i64,
}

impl User {
    pub fn created_at_rfc3339(&self) -> String {
        rfc3339_from_unix(self.created_at)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub token_hash: String,
    pub user_id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub csrf_token: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ApiKey {
    pub id: String,
    pub user_id: String,
    pub name: String,
    pub key_hash: String,
    pub prefix: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

impl ApiKey {
    pub fn created_at_rfc3339(&self) -> String {
        rfc3339_from_unix(self.created_at)
    }

    pub fn last_used_rfc3339(&self) -> Option<String> {
        self.last_used_at.map(rfc3339_from_unix)
    }

    pub fn revoked(&self) -> bool {
        self.revoked_at.is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct UsageCounters {
    pub preview_count: u64,
    pub quote_challenge_count: u64,
    pub quote_paid_count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageKind {
    Preview,
    QuoteChallenge,
    QuotePaid,
}

impl UsageKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            UsageKind::Preview => "preview",
            UsageKind::QuoteChallenge => "quote-challenge",
            UsageKind::QuotePaid => "quote-paid",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct QuoteHistoryEntry {
    pub id: String,
    pub user_id: String,
    pub recorded_at: String,
    pub gpu: String,
    pub variant: String,
    pub hours: u64,
    pub kind: String,
    pub cheapest_provider: Option<String>,
    pub price_per_hour_usd: Option<f64>,
    pub total_usd: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct WatchlistItem {
    pub id: String,
    pub user_id: String,
    pub gpu: String,
    pub variant: String,
    pub target_price_usd: f64,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountData {
    pub users: BTreeMap<String, User>,
    pub sessions: BTreeMap<String, Session>,
    pub api_keys: Vec<ApiKey>,
    pub usage: BTreeMap<String, UsageCounters>,
    pub watchlist: Vec<WatchlistItem>,
    pub quote_history: Vec<QuoteHistoryEntry>,
    pub receipt_owners: BTreeMap<String, String>,
}

#[derive(Clone)]
pub struct AccountStore {
    path: Arc<PathBuf>,
    inner: Arc<Mutex<AccountData>>,
    #[cfg(test)]
    fail_persist_after: Arc<std::sync::atomic::AtomicUsize>,
}

impl AccountStore {
    /// Opens the account store. An existing store that cannot be read or parsed
    /// fails closed instead of silently becoming empty (which a later mutation
    /// could persist over the real data). Empty state is created only when the
    /// file does not exist yet.
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        let data = match std::fs::read_to_string(&path) {
            Ok(raw) => {
                if raw.trim().is_empty() {
                    return Err(format!(
                        "account store {} is empty; refusing to replace it with empty state",
                        path.display()
                    ));
                }
                serde_json::from_str::<AccountData>(&raw).map_err(|err| {
                    format!(
                        "account store {} has invalid JSON: {err}; refusing to start with empty state",
                        path.display()
                    )
                })?
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => AccountData::default(),
            Err(err) => {
                return Err(format!(
                    "failed to read account store {}: {err}",
                    path.display()
                ))
            }
        };
        Ok(Self {
            path: Arc::new(path),
            inner: Arc::new(Mutex::new(data)),
            #[cfg(test)]
            fail_persist_after: Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX)),
        })
    }

    pub fn from_env() -> Result<Self, String> {
        let path = std::env::var("ACCOUNT_STORE_FILE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "data/accounts.json".to_string());
        Self::new(path)
    }

    #[cfg(test)]
    pub(crate) fn inject_persist_failure_after(&self, successful_writes: usize) {
        self.fail_persist_after
            .store(successful_writes, Ordering::SeqCst);
    }

    async fn persist(&self, data: &AccountData) -> Result<(), String> {
        #[cfg(test)]
        {
            let remaining = self.fail_persist_after.load(Ordering::SeqCst);
            if remaining != usize::MAX {
                if remaining == 0 {
                    self.fail_persist_after.store(usize::MAX, Ordering::SeqCst);
                    return Err("injected persist failure".to_string());
                }
                self.fail_persist_after
                    .fetch_sub(1, Ordering::SeqCst);
            }
        }
        let path = self.path.as_ref();
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                tokio::fs::create_dir_all(dir)
                    .await
                    .map_err(|e| format!("failed to create account store dir: {e}"))?;
            }
        }
        static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = PathBuf::from(format!(
            "{}.{}.{}.{}.tmp",
            path.to_string_lossy(),
            std::process::id(),
            nanos,
            seq
        ));
        let mut bytes = serde_json::to_vec_pretty(data)
            .map_err(|e| format!("failed to serialize account store: {e}"))?;
        bytes.push(b'\n');

        // Best-effort 0600 from creation so password hashes never sit world-readable.
        let write_result = {
            use std::os::unix::fs::OpenOptionsExt;
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp);
            match file {
                Ok(mut f) => {
                    use std::io::Write;
                    f.write_all(&bytes)
                        .and_then(|_| f.sync_all())
                        .map_err(|e| format!("failed to write account store: {e}"))
                }
                Err(e) => Err(format!("failed to create temp account store: {e}")),
            }
        };
        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        if let Err(err) = tokio::fs::rename(&tmp, path).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(format!("failed to atomically replace account store: {err}"));
        }
        Ok(())
    }

    pub async fn find_user_by_email(&self, email: &str) -> Option<User> {
        let data = self.inner.lock().await;
        data.users.values().find(|u| u.email == email).cloned()
    }

    pub async fn get_user(&self, user_id: &str) -> Option<User> {
        self.inner.lock().await.users.get(user_id).cloned()
    }

    /// Insert a new user if email is unique. Password hashing happens outside
    /// the lock on a blocking worker thread.
    pub async fn signup(
        &self,
        email_raw: &str,
        password: &str,
    ) -> Result<User, &'static str> {
        let email = validate_email(email_raw).map_err(|_| "invalid_email")?;
        validate_password(password).map_err(|_| "weak_password")?;
        let pw = password.to_string();
        let password_hash = tokio::task::spawn_blocking(move || hash_password(&pw))
            .await
            .map_err(|_| "store_unavailable")?
            .map_err(|_| "store_unavailable")?;
        let mut data = self.inner.lock().await;
        if data.users.values().any(|u| u.email == email) {
            return Err("duplicate_email");
        }
        let user = User {
            id: new_receipt_id(),
            email,
            password_hash,
            created_at: now_unix(),
        };
        data.users.insert(user.id.clone(), user.clone());
        if self.persist(&data).await.is_err() {
            data.users.remove(&user.id);
            return Err("store_unavailable");
        }
        Ok(user)
    }

    /// Verifies login credentials with a dummy Argon2 hash check on unknown
    /// emails so the code path and hashing cost stay constant-ish.
    pub async fn verify_login(&self, email_raw: &str, password: &str) -> Option<User> {
        let email = normalize_email(email_raw);
        let found = self.find_user_by_email(&email).await;
        let hash_str = found
            .as_ref()
            .map(|u| u.password_hash.clone())
            .unwrap_or_else(|| dummy_password_hash().to_string());
        let pw = password.to_string();
        let ok = tokio::task::spawn_blocking(move || verify_password_hash(&hash_str, &pw))
            .await
            .unwrap_or(false);
        if ok {
            found
        } else {
            None
        }
    }

    pub async fn create_session(&self, user_id: &str) -> Result<(String, String), String> {
        self.create_session_at(user_id, now_unix(), SESSION_TTL_SECS)
            .await
    }

    pub async fn create_session_at(
        &self,
        user_id: &str,
        now: i64,
        ttl_secs: i64,
    ) -> Result<(String, String), String> {
        let raw_token = random_hex(32);
        let token_hash = sha256_hex(raw_token.as_bytes());
        let csrf_token = random_hex(32);
        let mut data = self.inner.lock().await;
        let previous_sessions = data.sessions.clone();
        data.sessions.retain(|_, s| s.expires_at > now);
        data.sessions.insert(
            token_hash.clone(),
            Session {
                token_hash,
                user_id: user_id.to_string(),
                created_at: now,
                expires_at: now + ttl_secs,
                csrf_token: csrf_token.clone(),
            },
        );
        if let Err(err) = self.persist(&data).await {
            data.sessions = previous_sessions;
            return Err(err);
        }
        Ok((raw_token, csrf_token))
    }

    /// Returns the live session (with its csrf token) and prunes expired sessions.
    pub async fn find_session(&self, raw_token: &str) -> Option<Session> {
        if raw_token.is_empty() || raw_token.len() > 128 {
            return None;
        }
        let token_hash = sha256_hex(raw_token.as_bytes());
        let mut data = self.inner.lock().await;
        let now = now_unix();
        let before = data.sessions.len();
        data.sessions.retain(|_, s| s.expires_at > now);
        let mut pruned = data.sessions.len() != before;
        let found = data.sessions.get(&token_hash).cloned();
        if let Some(s) = &found {
            if !data.users.contains_key(&s.user_id) {
                data.sessions.remove(&token_hash);
                pruned = true;
            }
        }
        if pruned {
            let _ = self.persist(&data).await;
        }
        found.filter(|s| data.users.contains_key(&s.user_id))
    }

    pub async fn delete_session(&self, raw_token: &str) -> Result<(), String> {
        let token_hash = sha256_hex(raw_token.as_bytes());
        let mut data = self.inner.lock().await;
        let removed = data.sessions.remove(&token_hash);
        if let Err(err) = self.persist(&data).await {
            if let Some(session) = removed {
                data.sessions.insert(token_hash, session);
            }
            return Err(err);
        }
        Ok(())
    }

    pub async fn create_api_key(
        &self,
        user_id: &str,
        name_raw: &str,
    ) -> Result<(String, ApiKey), String> {
        let name = name_raw.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err("Key name must be 1 to 64 characters with no control characters.".to_string());
        }
        let raw_key = format!("rc_live_{}", random_hex(24));
        let key_hash = sha256_hex(raw_key.as_bytes());
        let prefix: String = raw_key.chars().take(16).collect();
        let key = ApiKey {
            id: new_receipt_id(),
            user_id: user_id.to_string(),
            name: name.to_string(),
            key_hash,
            prefix,
            created_at: now_unix(),
            last_used_at: None,
            revoked_at: None,
        };
        let mut data = self.inner.lock().await;
        data.api_keys.push(key.clone());
        if let Err(err) = self.persist(&data).await {
            if let Some(pos) = data.api_keys.iter().position(|k| k.id == key.id) {
                data.api_keys.remove(pos);
            }
            return Err(err);
        }
        Ok((raw_key, key))
    }

    pub async fn list_api_keys(&self, user_id: &str) -> Vec<ApiKey> {
        let data = self.inner.lock().await;
        let mut keys: Vec<ApiKey> = data
            .api_keys
            .iter()
            .filter(|k| k.user_id == user_id)
            .cloned()
            .collect();
        keys.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        keys
    }

    pub async fn revoke_api_key(&self, user_id: &str, key_id: &str) -> Result<bool, String> {
        let mut data = self.inner.lock().await;
        let mut changed = false;
        let mut previous = Vec::new();
        for (idx, key) in data.api_keys.iter_mut().enumerate() {
            if key.user_id == user_id && key.id == key_id && key.revoked_at.is_none() {
                previous.push((idx, key.revoked_at));
                key.revoked_at = Some(now_unix());
                changed = true;
            }
        }
        if changed {
            if let Err(err) = self.persist(&data).await {
                for (idx, old) in previous {
                    if let Some(key) = data.api_keys.get_mut(idx) {
                        key.revoked_at = old;
                    }
                }
                return Err(err);
            }
        }
        Ok(changed)
    }

    /// Authenticates a presented plaintext API key; revoked/unknown keys return None.
    /// Touches lastUsedAt at most once per minute per key to limit disk writes.
    pub async fn authenticate_api_key(&self, raw_key: &str) -> Option<(String, String)> {
        if !raw_key.starts_with("rc_live_") || raw_key.len() > 128 {
            return None;
        }
        let key_hash = sha256_hex(raw_key.as_bytes());
        let mut data = self.inner.lock().await;
        let now = now_unix();
        let mut touch = false;
        let mut found: Option<(String, String)> = None;
        for key in data.api_keys.iter_mut() {
            if key.key_hash == key_hash {
                if key.revoked_at.is_some() {
                    return None;
                }
                if key.last_used_at.map(|t| now - t >= 60).unwrap_or(true) {
                    key.last_used_at = Some(now);
                    touch = true;
                }
                found = Some((key.user_id.clone(), key.id.clone()));
                break;
            }
        }
        if touch {
            let _ = self.persist(&data).await;
        }
        found
    }

    pub async fn usage_for(&self, user_id: &str) -> UsageCounters {
        self.inner
            .lock()
            .await
            .usage
            .get(user_id)
            .cloned()
            .unwrap_or_default()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn record_usage(
        &self,
        user_id: &str,
        kind: UsageKind,
        gpu: &str,
        variant: &str,
        hours: u64,
        cheapest_provider: Option<String>,
        price_per_hour_usd: Option<f64>,
        total_usd: Option<f64>,
    ) {
        let mut data = self.inner.lock().await;
        {
            let counters = data.usage.entry(user_id.to_string()).or_default();
            match kind {
                UsageKind::Preview => counters.preview_count += 1,
                UsageKind::QuoteChallenge => counters.quote_challenge_count += 1,
                UsageKind::QuotePaid => counters.quote_paid_count += 1,
            }
        }
        data.quote_history.push(QuoteHistoryEntry {
            id: new_receipt_id(),
            user_id: user_id.to_string(),
            recorded_at: crate::x402::rfc3339_now(),
            gpu: gpu.to_string(),
            variant: variant.to_string(),
            hours,
            kind: kind.as_str().to_string(),
            cheapest_provider,
            price_per_hour_usd,
            total_usd,
        });
        // Keep only the newest MAX_HISTORY_PER_USER rows per user.
        let mut user_indices: Vec<usize> = data
            .quote_history
            .iter()
            .enumerate()
            .filter(|(_, e)| e.user_id == user_id)
            .map(|(i, _)| i)
            .collect();
        if user_indices.len() > MAX_HISTORY_PER_USER {
            let drop_count = user_indices.len() - MAX_HISTORY_PER_USER;
            user_indices.truncate(drop_count);
            user_indices.sort_unstable();
            user_indices.reverse();
            for idx in user_indices {
                data.quote_history.remove(idx);
            }
        }
        if data.quote_history.len() > 20_000 {
            let excess = data.quote_history.len() - 20_000;
            data.quote_history.drain(..excess);
        }
        let _ = self.persist(&data).await;
    }

    pub async fn quote_history_for(&self, user_id: &str) -> Vec<QuoteHistoryEntry> {
        let data = self.inner.lock().await;
        let mut rows: Vec<QuoteHistoryEntry> = data
            .quote_history
            .iter()
            .filter(|e| e.user_id == user_id)
            .cloned()
            .collect();
        rows.reverse();
        rows
    }

    pub async fn watchlist_for(&self, user_id: &str) -> Vec<WatchlistItem> {
        self.inner
            .lock()
            .await
            .watchlist
            .iter()
            .filter(|w| w.user_id == user_id)
            .cloned()
            .collect()
    }

    pub async fn add_watchlist(
        &self,
        user_id: &str,
        gpu_raw: &str,
        variant_raw: &str,
        target_raw: &str,
    ) -> Result<WatchlistItem, String> {
        let gpu = catalog::lookup_gpu(gpu_raw)
            .ok_or_else(|| "GPU must be a catalog GPU model.".to_string())?;
        let variant_entry = catalog::lookup_variant(gpu, variant_raw)
            .ok_or_else(|| format!("Variant is not valid for {gpu}."))?;
        let target: f64 = target_raw
            .trim()
            .parse()
            .map_err(|_| "Target price must be a positive number in USD/hour.".to_string())?;
        if !target.is_finite() || target <= 0.0 || target > 100_000.0 {
            return Err("Target price must be greater than 0 and at most 100000 USD/hour.".to_string());
        }
        let rounded_target = (target * 100.0).round() / 100.0;
        if !rounded_target.is_finite() || rounded_target <= 0.0 {
            return Err("Target price must be at least 0.01 USD/hour.".to_string());
        }
        let mut data = self.inner.lock().await;
        let existing_count = data.watchlist.iter().filter(|w| w.user_id == user_id).count();
        if existing_count >= MAX_WATCHLIST_PER_USER {
            return Err("Watchlist limit reached (50 items). Remove an item first.".to_string());
        }
        if data.watchlist.iter().any(|w| {
            w.user_id == user_id
                && w.gpu == gpu
                && w.variant == variant_entry.variant
        }) {
            return Err(format!(
                "{gpu} {} is already on your watchlist; remove it before re-adding.",
                variant_entry.variant
            ));
        }
        let item = WatchlistItem {
            id: new_receipt_id(),
            user_id: user_id.to_string(),
            gpu: gpu.to_string(),
            variant: variant_entry.variant.to_string(),
            target_price_usd: rounded_target,
            created_at: now_unix(),
        };
        data.watchlist.push(item.clone());
        if let Err(err) = self.persist(&data).await {
            if let Some(pos) = data.watchlist.iter().position(|w| w.id == item.id) {
                data.watchlist.remove(pos);
            }
            return Err(err);
        }
        Ok(item)
    }

    pub async fn remove_watchlist(&self, user_id: &str, item_id: &str) -> Result<bool, String> {
        let mut data = self.inner.lock().await;
        let previous = data.watchlist.clone();
        let before = data.watchlist.len();
        data.watchlist.retain(|w| !(w.user_id == user_id && w.id == item_id));
        let removed = data.watchlist.len() != before;
        if removed {
            if let Err(err) = self.persist(&data).await {
                data.watchlist = previous;
                return Err(err);
            }
        }
        Ok(removed)
    }

    pub async fn link_receipt(&self, receipt_id: &str, user_id: &str) {
        let mut data = self.inner.lock().await;
        data.receipt_owners.insert(receipt_id.to_string(), user_id.to_string());
        let _ = self.persist(&data).await;
    }

    pub async fn receipt_ids_for(&self, user_id: &str) -> Vec<String> {
        self.inner
            .lock()
            .await
            .receipt_owners
            .iter()
            .filter(|(_, uid)| uid.as_str() == user_id)
            .map(|(rid, _)| rid.clone())
            .collect()
    }
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u64;
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= (x ^ y) as u64;
    }
    diff == 0
}

pub fn random_hex(nbytes: usize) -> String {
    let mut buf = vec![0u8; nbytes];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .is_ok();
    if !ok {
        static FALLBACK_SEQ: AtomicU64 = AtomicU64::new(0);
        let mut seed = Vec::new();
        seed.extend_from_slice(&now_unix().to_be_bytes());
        seed.extend_from_slice(
            &std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
                .to_be_bytes(),
        );
        seed.extend_from_slice(&std::process::id().to_be_bytes());
        let mut out = Vec::new();
        while out.len() < nbytes {
            seed.extend_from_slice(&FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed).to_be_bytes());
            out.extend_from_slice(&Sha256::digest(&seed));
        }
        out.truncate(nbytes);
        return out.iter().map(|b| format!("{b:02x}")).collect();
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash_password(password: &str) -> Result<String, argon2::password_hash::Error> {
    let salt_bytes = random_hex(16);
    let salt_raw = hex_decode(&salt_bytes).unwrap_or_else(|| vec![7u8; 16]);
    let salt = SaltString::encode_b64(&salt_raw)?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok())
        .collect()
}

pub fn verify_password_hash(hash: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn dummy_password_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        let salt = SaltString::encode_b64(b"rackcite-dummy01").expect("valid dummy salt");
        Argon2::default()
            .hash_password(b"not-a-real-account-password", &salt)
            .map(|h| h.to_string())
            .unwrap_or_default()
    })
}

pub fn normalize_email(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

pub fn validate_email(raw: &str) -> Result<String, String> {
    let email = normalize_email(raw);
    if email.is_empty() || email.len() > 254 || email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Enter a valid email address.".to_string());
    }
    let parts: Vec<&str> = email.split('@').collect();
    if parts.len() != 2 {
        return Err("Enter a valid email address.".to_string());
    }
    let (local, domain) = (parts[0], parts[1]);
    if local.is_empty() || local.len() > 64 || domain.is_empty() || !domain.contains('.') {
        return Err("Enter a valid email address.".to_string());
    }
    if !local.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')) {
        return Err("Enter a valid email address.".to_string());
    }
    if !domain
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
    {
        return Err("Enter a valid email address.".to_string());
    }
    let tld = domain.rsplit('.').next().unwrap_or("");
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err("Enter a valid email address.".to_string());
    }
    Ok(email)
}

pub fn validate_password(password: &str) -> Result<(), String> {
    if password.chars().count() < 10 {
        return Err("Password must be at least 10 characters.".to_string());
    }
    if password.len() > 1024 {
        return Err("Password must be at most 1024 bytes.".to_string());
    }
    Ok(())
}

/// Only local absolute paths ("/dashboard?...") are allowed redirect targets;
/// scheme-relative "//evil" or backslash paths are rejected.
pub fn safe_next_path(raw: Option<&str>) -> String {
    let Some(s) = raw.map(str::trim) else {
        return "/dashboard".to_string();
    };
    if s.starts_with('/')
        && !s.starts_with("//")
        && !s.contains('\\')
        && !s.chars().any(|c| c.is_control())
        && s.len() <= 512
    {
        s.to_string()
    } else {
        "/dashboard".to_string()
    }
}

#[derive(Clone, Default)]
pub struct RateLimiter {
    inner: Arc<StdMutex<HashMap<String, VecDeque<i64>>>>,
}

impl RateLimiter {
    pub fn is_blocked(&self, key: &str, now: i64, max_failures: usize, window_secs: i64) -> bool {
        let map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(times) = map.get(key) else {
            return false;
        };
        let recent = times.iter().filter(|&&t| now - t < window_secs).count();
        recent >= max_failures
    }

    /// Atomically checks the limit and records an attempt under one lock.
    /// Returns true when allowed, false when blocked.
    pub fn try_record(
        &self,
        key: &str,
        now: i64,
        max_attempts: usize,
        window_secs: i64,
    ) -> bool {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 10_000 {
            map.retain(|_, ts| ts.back().map(|t| now - t < window_secs * 4).unwrap_or(false));
        }
        let entry = map.entry(key.to_string()).or_default();
        while entry.front().map(|&t| now - t >= window_secs).unwrap_or(false) {
            entry.pop_front();
        }
        if entry.len() >= max_attempts {
            return false;
        }
        entry.push_back(now);
        true
    }

    pub fn record_failure(&self, key: &str, now: i64, window_secs: i64) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 10_000 {
            map.retain(|_, ts| ts.back().map(|t| now - t < window_secs * 4).unwrap_or(false));
        }
        let entry = map.entry(key.to_string()).or_default();
        while entry.front().map(|&t| now - t >= window_secs).unwrap_or(false) {
            entry.pop_front();
        }
        entry.push_back(now);
    }

    pub fn clear(&self, key: &str) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("rackcite-acct-test-{}-{nanos}", std::process::id()))
            .join(name)
    }

    #[test]
    fn email_password_validation_and_safe_next() {
        assert!(validate_email("User.Name+tag@Example.COM").is_ok());
        assert_eq!(validate_email("  User@Example.com ").unwrap(), "user@example.com");
        for bad in ["", "a@b", "a@@b.com", "a b@c.com", "a@b.c", "<script>@x.com", "@x.com"] {
            assert!(validate_email(bad).is_err(), "should reject {bad:?}");
        }
        assert!(validate_password("1234567890").is_ok());
        assert!(validate_password("123456789").is_err());
        assert_eq!(safe_next_path(Some("/dashboard")), "/dashboard");
        assert_eq!(safe_next_path(Some("https://evil.test")), "/dashboard");
        assert_eq!(safe_next_path(Some("//evil.test")), "/dashboard");
        assert_eq!(safe_next_path(None), "/dashboard");
    }

    #[test]
    fn argon2_hash_verify_and_dummy_path() {
        let h = hash_password("correct horse battery").unwrap();
        assert!(h.starts_with("$argon2"));
        assert!(!h.contains("correct horse"));
        assert!(verify_password_hash(&h, "correct horse battery"));
        assert!(!verify_password_hash(&h, "wrong password 123"));
        let d = dummy_password_hash();
        assert!(verify_password_hash(d, "not-a-real-account-password"));
        assert!(!verify_password_hash(d, "other"));
    }

    #[test]
    fn constant_time_compare_and_rate_limiter() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        let rl = RateLimiter::default();
        for i in 0..10 {
            assert!(!rl.is_blocked("k", 1000 + i, 10, 900));
            rl.record_failure("k", 1000 + i, 900);
        }
        assert!(rl.is_blocked("k", 1015, 10, 900));
        assert!(!rl.is_blocked("other", 1015, 10, 900));
        rl.clear("k");
        assert!(!rl.is_blocked("k", 1015, 10, 900));
        // Window expiry: failures older than window drop out.
        for i in 0..10 {
            rl.record_failure("w", 1000 + i, 900);
        }
        assert!(rl.is_blocked("w", 1015, 10, 900));
        assert!(!rl.is_blocked("w", 1910, 10, 900));
    }

    #[tokio::test]
    async fn store_signup_sessions_keys_watchlist_and_no_plaintext_at_rest() {
        let dir = temp_path("nested");
        let path = dir.join("accounts.json");
        let store = AccountStore::new(&path).unwrap();
        let user = store.signup("Alice@Example.com", "password-12345").await.unwrap();
        assert_eq!(user.email, "alice@example.com");
        assert_eq!(
            store.signup("alice@example.com", "password-12345").await,
            Err("duplicate_email")
        );
        assert!(store.verify_login("alice@example.com", "password-12345").await.is_some());
        assert!(store.verify_login("nobody@example.com", "password-12345").await.is_none());
        assert!(store.verify_login("alice@example.com", "wrong-password-1").await.is_none());

        let (raw_tok, csrf1) = store.create_session(&user.id).await.unwrap();
        let sess = store.find_session(&raw_tok).await.unwrap();
        assert_eq!(sess.csrf_token, csrf1);

        // Expired session rejected and pruned.
        let (exp_tok, _) = store
            .create_session_at(&user.id, now_unix() - 1000, 60)
            .await
            .unwrap();
        assert!(store.find_session(&exp_tok).await.is_none());

        let (api_key, rec) = store.create_api_key(&user.id, "CI key").await.unwrap();
        assert!(api_key.starts_with("rc_live_"));
        assert_eq!(store.authenticate_api_key(&api_key).await.map(|x| x.0), Some(user.id.clone()));
        assert_eq!(store.authenticate_api_key("rc_live_bogus").await, None);
        assert!(store.revoke_api_key(&user.id, &rec.id).await.unwrap());
        assert_eq!(store.authenticate_api_key(&api_key).await, None);

        store.add_watchlist(&user.id, "h100", "sxm", "2.50").await.unwrap();
        assert!(store.add_watchlist(&user.id, "H100", "SXM", "2.00").await.is_err());
        assert!(store.add_watchlist(&user.id, "H100", "BADVAR", "2.0").await.is_err());
        assert!(store.add_watchlist(&user.id, "H100", "SXM", "-1").await.is_err());
        assert!(store.add_watchlist(&user.id, "NOPE", "SXM", "2.0").await.is_err());
        let wl = store.watchlist_for(&user.id).await;
        assert_eq!(wl.len(), 1);
        assert_eq!(wl[0].gpu, "H100");

        store.record_usage(&user.id, UsageKind::Preview, "H100", "SXM", 168, Some("X".into()), Some(2.5), Some(420.0)).await;
        assert_eq!(store.usage_for(&user.id).await.preview_count, 1);
        assert_eq!(store.quote_history_for(&user.id).await.len(), 1);

        store.link_receipt("rcpt-1", &user.id).await;
        assert_eq!(store.receipt_ids_for(&user.id).await, vec!["rcpt-1".to_string()]);

        // Reopen from disk: persistent across instances, file 0600, no plaintext secrets.
        let reopened = AccountStore::new(&path).unwrap();
        assert!(reopened.find_session(&raw_tok).await.is_some());
        let raw_file = std::fs::read_to_string(&path).unwrap();
        assert!(!raw_file.contains("password-12345"));
        assert!(!raw_file.contains(&raw_tok));
        assert!(!raw_file.contains(&api_key));
        assert!(raw_file.contains("CI key")); // key display name is not secret
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        store.delete_session(&raw_tok).await.unwrap();
        assert!(AccountStore::new(&path).unwrap().find_session(&raw_tok).await.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn existing_unreadable_store_fails_closed_and_is_preserved() {
        let dir = temp_path("corrupt");
        let path = dir.join("accounts.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "{not valid json").unwrap();
        let err = match AccountStore::new(&path) {
            Ok(_) => panic!("malformed store must not initialize empty"),
            Err(err) => err,
        };
        assert!(err.contains("invalid JSON"), "unexpected error: {err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not valid json");

        let empty_path = dir.join("empty.json");
        std::fs::write(&empty_path, "   \n").unwrap();
        assert!(AccountStore::new(&empty_path).is_err());
        assert_eq!(std::fs::read_to_string(&empty_path).unwrap(), "   \n");

        // A missing file is the only case that initializes empty state.
        let missing = dir.join("missing.json");
        assert!(AccountStore::new(&missing).is_ok());
        assert!(!missing.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn watchlist_rejects_targets_that_round_to_zero() {
        let dir = temp_path("tiny");
        let path = dir.join("accounts.json");
        let store = AccountStore::new(&path).unwrap();
        let user = store.signup("tiny@example.com", "password-12345").await.unwrap();
        assert!(store.add_watchlist(&user.id, "H100", "SXM", "0.004").await.is_err());
        assert!(store.add_watchlist(&user.id, "H100", "SXM", "0.001").await.is_err());
        assert!(store.watchlist_for(&user.id).await.is_empty());
        let ok = store.add_watchlist(&user.id, "H100", "SXM", "0.01").await.unwrap();
        assert!(ok.target_price_usd > 0.0);
        assert_eq!(ok.target_price_usd, 0.01);
        // Variant validity is checked against the selected GPU's catalog variants.
        assert!(store.add_watchlist(&user.id, "GH200", "SXM", "2.00").await.is_err());
        assert!(store.add_watchlist(&user.id, "GH200", "standard", "2.00").await.is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn failed_persist_rolls_back_in_memory_mutations() {
        let dir = temp_path("rollback");
        let path = dir.join("accounts.json");
        let store = AccountStore::new(&path).unwrap();

        // Signup rolls back when the write fails, so retry is not duplicate_email.
        store.inject_persist_failure_after(0);
        assert_eq!(
            store.signup("rollback@example.com", "password-12345").await,
            Err("store_unavailable")
        );
        assert!(store.find_user_by_email("rollback@example.com").await.is_none());
        let user = store.signup("rollback@example.com", "password-12345").await.unwrap();

        // Session deletion rolls back when persistence fails.
        let (raw_tok, _) = store.create_session(&user.id).await.unwrap();
        store.inject_persist_failure_after(0);
        assert!(store.delete_session(&raw_tok).await.is_err());
        assert!(store.find_session(&raw_tok).await.is_some());

        // API key creation rolls back.
        store.inject_persist_failure_after(0);
        assert!(store.create_api_key(&user.id, "CI").await.is_err());
        assert!(store.list_api_keys(&user.id).await.is_empty());
        let (api_key, rec) = store.create_api_key(&user.id, "CI").await.unwrap();

        // API key revocation rolls back.
        store.inject_persist_failure_after(0);
        assert!(store.revoke_api_key(&user.id, &rec.id).await.is_err());
        assert!(!store.list_api_keys(&user.id).await[0].revoked());
        assert!(store.authenticate_api_key(&api_key).await.is_some());

        // Watchlist add and remove roll back.
        store.inject_persist_failure_after(0);
        assert!(store.add_watchlist(&user.id, "H100", "SXM", "2.50").await.is_err());
        assert!(store.watchlist_for(&user.id).await.is_empty());
        let item = store.add_watchlist(&user.id, "H100", "SXM", "2.50").await.unwrap();
        store.inject_persist_failure_after(0);
        assert!(store.remove_watchlist(&user.id, &item.id).await.is_err());
        assert_eq!(store.watchlist_for(&user.id).await.len(), 1);

        // Session creation rolls back on failed persist.
        store.inject_persist_failure_after(0);
        assert!(store.create_session(&user.id).await.is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

}
