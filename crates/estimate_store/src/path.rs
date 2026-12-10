use super::{Result, ensure, error};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
fn unsupported(s: &str) -> Result<()> {
    ensure(
        !(s.starts_with(r"\\") || s.starts_with("//")),
        "UNSUPPORTED",
        "network paths are unsupported",
    )?;
    ensure(
        !s.split(['/', '\\']).any(|part| {
            let part = pytext::casefold(part);
            part == "onedrive" || part.starts_with("onedrive - ")
        }),
        "UNSUPPORTED",
        "synchronization folders are unsupported",
    )?;
    let absolute =
        std::path::absolute(s).map_err(|_| error("INVALID", "path cannot be resolved"))?;
    for name in ["OneDrive", "OneDriveCommercial", "OneDriveConsumer"] {
        if let Some(base) = std::env::var_os(name).filter(|s| !s.is_empty()) {
            let base = std::path::absolute(base)
                .map_err(|_| error("INVALID", "path cannot be resolved"))?;
            #[cfg(windows)]
            let (absolute, base) = (
                PathBuf::from(absolute.to_string_lossy().to_lowercase()),
                PathBuf::from(base.to_string_lossy().to_lowercase()),
            );
            ensure(
                !absolute.starts_with(base),
                "UNSUPPORTED",
                "synchronization folders are unsupported",
            )?;
        }
    }
    Ok(())
}
fn resolved(path: &Path, links: usize) -> Result<PathBuf> {
    let fail = || error("INVALID", "path cannot be resolved");
    ensure(links < 64, "INVALID", "path cannot be resolved")?;
    match fs::canonicalize(path) {
        Ok(p) => Ok(p),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let parent = path.parent().ok_or_else(fail)?;
            if let Ok(dest) = fs::read_link(path) {
                return resolved(&parent.join(dest), links + 1);
            }
            Ok(resolved(parent, links)?.join(path.file_name().ok_or_else(fail)?))
        }
        Err(_) => Err(fail()),
    }
}
pub fn checked(path: &Path) -> Result<PathBuf> {
    let raw = path
        .to_str()
        .ok_or(error("INVALID", "text filesystem path required"))?;
    ensure(
        !raw.is_empty() && !raw.contains('\0'),
        "INVALID",
        "invalid filesystem path",
    )?;
    unsupported(raw)?;
    let absolute =
        std::path::absolute(path).map_err(|_| error("INVALID", "path cannot be resolved"))?;
    unsupported(&absolute.to_string_lossy())?;
    let destination = resolved(&absolute, 0)?;
    let s = destination.to_string_lossy();
    #[cfg(windows)]
    {
        if s.starts_with(r"\\?\UNC\") {
            return Err(error("UNSUPPORTED", "network paths are unsupported"));
        }
        unsupported(s.strip_prefix(r"\\?\").unwrap_or(&s))?;
    }
    #[cfg(not(windows))]
    unsupported(&s)?;
    Ok(absolute)
}
