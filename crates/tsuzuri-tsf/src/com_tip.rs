//! Windows TSF Text Input Processor (TIP) COM in-proc DLL (`#[cfg(windows)]`).
//!
//! Exports standard COM in-proc DLL entry points:
//! - `DllMain`
//! - `DllGetClassObject` (`IClassFactory` for `CLSID_TSUZURI_TIP`)
//! - `DllCanUnloadNow`
//! - `DllRegisterServer` / `DllUnregisterServer`
//!
//! Implements the Phase 2 TSF TIP interfaces:
//! - `ITfTextInputProcessor` (`Activate`, `Deactivate`)
//! - `ITfKeyEventSink` (`OnTestKeyDown`, `OnKeyDown`, ...) with `ToUnicodeEx` layout tracking
//! - `ITfCompositionSink` (`OnCompositionTerminated`)
//! - `ITfDisplayAttributeProvider` / `ITfDisplayAttributeInfo` / `IEnumTfDisplayAttributeInfo`
//!   (inline dotted underline during Composing, bold solid underline during Converting)
//! - `ITfEditSession` (`DoEditSession` applying `SetComposition` + `GUID_PROP_ATTRIBUTE`,
//!   `CommitText`, and `ClearComposition`)

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::core::{implement, Error, Interface, BSTR, GUID, HRESULT, PCWSTR, VARIANT};
use windows::Win32::Foundation::{
    BOOL, CLASS_E_CLASSNOTAVAILABLE, CloseHandle, E_FAIL, E_INVALIDARG, E_NOINTERFACE, HANDLE,
    HINSTANCE, HMODULE, INVALID_HANDLE_VALUE, LPARAM, RECT, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IClassFactory, IClassFactory_Impl, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CLASSES_ROOT,
    KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, MapVirtualKeyExW, ToUnicodeEx, MAPVK_VK_TO_VSC, VK_CAPITAL,
    VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles, GUID_PROP_ATTRIBUTE,
    GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER, GUID_TFCAT_TIP_KEYBOARD, IEnumTfDisplayAttributeInfo,
    IEnumTfDisplayAttributeInfo_Impl, INSERT_TEXT_AT_SELECTION_FLAGS, ITfCategoryMgr,
    ITfComposition, ITfCompositionSink, ITfCompositionSink_Impl, ITfContext,
    ITfContextComposition, ITfDisplayAttributeInfo, ITfDisplayAttributeInfo_Impl,
    ITfDisplayAttributeProvider, ITfDisplayAttributeProvider_Impl, ITfEditSession,
    ITfEditSession_Impl, ITfInputProcessorProfiles, ITfInsertAtSelection, ITfKeyEventSink,
    ITfKeyEventSink_Impl, ITfKeystrokeMgr, ITfTextInputProcessor, ITfTextInputProcessor_Impl,
    ITfThreadMgr, TF_ANCHOR_START, TF_ATTR_INPUT, TF_ATTR_TARGET_CONVERTED, TF_CT_NONE,
    TF_DA_COLOR, TF_DISPLAYATTRIBUTE, TF_ES_READ, TF_ES_READWRITE, TF_ES_SYNC, TF_IAS_QUERYONLY,
    TF_LS_DOT, TF_LS_SOLID, TF_SELECTION,
};

use tsuzuri_core::{
    is_external_edit_or_navigation_key, KeyEvent, Modifiers, TOUNICODE_FLAG_NO_STATE_CHANGE,
};

use crate::bridge::{
    build_tsf_key_state, translate_tsf_vk_with_resolver, TsfEditOp, TsfTipCore,
    TsfToUnicodeOutcome,
};
use crate::display_attr::{
    display_attribute_for_phase, spec_for_kind, TsfDisplayAttributeKind, TsfDisplayAttributeSpec,
    TsfUnderlineStyle, DISPLAY_ATTRIBUTE_SPECS,
};
use crate::guid::{
    format_registry_guid, CLSID_TSUZURI_TIP, GUID_TSUZURI_DISPLAY_ATTR_CONVERTED,
    GUID_TSUZURI_DISPLAY_ATTR_INPUT, GUID_TSUZURI_PROFILE, LANGID_JAPANESE,
};
use crate::popup_win::TsfCandidatePopup;

static DLL_REF_COUNT: AtomicU32 = AtomicU32::new(0);
static DLL_MODULE: AtomicIsize = AtomicIsize::new(0);

/// Named shared memory published by `tsuzuri_tsf.dll` (`[pid: u32, tid: u32, tick_lo: u32, tick_hi: u32]`)
/// so `tsuzuri-win`'s low-level hook immediately knows when Tsuzuri's TSF TIP owns the
/// foreground thread and passes keys through without double conversion.
const TSF_ACTIVE_SHM_NAME: &str = "Local\\TsuzuriTsfActiveStateV2";

