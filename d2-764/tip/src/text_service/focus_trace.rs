// Diagnostic-only build: observe focus and open requests without changing policy.
pub(super) fn key_route(stage: &str, vk: usize, eaten: Option<bool>) {
    if !matches!(vk, 0x20 | 0x11 | 0xa2 | 0xa3) { return; }
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
    unsafe {
        trace(&format!("key_route stage={stage} vk={vk} ctrl={} alt={} shift={} eaten={eaten:?}",
            GetKeyState(VK_CONTROL.0 as i32) < 0,
            GetKeyState(VK_MENU.0 as i32) < 0,
            GetKeyState(VK_SHIFT.0 as i32) < 0));
    }
}

// Module-relative addresses only; no document text or stack memory is recorded.
pub(super) fn open_request_stack() {
    use windows::Win32::{Foundation::HMODULE, System::{Diagnostics::Debug::RtlCaptureStackBackTrace,
        LibraryLoader::{GetModuleHandleExW, GetModuleFileNameW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT}}};
    use windows_core::PCWSTR;
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 32 {return;}
    let mut frames = [std::ptr::null_mut(); 24];
    let count = unsafe {RtlCaptureStackBackTrace(1, &mut frames, None)} as usize;
    let mut result = String::new();
    for address in frames.iter().take(count) {
        let mut module = HMODULE::default();
        unsafe {
            if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                PCWSTR(*address as *const u16), &mut module).is_ok() {
                let mut name = [0u16; 512];
                let n=GetModuleFileNameW(Some(module), &mut name) as usize;
                let path=String::from_utf16_lossy(&name[..n]);
                let basename=path.rsplit('\\').next().unwrap_or(&path);
                result.push_str(&format!(" {basename}+0x{:x}", (*address as usize).saturating_sub(module.0 as usize)));
            }
        }
    }
    trace(&format!("key_route open_request_stack{result}"));
}

pub(super) fn trace(message: &str) {
    let explicit_path = std::env::var_os("CHEWING_FOCUS_TRACE").map(std::path::PathBuf::from);
    #[cfg(feature = "focus-diagnostics")]
    let path = explicit_path.or_else(default_path);
    #[cfg(not(feature = "focus-diagnostics"))]
    let path = explicit_path;
    if let Some(path) = path {
        use std::io::Write;
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let Ok(_guard) = LOCK.try_lock() else { return };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // Separate files per process avoid cross-process rotation contention.
        if std::fs::metadata(&path).is_ok_and(|m| m.len() >= 524_288) {
            let backup = path.with_extension("previous.log");
            let _ = std::fs::remove_file(&backup);
            if std::fs::rename(&path, backup).is_err() { return }
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis()).unwrap_or_default();
            #[cfg(feature = "focus-diagnostics")]
            let native = native_focus();
            #[cfg(not(feature = "focus-diagnostics"))]
            let native = String::new();
            let _ = writeln!(file, "utc_ms={time} pid={} {message} {native}", std::process::id());
        }
    }
}

#[cfg(feature = "focus-diagnostics")]
fn default_path() -> Option<std::path::PathBuf> {
    let version = if cfg!(feature = "focus-rule-tests") { "D2" } else { "D1" };
    Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("ChewingTextService").join("FocusDiagnostics")
        .join(format!("focus-{version}-{}.log", std::process::id())))
}

#[cfg(feature = "focus-diagnostics")]
fn native_focus() -> String {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetGUIThreadInfo, GUITHREADINFO};
    let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe {
        if GetGUIThreadInfo(0, &mut info).is_err() { return "native_query=failed".into() }
        let mut class = [0u16; 128];
        let len = GetClassNameW(info.hwndFocus, &mut class).max(0) as usize;
        format!("focus_hwnd={:?} focus_class={} caret_hwnd={:?} caret_rect={:?} gui_flags={:?}",
            info.hwndFocus, String::from_utf16_lossy(&class[..len]), info.hwndCaret, info.rcCaret, info.flags)
    }
}

pub(super) fn context(context: &windows::Win32::UI::TextServices::ITfContext) {
    #[cfg(feature = "focus-diagnostics")]
    unsafe {
        use windows_core::Interface;
        use windows::Win32::UI::TextServices::{ITfCompartmentMgr, GUID_COMPARTMENT_EMPTYCONTEXT, GUID_COMPARTMENT_KEYBOARD_DISABLED};
        let status = context.GetStatus().map(|s| (s.dwDynamicFlags, s.dwStaticFlags));
        let window = context.GetActiveView().and_then(|v| v.GetWnd());
        let flags = context.cast::<ITfCompartmentMgr>().map(|mgr| {
            let read = |guid: &windows_core::GUID| mgr.GetCompartment(guid).and_then(|c| c.GetValue())
                .map(|v| format!("type={:?},integer={:?}", v.vt(), i32::try_from(&v)));
            (read(&GUID_COMPARTMENT_EMPTYCONTEXT), read(&GUID_COMPARTMENT_KEYBOARD_DISABLED))
        });
        trace(&format!("context_status={status:?} context_hwnd={window:?} compartments={flags:?}"));
    }
    #[cfg(not(feature = "focus-diagnostics"))]
    let _ = context;
}
