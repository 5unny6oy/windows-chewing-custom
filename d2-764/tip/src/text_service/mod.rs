// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Kan-Ru Chen

use std::{
    cell::{Cell, RefCell},
    ptr::null_mut,
};

use log::{debug, error};
use scoped_error::{ErrorExt, expect_error, impl_context_error};
use windows::Win32::{
    Foundation::{E_UNEXPECTED, FALSE, LPARAM, WPARAM},
    UI::TextServices::*,
};
use windows_core::{
    BOOL, BSTR, ComObjectInterface, GUID, IUnknown, IUnknown_Vtbl, Interface, InterfaceRef, Ref,
    Result, implement, interface,
};

use crate::{
    quirk::{FpGuard, Quirk},
    text_service::chewing::ReentrantOps,
    w32::imm32::{ImeDpi, patch_ime_info, release_ime_info},
};

use self::chewing::ChewingTextService;
use self::display_attribute::{EnumTfDisplayAttributeInfo, get_display_attribute_info};
use self::key_event::SystemKeyboardEvent;

mod chewing;
mod d2_migration;
mod display_attribute;
mod edit_session;
mod icons;
mod focus_trace;
mod input_rules;
mod imm_focus_route;
mod key_event;
mod native_ctrl_space;
mod lang_bar;
mod menu;
mod resources;
mod theme;
mod ui_elements;

impl_context_error!(TipError);

const CHEWING_TSF_CLSID: GUID = GUID::from_u128(0x13F2EF08_575C_4D8C_88E0_F67BB8052B84);
const GUID_INPUT_DISPLAY_ATTRIBUTE_1: GUID = GUID::from_u128(0xEEA32958_DC57_4542_9FC833C74F5CAAA9);
const GUID_INPUT_DISPLAY_ATTRIBUTE_2: GUID =
    GUID::from_u128(0x211F1E9E_8C3F_437A_B25E_C83F627468DB);

#[derive(Debug, Copy, Clone)]
#[repr(C)]
pub(super) enum CommandType {
    LeftClick,
    RightClick,
    Menu,
}

#[interface("f320f835-b95d-4d3f-89d5-fd4ab7b9d7bb")]
pub(super) unsafe trait IFnRunCommand: IUnknown {
    fn on_command(&self, id: u32, cmd_type: CommandType);
}

#[implement(
    IFnRunCommand,
    ITfCompartmentEventSink,
    ITfCompositionSink,
    ITfDisplayAttributeProvider,
    ITfFunctionProvider,
    ITfKeyEventSink,
    ITfTextInputProcessorEx,
    ITfThreadMgrEventSink,
    ITfThreadFocusSink
)]
pub(super) struct TextService {
    inner: RefCell<Option<ChewingTextService>>,
    tid: Cell<u32>,
    thread_cookies: RefCell<Vec<u32>>,
    keyboard_openclose_cookie: Cell<u32>,
    key_busy: Cell<bool>,
    composition_terminated: Cell<bool>,
    pimedpi: Cell<*mut ImeDpi>,
}

// Only suppress the synchronous document replacement caused by a key handler.
// TSF is not required to deliver OnKeyUp after every handled OnKeyDown.
struct KeyBusyScope<'a> { cell: &'a Cell<bool>, previous: bool }
impl<'a> KeyBusyScope<'a> {
    fn enter(cell: &'a Cell<bool>) -> Self {
        Self { cell, previous: cell.replace(true) }
    }
}
impl Drop for KeyBusyScope<'_> {
    fn drop(&mut self) { self.cell.set(self.previous); }
}

