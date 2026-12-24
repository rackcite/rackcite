use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Receipt {
    pub id: String,
    #[serde(rename = "txHash")]
    pub tx_hash: String,
    pub payer: Option<String>,
    pub amount: String,
    pub network: String,
    pub asset: String,
    pub resource: String,
    #[serde(rename = "settledAt")]
    pub settled_at: String,
    #[serde(default = "default_status")]
    pub status: String,
    /// Network-scoped idempotency/replay key ("<network>:<sha256>"); omitted
    /// from JSON for legacy receipts without one.
    #[serde(
        default,
        rename = "idempotencyKey",
        skip_serializing_if = "Option::is_none"
    )]
    pub idempotency_key: Option<String>,
}

fn default_status() -> String {
    "settled".to_string()
}

#[derive(Clone, Debug)]
pub enum SettlementClaim {
    Reserved(Receipt),
    Reconcile(Receipt),
    Settled(Receipt),
    InProgress(Receipt),
}

#[derive(Clone)]
pub struct ReceiptStore {
    path: Arc<PathBuf>,
    lock: Arc<Mutex<()>>,
}

impl ReceiptStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Arc::new(path.into()),
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn from_env() -> Self {
        let path = std::env::var("RECEIPTS_FILE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "data/receipts.json".to_string());
        Self::new(path)
    }

    pub fn path(&self) -> &Path {
        self.path.as_path()
    }

    pub async fn list(&self) -> Result<Vec<Receipt>, String> {
        let _guard = self.lock.lock().await;
        self.read_all().await
    }

    pub async fn add(&self, receipt: Receipt) -> Result<Receipt, String> {
        let _guard = self.lock.lock().await;
        let mut all = self.read_all().await?;
        all.push(receipt.clone());
        self.write_all(&all).await?;
        Ok(receipt)
    }

    /// Atomically reserve a network-scoped idempotency key before settlement.
    /// Existing records decide the outcome under the same lock so concurrent
    /// requests with the same payload cannot both reach /settle:
    /// - settled -> Settled (caller returns 409, no second settle)
    /// - settlement_pending/unknown -> Reconcile (identical-body poll allowed)
    /// - settlement_attempted/in-flight -> InProgress (409, no second settle)
    pub async fn claim_settlement(&self, attempt: Receipt) -> Result<SettlementClaim, String> {
        let key = attempt
            .idempotency_key
            .clone()
            .filter(|k| !k.is_empty())
            .ok_or_else(|| "settlement claim requires an idempotency key".to_string())?;
        let _guard = self.lock.lock().await;
        let mut all = self.read_all().await?;
        let matching: Vec<&Receipt> = all
            .iter()
            .filter(|r| r.idempotency_key.as_deref() == Some(key.as_str()))
            .collect();
        if !matching.is_empty() {
            if let Some(settled) = matching.iter().find(|r| r.status == "settled") {
                return Ok(SettlementClaim::Settled((*settled).clone()));
            }
            if let Some(pending) = matching.iter().find(|r| {
                r.status.starts_with("settlement_pending")
                    || r.status.starts_with("settlement_unknown")
            }) {
                return Ok(SettlementClaim::Reconcile((*pending).clone()));
            }
            return Ok(SettlementClaim::InProgress(matching[0].clone()));
        }
        all.push(attempt.clone());
        self.write_all(&all).await?;
        Ok(SettlementClaim::Reserved(attempt))
    }

    pub async fn update_by_id(&self, id: &str, replacement: Receipt) -> Result<(), String> {
        let _guard = self.lock.lock().await;
        let mut all = self.read_all().await?;
        let Some(slot) = all.iter_mut().find(|r| r.id == id) else {
            return Err(format!("receipt {id} not found"));
        };
        let mut replacement = replacement;
        replacement.id = id.to_string();
        *slot = replacement;
        self.write_all(&all).await
    }

    pub async fn remove_by_id(&self, id: &str) -> Result<bool, String> {
        let _guard = self.lock.lock().await;
        let mut all = self.read_all().await?;
        let before = all.len();
        all.retain(|r| r.id != id);
        if all.len() == before {
            return Ok(false);
        }
        self.write_all(&all).await?;
        Ok(true)
    }

    async fn read_all(&self) -> Result<Vec<Receipt>, String> {
        match tokio::fs::read_to_string(self.path()).await {
            Ok(raw) => {
                if raw.trim().is_empty() {
                    return Ok(Vec::new());
                }
                let value: Value = serde_json::from_str(&raw)
                    .map_err(|e| format!("receipts file {} is invalid JSON: {e}", self.path().display()))?;
                if value.is_null() {
                    return Ok(Vec::new());
                }
                serde_json::from_value::<Vec<Receipt>>(value)
                    .map_err(|e| format!("receipts file {} has invalid shape: {e}", self.path().display()))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(format!("failed to read {}: {err}", self.path().display())),
        }
    }

    async fn write_all(&self, receipts: &[Receipt]) -> Result<(), String> {
        if let Some(dir) = self.path().parent() {
            if !dir.as_os_str().is_empty() {
                tokio::fs::create_dir_all(dir)
                    .await
                    .map_err(|e| format!("failed to create receipts dir {}: {e}", dir.display()))?;
            }
        }

        static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = PathBuf::from(format!(
            "{}.{}.{}.{}.tmp",
            self.path().to_string_lossy(),
            std::process::id(),
            nanos,
            seq
        ));

        let mut bytes = serde_json::to_vec_pretty(receipts)
            .map_err(|e| format!("failed to serialize receipts: {e}"))?;
        bytes.push(b'\n');

        // Create temp file 0600 from the start so receipt records never sit
        // world-readable even under a permissive umask.
        let write_result = async {
            use tokio::io::AsyncWriteExt;
            let mut opts = tokio::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true).mode(0o600);
            let mut file = opts
                .open(&tmp_path)
                .await
                .map_err(|e| format!("failed to create temp receipts file: {e}"))?;
            file.write_all(&bytes)
                .await
                .map_err(|e| format!("failed to write temp receipts file: {e}"))?;
            file.sync_all()
                .await
                .map_err(|e| format!("failed to sync temp receipts file: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                tokio::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600))
                    .await
                    .map_err(|e| format!("failed to set receipts file permissions: {e}"))?;
            }
            Ok(())
        }
        .await;
        if let Err(err) = write_result {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(err);
        }
        if let Err(err) = tokio::fs::rename(&tmp_path, self.path()).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(format!("failed to atomically replace receipts file: {err}"));
        }
        Ok(())
    }
}

