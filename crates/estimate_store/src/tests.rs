use super::*;
use std::sync::mpsc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[test]
fn schema_transactions_and_busy_writers() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let root = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = root.join(format!(
        "장부 시험 {}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir(&dir)?;
    let path = dir.join("합성.sqlite");
    let store = Ledger::open(&path, true)?;
    let raw = store.connect()?;
    assert_eq!(
        raw.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, i64>(0))?,
        1
    );
    assert_eq!(
        raw.query_row("PRAGMA busy_timeout", [], |r| r.get::<_, i64>(0))?,
        5000
    );
    assert_eq!(
        raw.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
        0
    );
    raw.execute_batch(
        "BEGIN IMMEDIATE;
    INSERT INTO import_sources VALUES(1,'i','P','{}','t');
    INSERT INTO snapshots VALUES(1,'s','P','ORIGINAL',NULL,'i','{}','t');
    INSERT INTO locks VALUES('P',0,'s','r','t');",
    )?;
    for table in ["meta", "import_sources", "snapshots", "locks"] {
        for stmt in [
            format!("DELETE FROM {table}"),
            format!("UPDATE {table} SET rowid=rowid"),
        ] {
            let e = raw
                .execute(&stmt, [])
                .err()
                .ok_or("trigger allowed modification")?;
            assert!(e.to_string().contains("append-only"));
        }
    }
    raw.execute_batch("ROLLBACK")?;
    let rollback: Result<()> = store.with(true, |c| {
        c.execute("INSERT INTO import_sources VALUES(1,'i','P','{}','t')", [])
            .map_err(db)?;
        c.execute(
            "INSERT INTO snapshots VALUES(1,'s','P','CHANGE','missing',NULL,'{}','t')",
            [],
        )
        .map_err(db)?;
        Ok(())
    });
    assert_eq!(rollback.err().map(|e| e.code), Some("INTEGRITY"));
    assert_eq!(
        raw.query_row("SELECT count(*) FROM import_sources", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    raw.execute_batch("BEGIN IMMEDIATE")?;
    let start = Instant::now();
    assert_eq!(
        store.with(true, |_| Ok(())).err().map(|e| e.code),
        Some("CONFLICT")
    );
    assert!(start.elapsed() >= Duration::from_millis(4800));
    std::thread::scope(
        |scope| -> std::result::Result<(), Box<dyn std::error::Error>> {
            let (start_tx, start_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let writer = &store;
            scope.spawn(move || {
                let _ = start_tx.send(());
                let _ = done_tx.send(writer.with(true, |_| Ok(())));
            });
            start_rx.recv_timeout(Duration::from_secs(5))?;
            assert!(matches!(
                done_rx.recv_timeout(Duration::from_millis(125)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            raw.execute_batch("ROLLBACK")?;
            done_rx.recv_timeout(Duration::from_secs(10))??;
            Ok(())
        },
    )?;
    let record = ledger::make_import_source(
        &json!({"project":"P","file_sha256":"a".repeat(64),"file_name":"가.xlsx","source_format":"XLSX","byte_size":1,
        "producer":"","formula_cache":"NO_FORMULAS","declared_total":null,"recomputed_total":null,"findings":[]}),
    )?;
    let key = store.add_import_source(&record, "2024-02-29T10:05:00Z")?;
    assert_eq!(store.get_import_source(&key)?, record);
    assert_eq!(
        store
            .add_import_source(&record, "2023-02-29T00:00:00Z")
            .err()
            .map(|e| e.code),
        Some("INVALID")
    );
    raw.execute_batch("DROP TRIGGER meta_no_delete")?;
    assert_eq!(
        store.get_import_source(&key).err().map(|e| e.code),
        Some("INTEGRITY")
    );
    drop(raw);
    fs::remove_file(&path)?;
    // DDL 커밋 뒤 새 파일 검사가 실패해도 이 호출이 만든 파일만 회수한다.
    let failed = Ledger {
        path: path.clone(),
        expected: Vec::new(),
    };
    assert_eq!(failed.create().err().map(|e| e.code), Some("INTEGRITY"));
    assert!(!path.exists());
    fs::write(&path, b"existing fixture")?;
    assert_eq!(failed.create().err().map(|e| e.code), Some("EXISTS"));
    assert_eq!(fs::read(&path)?, b"existing fixture");
    fs::remove_file(path)?;
    fs::remove_dir(dir)?;
    Ok(())
}
