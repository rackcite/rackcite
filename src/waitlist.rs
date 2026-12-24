//! Price-alert waitlist: append-only JSONL records, never publicly listable.
//! Emails are stored only in the configured data-volume file (mode 0600) and
//! are never logged or returned by any listing endpoint.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::accounts::RateLimiter;
use crate::receipts::new_receipt_id;
use crate::x402::rfc3339_now;

pub const WAITLIST_INTENT: &str = "price_alert";
pub const WAITLIST_RATE_MAX: usize = 5;
pub const WAITLIST_RATE_WINDOW_SECS: i64 = 600;
pub const MAX_CONTEXT_LEN: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WaitlistRecord {
    pub id: String,
    pub email: String,
    pub intent: String,
    pub gpu: Option<String>,
    pub variant: Option<String>,
    pub provider: Option<String>,
    pub created_at: String,
}

#[derive(Clone)]
pub struct WaitlistStore {
    path: Arc<PathBuf>,
    lock: Arc<Mutex<()>>,
    limiter: RateLimiter,
}

impl WaitlistStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Arc::new(path.into()),
            lock: Arc::new(Mutex::new(())),
            limiter: RateLimiter::default(),
        }
    }

    pub fn from_env() -> Self {
        let path = std::env::var("WAITLIST_FILE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "data/waitlist.jsonl".to_string());
        Self::new(path)
    }

    pub fn path(&self) -> &Path {
        self.path.as_path()
    }

    /// Atomically checks the per-IP limit and records this attempt.
    /// Returns true when the attempt is allowed, false when rate limited.
    pub fn try_acquire(&self, ip: &str, now: i64) -> bool {
        self.limiter.try_record(
            ip,
            now,
            WAITLIST_RATE_MAX,
            WAITLIST_RATE_WINDOW_SECS,
        )
    }

    /// Appends one record as a JSON line. Returns Ok(true) when appended,
    /// Ok(false) when an identical email+context record already exists.
    pub async fn append_if_new(
        &self,
        record: WaitlistRecord,
    ) -> Result<bool, String> {
        let _guard = self.lock.lock().await;
        let existing = self.read_records().await?;
        let duplicate = existing.iter().any(|r| {
            r.email.eq_ignore_ascii_case(&record.email)
                && r.intent == record.intent
                && r.gpu == record.gpu
                && r.variant == record.variant
                && r.provider == record.provider
        });
        if duplicate {
            return Ok(false);
        }
        self.append_line(&record).await?;
        Ok(true)
    }

    async fn read_records(&self) -> Result<Vec<WaitlistRecord>, String> {
        match tokio::fs::read_to_string(self.path()).await {
            Ok(raw) => {
                let mut out = Vec::new();
                for line in raw.lines().filter(|l| !l.trim().is_empty()) {
                    if let Ok(rec) = serde_json::from_str::<WaitlistRecord>(line) {
                        out.push(rec);
                    }
                }
                Ok(out)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(format!("failed to read waitlist file: {err}")),
        }
    }

    async fn append_line(&self, record: &WaitlistRecord) -> Result<(), String> {
        if let Some(dir) = self.path().parent() {
            if !dir.as_os_str().is_empty() {
                tokio::fs::create_dir_all(dir)
                    .await
                    .map_err(|e| format!("failed to create waitlist dir: {e}"))?;
            }
        }
        let mut line = serde_json::to_string(record)
            .map_err(|e| format!("failed to serialize waitlist record: {e}"))?;
        line.push('\n');
        // Recover from a previously truncated write: if the file does not end
        // with a newline, terminate the partial line before appending so the
        // new record stays a readable JSONL line.
        if let Ok(existing) = tokio::fs::read(self.path()).await {
            if !existing.is_empty() && existing.last() != Some(&b'\n') {
                line.insert(0, '\n');
            }
        }
        let mut opts = tokio::fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
        }
        let mut file = opts
            .open(self.path())
            .await
            .map_err(|e| format!("failed to open waitlist file: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            tokio::fs::set_permissions(self.path(), perms)
                .await
                .map_err(|e| format!("failed to set waitlist permissions: {e}"))?;
        }
        use tokio::io::AsyncWriteExt;
        file.write_all(line.as_bytes())
            .await
            .map_err(|e| format!("failed to append waitlist record: {e}"))?;
        file.flush()
            .await
            .map_err(|e| format!("failed to flush waitlist record: {e}"))?;
        Ok(())
    }
}

/// Sanitizes optional context fields (gpu, variant, provider) to a bounded,
/// printable token. Empty values become None.
pub fn clean_context(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw else { return Ok(None) };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_CONTEXT_LEN {
        return Err("context field is too long".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '/'))
    {
        return Err("context field contains invalid characters".to_string());
    }
    Ok(Some(trimmed.to_string()))
}

pub fn new_record(
    email: String,
    intent: String,
    gpu: Option<String>,
    variant: Option<String>,
    provider: Option<String>,
) -> Result<WaitlistRecord, String> {
    Ok(WaitlistRecord {
        id: new_receipt_id()?,
        email,
        intent,
        gpu,
        variant,
        provider,
        created_at: rfc3339_now(),
    })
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
            .join(format!("rackcite-waitlist-test-{}-{nanos}", std::process::id()))
            .join(name)
    }

    #[tokio::test]
    async fn append_creates_private_file_and_dedupes() {
        let path = temp_path("waitlist.jsonl");
        let store = WaitlistStore::new(&path);
        let rec = new_record(
            "alice@example.com".to_string(),
            WAITLIST_INTENT.to_string(),
            Some("H100".to_string()),
            Some("SXM".to_string()),
            None,
        )
        .unwrap();
        assert!(store.append_if_new(rec.clone()).await.unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "waitlist file must be 0600");
        }
        // Exact duplicate is not appended again.
        assert!(!store.append_if_new(rec.clone()).await.unwrap());
        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(raw.lines().count(), 1);

        // Different context appends a second line (append-only).
        let other = new_record(
            "alice@example.com".to_string(),
            WAITLIST_INTENT.to_string(),
            Some("H200".to_string()),
            Some("SXM".to_string()),
            None,
        )
        .unwrap();
        assert!(store.append_if_new(other).await.unwrap());
        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(raw.lines().count(), 2);
        let parsed: WaitlistRecord = serde_json::from_str(raw.lines().next().unwrap()).unwrap();
        assert_eq!(parsed.email, "alice@example.com");
        assert_eq!(parsed.intent, "price_alert");
    }

    #[tokio::test]
    async fn rate_limit_blocks_after_max_attempts_per_ip() {
        let store = WaitlistStore::new(temp_path("waitlist.jsonl"));
        let now = 1_800_000_000;
        for i in 0..WAITLIST_RATE_MAX {
            assert!(store.try_acquire("203.0.113.7", now + i as i64));
        }
        assert!(!store.try_acquire("203.0.113.7", now + 10));
        assert!(store.try_acquire("203.0.113.8", now + 10));
        assert!(store.try_acquire("203.0.113.7", now + WAITLIST_RATE_WINDOW_SECS + 10));
    }

    #[tokio::test]
    async fn append_recovers_from_truncated_final_line() {
        let path = temp_path("waitlist-truncated.jsonl");
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(&path, "{\"id\":\"partial").unwrap();
        let store = WaitlistStore::new(&path);
        let rec = new_record(
            "recovered@example.com".to_string(),
            WAITLIST_INTENT.to_string(),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(store.append_if_new(rec).await.unwrap());
        let raw = std::fs::read_to_string(&path).unwrap();
        let last = raw.lines().last().unwrap();
        let parsed: WaitlistRecord = serde_json::from_str(last).unwrap();
        assert_eq!(parsed.email, "recovered@example.com");
    }

    #[test]
    fn context_sanitization_and_email_validation_helpers() {
        assert_eq!(clean_context(None).unwrap(), None);
        assert_eq!(clean_context(Some("  ")).unwrap(), None);
        assert_eq!(clean_context(Some(" H100 ")).unwrap(), Some("H100".to_string()));
        assert!(clean_context(Some("H100<script>")).is_err());
        assert!(clean_context(Some(&"A".repeat(MAX_CONTEXT_LEN + 1))).is_err());
        assert_eq!(
            crate::accounts::validate_email(" User@Example.com ").unwrap(),
            "user@example.com"
        );
        assert!(crate::accounts::validate_email("not-an-email").is_err());
    }
}
