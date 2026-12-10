//! Fail-Closed Append-Only Hash-Chained Audit Log (`audit.jsonl`).
//!
//! Security & Durability invariants (02_HARNESS_SECURITY_SPEC.md §1.2 + COS f21a6cfe 1-9):
//! 1. Every ACP reverse-RPC block and every MCP `tools/call` MUST be recorded to the audit sink
//!    BEFORE any payload is returned or local staging state is mutated.
//! 2. Reopening an existing `audit.jsonl` via `AuditChain::open_file` verifies the entire existing
//!    hash chain (failing closed on truncated/corrupt trailing records) and resumes strictly from
//!    `last_seq + 1` and `last_hash` (never restarting from `seq=1` / Genesis!).
//! 3. `FileAuditSink` acquires an exclusive sibling `.lock` file (`create_new(true)`, released on
//!    drop) so concurrent processes cannot interleave or fork the same hash chain.

use arch_schema::{canonical_digest, constant_time_eq};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const GENESIS_AUDIT_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntryBody {
    pub seq: u64,
    pub timestamp_utc: String,
    pub prev_hash: String,
    pub plane: String,
    pub method: String,
    pub verdict: String,
    pub redaction_mode: String,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditEntry {
    pub seq: u64,
    pub timestamp_utc: String,
    pub prev_hash: String,
    pub plane: String,
    pub method: String,
    pub verdict: String,
    pub redaction_mode: String,
    pub summary: String,
    pub entry_hash: String,
}

impl AuditEntry {
    #[must_use]
    pub fn body(&self) -> AuditEntryBody {
        AuditEntryBody {
            seq: self.seq,
            timestamp_utc: self.timestamp_utc.clone(),
            prev_hash: self.prev_hash.clone(),
            plane: self.plane.clone(),
            method: self.method.clone(),
            verdict: self.verdict.clone(),
            redaction_mode: self.redaction_mode.clone(),
            summary: self.summary.clone(),
        }
    }
}

pub trait AuditSink {
    fn append_line(&mut self, json_line: &str) -> Result<(), String>;
}

/// In-memory audit sink for tests, WASM previews, and local web simulations.
#[derive(Clone, Debug, Default)]
pub struct MemoryAuditSink {
    pub lines: Vec<String>,
}

impl AuditSink for MemoryAuditSink {
    fn append_line(&mut self, json_line: &str) -> Result<(), String> {
        self.lines.push(json_line.to_owned());
        Ok(())
    }
}

/// Single-writer exclusive OS file lock guard (RAII) preventing concurrent audit chain forks.
/// Uses kernel-managed `File::try_lock()` so forced termination (`taskkill /F` / `kill_tree`)
/// immediately releases the lock without leaving permanent stale `.lock` files on disk.
struct ExclusiveLockGuard {
    _lock_file: File,
}

impl ExclusiveLockGuard {
    fn acquire(audit_path: &Path) -> Result<Self, String> {
        let mut lock_os = audit_path.as_os_str().to_os_string();
        lock_os.push(".lock");
        let lock_path = PathBuf::from(lock_os);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| format!("audit lock file open failed ({}): {e}", lock_path.display()))?;
        file.try_lock().map_err(|e| {
            format!(
                "AUDIT_LOCK_CONFLICT: another writer holds {} ({e})",
                lock_path.display()
            )
        })?;
        Ok(Self { _lock_file: file })
    }
}

/// Durable single-writer append-only JSONL audit sink with `sync_all()` (`fsync`) on every record.
/// Tracks `poisoned` state fail-closed if a partial write cannot be cleanly truncated and synced.
pub struct FileAuditSink {
    file: File,
    poisoned: bool,
    _lock: ExclusiveLockGuard,
}

impl FileAuditSink {
    pub fn open(path: &Path) -> Result<(Self, Vec<AuditEntry>), String> {
        let lock = ExclusiveLockGuard::acquire(path)?;
        let existing_entries = if path.exists() {
            read_and_verify_existing_audit_file(path)?
        } else {
            Vec::new()
        };
        // Open with `.write(true)` (without `.append(true)`) so `set_len` rollback has
        // `FILE_WRITE_DATA` on Windows while `ExclusiveLockGuard` serializes writers and
        // `append_line` seeks to `SeekFrom::End(0)` before every write.
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(path)
            .map_err(|e| format!("audit file open failed: {e}"))?;
        Ok((
            Self {
                file,
                poisoned: false,
                _lock: lock,
            },
            existing_entries,
        ))
    }
}

impl AuditSink for FileAuditSink {
    fn append_line(&mut self, json_line: &str) -> Result<(), String> {
        if self.poisoned {
            return Err(
                "AUDIT_SINK_POISONED: previous write rollback failed; audit sink halted fail-closed"
                    .to_owned(),
            );
        }
        let prev_len = self
            .file
            .seek(SeekFrom::End(0))
            .map_err(|e| format!("audit pre-write seek failed: {e}"))?;
        // Emit complete line in a single buffer write before fsync to minimize torn writes.
        let mut buf = Vec::with_capacity(json_line.len() + 1);
        buf.extend_from_slice(json_line.as_bytes());
        buf.push(b'\n');
        if let Err(write_err) = self
            .file
            .write_all(&buf)
            .and_then(|()| self.file.sync_all())
        {
            match self
                .file
                .set_len(prev_len)
                .and_then(|()| self.file.sync_all())
            {
                Ok(()) => {
                    return Err(format!(
                        "audit fsync write failed (rolled back cleanly): {write_err}"
                    ));
                }
                Err(rb_err) => {
                    self.poisoned = true;
                    return Err(format!(
                        "AUDIT_SINK_POISONED: write failed ({write_err}) AND rollback failed ({rb_err})"
                    ));
                }
            }
        }
        Ok(())
    }
}