impl TextService {
    fn imm_focus_snapshot(&self) -> Option<imm_focus_route::Snapshot> {
        let borrowed = self.inner.try_borrow().ok()?;
        borrowed.as_ref().map(ChewingTextService::imm_focus_snapshot)
    }
    fn refresh_imm_focus(&self) {
        let snapshot = self.imm_focus_snapshot();
        if let Some(snapshot) = snapshot { snapshot.run(); }
    }
    fn release_imm_focus(&self) {
        let snapshot = self.imm_focus_snapshot();
        if let Some(snapshot) = snapshot { snapshot.shutdown(); }
    }
    pub(super) fn new() -> TextService {
        TextService {
            inner: RefCell::default(),
            tid: Cell::default(),
            thread_cookies: RefCell::new(vec![]),
            keyboard_openclose_cookie: Cell::new(TF_INVALID_COOKIE),
            key_busy: Cell::new(false),
            composition_terminated: Cell::new(false),
            pimedpi: Cell::new(null_mut()),
        }
    }
    fn tail_handler(&self) {
        if self.composition_terminated.take() {
            let Ok(mut borrowed_ts) = self.inner.try_borrow_mut() else {
                error!("text service was borrowed mutably when executing tail handler.");
                return;
            };
            let Some(ts) = borrowed_ts.as_mut() else {
                return;
            };
            if let Err(error) = ts.on_composition_terminated_tail() {
                error!("failed to handle on_composition_terminated_tail: {error}");
            }
        }
        // Compartment callbacks update mode through an immutable borrow.
        // Finish composition only after the callback's reference is released.
        if let Ok(mut borrowed_ts) = self.inner.try_borrow_mut()
            && let Some(ts) = borrowed_ts.as_mut()
            && let Err(error) = ts.finish_closed_composition()
        {
            error!("Unable to finish closed composition: {error:#}");
        }
        self.refresh_imm_focus();
    }
}

// XXX MS document says "The TSF manager obtains an instance of this
// interface by calling CoCreateInstance with the class identifier
// passed to ITfCategoryMgr::RegisterCategory with GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER
// and IID_ITfDisplayAttributeProvider. For more information, see
// Providing Display Attributes." However, in practice the DisplayAttributeMgr
// directly queries the text service object for the interface, so we need
// to handle the query interface here.
impl ITfDisplayAttributeProvider_Impl for TextService_Impl {
    fn EnumDisplayAttributeInfo(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        Ok(EnumTfDisplayAttributeInfo::default().into())
    }

    fn GetDisplayAttributeInfo(&self, guid: *const GUID) -> Result<ITfDisplayAttributeInfo> {
        get_display_attribute_info(guid)
    }
}

impl ITfFunctionProvider_Impl for TextService_Impl {
    fn GetType(&self) -> Result<GUID> {
        Ok(GUID::zeroed())
    }

    fn GetDescription(&self) -> Result<BSTR> {
        Ok(BSTR::from("Chewing TSF Function Provider"))
    }

    fn GetFunction(&self, _rguid: *const GUID, riid: *const GUID) -> Result<IUnknown> {
        if !riid.is_null() && unsafe { *riid } == IFnRunCommand::IID {
            let punk: InterfaceRef<IUnknown> = self.as_interface_ref();
            return Ok(punk.to_owned());
        }
        Err(TS_E_NOINTERFACE.into())
    }
}

impl IFnRunCommand_Impl for TextService_Impl {
    unsafe fn on_command(&self, id: u32, cmd_type: CommandType) {
        let mut borrowed_ts = self.inner.borrow_mut();
        let Some(ts) = borrowed_ts.as_mut() else {
            return;
        };
        ts.on_command(id, cmd_type);
        let reentrant_ops = ReentrantOps::from_mut(&self.inner, borrowed_ts);
        if let Err(error) = reentrant_ops.sync_keyboard_openclose(false) {
            error!("Unable to sync lang mode: {error:#}");
        }
    }
}

impl ITfTextInputProcessor_Impl for TextService_Impl {
    fn Activate(&self, ptim: Ref<ITfThreadMgr>, tid: u32) -> Result<()> {
        let _fp = FpGuard::enter();
        focus_trace::trace("key_route build=D2-26.12.764.1 activate");
        let res = expect_error::<(), TipError>("Failed to activate chewing_tip", || {
            debug!(tid; "tip::activate");

            if matches!(
                Quirk::query(),
                None | Some(Quirk {
                    skip_imm32_patch: false
                })
            ) {
                debug!("trying to override the default IMM32 property set by MSCTF.dll");
                let pimedpi = match patch_ime_info() {
                    Ok(p) => p,
                    Err(error) => {
                        error!("{:?}", error);
                        null_mut()
                    }
                };
                self.pimedpi.set(pimedpi);
            }

            self.tid.set(tid);
            let mut ts = self.inner.borrow_mut();
            let mut thread_cookies = self.thread_cookies.borrow_mut();
            let thread_mgr = ptim.ok()?;
            let composition_sink: InterfaceRef<ITfCompositionSink> = self.as_interface_ref();
            let cts =
                ChewingTextService::new(thread_mgr.clone(), tid, composition_sink.cast_object()?)?;
            ts.replace(cts);

            let punk: InterfaceRef<IUnknown> = self.as_interface_ref();
            // Set up event sinks
            unsafe {
                let source: ITfSource = thread_mgr.cast()?;
                thread_cookies
                    .push(source.AdviseSink(&ITfThreadMgrEventSink::IID, self.as_interface_ref())?);
                thread_cookies
                    .push(source.AdviseSink(&ITfThreadFocusSink::IID, self.as_interface_ref())?);
                let source_single: ITfSourceSingle = thread_mgr.cast()?;
                if let Err(error) =
                    source_single.AdviseSingleSink(tid, &ITfFunctionProvider::IID, punk)
                {
                    error!("Unable to register function provider: {error:#}");
                }
                let keystroke_mgr: ITfKeystrokeMgr = thread_mgr.cast()?;
                if let Err(error) =
                    keystroke_mgr.AdviseKeyEventSink(tid, self.as_interface_ref(), true)
                {
                    error!("Unable to register key event sink: {error:#}");
                }
                let compartment_mgr: ITfCompartmentMgr = thread_mgr.cast()?;
                let openclose_compartment =
                    compartment_mgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)?;
                let source: ITfSource = openclose_compartment.cast()?;
                self.keyboard_openclose_cookie.set(
                    source.AdviseSink(&ITfCompartmentEventSink::IID, self.as_interface_ref())?,
                );
            }
            Ok(())
        });

