//! Ending a process tree at once (v1.3). `taskkill /T /F` does the same through a new process and
//! took ~0.25 s — every interruption waited for it.

use std::collections::HashSet;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};

struct Proc(HANDLE);

impl Proc {
    fn open(pid: u32) -> Option<Proc> {
        let h = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!h.is_null()).then_some(Proc(h))
    }
    /// creation time (100 ns ticks)
    fn born(&self) -> Option<u64> {
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut c, mut e, mut k, mut u) = (z, z, z, z);
        let ok = unsafe { GetProcessTimes(self.0, &mut c, &mut e, &mut k, &mut u) };
        (ok != 0).then(|| ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64)
    }
    fn kill(&self) -> bool {
        unsafe { TerminateProcess(self.0, 1) != 0 }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// (pid, parent pid) of every process.
fn table() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            out.push((e.th32ProcessID, e.th32ParentProcessID));
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// Kill `pid` and its descendants, the parent first (it must not start another one). A process
/// whose parent id merely *was* one of these (Windows reuses ids) is older than its "parent" and
/// is left alone.
pub fn kill_tree(pid: u32) -> bool {
    if pid <= 4 || pid == std::process::id() {
        return false;
    }
    let Some(root) = Proc::open(pid) else { return false };
    let all = table();
    let mut found: Vec<(Proc, u32)> = vec![];
    let mut seen: HashSet<u32> = HashSet::from([pid, std::process::id()]);
    let mut todo = vec![(pid, root.born().unwrap_or(0))];
    while let Some((parent, born)) = todo.pop() {
        for (child, _) in all.iter().filter(|(c, p)| *p == parent && *c > 4) {
            if !seen.insert(*child) {
                continue;
            }
            let Some(h) = Proc::open(*child) else { continue };
            let Some(b) = h.born().filter(|b| *b >= born) else { continue };
            todo.push((*child, b));
            found.push((h, *child));
        }
    }
    let ok = root.kill();
    for (h, _) in &found {
        h.kill();
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// cmd → cmd → ping: the whole chain ends, an unrelated process stays.
    #[test]
    fn ends_the_whole_tree() {
        let mut other = Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        let mut root = Command::new("cmd").args(["/c", "cmd /c ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let kids = |p: u32| table().into_iter().filter(|(_, q)| *q == p).map(|(c, _)| c).collect::<Vec<_>>();
        let child = kids(root.id());
        assert!(!child.is_empty(), "no child yet");
        let t = Instant::now();
        assert!(kill_tree(root.id()));
        let ms = t.elapsed().as_millis();
        eprintln!("kill_tree: {ms} ms, {} direct children", child.len());
        std::thread::sleep(Duration::from_millis(300));
        assert!(root.try_wait().unwrap().is_some());
        let left: Vec<u32> = table().into_iter().map(|(p, _)| p).filter(|p| child.contains(p)).collect();
        assert!(left.is_empty(), "{left:?} still there");
        assert!(other.try_wait().unwrap().is_none(), "an unrelated process was killed");
        assert!(kill_tree(other.id()));
        assert!(!kill_tree(0) && !kill_tree(std::process::id()));
    }
}
