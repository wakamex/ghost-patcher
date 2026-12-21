use anyhow::Result;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[cfg_attr(not(windows), allow(dead_code))]
pub const ANTICHEAT_SIGNATURES: &[&str] = &[
    "easyanticheat",
    "bedaisy",
    "beservice",
    "beclient",
    "vgk.sys",
    "vgc.exe",
    "faceit",
    "gameguard",
    "xigncode",
    "warden",
    "nprotect",
];

#[cfg_attr(not(windows), allow(dead_code))]
pub fn detect_anticheat_name(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    ANTICHEAT_SIGNATURES
        .iter()
        .copied()
        .find(|sig| lower.contains(sig))
}

/// Builds a self-contained Python runner script that runs on CPython's main thread,
/// executes `overlay_source` (for apply) or queries/reverts `sys._ghost_patcher`,
/// and writes a JSON report to `result_path`.
pub fn build_apply_runner(
    overlay_source: &str,
    fix_ids: &[String],
    result_path: &Path,
) -> Result<String> {
    let overlay_json = serde_json::to_string(overlay_source)?;
    let ids_json = serde_json::to_string(fix_ids)?;
    let result_json = serde_json::to_string(&result_path.to_string_lossy())?;
    Ok(format!(
        r#"
import json, sys, traceback
_res_path = {result_json}
_out = {{"ok": False}}
try:
    _ns = {{"__name__": "_ghost_patcher_overlay"}}
    exec({overlay_json}, _ns)
    _out = _ns["apply_selected"]({ids_json})
except Exception as _exc:
    _out = {{"ok": False, "error": str(_exc), "traceback": traceback.format_exc()}}
with open(_res_path, "w", encoding="utf-8") as _f:
    json.dump(_out, _f, indent=2)
"#
    ))
}

pub fn build_status_runner(result_path: &Path) -> Result<String> {
    let result_json = serde_json::to_string(&result_path.to_string_lossy())?;
    Ok(format!(
        r#"
import json, sys, traceback
_res_path = {result_json}
try:
    _reg = getattr(sys, "_ghost_patcher", None)
    if _reg is None:
        _out = {{"ok": True, "active": [], "history": []}}
    else:
        _out = {{
            "ok": True,
            "active": sorted(list(_reg.get("undos", {{}}).keys())),
            "meta": _reg.get("meta", {{}}),
        }}
except Exception as _exc:
    _out = {{"ok": False, "error": str(_exc), "traceback": traceback.format_exc()}}
with open(_res_path, "w", encoding="utf-8") as _f:
    json.dump(_out, _f, indent=2)
"#
    ))
}

pub fn build_revert_runner(fix_ids: Option<&[String]>, result_path: &Path) -> Result<String> {
    let ids_json = match fix_ids {
        Some(ids) => serde_json::to_string(ids)?,
        None => "None".to_string(),
    };
    let result_json = serde_json::to_string(&result_path.to_string_lossy())?;
    Ok(format!(
        r#"
import json, sys, traceback
_res_path = {result_json}
try:
    _reg = getattr(sys, "_ghost_patcher", None)
    if _reg is None:
        _out = {{"ok": True, "reverted": [], "remaining": []}}
    else:
        _undos = _reg.get("undos", {{}})
        _wanted = {ids_json}
        _targets = list(_undos.keys()) if _wanted is None else list(_wanted)
        _reverted = []
        _errors = {{}}
        for _fid in reversed(_targets):
            _fn = _undos.get(_fid)
            if _fn is None:
                continue
            try:
                _fn()
                del _undos[_fid]
                _reg.get("meta", {{}}).pop(_fid, None)
                _reverted.append(_fid)
            except Exception as _e:
                _errors[_fid] = str(_e)
        _out = {{
            "ok": len(_errors) == 0,
            "reverted": _reverted,
            "remaining": sorted(list(_undos.keys())),
            "errors": _errors,
        }}
except Exception as _exc:
    _out = {{"ok": False, "error": str(_exc), "traceback": traceback.format_exc()}}
with open(_res_path, "w", encoding="utf-8") as _f:
    json.dump(_out, _f, indent=2)
"#
    ))
}