        // Log error - never return failure from this method because the
        // TSF manager might not be able to initialize again.
        if let Err(error) = res {
            error!("{}", error.report());
        }
        Ok(())
    }

    fn Deactivate(&self) -> Result<()> {
        let _fp = FpGuard::enter();
        self.release_imm_focus();
        let res = expect_error::<(), TipError>("Failed to deactivate chewing_tip", || {
            debug!("tip::deactivate");
            if !self.pimedpi.get().is_null() {
                debug!("releasing previously acquired PIMEDPI pointer");
                if let Err(error) = release_ime_info(self.pimedpi.get()) {
                    error!("{:?}", error);
                }
                self.pimedpi.set(null_mut());
            }
            let thread_cookies = self.thread_cookies.take();

            if let Some(ts) = self.inner.borrow_mut().take() {
                let thread_mgr = ts.deactivate();

                // Remove event sinks
                unsafe {
                    let source: ITfSource = thread_mgr.cast()?;
                    for cookie in thread_cookies {
                        source.UnadviseSink(cookie)?;
                    }
                    let source_single: ITfSourceSingle = thread_mgr.cast()?;
                    source_single.UnadviseSingleSink(self.tid.get(), &ITfFunctionProvider::IID)?;
                    let keystroke_mgr: ITfKeystrokeMgr = thread_mgr.cast()?;
                    keystroke_mgr.UnadviseKeyEventSink(self.tid.get())?;
                    let compartment_mgr: ITfCompartmentMgr = thread_mgr.cast()?;
                    let openclose_compartment =
                        compartment_mgr.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)?;
                    let source: ITfSource = openclose_compartment.cast()?;
                    source.UnadviseSink(self.keyboard_openclose_cookie.get())?;
                }
            }
            Ok(())
        });
        if let Err(error) = res {
            error!("{}", error.report());
        }
        Ok(())
    }
}

impl ITfTextInputProcessorEx_Impl for TextService_Impl {
    fn ActivateEx(&self, ptim: Ref<ITfThreadMgr>, tid: u32, _dwflags: u32) -> Result<()> {
        self.Activate(ptim, tid)
    }
}

impl ITfThreadMgrEventSink_Impl for TextService_Impl {
    fn OnInitDocumentMgr(&self, _pdim: Ref<ITfDocumentMgr>) -> Result<()> {
        debug!("OnInitDocumentMgr");
        Ok(())
    }

    fn OnUninitDocumentMgr(&self, _pdim: Ref<ITfDocumentMgr>) -> Result<()> {
        debug!("OnUninitDocumentMgr");
        Ok(())
    }

