//! Persistent, size-limited errors. OSC traffic stays in the live debug view.
use std::{fs::{self, OpenOptions}, io::{self, Write}, path::PathBuf, sync::Mutex};
use once_cell::sync::OnceCell;

const MAX_BYTES: u64 = 1024 * 1024;
static LOGGER: OnceCell<Result<Mutex<ErrorFile>, String>> = OnceCell::new();

struct ErrorFile { path: PathBuf, limit: u64 }
impl ErrorFile {
    fn append(&self, level: &str, message: &str) -> io::Result<()> {
        let cap = 8192.min(self.limit.saturating_sub(160) as usize);
        let mut text = message.replace('\r', "\\r").replace('\n', "\\n");
        if text.len() > cap {
            let mut end = cap.saturating_sub(3);
            while !text.is_char_boundary(end) { end -= 1; }
            text.truncate(end);
            text.push_str("...");
        }
        let record = format!("{} [{}] [pid {}] {}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f %:z"), level, std::process::id(), text);
        let size = match fs::metadata(&self.path) {
            Ok(meta) => meta.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            Err(e) => return Err(e),
        };
        if size > 0 && size + record.len() as u64 > self.limit {
            let previous = self.path.with_file_name("errors.previous.log");
            match fs::remove_file(&previous) {
                Ok(()) => {},
                Err(e) if e.kind() == io::ErrorKind::NotFound => {},
                Err(e) => return Err(e),
            }
            fs::rename(&self.path, previous)?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(&self.path)?;
        file.write_all(record.as_bytes())?;
        file.flush()
    }
}

pub fn initialize() -> Result<PathBuf, String> {
    match LOGGER.get_or_init(|| {
        let folder = dirs::data_local_dir().ok_or_else(|| "Local application data folder unavailable".to_string())?
            .join("GiggleTech").join("logs");
        fs::create_dir_all(&folder).map_err(|e| format!("{}: {}", folder.display(), e))?;
        let file = ErrorFile { path: folder.join("errors.log"), limit: MAX_BYTES };
        file.append("SESSION", &format!("{} started; config: {}", crate::_version::display_name(), crate::config::config_file_path().display()))
            .map_err(|e| format!("{}: {}", file.path.display(), e))?;
        Ok(Mutex::new(file))
    }) {
        Ok(logger) => Ok(logger.lock().unwrap_or_else(|e| e.into_inner()).path.clone()),
        Err(e) => Err(e.clone()),
    }
}
pub fn write_error(message: &str) -> Result<(), String> {
    // Unit tests and library use do not initialize the application log.
    match LOGGER.get() {
        Some(Ok(logger)) => logger.lock().unwrap_or_else(|e| e.into_inner()).append("ERROR", message).map_err(|e| e.to_string()),
        Some(Err(e)) => Err(e.clone()),
        None => Ok(()),
    }
}
pub fn open_folder() -> Result<(), String> {
    let path = initialize()?;
    let folder = path.parent().ok_or_else(|| "Log folder unavailable".to_string())?;
    #[cfg(windows)]
    std::process::Command::new("explorer.exe").arg(folder).spawn().map_err(|e| e.to_string())?;
    #[cfg(not(windows))]
    return Err(format!("Open {}", folder.display()));
    #[cfg(windows)]
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn errors_survive_reopen_rotate_and_bound_large_unicode_messages() {
        let folder = std::env::temp_dir().join(format!("giggletech-errors-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("errors.log");
        let log = ErrorFile { path: path.clone(), limit: 512 };
        log.append("ERROR", "first failure").unwrap();
        // Another logger instance represents a later process launch.
        ErrorFile { path: path.clone(), limit: 512 }.append("ERROR", "second failure").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[ERROR]") && text.contains("first failure") && text.contains("second failure"));
        log.append("ERROR", &"\u{1f600}".repeat(2000)).unwrap();
        assert!(fs::metadata(&path).unwrap().len() <= 512);
        assert!(fs::read_to_string(&path).unwrap().contains("..."));
        let previous = folder.join("errors.previous.log");
        assert!(fs::read_to_string(&previous).unwrap().contains("first failure"));
        log.append("ERROR", &"x".repeat(2000)).unwrap();
        assert!(fs::metadata(&previous).unwrap().len() <= 512);
        fs::remove_file(&path).unwrap(); fs::remove_file(&previous).unwrap(); fs::remove_dir(&folder).unwrap();
    }
    #[test]
    fn write_failures_are_returned() {
        let missing = std::env::temp_dir().join(format!("giggletech-missing-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())).join("errors.log");
        let log = ErrorFile { path: missing, limit: MAX_BYTES };
        assert!(log.append("ERROR", "missing parent folder").is_err());
    }
}
