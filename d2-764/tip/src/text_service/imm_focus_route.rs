// SPDX-License-Identifier: GPL-3.0-or-later
//! Process-local IMM association guard. No hotkey registration or system setting.
//! Only a known noneditable TSF context permits detachment. Missing information
//! restores the application's original association rather than disabling input.
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::atomic::Ordering;
use windows::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{Input::{Ime::{HIMC, ImmAssociateContext, ImmGetContext, ImmReleaseContext},
                  KeyboardAndMouse::GetFocus},
        TextServices::*, WindowsAndMessaging::*},
};
use windows_core::{Interface, IUnknown, PCWSTR, w};

const APPLY_ROUTE: u32 = WM_APP + 0x2d2;

#[derive(Clone, Copy)]
struct Lease { window: HWND, context: HIMC, thread: u32 }

#[derive(Default)]
pub(super) struct ImmFocusRoute {
    lease: Cell<Option<Lease>>,
    busy: Cell<bool>,
    watched: RefCell<Option<ITfContext>>,
    subscriptions: RefCell<Vec<(ITfSource, u32)>>,
    queue_window: Cell<HWND>,
    queue_class: RefCell<Vec<u16>>,
    queued: Cell<bool>,
    pending: RefCell<Option<Snapshot>>,
}

struct BusyReset<'a>(&'a Cell<bool>);
impl Drop for BusyReset<'_> { fn drop(&mut self) { self.0.set(false); } }
impl Drop for ImmFocusRoute { fn drop(&mut self) { self.shutdown(); } }

// Clone this data under the service borrow, then release that borrow before
// calling run(). IMM synchronously delivers mutable document-focus callbacks.
pub(super) struct Snapshot {
    pub(super) route: Rc<ImmFocusRoute>,
    pub(super) manager: ITfThreadMgr,
    pub(super) enabled: bool,
    pub(super) composing: bool,
    pub(super) sink: ITfCompositionSink,
}
impl Snapshot {
    pub(super) fn run(self) {
        let route = self.route.clone();
        route.enqueue(self);
    }
    fn apply(self) {
        if let Ok(sink) = self.sink.cast::<IUnknown>() {
            self.route.refresh(&self.manager, self.enabled, self.composing, &sink);
        }
    }
    pub(super) fn shutdown(self) { self.route.shutdown(); }
}

unsafe extern "system" fn queue_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let pointer = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *mut Weak<ImmFocusRoute>;
    if message == APPLY_ROUTE && !pointer.is_null() {
        let route = unsafe { &*pointer }.upgrade();
        if let Some(route) = route { route.flush(); }
        return LRESULT(0);
    }
    if message == WM_NCDESTROY && !pointer.is_null() {
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0); drop(Box::from_raw(pointer)); }
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

pub(super) fn may_detach(enabled: bool, own_foreground: bool, composing: bool,
                         explicitly_noneditable: Option<bool>) -> bool {
    enabled && own_foreground && !composing && explicitly_noneditable == Some(true)
}