    fn OnSetFocus(
        &self,
        pdimfocus: Ref<ITfDocumentMgr>,
        pdimprevfocus: Ref<ITfDocumentMgr>,
    ) -> Result<()> {
        let _fp = FpGuard::enter();
        debug!(
            focus:? = pdimfocus.as_ref(),
            prevfocus:? = pdimprevfocus.as_ref(); "on_set_focus"
        );
        // Excel switches document upon first key down. Skip this superflos
        // focus change.
        if self.key_busy.get() {
            return Ok(());
        }
        let Ok(mut borrowed_ts) = self.inner.try_borrow_mut() else {
            debug!("nested borrow - abort on_set_focus");
            return Ok(());
        };
        let Some(ts) = borrowed_ts.as_mut() else {
            return Ok(());
        };
        // A -> B can be a direct document transition without a NULL focus.
        // Retain the upstream Excel guard above for key-driven replacement.
        let document_changed =
            pdimprevfocus.as_ref().is_some() && pdimfocus.as_ref() != pdimprevfocus.as_ref();
        let mut focus_result = Ok(());
        if pdimfocus.is_null() || (document_changed && ts.needs_thread_focus_events()) {
            let prevcontext = pdimprevfocus
                .as_ref()
                .and_then(|doc_mgr| unsafe { doc_mgr.GetTop().ok() });
            focus_result = ts.on_kill_focus(prevcontext);
        }
        if !pdimfocus.is_null() {
            ts.on_focus(pdimfocus.as_ref() != pdimprevfocus.as_ref()).map_err(|error| {
                error!("Unable to handle focus: {error:#}");
                windows::core::Error::from(E_UNEXPECTED)
            })?;
        }
        let reentrant_ops = ReentrantOps::from_mut(&self.inner, borrowed_ts);
        reentrant_ops
            .sync_keyboard_openclose(true)
            .map_err(|error| {
                error!("Unable to sync keyboard: {error:#}");
                windows::core::Error::from(E_UNEXPECTED)
            })?;
        drop(reentrant_ops);
        self.refresh_imm_focus();
        focus_result.map_err(|error| {
            error!("Unable to kill focus: {error:#}");
            windows::core::Error::from(E_UNEXPECTED)
        })?;
        Ok(())
    }

    fn OnPushContext(&self, _pic: Ref<ITfContext>) -> Result<()> {
        self.refresh_imm_focus();
        Ok(())
    }

    fn OnPopContext(&self, _pic: Ref<ITfContext>) -> Result<()> {
        self.refresh_imm_focus();
        Ok(())
    }
}

impl ITfThreadFocusSink_Impl for TextService_Impl {
    fn OnSetThreadFocus(&self) -> Result<()> {
        let _fp = FpGuard::enter();
        debug!("on_set_thread_focus");
        let Ok(mut borrowed_ts) = self.inner.try_borrow_mut() else {
            return Ok(());
        };
        let Some(ts) = borrowed_ts.as_mut() else {
            return Ok(());
        };
        if let Err(error) = ts.on_thread_focus() {
            error!("Unable to handle focus: {error:#}");
            return Err(E_UNEXPECTED.into());
        }
        let reentrant_ops = ReentrantOps::from_mut(&self.inner, borrowed_ts);
        if let Err(error) = reentrant_ops.sync_keyboard_openclose(true) {
            error!("Unable to sync lang mode: {error:#}");
            return Err(E_UNEXPECTED.into());
        }
        drop(reentrant_ops);
        self.refresh_imm_focus();
        Ok(())
    }
    fn OnKillThreadFocus(&self) -> Result<()> {
        debug!("on_kill_thread_focus");
        let Ok(mut borrowed_ts) = self.inner.try_borrow_mut() else {
            return Ok(());
        };
        let Some(ts) = borrowed_ts.as_mut() else {
            return Ok(());
        };
        if !ts.needs_thread_focus_events() {
            return Ok(());
        }
        let focus_result = ts.on_kill_thread_focus();
        let reentrant_ops = ReentrantOps::from_mut(&self.inner, borrowed_ts);
        reentrant_ops
            .sync_keyboard_openclose(true)
            .map_err(|error| {
                error!("Unable to close keyboard: {error:#}");
                windows::core::Error::from(E_UNEXPECTED)
            })?;
        drop(reentrant_ops);
        self.refresh_imm_focus();
        focus_result.map_err(|error| {
            error!("Unable to kill thread focus: {error:#}");
            windows::core::Error::from(E_UNEXPECTED)
        })?;
        Ok(())
    }
}

impl ITfKeyEventSink_Impl for TextService_Impl {
    fn OnSetFocus(&self, foreground: BOOL) -> Result<()> {
        debug!(foreground:?; "ITfKeyEventSink::OnSetFocus");
        if foreground.as_bool() { self.refresh_imm_focus(); }
        else { self.release_imm_focus(); }
        Ok(())
    }

