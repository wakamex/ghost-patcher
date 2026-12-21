//! Minimal, transparent CPython 3.12 runtime attach helper for ghost-patcher.
//!
//! Safety design:
//! - DllMain is a no-op (zero work under the Windows loader lock).
//! - GhostPatcherRun never runs Python code on the foreign remote thread. Instead it
//!   resolves `Py_AddPendingCall` from the already-loaded `python312.dll` and schedules a
//!   single callback to run on CPython's own main thread with the GIL held cleanly
//!   between bytecode instructions.
//! - Exit codes returned by GhostPatcherRun:
//!   0 = callback ran on main thread and PyRun_SimpleString returned 0
//!   1 = invalid parameter or unreadable request/script file
//!   2 = timed out waiting 15 s for main thread pending-call execution (do NOT FreeLibrary)
//!   3 = Py_AddPendingCall rejected after retries
//!   4 = python312.dll not loaded in target process or missing expected CPython exports
//!   5 = Py_IsInitialized() returned 0
//!   6 = CreateEventW failed
//!   10 = callback ran on main thread, PyRun_SimpleString returned non-zero (check result file)

#[cfg(windows)]
mod imp {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::fs;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, Sleep, WaitForSingleObject};

    type PyIsInitializedFn = unsafe extern "C" fn() -> c_int;
    type PyPendingFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type PyAddPendingCallFn = unsafe extern "C" fn(PyPendingFn, *mut c_void) -> c_int;
    type PyRunSimpleStringFn = unsafe extern "C" fn(*const c_char) -> c_int;

    struct PendingCtx {
        code: CString,
        py_run_simple_string: PyRunSimpleStringFn,
        event: HANDLE,
        rc: AtomicI32,
        done: AtomicBool,
    }

    unsafe extern "C" fn main_thread_callback(arg: *mut c_void) -> c_int {
        if arg.is_null() {
            return 0;
        }
        let ctx = &*(arg as *const PendingCtx);
        let rc = (ctx.py_run_simple_string)(ctx.code.as_ptr());
        ctx.rc.store(rc, Ordering::Release);
        ctx.done.store(true, Ordering::Release);
        SetEvent(ctx.event);
        0
    }

    #[no_mangle]
    pub extern "system" fn DllMain(_hinst: HMODULE, _reason: u32, _reserved: *mut c_void) -> i32 {
        1
    }

    #[no_mangle]
    pub unsafe extern "system" fn GhostPatcherRun(param: *mut c_void) -> u32 {
        if param.is_null() {
            return 1;
        }
        let script_path = match CStr::from_ptr(param as *const c_char).to_str() {
            Ok(s) if !s.is_empty() => s,
            _ => return 1,
        };
        let script_source = match fs::read_to_string(script_path) {
            Ok(s) => s,
            Err(_) => return 1,
        };
        let code = match CString::new(script_source) {
            Ok(c) => c,
            Err(_) => return 1,
        };

        let py_mod = GetModuleHandleA(c"python312.dll".as_ptr() as *const u8);
        if py_mod.is_null() {
            return 4;
        }
        let p_is_init = GetProcAddress(py_mod, c"Py_IsInitialized".as_ptr() as *const u8);
        let p_add_pending = GetProcAddress(py_mod, c"Py_AddPendingCall".as_ptr() as *const u8);
        let p_run_simple = GetProcAddress(py_mod, c"PyRun_SimpleString".as_ptr() as *const u8);
        let (Some(p_is_init), Some(p_add_pending), Some(p_run_simple)) =
            (p_is_init, p_add_pending, p_run_simple)
        else {
            return 4;
        };

        let py_is_initialized: PyIsInitializedFn = std::mem::transmute(p_is_init);
        let py_add_pending_call: PyAddPendingCallFn = std::mem::transmute(p_add_pending);
        let py_run_simple_string: PyRunSimpleStringFn = std::mem::transmute(p_run_simple);

        if py_is_initialized() == 0 {
            return 5;
        }

        let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        if event.is_null() {
            return 6;
        }

        let ctx_box = Box::new(PendingCtx {
            code,
            py_run_simple_string,
            event,
            rc: AtomicI32::new(-1),
            done: AtomicBool::new(false),
        });
        let ctx_ptr = Box::into_raw(ctx_box);

        let mut queued = false;
        for _ in 0..20 {
            if py_add_pending_call(main_thread_callback, ctx_ptr as *mut c_void) == 0 {
                queued = true;
                break;
            }
            Sleep(50);
        }
        if !queued {
            CloseHandle(event);
            drop(Box::from_raw(ctx_ptr));
            return 3;
        }

        let wait_res = WaitForSingleObject(event, 15_000);
        if wait_res == WAIT_OBJECT_0 && (*ctx_ptr).done.load(Ordering::Acquire) {
            let rc = (*ctx_ptr).rc.load(Ordering::Acquire);
            CloseHandle(event);
            drop(Box::from_raw(ctx_ptr));
            if rc == 0 {
                0
            } else {
                10
            }
        } else {
            // Timed out while callback is still queued on the main thread.
            // Intentionally leak ctx_ptr + event and return 2 so the CLI does NOT FreeLibrary.
            2
        }
    }
}
