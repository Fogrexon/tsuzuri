//! Windows TSF Text Input Processor (TIP) COM in-proc DLL (`#[cfg(windows)]`).
//!
//! Exports standard COM in-proc DLL entry points:
//! - `DllMain`
//! - `DllGetClassObject` (`IClassFactory` for `CLSID_TSUZURI_TIP`)
//! - `DllCanUnloadNow`
//! - `DllRegisterServer` / `DllUnregisterServer`
//!
//! Implements the minimal Phase 2 vertical slice:
//! - `ITfTextInputProcessor` (`Activate`, `Deactivate`)
//! - `ITfKeyEventSink` (`OnTestKeyDown`, `OnKeyDown`, ...)
//! - `ITfCompositionSink` (`OnCompositionTerminated`)
//! - `ITfEditSession` (`DoEditSession` applying `SetComposition` / `CommitText` / `ClearComposition`)

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::core::{implement, Error, Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, CLASS_E_CLASSNOTAVAILABLE, E_FAIL, E_INVALIDARG, E_NOINTERFACE, HINSTANCE, HMODULE,
    LPARAM, RECT, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IClassFactory, IClassFactory_Impl, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CLASSES_ROOT,
    KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles, GUID_TFCAT_TIP_KEYBOARD,
    INSERT_TEXT_AT_SELECTION_FLAGS, ITfCategoryMgr, ITfComposition, ITfCompositionSink,
    ITfCompositionSink_Impl, ITfContext, ITfContextComposition, ITfEditSession,
    ITfEditSession_Impl, ITfInputProcessorProfiles, ITfInsertAtSelection, ITfKeyEventSink,
    ITfKeyEventSink_Impl, ITfKeystrokeMgr, ITfTextInputProcessor, ITfTextInputProcessor_Impl,
    ITfThreadMgr, TF_ES_READWRITE, TF_ES_SYNC, TF_IAS_QUERYONLY,
};

use tsuzuri_core::Modifiers;

use crate::bridge::{translate_tsf_vk, TsfEditOp, TsfTipCore};
use crate::guid::{
    format_registry_guid, CLSID_TSUZURI_TIP, GUID_TSUZURI_PROFILE, LANGID_JAPANESE,
};
use crate::popup_win::TsfCandidatePopup;

static DLL_REF_COUNT: AtomicU32 = AtomicU32::new(0);
static DLL_MODULE: AtomicIsize = AtomicIsize::new(0);

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_vk_down(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn current_modifiers() -> Modifiers {
    Modifiers {
        shift: is_vk_down(VK_SHIFT.0),
        ctrl: is_vk_down(VK_CONTROL.0),
        alt: is_vk_down(VK_MENU.0),
    }
}

// ---------------------------------------------------------------------------
// ITfEditSession applying TsfEditOps to an ITfContext
// ---------------------------------------------------------------------------

#[implement(ITfEditSession)]
struct TsuzuriEditSession {
    context: ITfContext,
    composition_slot: std::rc::Rc<RefCell<Option<ITfComposition>>>,
    composition_sink: ITfCompositionSink,
    ops: Vec<TsfEditOp>,
    caret_rect_out: std::rc::Rc<RefCell<Option<RECT>>>,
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
// TsuzuriTextService: ITfTextInputProcessor + ITfKeyEventSink + ITfCompositionSink
// ---------------------------------------------------------------------------

struct ActiveTipState {
    thread_mgr: ITfThreadMgr,
    client_id: u32,
    core: TsfTipCore,
    composition: std::rc::Rc<RefCell<Option<ITfComposition>>>,
    popup: Option<TsfCandidatePopup>,
}

#[implement(ITfTextInputProcessor, ITfKeyEventSink, ITfCompositionSink)]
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

impl ITfTextInputProcessor_Impl for TsuzuriTextService_Impl {
    fn Activate(&self, ptim: Option<&ITfThreadMgr>, tid: u32) -> windows::core::Result<()> {
        let thread_mgr = ptim.ok_or_else(|| Error::from(E_INVALIDARG))?.clone();
        let keystroke_mgr: ITfKeystrokeMgr = thread_mgr.cast()?;
        let sink: ITfKeyEventSink = unsafe { self.cast()? };
        unsafe {
            keystroke_mgr.AdviseKeyEventSink(tid, &sink, true)?;
        }

        let popup = TsfCandidatePopup::create(DLL_MODULE.load(Ordering::SeqCst));

        *self.state.borrow_mut() = Some(ActiveTipState {
            thread_mgr,
            client_id: tid,
            core: TsfTipCore::from_default_config(),
            composition: std::rc::Rc::new(RefCell::new(None)),
            popup,
        });
        Ok(())
    }

    fn Deactivate(&self) -> windows::core::Result<()> {
        if let Some(active) = self.state.borrow_mut().take() {
            if let Some(ref popup) = active.popup {
                popup.hide();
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

impl ITfKeyEventSink_Impl for TsuzuriTextService_Impl {
    fn OnSetFocus(&self, fforeground: BOOL) -> windows::core::Result<()> {
        if !fforeground.as_bool() {
            if let Ok(guard) = self.state.try_borrow() {
                if let Some(active) = guard.as_ref() {
                    if let Some(ref popup) = active.popup {
                        popup.hide();
                    }
                }
            }
        }
        Ok(())
    }

    fn OnTestKeyDown(
        &self,
        _pic: Option<&ITfContext>,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        let guard = self.state.borrow();
        let Some(active) = guard.as_ref() else {
            return Ok(BOOL(0));
        };
        let Some(event) = translate_tsf_vk(wparam.0 as u16, current_modifiers()) else {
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
        _lparam: LPARAM,
    ) -> windows::core::Result<BOOL> {
        let Some(context) = pic else {
            return Ok(BOOL(0));
        };
        let Some(event) = translate_tsf_vk(wparam.0 as u16, current_modifiers()) else {
            return Ok(BOOL(0));
        };

        let (eaten, ops, view_snapshot, client_id, comp_slot) = {
            let mut guard = self.state.borrow_mut();
            let Some(active) = guard.as_mut() else {
                return Ok(BOOL(0));
            };
            match active.core.process_key(event) {
                Ok((eaten, ops)) => (
                    eaten,
                    ops,
                    active.core.session().view(),
                    active.client_id,
                    std::rc::Rc::clone(&active.composition),
                ),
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
                caret_rect_out: std::rc::Rc::clone(&caret_rect_out),
            }
            .into();
            let _ = unsafe {
                context.RequestEditSession(
                    client_id,
                    &edit_session,
                    TF_ES_SYNC | TF_ES_READWRITE,
                )?
            };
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
                active.core.on_composition_terminated();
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

    S_OK
}

#[no_mangle]
pub unsafe extern "system" fn DllUnregisterServer() -> HRESULT {
    let clsid: GUID = CLSID_TSUZURI_TIP.into();

    if let Ok(cat_mgr) =
        CoCreateInstance::<_, ITfCategoryMgr>(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)
    {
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