    fn OnTestKeyDown(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let _fp = FpGuard::enter();
        focus_trace::key_route("OnTestKeyDown.enter", wparam.0, None);
        debug!(wparam:?, lparam:?; "on_test_keydown");
        let should_handle = {
            let mut borrowed_ts = self.inner.borrow_mut();
            let Some(ts) = borrowed_ts.as_mut() else {
                return Ok(FALSE);
            };
            let ev = SystemKeyboardEvent::new(wparam.0 as u16, lparam.0);
            match ts.on_test_keydown(pic.ok()?, ev) {
                Ok(v) => v,
                Err(error) => {
                    error!("Unable to handle OnTestKeyDown: {error:#}");
                    return Err(E_UNEXPECTED.into());
                }
            }
        };
        self.tail_handler();
        focus_trace::key_route("OnTestKeyDown.exit", wparam.0, Some(should_handle));
        Ok(should_handle.into())
    }

    fn OnTestKeyUp(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let _fp = FpGuard::enter();
        focus_trace::key_route("OnTestKeyUp.enter", wparam.0, None);
        debug!(wparam:?, lparam:?; "on_test_keyup");
        let should_handle = {
            let mut borrowed_ts = self.inner.borrow_mut();
            let Some(ts) = borrowed_ts.as_mut() else {
                return Ok(FALSE);
            };
            let ev = SystemKeyboardEvent::new(wparam.0 as u16, lparam.0);
            let should_handle = match ts.on_test_keyup(pic.ok()?, ev) {
                Ok(v) => v,
                Err(error) => {
                    error!("Unable to handle OnTestKeyUp: {error:#}");
                    return Err(E_UNEXPECTED.into());
                }
            };
            let reentrant_ops = ReentrantOps::from_mut(&self.inner, borrowed_ts);
            if let Err(error) = reentrant_ops.sync_keyboard_openclose(false) {
                error!("Unable to sync lang mode: {error:#}");
                return Err(E_UNEXPECTED.into());
            }
            should_handle
        };
        self.tail_handler();
        focus_trace::key_route("OnTestKeyUp.exit", wparam.0, Some(should_handle));
        Ok(should_handle.into())
    }

    fn OnKeyDown(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let _fp = FpGuard::enter();
        focus_trace::key_route("OnKeyDown.enter", wparam.0, None);
        debug!(wparam:?, lparam:?; "on_keydown");
        let _key_busy = KeyBusyScope::enter(&self.key_busy);
        let handled = {
            let mut borrowed_ts = self.inner.borrow_mut();
            let Some(ts) = borrowed_ts.as_mut() else {
                return Ok(FALSE);
            };
            let ev = SystemKeyboardEvent::new(wparam.0 as u16, lparam.0);
            let sync_native = ts.native_ctrl_space_requested(ev);
            let handled = match ts.on_keydown(pic.ok()?, ev) {
                Ok(v) => v,
                Err(error) => {
                    error!("Unable to handle OnKeyDown: {error:#}");
                    return Err(E_UNEXPECTED.into());
                }
            };
            if sync_native {
                let reentrant_ops = ReentrantOps::from_mut(&self.inner, borrowed_ts);
                if let Err(error) = reentrant_ops.sync_keyboard_openclose(false) {
                    error!("Unable to sync native shortcut: {error:#}");
                    return Err(E_UNEXPECTED.into());
                }
            }
            handled
        };
        self.tail_handler();
        focus_trace::key_route("OnKeyDown.exit", wparam.0, Some(handled));
        Ok(handled.into())
    }

    fn OnKeyUp(&self, pic: Ref<ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let _fp = FpGuard::enter();
        focus_trace::key_route("OnKeyUp.enter", wparam.0, None);
        debug!(wparam:?, lparam:?; "on_keyup");
        self.key_busy.set(false);
        let handled = {
            let mut borrowed_ts = self.inner.borrow_mut();
            let Some(ts) = borrowed_ts.as_mut() else {
                return Ok(FALSE);
            };
            let ev = SystemKeyboardEvent::new(wparam.0 as u16, lparam.0);
            let handled = match ts.on_keyup(pic.ok()?, ev) {
                Ok(v) => v,
                Err(error) => {
                    error!("Unable to handle OnKeyUp: {error:#}");
                    return Err(E_UNEXPECTED.into());
                }
            };
            let reentrant_ops = ReentrantOps::from_mut(&self.inner, borrowed_ts);
            if let Err(error) = reentrant_ops.sync_keyboard_openclose(false) {
                error!("Unable to sync lang mode: {error:#}");
                return Err(E_UNEXPECTED.into());
            }
            handled
        };
        self.tail_handler();
        focus_trace::key_route("OnKeyUp.exit", wparam.0, Some(handled));
        Ok(handled.into())
    }

