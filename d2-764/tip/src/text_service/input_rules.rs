// SPDX-License-Identifier: GPL-3.0-or-later
// Opt-in experiments only; no keyboard hook, no executable-name classification.
use windows::Win32::UI::TextServices::ITfThreadMgr;

pub(super) fn blocked(thread: &ITfThreadMgr, event: &str) -> bool {
    #[cfg(feature = "focus-rule-tests")]
    { experiments::evaluate(thread, event) }
    #[cfg(not(feature = "focus-rule-tests"))]
    { let _ = (thread, event); false }
}

pub(super) fn active() -> bool {
    #[cfg(feature = "focus-rule-tests")]
    { experiments::session().is_some_and(|s| s.mask != 0) }
    #[cfg(not(feature = "focus-rule-tests"))]
    { false }
}

#[cfg(feature = "focus-rule-tests")]
mod experiments {
    use super::*;
    use serde::Deserialize;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::Win32::UI::TextServices::*;
    use windows_core::Interface;

    const ALL: u64 = (1 << 22) - 1;
    #[derive(Deserialize, Default)]
    pub(super) struct Session {
        version: u32, enabled: bool, pub(super) mask: u64, updated_ms: u64,
        uia_ms: u64, uia_focus: u64, uia_pid: u32, uia_bits: u32,
    }
    fn now() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map(|v| v.as_millis() as u64).unwrap_or_default()
    }
    fn root() -> Option<std::path::PathBuf> {
        Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("ChewingTextService").join("FocusRuleTest"))
    }
    fn fresh(timestamp: u64, now: u64, limit: u64) -> bool {
        timestamp != 0 && timestamp <= now.saturating_add(200)
            && now.saturating_sub(timestamp) <= limit
    }
    fn active(s: &Session, time: u64) -> bool {
        s.version == 2 && s.enabled && fresh(s.updated_ms, time, 1800)
            && s.mask & !ALL == 0
    }
    pub(super) fn session() -> Option<Session> {
        let path = root()?.join("rules-D2.json");
        if !std::fs::metadata(&path).is_ok_and(|m| m.len() <= 4096) { return None }
        let bytes = std::fs::read(path).ok()?;
        let s: Session = serde_json::from_slice(&bytes).ok()?;
        active(&s, now()).then_some(s)
    }
    #[derive(Default)]
    struct Facts {
        class: String, style: u32, caret: bool, root_focus: bool, menu: bool,
        native_missing: bool, readonly: bool, loading: bool, no_context: bool,
        missing_flags: bool, uia: u32,
    }
    fn matches(f: &Facts) -> u64 {
        let c = f.class.to_ascii_lowercase();
        let edit = c == "edit" || c.starts_with("richedit");
        let ordinary = edit || matches!(c.as_str(), "button" | "syslistview32" | "systreeview32"
            | "combobox" | "combolbox" | "static" | "scrollbar" | "msctls_trackbar32" | "msctls_progress32");
        let tests = [
            c == "button", c == "syslistview32", c == "systreeview32",
            c == "combobox" && f.style & 3 == 3,
            matches!(c.as_str(), "scrollbar" | "msctls_trackbar32" | "msctls_progress32"),
            c == "static", f.menu, f.root_focus, !ordinary && !f.native_missing,
            !f.caret && !f.native_missing, edit && f.style & 0x800 != 0,
            f.readonly, f.loading, f.no_context, f.missing_flags,
            f.uia & 1 != 0, f.uia & 2 != 0, f.uia & 4 != 0, f.uia & 8 != 0,
            f.uia & 16 != 0, f.uia & 32 != 0, f.native_missing,
        ];
        tests.iter().enumerate().fold(0, |m, (i, yes)| if *yes { m | 1 << i } else { m })
    }
    pub(super) fn evaluate(thread: &ITfThreadMgr, event: &str) -> bool {
        let Some(s) = session() else { return false };
        let time = now();
        if !active(&s, time) { return false }
        let mut f = Facts::default();
        unsafe {
            let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            f.native_missing = GetGUIThreadInfo(0, &mut info).is_err() || info.hwndFocus.is_invalid();
            let window = if info.hwndFocus.is_invalid() { GetForegroundWindow() } else { info.hwndFocus };
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            // Do not apply another foreground application's facts to a background TIP.
            if pid != std::process::id() { return false }
            let mut name = [0u16; 128];
            let count = GetClassNameW(info.hwndFocus, &mut name).max(0) as usize;
            f.class = String::from_utf16_lossy(&name[..count]);
            f.style = GetWindowLongPtrW(info.hwndFocus, GWL_STYLE) as u32;
            f.caret = !info.hwndCaret.is_invalid();
            f.root_focus = !f.native_missing && GetAncestor(info.hwndFocus, GA_ROOT) == info.hwndFocus;
            f.menu = info.flags.0 & (GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0 | GUI_SYSTEMMENUMODE.0) != 0;
            f.uia = if fresh(s.uia_ms, time, 650) && s.uia_focus == info.hwndFocus.0 as usize as u64 && s.uia_pid == pid {
                s.uia_bits
            } else { 16 };
            let context = thread.GetFocus().and_then(|doc| doc.GetTop());
            f.no_context = context.is_err();
            if let Ok(context) = context {
                if let Ok(status) = context.GetStatus() {
                    f.readonly = status.dwDynamicFlags & TF_SD_READONLY != 0;
                    f.loading = status.dwDynamicFlags & TF_SD_LOADING != 0;
                }
                if let Ok(mgr) = context.cast::<ITfCompartmentMgr>() {
                    let integer = |guid: &windows_core::GUID| mgr.GetCompartment(guid)
                        .and_then(|c| c.GetValue()).is_ok_and(|v| v.vt().0 == 3);
                    f.missing_flags = !integer(&GUID_COMPARTMENT_EMPTYCONTEXT) && !integer(&GUID_COMPARTMENT_KEYBOARD_DISABLED);
                } else { f.missing_flags = true; }
            }
        }
        let matching = matches(&f) & s.mask;
        let result = format!("D2 event={event} pid={} selected=0x{:06x} matched=0x{matching:06x} extra_block={} class={} uia_bits={} utc_ms={time}",
            std::process::id(), s.mask, matching != 0, f.class, f.uia);
        super::super::focus_trace::trace(&result);
        matching != 0
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test] fn baseline_does_not_enable_any_rule() {
            let f = Facts { class: "CustomGameWindow".into(), ..Default::default() };
            assert_eq!(matches(&f) & 0, 0);
        }
        #[test] fn list_rule_does_not_block_rename_edit() {
            assert_ne!(matches(&Facts { class: "SysListView32".into(), ..Default::default() }) & 2, 0);
            assert_eq!(matches(&Facts { class: "Edit".into(), caret: true, ..Default::default() }) & 2, 0);
        }
        #[test] fn combo_rule_only_blocks_dropdownlist() {
            assert_ne!(matches(&Facts { class: "ComboBox".into(), style: 3, ..Default::default() }) & 8, 0);
            assert_eq!(matches(&Facts { class: "ComboBox".into(), style: 2, ..Default::default() }) & 8, 0);
        }
        #[test] fn custom_and_caret_are_separate_experiments() {
            let f = Facts { class: "Chrome_WidgetWin_1".into(), caret: true, ..Default::default() };
            assert_ne!(matches(&f) & (1 << 8), 0);
            assert_eq!(matches(&f) & (1 << 9), 0);
        }
        #[test] fn missing_data_is_only_an_explicit_rule() {
            let f = Facts { native_missing: true, uia: 16, ..Default::default() };
            assert_eq!(matches(&f) & (1 << 8 | 1 << 9), 0);
            assert_ne!(matches(&f) & (1 << 19 | 1 << 21), 0);
        }
        #[test] fn expired_closed_invalid_sessions_are_inactive() {
            let mut s = Session { version: 2, enabled: true, updated_ms: 10000, ..Default::default() };
            assert!(active(&s, 11000)); assert!(!active(&s, 12000));
            s.enabled = false; assert!(!active(&s, 10000));
            s.enabled = true; s.mask = 1 << 40; assert!(!active(&s, 10000));
            s.mask = 0; s.version = 1; assert!(!active(&s, 10000));
        }
    }
}