pub fn infer_game_dir_from_exe(exe_path: &Path) -> Option<PathBuf> {
    let parent = exe_path.parent()?;
    if parent.join("start.ini").exists() && parent.join("code.ccp").exists() {
        return Some(parent.to_path_buf());
    }
    let grand = parent.parent()?;
    if grand.join("start.ini").exists() && grand.join("code.ccp").exists() {
        return Some(grand.to_path_buf());
    }
    None
}

#[cfg(not(windows))]
pub fn find_target_pid(_explicit_pid: Option<u32>, _process_name: &str) -> Result<(u32, PathBuf)> {
    anyhow::bail!("Runtime process attachment is supported on Windows only.")
}

#[cfg(not(windows))]
pub fn check_no_anticheat(_pid: u32, _game_dir: Option<&Path>) -> Result<()> {
    Ok(())
}

#[cfg(not(windows))]
pub fn execute_in_target(_pid: u32, _hook_dll: &Path, _python_runner: &str, _result_path: &Path) -> Result<Value> {
    anyhow::bail!("Runtime process attachment is supported on Windows only.")
}

#[cfg(windows)]
pub fn find_target_pid(explicit_pid: Option<u32>, process_name: &str) -> Result<(u32, PathBuf)> {
    use anyhow::{anyhow, bail};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let pid = if let Some(p) = explicit_pid {
        p
    } else {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                bail!("CreateToolhelp32Snapshot failed");
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut found = Vec::new();
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    if name.eq_ignore_ascii_case(process_name) {
                        found.push(entry.th32ProcessID);
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            match found.as_slice() {
                [] => bail!("No running process named '{process_name}' found. Pass --pid PID to target a specific process."),
                [one] => *one,
                many => bail!("Multiple '{process_name}' processes found ({many:?}). Pass --pid PID explicitly."),
            }
        }
    };

    let exe_path = unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return Err(anyhow!("OpenProcess(QUERY_LIMITED) failed for PID {pid}"));
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return Err(anyhow!("QueryFullProcessImageNameW failed for PID {pid}"));
        }
        PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]))
    };

    Ok((pid, exe_path))
}