struct TsfActiveShm {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

impl TsfActiveShm {
    fn open_or_create() -> Option<Self> {
        let name_w = to_wide_null(TSF_ACTIVE_SHM_NAME);
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                16,
                PCWSTR(name_w.as_ptr()),
            )
            .ok()?
        };
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, 16) };
        if view.Value.is_null() {
            let _ = unsafe { CloseHandle(handle) };
            return None;
        }
        Some(Self { handle, view })
    }

    fn slots(&self) -> (&AtomicU32, &AtomicU32, &AtomicU32, &AtomicU32) {
        unsafe {
            let ptr = self.view.Value as *const AtomicU32;
            (&*ptr, &*ptr.add(1), &*ptr.add(2), &*ptr.add(3))
        }
    }

    fn mark_active(&self) {
        let pid = unsafe { GetCurrentProcessId() };
        let tid = unsafe { GetCurrentThreadId() };
        let tick = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let (pid_slot, tid_slot, tick_lo, tick_hi) = self.slots();
        pid_slot.store(pid, Ordering::SeqCst);
        tid_slot.store(tid, Ordering::SeqCst);
        tick_lo.store(tick as u32, Ordering::SeqCst);
        tick_hi.store((tick >> 32) as u32, Ordering::SeqCst);
    }

    fn clear_if_owner(&self) {
        let pid = unsafe { GetCurrentProcessId() };
        let tid = unsafe { GetCurrentThreadId() };
        let (pid_slot, tid_slot, tick_lo, tick_hi) = self.slots();
        if pid_slot.load(Ordering::SeqCst) == pid && tid_slot.load(Ordering::SeqCst) == tid {
            tick_lo.store(0, Ordering::SeqCst);
            tick_hi.store(0, Ordering::SeqCst);
            tid_slot.store(0, Ordering::SeqCst);
            pid_slot.store(0, Ordering::SeqCst);
        }
    }
}

