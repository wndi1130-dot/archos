//! 개발 도구가 골든 파일·유니코드 표를 완성한 뒤 같은 볼륨 안에서 교체한다.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

pub fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let serial = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}-{stamp}-{serial}.tmp", std::process::id()));
    let temporary = PathBuf::from(name);
    let mut file = File::create_new(&temporary)?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    let published = written.and_then(|()| fs::rename(&temporary, path));
    if published.is_err() {
        // 이 호출이 독점 생성한 임시 파일만 정리한다.
        let _ = fs::remove_file(&temporary);
    }
    published
}