fn read_and_verify_existing_audit_file(path: &Path) -> Result<Vec<AuditEntry>, String> {
    let f = File::open(path).map_err(|e| format!("existing audit read failed: {e}"))?;
    let mut reader = BufReader::new(f);
    let mut entries = Vec::new();
    let mut line = String::new();
    let mut line_no = 0usize;
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("existing audit read error: {e}"))?;
        if n == 0 {
            break;
        }
        line_no += 1;
        // Fail closed on truncated trailing record lacking newline delimiter (COS 1-9)
        if !line.ends_with('\n') {
            return Err(format!(
                "AUDIT_TRUNCATED_RECORD at line {line_no}: missing trailing newline"
            ));
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Err(format!("AUDIT_BLANK_LINE at line {line_no}"));
        }
        let entry: AuditEntry = serde_json::from_str(trimmed)
            .map_err(|e| format!("AUDIT_CORRUPT_JSON at line {line_no}: {e}"))?;
        entries.push(entry);
    }
    verify_audit_chain(&entries)?;
    Ok(entries)
}

/// Tamper-evident hash-chained audit recorder.
pub struct AuditChain<S: AuditSink> {
    sink: S,
    next_seq: u64,
    last_hash: String,
    entries: Vec<AuditEntry>,
}

impl<S: AuditSink> AuditChain<S> {
    pub fn new(sink: S) -> Self {
        Self {
            sink,
            next_seq: 1,
            last_hash: GENESIS_AUDIT_HASH.to_owned(),
            entries: Vec::new(),
        }
    }

    pub fn from_verified_entries(sink: S, existing: Vec<AuditEntry>) -> Result<Self, String> {
        verify_audit_chain(&existing)?;
        let (next_seq, last_hash) = match existing.last() {
            Some(last) => (last.seq.saturating_add(1), last.entry_hash.clone()),
            None => (1, GENESIS_AUDIT_HASH.to_owned()),
        };
        Ok(Self {
            sink,
            next_seq,
            last_hash,
            entries: existing,
        })
    }

    pub fn record(
        &mut self,
        timestamp_utc: &str,
        plane: &str,
        method: &str,
        verdict: &str,
        redaction_mode: &str,
        summary: &str,
    ) -> Result<AuditEntry, String> {
        let body = AuditEntryBody {
            seq: self.next_seq,
            timestamp_utc: timestamp_utc.to_owned(),
            prev_hash: self.last_hash.clone(),
            plane: plane.to_owned(),
            method: method.to_owned(),
            verdict: verdict.to_owned(),
            redaction_mode: redaction_mode.to_owned(),
            summary: summary.to_owned(),
        };
        let entry_hash = canonical_digest(&body).map_err(|e| format!("audit digest error: {e}"))?;
        let entry = AuditEntry {
            seq: body.seq,
            timestamp_utc: body.timestamp_utc,
            prev_hash: body.prev_hash,
            plane: body.plane,
            method: body.method,
            verdict: body.verdict,
            redaction_mode: body.redaction_mode,
            summary: body.summary,
            entry_hash: entry_hash.clone(),
        };
        let line =
            serde_json::to_string(&entry).map_err(|e| format!("audit serialize error: {e}"))?;
        // Fail-closed: only advance chain state AFTER sink commits!
        self.sink.append_line(&line)?;
        self.next_seq = self.next_seq.saturating_add(1);
        self.last_hash = entry_hash;
        self.entries.push(entry.clone());
        Ok(entry)
    }

    #[must_use]
    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    #[must_use]
    pub fn last_hash(&self) -> &str {
        &self.last_hash
    }

    #[must_use]
    pub fn sink(&self) -> &S {
        &self.sink
    }
}

impl AuditChain<FileAuditSink> {
    /// Open or resume a durable hash-chained `audit.jsonl` under an exclusive writer lock.
    pub fn open_file(path: &Path) -> Result<Self, String> {
        let (sink, existing) = FileAuditSink::open(path)?;
        Self::from_verified_entries(sink, existing)
    }
}

/// Offline verifier for a full hash-chained audit trail.
pub fn verify_audit_chain(entries: &[AuditEntry]) -> Result<(), String> {
    let mut expected_prev = GENESIS_AUDIT_HASH.to_owned();
    for (idx, e) in entries.iter().enumerate() {
        let expected_seq = (idx as u64) + 1;
        if e.seq != expected_seq {
            return Err(format!(
                "AUDIT_SEQ_GAP at index {idx}: expected {expected_seq}, got {}",
                e.seq
            ));
        }
        if !constant_time_eq(&e.prev_hash, &expected_prev) {
            return Err(format!("AUDIT_CHAIN_BROKEN at seq {}", e.seq));
        }
        let recomputed =
            canonical_digest(&e.body()).map_err(|err| format!("audit digest error: {err}"))?;
        if !constant_time_eq(&recomputed, &e.entry_hash) {
            return Err(format!("AUDIT_HASH_TAMPERED at seq {}", e.seq));
        }
        expected_prev = e.entry_hash.clone();
    }
    Ok(())
}