#[cfg(windows)]
pub fn check_no_anticheat(pid: u32, game_dir: Option<&Path>) -> Result<()> {
    use anyhow::bail;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W,
        TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32,
    };

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
        if snap != INVALID_HANDLE_VALUE {
            let mut me: MODULEENTRY32W = std::mem::zeroed();
            me.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
            if Module32FirstW(snap, &mut me) != 0 {
                loop {
                    let len = me
                        .szModule
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(me.szModule.len());
                    let name = String::from_utf16_lossy(&me.szModule[..len]);
                    if let Some(sig) = detect_anticheat_name(&name) {
                        CloseHandle(snap);
                        bail!(
                            "Anti-cheat module detected ({name}, matched '{sig}'). ghost-patcher NEVER evades anti-cheat; aborting."
                        );
                    }
                    if Module32NextW(snap, &mut me) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
    }

    if let Some(dir) = game_dir {
        for sub in [dir.to_path_buf(), dir.join("bin64")] {
            if let Ok(entries) = std::fs::read_dir(&sub) {
                for ent in entries.flatten() {
                    let fname = ent.file_name().to_string_lossy().into_owned();
                    if let Some(sig) = detect_anticheat_name(&fname) {
                        bail!(
                            "Anti-cheat binary detected in {} ({fname}, matched '{sig}'). ghost-patcher NEVER evades anti-cheat; aborting.",
                            sub.display()
                        );
                    }
                }
            }
        }
    }

    Ok(())
}

#[cfg(windows)]
pub fn execute_in_target(
    pid: u32,
    hook_dll: &Path,
    python_runner: &str,
    result_path: &Path,
) -> Result<Value> {
    use anyhow::{anyhow, bail, Context};
    use std::ffi::{c_void, CString};
    use std::fs;
    use windows_sys::Win32::Foundation::{CloseHandle, FreeLibrary, GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleA, GetProcAddress, LoadLibraryW,
    };
    use windows_sys::Win32::System::Memory::{
        VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
    };
    use windows_sys::Win32::System::Threading::{
        CreateRemoteThread, GetExitCodeThread, OpenProcess, WaitForSingleObject,
        PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ,
        PROCESS_VM_WRITE,
    };

    let dll_abs = fs::canonicalize(hook_dll)
        .with_context(|| format!("missing hook DLL at {}", hook_dll.display()))?;
    // Strip Windows extended-length prefix \\?\ if present for clean LoadLibraryW compatibility
    let dll_str = dll_abs
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .map(|s| s.to_string())
        .unwrap_or_else(|| dll_abs.to_string_lossy().into_owned());
    let dll_wide: Vec<u16> = dll_str.encode_utf16().chain(std::iter::once(0)).collect();

    let script_path = result_path.with_extension("runner.py");
    fs::write(&script_path, python_runner)
        .with_context(|| format!("failed writing {}", script_path.display()))?;
    let script_c = CString::new(script_path.to_string_lossy().as_bytes())?;

    // Compute GhostPatcherRun RVA by loading the DLL locally once
    let run_rva: usize = unsafe {
        let local_mod = LoadLibraryW(dll_wide.as_ptr());
        if local_mod.is_null() {
            let _ = fs::remove_file(&script_path);
            bail!("local LoadLibraryW({}) failed: err={}", dll_str, GetLastError());
        }
        let proc = GetProcAddress(local_mod, c"GhostPatcherRun".as_ptr() as *const u8);
        let rva = proc.map(|p| (p as usize) - (local_mod as usize));
        FreeLibrary(local_mod);
        rva.ok_or_else(|| anyhow!("GhostPatcherRun export not found in {}", dll_str))?
    };

    let hproc = unsafe {
        OpenProcess(
            PROCESS_CREATE_THREAD
                | PROCESS_QUERY_INFORMATION
                | PROCESS_VM_OPERATION
                | PROCESS_VM_WRITE
                | PROCESS_VM_READ,
            0,
            pid,
        )
    };
    if hproc.is_null() {
        let _ = fs::remove_file(&script_path);
        bail!("OpenProcess(PID={pid}) failed: err={}", unsafe { GetLastError() });
    }

    let k32 = unsafe { GetModuleHandleA(c"kernel32.dll".as_ptr() as *const u8) };
    let load_lib_w = unsafe { GetProcAddress(k32, c"LoadLibraryW".as_ptr() as *const u8) }
        .ok_or_else(|| anyhow!("GetProcAddress(LoadLibraryW) failed"))?;
    let free_lib = unsafe { GetProcAddress(k32, c"FreeLibrary".as_ptr() as *const u8) }
        .ok_or_else(|| anyhow!("GetProcAddress(FreeLibrary) failed"))?;

    // Helper: call remote 1-arg function and return its thread exit code
    let run_remote = |func: *const c_void, arg: *mut c_void, timeout_ms: u32| -> Result<u32> {
        unsafe {
            let start: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(func);
            let th = CreateRemoteThread(hproc, std::ptr::null(), 0, Some(start), arg, 0, std::ptr::null_mut());
            if th.is_null() {
                bail!("CreateRemoteThread failed: err={}", GetLastError());
            }
            let wait = WaitForSingleObject(th, timeout_ms);
            let mut code: u32 = u32::MAX;
            GetExitCodeThread(th, &mut code);
            CloseHandle(th);
            if wait != 0 {
                bail!("Remote thread timed out after {timeout_ms} ms (wait={wait})");
            }
            Ok(code)
        }
    };

    // 1. Load ghost_patcher_hook.dll in target
    let dll_bytes = dll_wide.len() * 2;
    let rem_dll = unsafe {
        VirtualAllocEx(hproc, std::ptr::null(), dll_bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)
    };
    if rem_dll.is_null() {
        unsafe { CloseHandle(hproc) };
        let _ = fs::remove_file(&script_path);
        bail!("VirtualAllocEx failed");
    }
    unsafe {
        WriteProcessMemory(
            hproc,
            rem_dll,
            dll_wide.as_ptr() as *const c_void,
            dll_bytes,
            std::ptr::null_mut(),
        );
    }
    let load_res = run_remote(load_lib_w as *const c_void, rem_dll, 10_000);
    unsafe { VirtualFreeEx(hproc, rem_dll, 0, MEM_RELEASE) };
    load_res?;

    // Locate the exact 64-bit base address of ghost_patcher_hook.dll inside target via ToolHelp
    let dll_fname = Path::new(&dll_str)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ghost_patcher_hook.dll".to_string());
    let remote_base: usize = unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid);
        if snap == INVALID_HANDLE_VALUE {
            CloseHandle(hproc);
            let _ = fs::remove_file(&script_path);
            bail!("CreateToolhelp32Snapshot(SNAPMODULE) failed");
        }
        let mut me: MODULEENTRY32W = std::mem::zeroed();
        me.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
        let mut found = None;
        if Module32FirstW(snap, &mut me) != 0 {
            loop {
                let len = me.szModule.iter().position(|&c| c == 0).unwrap_or(me.szModule.len());
                let name = String::from_utf16_lossy(&me.szModule[..len]);
                if name.eq_ignore_ascii_case(&dll_fname) {
                    found = Some(me.modBaseAddr as usize);
                    break;
                }
                if Module32NextW(snap, &mut me) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found.ok_or_else(|| anyhow!("Loaded {dll_fname} not found in target PID {pid} modules"))?
    };

    // 2. Write script_path and invoke remote GhostPatcherRun
    let sbytes = script_c.as_bytes_with_nul();
    let rem_arg = unsafe {
        VirtualAllocEx(hproc, std::ptr::null(), sbytes.len(), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)
    };
    if rem_arg.is_null() {
        unsafe { CloseHandle(hproc) };
        let _ = fs::remove_file(&script_path);
        bail!("VirtualAllocEx for script path failed");
    }
    unsafe {
        WriteProcessMemory(
            hproc,
            rem_arg,
            sbytes.as_ptr() as *const c_void,
            sbytes.len(),
            std::ptr::null_mut(),
        );
    }

    let remote_run = (remote_base + run_rva) as *const c_void;
    let run_code = run_remote(remote_run, rem_arg, 20_000);
    unsafe { VirtualFreeEx(hproc, rem_arg, 0, MEM_RELEASE) };

    // 3. Unload ghost_patcher_hook.dll cleanly unless pending callback timed out (code == 2)
    let exit_code = run_code.unwrap_or(2);
    if exit_code != 2 {
        let _ = run_remote(free_lib as *const c_void, remote_base as *mut c_void, 5_000);
    }
    unsafe { CloseHandle(hproc) };
    let _ = fs::remove_file(&script_path);

    match exit_code {
        0 | 10 => {
            let text = fs::read_to_string(result_path)
                .with_context(|| format!("hook exited {exit_code} but {} was not written", result_path.display()))?;
            let _ = fs::remove_file(result_path);
            let val: Value = serde_json::from_str(&text)
                .with_context(|| format!("invalid JSON written to {}", result_path.display()))?;
            Ok(val)
        }
        2 => bail!("Timed out waiting 15 s for target CPython main thread to run pending call."),
        3 => bail!("Py_AddPendingCall queue rejected the callback after retries."),
        4 => bail!("Target process PID {pid} does not have python312.dll loaded (or lacks expected CPython exports)."),
        5 => bail!("CPython in target PID {pid} is not initialized yet."),
        other => bail!("GhostPatcherRun returned error code {other}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anticheat_detector_flags_known_names() {
        assert!(detect_anticheat_name("EasyAntiCheat_EOS.dll").is_some());
        assert!(detect_anticheat_name("BEDaisy.sys").is_some());
        assert!(detect_anticheat_name("python312.dll").is_none());
        assert!(detect_anticheat_name("zk_signer.exe").is_none());
    }
}