impl ImmFocusRoute {
    fn instance() -> HINSTANCE {
        HINSTANCE(crate::com::G_HINSTANCE.load(Ordering::Relaxed) as *mut _)
    }
    fn queue_window(self: &Rc<Self>) -> Option<HWND> {
        if !self.queue_window.get().0.is_null() { return Some(self.queue_window.get()); }
        let class: Vec<u16> = format!("ChewingD2ImmRoute_{:p}\0", Rc::as_ptr(self)).encode_utf16().collect();
        let instance = Self::instance();
        let wc = WNDCLASSW { lpfnWndProc: Some(queue_proc), hInstance: instance,
            lpszClassName: PCWSTR(class.as_ptr()), ..Default::default() };
        if unsafe { RegisterClassW(&wc) } == 0 { return None; }
        let window = unsafe { CreateWindowExW(WINDOW_EX_STYLE::default(), PCWSTR(class.as_ptr()),
            w!("Chewing native focus routing"), WINDOW_STYLE::default(), 0, 0, 0, 0,
            Some(HWND_MESSAGE), None, Some(instance), None) };
        let Ok(window) = window else {
            unsafe { let _ = UnregisterClassW(PCWSTR(class.as_ptr()), Some(instance)); }
            return None;
        };
        let data = Box::into_raw(Box::new(Rc::downgrade(self)));
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, data as isize as _); }
        self.queue_class.replace(class);
        self.queue_window.set(window);
        Some(window)
    }
    fn enqueue(self: &Rc<Self>, snapshot: Snapshot) {
        let Some(window) = self.queue_window() else {
            super::focus_trace::trace("imm_route message queue unavailable; detachment skipped");
            return;
        };
        self.pending.replace(Some(snapshot));
        if !self.queued.replace(true)
            && unsafe { PostMessageW(Some(window), APPLY_ROUTE, WPARAM(0), LPARAM(0)) }.is_err() {
            self.queued.set(false);
            self.pending.take();
            super::focus_trace::trace("imm_route queue post failed; detachment skipped");
        }
    }
    fn flush(&self) {
        self.queued.set(false);
        let pending = self.pending.take();
        if let Some(snapshot) = pending { snapshot.apply(); }
    }
    fn close_queue(&self) {
        self.pending.take();
        self.queued.set(false);
        let window = self.queue_window.replace(HWND::default());
        if !window.0.is_null() { unsafe { let _ = DestroyWindow(window); } }
        let class = self.queue_class.take();
        if !class.is_empty() { unsafe {
            let _ = UnregisterClassW(PCWSTR(class.as_ptr()), Some(Self::instance()));
        } }
    }
    fn current(window: HWND) -> HIMC {
        unsafe {
            let context = ImmGetContext(window);
            if !context.0.is_null() { let _ = ImmReleaseContext(window, context); }
            context
        }
    }

    fn restore(&self) {
        let Some(saved) = self.lease.take() else { return; };
        unsafe {
            if !IsWindow(Some(saved.window)).as_bool()
                || GetCurrentThreadId() != saved.thread
                || GetWindowThreadProcessId(saved.window, None) != saved.thread {
                super::focus_trace::trace("imm_route restore skipped: window/thread no longer valid");
                return;
            }
            // The host may have deliberately assigned a new context. Never
            // overwrite it with our saved one, or with a default context.
            if !Self::current(saved.window).0.is_null() {
                super::focus_trace::trace("imm_route restore skipped: host replaced association");
                return;
            }
            ImmAssociateContext(saved.window, saved.context);
            super::focus_trace::trace(&format!("imm_route restore window={:?} matched={}",
                saved.window, Self::current(saved.window) == saved.context));
        }
    }

    fn unwatch(&self) {
        let subscriptions = self.subscriptions.take();
        self.watched.replace(None);
        for (source, cookie) in subscriptions {
            unsafe { let _ = source.UnadviseSink(cookie); }
        }
    }

    fn watch(&self, context: Option<ITfContext>, sink: &IUnknown) -> bool {
        if *self.watched.borrow() == context {
            return context.is_some() && self.subscriptions.borrow().len() == 2;
        }
        self.unwatch();
        let Some(context) = context else { return false; };
        let Ok(manager) = context.cast::<ITfCompartmentMgr>() else { return false; };
        let mut pending = Vec::new();
        for guid in [&GUID_COMPARTMENT_EMPTYCONTEXT, &GUID_COMPARTMENT_KEYBOARD_DISABLED] {
            let registered = unsafe { manager.GetCompartment(guid) }
                .and_then(|compartment| compartment.cast::<ITfSource>())
                .and_then(|source| {
                    let cookie = unsafe { source.AdviseSink(&ITfCompartmentEventSink::IID, sink) }?;
                    Ok((source, cookie))
                });
            match registered {
                Ok(subscription) => pending.push(subscription),
                Err(_) => {
                    for (source, cookie) in pending { unsafe { let _ = source.UnadviseSink(cookie); } }
                    return false;
                }
            }
        }
        self.watched.replace(Some(context));
        self.subscriptions.replace(pending);
        true
    }

    fn noneditable(context: &ITfContext) -> Option<bool> {
        unsafe {
            // Only subscribed compartments permit detachment. A standalone
            // read-only flag has no matching change notification here.
            let manager = context.cast::<ITfCompartmentMgr>().ok()?;
            let mut blocked = false;
            for guid in [&GUID_COMPARTMENT_EMPTYCONTEXT, &GUID_COMPARTMENT_KEYBOARD_DISABLED] {
                let value = manager.GetCompartment(guid).ok()?.GetValue().ok()?;
                // VT_EMPTY is the default (not disabled), not a proven block.
                if let Ok(value) = i32::try_from(&value) { blocked |= value == 1; }
            }
            Some(blocked)
        }
    }

    pub(super) fn refresh(&self, manager: &ITfThreadMgr, enabled: bool, composing: bool, sink: &IUnknown) {
        if self.busy.replace(true) { return; }
        let _reset = BusyReset(&self.busy);
        let context = unsafe { manager.GetFocus().and_then(|doc| doc.GetTop()).ok() };
        let window = unsafe { GetFocus() };
        let thread = unsafe { GetCurrentThreadId() };
        let active_d2 = manager.cast::<ITfKeystrokeMgr>()
            .and_then(|keys| unsafe { keys.GetForeground() })
            .is_ok_and(|clsid| clsid == super::CHEWING_TSF_CLSID);
        let own_foreground = active_d2 && !window.0.is_null() && unsafe {
            GetWindowThreadProcessId(window, None) == thread
                && GetWindowThreadProcessId(GetForegroundWindow(), None) == thread
        };
        let watched = enabled && own_foreground && self.watch(context.clone(), sink);
        let blocked = context.as_ref().and_then(Self::noneditable);
        if !watched || !may_detach(enabled, own_foreground, composing, blocked) {
            self.restore();
            if !enabled || !own_foreground { self.unwatch(); }
            return;
        }
        if let Some(saved) = self.lease.get() {
            if saved.window == window { return; }
            self.restore();
        }
        let context = Self::current(window);
        if context.0.is_null() { return; } // Host already disabled IMM; do not own it.
        let original = unsafe { ImmAssociateContext(window, HIMC::default()) };
        if original.0.is_null() { return; }
        if Self::current(window).0.is_null() {
            self.lease.set(Some(Lease { window, context: original, thread }));
            super::focus_trace::trace(&format!("imm_route detached window={window:?}"));
        } else {
            super::focus_trace::trace("imm_route detach superseded by host; association not owned");
        }
    }

    pub(super) fn shutdown(&self) {
        if self.busy.replace(true) { return; }
        let _reset = BusyReset(&self.busy);
        self.unwatch();
        self.restore();
        self.close_queue();
    }
}

#[cfg(test)]
mod tests {
    use super::may_detach;
    #[test]
    fn noneditable_requires_own_foreground_and_known_policy() {
        assert!(may_detach(true, true, false, Some(true)));
        assert!(!may_detach(false, true, false, Some(true)));
        assert!(!may_detach(true, false, false, Some(true)));
        assert!(!may_detach(true, true, true, Some(true)));
        assert!(!may_detach(true, true, false, Some(false)));
        assert!(!may_detach(true, true, false, None));
    }
}