    fn OnPreservedKey(&self, _pic: Ref<ITfContext>, _rguid: *const GUID) -> Result<BOOL> {
        if !_rguid.is_null() {focus_trace::trace(&format!("key_route OnPreservedKey guid={:?} eaten=false", unsafe {*_rguid}));}
        Ok(FALSE)
    }
}

impl ITfCompositionSink_Impl for TextService_Impl {
    fn OnCompositionTerminated(
        &self,
        ecwrite: u32,
        pcomposition: Ref<ITfComposition>,
    ) -> Result<()> {
        let _fp = FpGuard::enter();
        debug!("on_composition_terminated");
        // This is called by TSF when our composition is terminated by others.
        // For example, when the user click on another text editor and the input focus is
        // grabbed by others, we're ``forced'' to terminate current composition.
        // If we end the composition by calling ITfComposition::EndComposition() ourselves,
        // this event is not triggered.
        let Ok(mut borrowed_ts) = self.inner.try_borrow_mut() else {
            // Some sync EditSession can trigger reentrant. We will handle them in the handler's tail.
            debug!("reentrent detected, deferring on_composition_terminated to tail handler");
            self.composition_terminated.set(true);
            return Ok(());
        };
        let Some(ts) = borrowed_ts.as_mut() else {
            return Ok(());
        };
        if let Some(composition) = pcomposition.as_ref()
            && let Err(error) = ts.on_composition_terminated(ecwrite, composition)
        {
            error!("failed to properly terminate composition: {error:#}");
        }

        Ok(())
    }
}

impl ITfCompartmentEventSink_Impl for TextService_Impl {
    fn OnChange(&self, rguid: *const GUID) -> Result<()> {
        let _fp = FpGuard::enter();
        if let Some(rguid) = unsafe { rguid.as_ref() } {
            // Context capability changes can happen without a document switch
            // (for example a browser canvas becoming an editable field).
            if rguid == &GUID_COMPARTMENT_EMPTYCONTEXT
                || rguid == &GUID_COMPARTMENT_KEYBOARD_DISABLED
            {
                self.refresh_imm_focus();
                return Ok(());
            }
            debug!(rguid:?; "compartment::on_change");
            // Ending a composition may reenter while a mutable reference is
            // held. The pending close is synchronized after that reference drops.
            let Ok(borrowed) = self.inner.try_borrow() else {
                return Ok(());
            };
            let should_sync = borrowed
                .as_ref()
                .is_some_and(|ts| ts.should_sync_keyboard_openclose());
            drop(borrowed);
            if should_sync {
                let borrowed_ts = self.inner.borrow();
                let Some(ts) = borrowed_ts.as_ref() else {
                    error!("text_service is not initialized");
                    return Ok(());
                };
                if let Err(error) = ts.on_compartment_change_ro(rguid) {
                    error!("Unable to handle compartment change: {error:#}");
                    return Err(E_UNEXPECTED.into());
                }
                if rguid == &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE {
                    let reentrant_ops = ReentrantOps::from_ref(&self.inner, borrowed_ts);
                    if let Err(error) = reentrant_ops.sync_keyboard_openclose(true) {
                        error!("Unable to sync lang mode: {error:#}");
                        return Err(E_UNEXPECTED.into());
                    }
                }
            } else {
                let Ok(mut borrowed_ts) = self.inner.try_borrow_mut() else {
                    debug!("reentrent detected - abort compartment::on_change");
                    return Ok(());
                };
                let Some(ts) = borrowed_ts.as_mut() else {
                    error!("text_service is not initialized");
                    return Ok(());
                };
                if let Err(error) = ts.on_compartment_change(rguid) {
                    error!("Unable to handle compartment change: {error:#}");
                    return Err(E_UNEXPECTED.into());
                }
            }
        }
        self.tail_handler();
        Ok(())
    }
}

#[cfg(test)]
mod key_busy_scope_tests {
    use super::KeyBusyScope;
    use std::cell::Cell;
    #[test]
    fn key_handler_finishes_without_waiting_for_an_optional_keyup_callback() {
        let busy=Cell::new(false);
        { let _scope=KeyBusyScope::enter(&busy); assert!(busy.get()); }
        assert!(!busy.get());
    }
    #[test]
    fn nested_handler_keeps_the_outer_guard_until_it_returns() {
        let busy=Cell::new(false);
        { let _outer=KeyBusyScope::enter(&busy);
          { let _inner=KeyBusyScope::enter(&busy); assert!(busy.get()); }
          assert!(busy.get()); }
        assert!(!busy.get());
    }
}


