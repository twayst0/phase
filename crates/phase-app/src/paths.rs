//! Where phase keeps its files.
//!
//! * `%APPDATA%\phase`       — prefs, engine.json, tokens, shell.json   ([`data_dir`])
//! * `%LOCALAPPDATA%\phase`  — logs, WebView2 profile                    ([`local_dir`])
//!
//! `PHASE_HOME` overrides both (tests): data = `$PHASE_HOME`, local = `$PHASE_HOME/local`.

use std::path::PathBuf;

fn env_abs(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute())
}

pub fn home() -> PathBuf {
    env_abs(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .or_else(|| env_abs("HOME"))
        .unwrap_or_else(std::env::temp_dir)
}

/// `%APPDATA%\phase` (or `$PHASE_HOME`).
pub fn data_dir() -> PathBuf {
    if let Some(h) = env_abs("PHASE_HOME") {
        return h;
    }
    if cfg!(windows) {
        env_abs("APPDATA").unwrap_or_else(home).join("phase")
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support/phase")
    } else {
        env_abs("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home().join(".config"))
            .join("phase")
    }
}

/// `%LOCALAPPDATA%\phase` (or `$PHASE_HOME/local`).
pub fn local_dir() -> PathBuf {
    if let Some(h) = env_abs("PHASE_HOME") {
        return h.join("local");
    }
    if cfg!(windows) {
        env_abs("LOCALAPPDATA").unwrap_or_else(home).join("phase")
    } else if cfg!(target_os = "macos") {
        home().join("Library/Caches/phase")
    } else {
        env_abs("XDG_STATE_HOME")
            .unwrap_or_else(|| home().join(".local").join("state"))
            .join("phase")
    }
}

pub fn logs_dir() -> PathBuf {
    if cfg!(target_os = "macos") && env_abs("PHASE_HOME").is_none() {
        return home().join("Library/Logs/phase");
    }
    local_dir().join("logs")
}

/// Written while an engine with a server runs (app or `engine --headless`).
pub fn engine_json() -> PathBuf {
    data_dir().join("engine.json")
}

/// MCP pipe token of the running engine (separate file so engine.json stays harmless to share).
pub fn engine_token() -> PathBuf {
    data_dir().join("engine.token")
}

/// Window position (compact bar).
pub fn shell_prefs() -> PathBuf {
    data_dir().join("shell.json")
}

pub fn webview_dir() -> PathBuf {
    local_dir().join("webview")
}

/// Absolute path of the running executable, without the `\\?\` verbatim prefix (configs written
/// for other programs must contain a plain path).
pub fn exe_path() -> PathBuf {
    let p = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("phase.exe"));
    let p = p.canonicalize().unwrap_or(p);
    strip_verbatim(p)
}

pub fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest.to_string())
    } else {
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_prefix_is_removed() {
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\D:\Apps\phase\phase.exe")),
            PathBuf::from(r"D:\Apps\phase\phase.exe")
        );
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\UNC\server\share\phase.exe")),
            PathBuf::from(r"\\server\share\phase.exe")
        );
        assert_eq!(strip_verbatim(PathBuf::from("/usr/bin/x")), PathBuf::from("/usr/bin/x"));
    }
}