/// Reads exactly `buf.len()` bytes from `reader` or returns Err without
/// synthesizing fallback bytes (never derives entropy from time, pid, or counters).
pub(crate) fn read_random_exact<R: std::io::Read>(
    reader: std::io::Result<R>,
    buf: &mut [u8],
) -> Result<(), String> {
    let mut r = reader.map_err(|_| "operating system randomness source unavailable".to_string())?;
    r.read_exact(buf)
        .map_err(|_| "operating system randomness read failed".to_string())
}

/// Generates a UUIDv4 from OS CSPRNG bytes. Fails closed with Err when the OS
/// randomness source cannot be opened or fully read.
pub fn new_receipt_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    let file = std::fs::File::open("/dev/urandom");
    read_random_exact(file, &mut bytes)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11],
        bytes[12], bytes[13], bytes[14], bytes[15]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::x402;

    fn temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("rackcite-test-{}-{nanos}", std::process::id()))
            .join(name)
    }

    #[tokio::test]
    async fn receipt_store_roundtrip_and_atomic_write() {
        let path = temp_path("nested/receipts.json");
        let store = ReceiptStore::new(&path);
        assert_eq!(store.list().await.unwrap(), Vec::<Receipt>::new());

        let receipt = Receipt {
            id: new_receipt_id().unwrap(),
            tx_hash: "0x1234567890abcdef".to_string(),
            payer: Some("0x8a3c7524Aaed081825aC88eC7f4cCECFc583ee7D".to_string()),
            amount: "20000".to_string(),
            network: x402::NETWORK.to_string(),
            asset: x402::USDC_ASSET.to_string(),
            resource: "http://localhost:4020/api/quote?gpu=H100&hours=168&variant=SXM&billing=on-demand".to_string(),
            settled_at: x402::rfc3339_now(),
            status: "settled".to_string(),
            idempotency_key: Some(format!("{}:deadbeef", x402::BASE_NETWORK)),
        };
        store.add(receipt.clone()).await.unwrap();
        store
            .add(Receipt {
                id: new_receipt_id().unwrap(),
                tx_hash: "0xsecond".to_string(),
                payer: None,
                ..receipt.clone()
            })
            .await
            .unwrap();

        // A fresh store instance (new lock) reads the persisted file cleanly.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "receipts file must not be world-readable");
        }

        let reopened = ReceiptStore::new(&path);
        let listed = reopened.list().await.unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0], receipt);
        assert_eq!(listed[1].payer, None);
        assert_eq!(listed[1].tx_hash, "0xsecond");

        // JSON file is a plain array with camelCase keys and no leftover temp files.
        let raw = std::fs::read_to_string(&path).unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        assert!(value.is_array());
        assert_eq!(value[0]["txHash"], json_str("0x1234567890abcdef"));
        assert_eq!(value[0]["network"], json_str(x402::NETWORK));
        assert_eq!(
            value[0]["idempotencyKey"],
            json_str(&format!("{}:deadbeef", x402::BASE_NETWORK))
        );
        assert!(value[0].get("settledAt").is_some());
        assert!(value[0].get("tx_hash").is_none());

        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");

        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    fn json_str(s: &str) -> Value {
        Value::String(s.to_string())
    }

    #[test]
    fn receipt_ids_are_unique_and_formatted() {
        let a = new_receipt_id().unwrap();
        let b = new_receipt_id().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(a.chars().nth(14), Some('4'));
    }

    #[test]
    fn csprng_reader_fails_closed_without_fallback_bytes() {
        use std::io::{self, Read};
        struct BrokenReader;
        impl Read for BrokenReader {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("simulated urandom failure"))
            }
        }
        let mut buf = [0u8; 32];
        assert!(read_random_exact(Ok(BrokenReader), &mut buf).is_err());
        let open_err: std::io::Result<std::fs::File> =
            Err(io::Error::from(io::ErrorKind::NotFound));
        assert!(read_random_exact(open_err, &mut buf).is_err());

        // Short read (truncated entropy source) must not succeed with partial bytes.
        let mut short_cursor = io::Cursor::new(vec![0xABu8; 5]);
        assert!(read_random_exact(Ok(&mut short_cursor), &mut buf).is_err());

        let mut exact_cursor = io::Cursor::new(vec![0xCDu8; 32]);
        assert!(read_random_exact(Ok(&mut exact_cursor), &mut buf).is_ok());
        assert_eq!(buf, [0xCDu8; 32]);
    }
}