impl Drop for TsfActiveShm {
    fn drop(&mut self) {
        self.clear_if_owner();
        let _ = unsafe { UnmapViewOfFile(self.view) };
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_vk_down(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn is_caps_lock_on() -> bool {
    unsafe { (GetKeyState(VK_CAPITAL.0 as i32) & 0x0001) != 0 }
}

fn current_modifiers() -> Modifiers {
    Modifiers {
        shift: is_vk_down(VK_SHIFT.0),
        ctrl: is_vk_down(VK_CONTROL.0),
        alt: is_vk_down(VK_MENU.0),
    }
}

fn resolve_tsf_tounicode(vk: u16, scan_code: u32, modifiers: Modifiers) -> TsfToUnicodeOutcome {
    let hkl = unsafe { GetKeyboardLayout(0) };
    let key_state = build_tsf_key_state(modifiers, is_caps_lock_on());
    let effective_scan = if scan_code != 0 {
        scan_code
    } else {
        unsafe { MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC, hkl) }
    };
    let mut buf = [0u16; 8];
    let ret = unsafe {
        ToUnicodeEx(
            vk as u32,
            effective_scan,
            &key_state,
            &mut buf,
            TOUNICODE_FLAG_NO_STATE_CHANGE,
            hkl,
        )
    };
    TsfToUnicodeOutcome::from_raw(ret, &buf)
}

fn translate_tsf_key(wparam: WPARAM, lparam: LPARAM) -> Option<KeyEvent> {
    let vk = wparam.0 as u16;
    let scan_code = ((lparam.0 >> 16) & 0xFF) as u32;
    translate_tsf_vk_with_resolver(vk, scan_code, current_modifiers(), resolve_tsf_tounicode)
}

// ---------------------------------------------------------------------------
// ITfDisplayAttributeInfo + IEnumTfDisplayAttributeInfo
// ---------------------------------------------------------------------------

fn spec_to_tf_display_attribute(spec: &TsfDisplayAttributeSpec) -> TF_DISPLAYATTRIBUTE {
    let color_none = TF_DA_COLOR {
        r#type: TF_CT_NONE,
        Anonymous: Default::default(),
    };
    let line_style = match spec.line_style {
        TsfUnderlineStyle::Dot => TF_LS_DOT,
        TsfUnderlineStyle::Solid => TF_LS_SOLID,
    };
    let b_attr = match spec.kind {
        TsfDisplayAttributeKind::Input => TF_ATTR_INPUT,
        TsfDisplayAttributeKind::Converted => TF_ATTR_TARGET_CONVERTED,
    };
    TF_DISPLAYATTRIBUTE {
        crText: color_none,
        crBk: color_none,
        lsStyle: line_style,
        fBoldLine: BOOL(i32::from(spec.bold_line)),
        crLine: color_none,
        bAttr: b_attr,
    }
}

#[implement(ITfDisplayAttributeInfo)]
struct TsuzuriDisplayAttributeInfo {
    spec: &'static TsfDisplayAttributeSpec,
    attr: RefCell<TF_DISPLAYATTRIBUTE>,
}

impl TsuzuriDisplayAttributeInfo {
    fn new(spec: &'static TsfDisplayAttributeSpec) -> Self {
        DLL_REF_COUNT.fetch_add(1, Ordering::SeqCst);
        Self {
            spec,
            attr: RefCell::new(spec_to_tf_display_attribute(spec)),
        }
    }
}

impl Drop for TsuzuriDisplayAttributeInfo {
    fn drop(&mut self) {
        DLL_REF_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ITfDisplayAttributeInfo_Impl for TsuzuriDisplayAttributeInfo_Impl {
    fn GetGUID(&self) -> windows::core::Result<GUID> {
        Ok(self.spec.guid.into())
    }

    fn GetDescription(&self) -> windows::core::Result<BSTR> {
        Ok(BSTR::from(self.spec.description))
    }

    fn GetAttributeInfo(&self, pda: *mut TF_DISPLAYATTRIBUTE) -> windows::core::Result<()> {
        if pda.is_null() {
            return Err(Error::from(E_INVALIDARG));
        }
        unsafe {
            *pda = *self.attr.borrow();
        }
        Ok(())
    }

    fn SetAttributeInfo(&self, pda: *const TF_DISPLAYATTRIBUTE) -> windows::core::Result<()> {
        if pda.is_null() {
            return Err(Error::from(E_INVALIDARG));
        }
        unsafe {
            *self.attr.borrow_mut() = *pda;
        }
        Ok(())
    }

    fn Reset(&self) -> windows::core::Result<()> {
        *self.attr.borrow_mut() = spec_to_tf_display_attribute(self.spec);
        Ok(())
    }
}

#[implement(IEnumTfDisplayAttributeInfo)]
struct TsuzuriEnumDisplayAttributeInfo {
    index: Cell<usize>,
}

impl TsuzuriEnumDisplayAttributeInfo {
    fn new(index: usize) -> Self {
        DLL_REF_COUNT.fetch_add(1, Ordering::SeqCst);
        Self {
            index: Cell::new(index.min(DISPLAY_ATTRIBUTE_SPECS.len())),
        }
    }
}

impl Drop for TsuzuriEnumDisplayAttributeInfo {
    fn drop(&mut self) {
        DLL_REF_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

impl IEnumTfDisplayAttributeInfo_Impl for TsuzuriEnumDisplayAttributeInfo_Impl {
    fn Clone(&self) -> windows::core::Result<IEnumTfDisplayAttributeInfo> {
        Ok(TsuzuriEnumDisplayAttributeInfo::new(self.index.get()).into())
    }

    fn Next(
        &self,
        ulcount: u32,
        rginfo: *mut Option<ITfDisplayAttributeInfo>,
        pcfetched: *mut u32,
    ) -> windows::core::Result<()> {
        if rginfo.is_null() || (ulcount > 1 && pcfetched.is_null()) {
            return Err(Error::from(E_INVALIDARG));
        }

        let mut fetched: u32 = 0;
        let mut idx = self.index.get();
        while fetched < ulcount && idx < DISPLAY_ATTRIBUTE_SPECS.len() {
            let info: ITfDisplayAttributeInfo =
                TsuzuriDisplayAttributeInfo::new(&DISPLAY_ATTRIBUTE_SPECS[idx]).into();
            unsafe {
                std::ptr::write(rginfo.add(fetched as usize), Some(info));
            }
            fetched += 1;
            idx += 1;
        }
        self.index.set(idx);

        if !pcfetched.is_null() {
            unsafe {
                *pcfetched = fetched;
            }
        }
        if fetched == ulcount {
            Ok(())
        } else {
            Err(Error::from(S_FALSE))
        }
    }

    fn Reset(&self) -> windows::core::Result<()> {
        self.index.set(0);
        Ok(())
    }

    fn Skip(&self, ulcount: u32) -> windows::core::Result<()> {
        let cur = self.index.get();
        let remaining = DISPLAY_ATTRIBUTE_SPECS.len().saturating_sub(cur);
        let step = (ulcount as usize).min(remaining);
        self.index.set(cur + step);
        if step == ulcount as usize {
            Ok(())
        } else {
            Err(Error::from(S_FALSE))
        }
    }
}

// ---------------------------------------------------------------------------
// Read-only ITfEditSession reading live left context from the active ITfContext
// (only invoked when `[engine] use_left_context = true`; never accumulated internally).
// ---------------------------------------------------------------------------

#[implement(ITfEditSession)]
struct TsuzuriReadLeftContextSession {
    context: ITfContext,
    composition_slot: std::rc::Rc<RefCell<Option<ITfComposition>>>,
    result_out: std::rc::Rc<RefCell<Option<String>>>,
}

impl ITfEditSession_Impl for TsuzuriReadLeftContextSession_Impl {
    fn DoEditSession(&self, ec: u32) -> windows::core::Result<()> {
        const MAX_PRECEDING_UTF16: usize = 64;

        // Locate the anchor right before the current composition (or selection).
        let anchor_range = if let Some(ref comp) = *self.composition_slot.borrow() {
            unsafe { comp.GetRange().ok() }
        } else {
            let mut sel = [TF_SELECTION::default(); 1];
            let mut fetched: u32 = 0;
            if unsafe { self.context.GetSelection(ec, 0, &mut sel, &mut fetched) }.is_ok()
                && fetched > 0
            {
                unsafe { std::mem::ManuallyDrop::take(&mut sel[0].range) }
            } else {
                None
            }
        };

        let Some(range) = anchor_range else {
            return Ok(());
        };
        let Ok(cloned) = (unsafe { range.Clone() }) else {
            return Ok(());
        };
        if unsafe { cloned.Collapse(ec, TF_ANCHOR_START) }.is_err() {
            return Ok(());
        }

        let mut shifted: i32 = 0;
        if unsafe {
            cloned.ShiftStart(
                ec,
                -(MAX_PRECEDING_UTF16 as i32),
                &mut shifted,
                std::ptr::null(),
            )
        }
        .is_err()
        {
            return Ok(());
        }
        if shifted >= 0 {
            return Ok(());
        }

        let mut buf = [0u16; MAX_PRECEDING_UTF16];
        let mut text_len: u32 = 0;
        if unsafe { cloned.GetText(ec, 0, &mut buf, &mut text_len) }.is_ok() && text_len > 0 {
            let len = (text_len as usize).min(buf.len());
            let preceding = String::from_utf16_lossy(&buf[..len]);
            if let Ok(mut out) = self.result_out.try_borrow_mut() {
                *out = Some(preceding);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// ITfEditSession applying TsfEditOps + GUID_PROP_ATTRIBUTE to an ITfContext
// ---------------------------------------------------------------------------

#[implement(ITfEditSession)]
struct TsuzuriEditSession {
    context: ITfContext,
    composition_slot: std::rc::Rc<RefCell<Option<ITfComposition>>>,
    composition_sink: ITfCompositionSink,
    ops: Vec<TsfEditOp>,
    display_attr_atom: Option<u32>,
    caret_rect_out: std::rc::Rc<RefCell<Option<RECT>>>,
}

impl TsuzuriEditSession {
    fn apply_display_attribute(
        &self,
        ec: u32,
        range: &windows::Win32::UI::TextServices::ITfRange,
    ) {
        let Some(atom) = self.display_attr_atom else {
            return;
        };
        if let Ok(prop) = unsafe { self.context.GetProperty(&GUID_PROP_ATTRIBUTE) } {
            let var = VARIANT::from(atom as i32);
            let _ = unsafe { prop.SetValue(ec, range, &var) };
        }
    }

    fn clear_display_attribute(
        &self,
        ec: u32,
        range: &windows::Win32::UI::TextServices::ITfRange,
    ) {
        if let Ok(prop) = unsafe { self.context.GetProperty(&GUID_PROP_ATTRIBUTE) } {
            let _ = unsafe { prop.Clear(ec, range) };
        }
    }
}

impl ITfEditSession_Impl for TsuzuriEditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> windows::core::Result<()> {
        for op in &self.ops {
            match op {
                TsfEditOp::SetComposition(text) => {
                    let wide: Vec<u16> = text.encode_utf16().collect();
                    let mut comp_guard = self.composition_slot.borrow_mut();
                    if comp_guard.is_none() {
                        let insert: ITfInsertAtSelection = self.context.cast()?;
                        let range = unsafe {
                            insert.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[])?
                        };
                        let ctx_comp: ITfContextComposition = self.context.cast()?;
                        let comp = unsafe {
                            ctx_comp.StartComposition(ec, &range, &self.composition_sink)?
                        };
                        *comp_guard = Some(comp);
                    }
                    if let Some(ref comp) = *comp_guard {
                        let range = unsafe { comp.GetRange()? };
                        unsafe {
                            range.SetText(ec, 0, &wide)?;
                        }
                        self.apply_display_attribute(ec, &range);

                        // Capture exact screen-space caret rect from TSF view for candidate popup placement.
                        if let Ok(view) = unsafe { self.context.GetActiveView() } {
                            let mut rc = RECT::default();
                            let mut clipped = BOOL(0);
                            if unsafe { view.GetTextExt(ec, &range, &mut rc, &mut clipped) }.is_ok()
                            {
                                if let Ok(mut slot) = self.caret_rect_out.try_borrow_mut() {
                                    *slot = Some(rc);
                                }
                            }
                        }
                    }
                }
                TsfEditOp::CommitText(text) => {
                    let wide: Vec<u16> = text.encode_utf16().collect();
                    let mut comp_guard = self.composition_slot.borrow_mut();
                    if let Some(comp) = comp_guard.take() {
                        let range = unsafe { comp.GetRange()? };
                        self.clear_display_attribute(ec, &range);
                        unsafe {
                            range.SetText(ec, 0, &wide)?;
                            range.Collapse(ec, windows::Win32::UI::TextServices::TF_ANCHOR_END)?;
                            comp.EndComposition(ec)?;
                        }
                    } else if !wide.is_empty() {
                        let insert: ITfInsertAtSelection = self.context.cast()?;
                        let _ = unsafe {
                            insert.InsertTextAtSelection(
                                ec,
                                INSERT_TEXT_AT_SELECTION_FLAGS(0),
                                &wide,
                            )?
                        };
                    }
                }
                TsfEditOp::ClearComposition => {
                    let mut comp_guard = self.composition_slot.borrow_mut();
                    if let Some(comp) = comp_guard.take() {
                        let range = unsafe { comp.GetRange()? };
                        self.clear_display_attribute(ec, &range);
                        unsafe {
                            let _ = range.SetText(ec, 0, &[]);
                            let _ = comp.EndComposition(ec);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// TsuzuriTextService:
//   ITfTextInputProcessor + ITfKeyEventSink + ITfCompositionSink + ITfDisplayAttributeProvider
// ---------------------------------------------------------------------------

struct ActiveTipState {
    thread_mgr: ITfThreadMgr,
    client_id: u32,
    core: TsfTipCore,
    composition: std::rc::Rc<RefCell<Option<ITfComposition>>>,
    active_context: Option<ITfContext>,
    active_context_ptr: usize,
    popup: Option<TsfCandidatePopup>,
    attr_atom_input: Option<u32>,
    attr_atom_converted: Option<u32>,
    active_shm: Option<TsfActiveShm>,
}

impl ActiveTipState {
    fn display_attr_atom_for_kind(&self, kind: Option<TsfDisplayAttributeKind>) -> Option<u32> {
        match kind {
            Some(TsfDisplayAttributeKind::Input) => self.attr_atom_input,
            Some(TsfDisplayAttributeKind::Converted) => self.attr_atom_converted,
            None => None,
        }
    }
}

impl TsuzuriTextService_Impl {
    /// Synchronously (with async fallback) clears any active `ITfComposition` on `context`.
    /// Callers MUST NOT hold `self.state` borrowed while calling this, because
    /// `EndComposition` may invoke `OnCompositionTerminated` synchronously.
    fn clear_composition_on_context(
        &self,
        context: &ITfContext,
        client_id: u32,
        comp_slot: std::rc::Rc<RefCell<Option<ITfComposition>>>,
    ) {
        if comp_slot.borrow().is_none() {
            return;
        }
        let Ok(comp_sink) = (unsafe { self.cast::<ITfCompositionSink>() }) else {
            return;
        };
        let edit_session: ITfEditSession = TsuzuriEditSession {
            context: context.clone(),
            composition_slot: std::rc::Rc::clone(&comp_slot),
            composition_sink: comp_sink,
            ops: vec![TsfEditOp::ClearComposition],
            display_attr_atom: None,
            caret_rect_out: std::rc::Rc::new(RefCell::new(None)),
        }
        .into();
        let sync_res = unsafe {
            context.RequestEditSession(client_id, &edit_session, TF_ES_SYNC | TF_ES_READWRITE)
        };
        if sync_res.is_err() {
            let _ = unsafe {
                context.RequestEditSession(client_id, &edit_session, TF_ES_READWRITE)
            };
        }
    }

    /// Detects switching between two `ITfContext`s on the same thread (e.g. moving from
    /// one text field to another inside the same window/browser tab) and clears the old
    /// field's uncommitted composition.
    ///
    /// Uses COM `IUnknown` identity (`QueryInterface(IID_IUnknown)`) rather than raw
    /// `ITfContext*` pointers so COM wrappers/tear-offs in Chromium/Edge never falsely
    /// trigger context-change resets during continuous typing in the same field.
    fn handle_context_switch_if_needed(&self, new_context: &ITfContext) {
        let new_ptr = new_context
            .cast::<windows::core::IUnknown>()
            .map(|u| u.as_raw() as usize)
            .unwrap_or_else(|_| new_context.as_raw() as usize);
        let pending_clear = {
            let Ok(mut guard) = self.state.try_borrow_mut() else {
                return;
            };
            let Some(active) = guard.as_mut() else {
                return;
            };
            if let Some(ref shm) = active.active_shm {
                shm.mark_active();
            }
            if active.active_context_ptr == 0 {
                active.active_context = Some(new_context.clone());
                active.active_context_ptr = new_ptr;
                None
            } else if active.active_context_ptr != new_ptr {
                let old_ctx = active.active_context.take();
                active.active_context = Some(new_context.clone());
                active.active_context_ptr = new_ptr;
                active.core.on_context_changed();
                if let Some(ref popup) = active.popup {
                    popup.hide();
                }
                old_ctx.map(|ctx| (ctx, active.client_id, std::rc::Rc::clone(&active.composition)))
            } else {
                None
            }
        };

        if let Some((old_ctx, client_id, comp_slot)) = pending_clear {
            self.clear_composition_on_context(&old_ctx, client_id, comp_slot);
        }
    }
}

#[implement(
    ITfTextInputProcessor,
    ITfKeyEventSink,
    ITfCompositionSink,
    ITfDisplayAttributeProvider
)]
struct TsuzuriTextService {
    state: RefCell<Option<ActiveTipState>>,
}

impl TsuzuriTextService {
    fn new() -> Self {
        DLL_REF_COUNT.fetch_add(1, Ordering::SeqCst);
        Self {
            state: RefCell::new(None),
        }
    }
}

impl Drop for TsuzuriTextService {
    fn drop(&mut self) {
        DLL_REF_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

fn register_display_attribute_atoms() -> (Option<u32>, Option<u32>) {
    let cat_mgr: windows::core::Result<ITfCategoryMgr> =
        unsafe { CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER) };
    let Ok(cat_mgr) = cat_mgr else {
        return (None, None);
    };
    let input_guid: GUID = GUID_TSUZURI_DISPLAY_ATTR_INPUT.into();
    let converted_guid: GUID = GUID_TSUZURI_DISPLAY_ATTR_CONVERTED.into();
    let input_atom = unsafe { cat_mgr.RegisterGUID(&input_guid) }.ok();
    let converted_atom = unsafe { cat_mgr.RegisterGUID(&converted_guid) }.ok();
    (input_atom, converted_atom)
}

impl ITfTextInputProcessor_Impl for TsuzuriTextService_Impl {
    fn Activate(&self, ptim: Option<&ITfThreadMgr>, tid: u32) -> windows::core::Result<()> {
        let thread_mgr = ptim.ok_or_else(|| Error::from(E_INVALIDARG))?.clone();
        let keystroke_mgr: ITfKeystrokeMgr = thread_mgr.cast()?;
        let sink: ITfKeyEventSink = unsafe { self.cast()? };
        unsafe {
            keystroke_mgr.AdviseKeyEventSink(tid, &sink, true)?;
        }

        let popup = TsfCandidatePopup::create(DLL_MODULE.load(Ordering::SeqCst));
        let (attr_atom_input, attr_atom_converted) = register_display_attribute_atoms();
        let active_shm = TsfActiveShm::open_or_create();
        if let Some(ref shm) = active_shm {
            shm.mark_active();
        }

        *self.state.borrow_mut() = Some(ActiveTipState {
            thread_mgr,
            client_id: tid,
            core: TsfTipCore::from_default_config(),
            composition: std::rc::Rc::new(RefCell::new(None)),
            active_context: None,
            active_context_ptr: 0,
            popup,
            attr_atom_input,
            attr_atom_converted,
            active_shm,
        });
        Ok(())
    }

    fn Deactivate(&self) -> windows::core::Result<()> {
        if let Some(mut active) = self.state.borrow_mut().take() {
            if let Some(old_ctx) = active.active_context.take() {
                self.clear_composition_on_context(
                    &old_ctx,
                    active.client_id,
                    std::rc::Rc::clone(&active.composition),
                );
            }
            if let Some(ref popup) = active.popup {
                popup.hide();
            }
            if let Some(ref shm) = active.active_shm {
                shm.clear_if_owner();
            }
            if let Ok(keystroke_mgr) = active.thread_mgr.cast::<ITfKeystrokeMgr>() {
                unsafe {
                    let _ = keystroke_mgr.UnadviseKeyEventSink(active.client_id);
                }
            }
        }
        Ok(())
    }
}

impl ITfDisplayAttributeProvider_Impl for TsuzuriTextService_Impl {
    fn EnumDisplayAttributeInfo(&self) -> windows::core::Result<IEnumTfDisplayAttributeInfo> {
        Ok(TsuzuriEnumDisplayAttributeInfo::new(0).into())
    }

    fn GetDisplayAttributeInfo(
        &self,
        guid: *const GUID,
    ) -> windows::core::Result<ITfDisplayAttributeInfo> {
        if guid.is_null() {
            return Err(Error::from(E_INVALIDARG));
        }
        let target = unsafe { *guid };
        let input_guid: GUID = GUID_TSUZURI_DISPLAY_ATTR_INPUT.into();
        let converted_guid: GUID = GUID_TSUZURI_DISPLAY_ATTR_CONVERTED.into();

        if target == input_guid {
            Ok(TsuzuriDisplayAttributeInfo::new(spec_for_kind(TsfDisplayAttributeKind::Input)).into())
        } else if target == converted_guid {
            Ok(
                TsuzuriDisplayAttributeInfo::new(spec_for_kind(TsfDisplayAttributeKind::Converted))
                    .into(),
            )
        } else {
            Err(Error::from(E_INVALIDARG))
        }
    }
}

impl ITfKeyEventSink_Impl for TsuzuriTextService_Impl {
    fn OnSetFocus(&self, fforeground: BOOL) -> windows::core::Result<()> {
        if fforeground.as_bool() {
            if let Ok(guard) = self.state.try_borrow() {
                if let Some(active) = guard.as_ref() {
                    if let Some(ref shm) = active.active_shm {
                        shm.mark_active();
                    }
                }
            }
            return Ok(());
        }

        // Focus left this window/thread: hide popup, discard uncommitted composition,
        // clear left_context, and clear active shared-memory state.
        let pending_clear = {
            if let Ok(mut guard) = self.state.try_borrow_mut() {
                if let Some(active) = guard.as_mut() {
                    if let Some(ref popup) = active.popup {
                        popup.hide();
                    }
                    if let Some(ref shm) = active.active_shm {
                        shm.clear_if_owner();
                    }
                    active.core.on_focus_lost();
                    let old_ctx = active.active_context.take();
                    active.active_context_ptr = 0;
                    old_ctx.map(|ctx| (ctx, active.client_id, std::rc::Rc::clone(&active.composition)))
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some((old_ctx, client_id, comp_slot)) = pending_clear {
            self.clear_composition_on_context(&old_ctx, client_id, comp_slot);
        }
        Ok(())
    }

    fn OnTestKeyDown(
        &self,
        pic: Option<&ITfContext>,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        if let Some(context) = pic {
            self.handle_context_switch_if_needed(context);
        }

        // External edit / navigation / Ctrl+A,C,V,X shortcuts MUST clear any active
        // composition + left_context BEFORE passing through to the host application.
        let vk = wparam.0 as u16;
        let mods = current_modifiers();
        if is_external_edit_or_navigation_key(vk, mods) {
            let pending_clear = {
                if let Ok(mut guard) = self.state.try_borrow_mut() {
                    if let Some(active) = guard.as_mut() {
                        if let Some(ref popup) = active.popup {
                            popup.hide();
                        }
                        active.core.on_focus_lost();
                        let ctx = pic
                            .cloned()
                            .or_else(|| active.active_context.clone());
                        ctx.map(|c| (c, active.client_id, std::rc::Rc::clone(&active.composition)))
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some((ctx, client_id, comp_slot)) = pending_clear {
                self.clear_composition_on_context(&ctx, client_id, comp_slot);
            }
            return Ok(BOOL(0));
        }

        let guard = self.state.borrow();
        let Some(active) = guard.as_ref() else {
            return Ok(BOOL(0));
        };
        let Some(event) = translate_tsf_key(wparam, lparam) else {
            return Ok(BOOL(0));
        };
        Ok(BOOL(i32::from(active.core.will_eat_key(event))))
    }

    fn OnTestKeyUp(
        &self,
        _pic: Option<&ITfContext>,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        Ok(BOOL(0))
    }

    fn OnKeyDown(
        &self,
        pic: Option<&ITfContext>,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        let Some(context) = pic else {
            return Ok(BOOL(0));
        };
        self.handle_context_switch_if_needed(context);

        let Some(event) = translate_tsf_key(wparam, lparam) else {
            return Ok(BOOL(0));
        };

        // If `[engine] use_left_context = true` AND this key triggers conversion, read
        // the live preceding text directly from `ITfContext` (zero internal caching).
        let live_left_ctx: Option<String> = {
            let read_plan = {
                let guard = self.state.borrow();
                guard.as_ref().and_then(|active| {
                    if active.core.needs_live_left_context(event) {
                        Some((active.client_id, std::rc::Rc::clone(&active.composition)))
                    } else {
                        None
                    }
                })
            };
            if let Some((client_id, comp_slot)) = read_plan {
                let result_out = std::rc::Rc::new(RefCell::new(None));
                let read_session: ITfEditSession = TsuzuriReadLeftContextSession {
                    context: context.clone(),
                    composition_slot: comp_slot,
                    result_out: std::rc::Rc::clone(&result_out),
                }
                .into();
                let _ = unsafe {
                    context.RequestEditSession(client_id, &read_session, TF_ES_SYNC | TF_ES_READ)
                };
                let taken = result_out.borrow_mut().take();
                taken
            } else {
                None
            }
        };

        let (eaten, ops, view_snapshot, display_attr_atom, client_id, comp_slot) = {
            let mut guard = self.state.borrow_mut();
            let Some(active) = guard.as_mut() else {
                return Ok(BOOL(0));
            };
            match active
                .core
                .process_key_with_live_context(event, live_left_ctx.as_deref())
            {
                Ok((eaten, ops)) => {
                    let view = active.core.session().view();
                    let attr_atom = active
                        .display_attr_atom_for_kind(display_attribute_for_phase(view.phase));
                    (
                        eaten,
                        ops,
                        view,
                        attr_atom,
                        active.client_id,
                        std::rc::Rc::clone(&active.composition),
                    )
                }
                Err(_) => return Ok(BOOL(0)),
            }
        };

        let caret_rect_out = std::rc::Rc::new(RefCell::new(None));
        if !ops.is_empty() {
            let comp_sink: ITfCompositionSink = unsafe { self.cast()? };
            let edit_session: ITfEditSession = TsuzuriEditSession {
                context: context.clone(),
                composition_slot: comp_slot,
                composition_sink: comp_sink,
                ops,
                display_attr_atom,
                caret_rect_out: std::rc::Rc::clone(&caret_rect_out),
            }
            .into();
            let sync_res = unsafe {
                context.RequestEditSession(
                    client_id,
                    &edit_session,
                    TF_ES_SYNC | TF_ES_READWRITE,
                )
            };
            if sync_res.is_err() {
                let _ = unsafe {
                    context.RequestEditSession(client_id, &edit_session, TF_ES_READWRITE)?
                };
            }
        }

        // Update or hide the non-activating TSF candidate popup window.
        let tsf_anchor = *caret_rect_out.borrow();
        if let Ok(mut guard) = self.state.try_borrow_mut() {
            if let Some(active) = guard.as_mut() {
                if active.popup.is_none() {
                    active.popup = TsfCandidatePopup::create(DLL_MODULE.load(Ordering::SeqCst));
                }
                if let Some(ref popup) = active.popup {
                    popup.update(&view_snapshot, tsf_anchor);
                }
            }
        }

        Ok(BOOL(i32::from(eaten)))
    }

    fn OnKeyUp(
        &self,
        _pic: Option<&ITfContext>,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        Ok(BOOL(0))
    }

    fn OnPreservedKey(
        &self,
        _pic: Option<&ITfContext>,
        _rguid: *const GUID,
    ) -> windows::core::Result<BOOL> {
        Ok(BOOL(0))
    }
}

impl ITfCompositionSink_Impl for TsuzuriTextService_Impl {
    fn OnCompositionTerminated(
        &self,
        _ecwrite: u32,
        _pcomposition: Option<&ITfComposition>,
    ) -> windows::core::Result<()> {
        if let Ok(mut guard) = self.state.try_borrow_mut() {
            if let Some(active) = guard.as_mut() {
                *active.composition.borrow_mut() = None;
                active.core.on_focus_lost();
                if let Some(ref popup) = active.popup {
                    popup.hide();
                }
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// IClassFactory + COM DLL exports
// ---------------------------------------------------------------------------

#[implement(IClassFactory)]
struct TsuzuriClassFactory;

impl IClassFactory_Impl for TsuzuriClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Option<&windows::core::IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        if punkouter.is_some() {
            return Err(Error::from(E_NOINTERFACE));
        }
        if riid.is_null() || ppvobject.is_null() {
            return Err(Error::from(E_INVALIDARG));
        }
        let service: ITfTextInputProcessor = TsuzuriTextService::new().into();
        unsafe { service.query(riid, ppvobject).ok() }
    }

    fn LockServer(&self, flock: BOOL) -> windows::core::Result<()> {
        if flock.as_bool() {
            DLL_REF_COUNT.fetch_add(1, Ordering::SeqCst);
        } else {
            DLL_REF_COUNT.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst: HINSTANCE,
    reason: u32,
    _reserved: *mut c_void,
) -> BOOL {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        DLL_MODULE.store(hinst.0 as isize, Ordering::SeqCst);
    }
    BOOL(1)
}

#[no_mangle]
pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
    if DLL_REF_COUNT.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if rclsid.is_null() || riid.is_null() || ppv.is_null() {
        return E_INVALIDARG;
    }
    *ppv = std::ptr::null_mut();

    let expected: GUID = CLSID_TSUZURI_TIP.into();
    if *rclsid != expected {
        return CLASS_E_CLASSNOTAVAILABLE;
    }

    let factory: IClassFactory = TsuzuriClassFactory.into();
    factory.query(riid, ppv)
}

fn current_dll_path() -> Result<String, HRESULT> {
    let raw = DLL_MODULE.load(Ordering::SeqCst);
    if raw == 0 {
        return Err(E_FAIL);
    }
    let hmod = HMODULE(raw as *mut c_void);
    let mut buf = [0u16; 512];
    let len = unsafe { GetModuleFileNameW(hmod, &mut buf) } as usize;
    if len == 0 || len >= buf.len() {
        return Err(E_FAIL);
    }
    Ok(String::from_utf16_lossy(&buf[..len]))
}

unsafe fn reg_set_sz(subkey: &str, name: Option<&str>, value: &str) -> Result<(), HRESULT> {
    let subkey_w = to_wide_null(subkey);
    let mut hkey = HKEY::default();
    let status = RegCreateKeyExW(
        HKEY_CLASSES_ROOT,
        PCWSTR(subkey_w.as_ptr()),
        0,
        PCWSTR::null(),
        REG_OPTION_NON_VOLATILE,
        KEY_WRITE,
        None,
        &mut hkey,
        None,
    );
    if status.is_err() {
        return Err(E_FAIL);
    }

    let name_w = name.map(to_wide_null);
    let name_ptr = name_w
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());
    let val_w = to_wide_null(value);
    let bytes = std::slice::from_raw_parts(val_w.as_ptr() as *const u8, val_w.len() * 2);
    let set_res = RegSetValueExW(hkey, name_ptr, 0, REG_SZ, Some(bytes));
    let _ = RegCloseKey(hkey);
    if set_res.is_err() {
        return Err(E_FAIL);
    }
    Ok(())
}

#[no_mangle]
pub unsafe extern "system" fn DllRegisterServer() -> HRESULT {
    let dll_path = match current_dll_path() {
        Ok(p) => p,
        Err(hr) => return hr,
    };
    let clsid_str = format_registry_guid(&CLSID_TSUZURI_TIP);
    let clsid_key = format!("CLSID\\{clsid_str}");
    let inproc_key = format!("{clsid_key}\\InprocServer32");

    if let Err(hr) = reg_set_sz(&clsid_key, None, "Tsuzuri Japanese Input") {
        return hr;
    }
    if let Err(hr) = reg_set_sz(&inproc_key, None, &dll_path) {
        return hr;
    }
    if let Err(hr) = reg_set_sz(&inproc_key, Some("ThreadingModel"), "Apartment") {
        return hr;
    }

    let clsid: GUID = CLSID_TSUZURI_TIP.into();
    let profile: GUID = GUID_TSUZURI_PROFILE.into();

    let profiles: ITfInputProcessorProfiles =
        match CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) {
            Ok(p) => p,
            Err(e) => return e.code(),
        };
    if let Err(e) = profiles.Register(&clsid) {
        return e.code();
    }
    let desc: Vec<u16> = "Tsuzuri".encode_utf16().collect();
    let icon_path: Vec<u16> = dll_path.encode_utf16().collect();
    if let Err(e) = profiles.AddLanguageProfile(
        &clsid,
        LANGID_JAPANESE,
        &profile,
        &desc,
        &icon_path,
        0,
    ) {
        return e.code();
    }

    let cat_mgr: ITfCategoryMgr =
        match CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER) {
            Ok(c) => c,
            Err(e) => return e.code(),
        };
    if let Err(e) = cat_mgr.RegisterCategory(&clsid, &GUID_TFCAT_TIP_KEYBOARD, &clsid) {
        return e.code();
    }
    if let Err(e) =
        cat_mgr.RegisterCategory(&clsid, &GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER, &clsid)
    {
        return e.code();
    }

    S_OK
}

#[no_mangle]
pub unsafe extern "system" fn DllUnregisterServer() -> HRESULT {
    let clsid: GUID = CLSID_TSUZURI_TIP.into();

    if let Ok(cat_mgr) =
        CoCreateInstance::<_, ITfCategoryMgr>(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)
    {
        let _ = cat_mgr.UnregisterCategory(&clsid, &GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER, &clsid);
        let _ = cat_mgr.UnregisterCategory(&clsid, &GUID_TFCAT_TIP_KEYBOARD, &clsid);
    }
    if let Ok(profiles) = CoCreateInstance::<_, ITfInputProcessorProfiles>(
        &CLSID_TF_InputProcessorProfiles,
        None,
        CLSCTX_INPROC_SERVER,
    ) {
        let _ = profiles.Unregister(&clsid);
    }

    let clsid_str = format_registry_guid(&CLSID_TSUZURI_TIP);
    let clsid_key = to_wide_null(&format!("CLSID\\{clsid_str}"));
    let _ = RegDeleteTreeW(HKEY_CLASSES_ROOT, PCWSTR(clsid_key.as_ptr()));
    S_OK
}
