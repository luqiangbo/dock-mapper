//! 原生 Win32 OLE `DoDragDrop` 拖出（P09：`Ctrl+拖` 拖出贴图文件到微信/浏览器/文档；P07：拖出选中的文字）。

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOINTERFACE,
    E_NOTIMPL, E_POINTER, GlobalFree, S_OK,
};
use windows::Win32::System::Com::{
    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IDataObject, IDataObject_Vtbl, STGMEDIUM,
    STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, DoDragDrop, IDropSource,
    IDropSource_Vtbl, OleInitialize,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{ILFree, SHCreateDataObject, SHCreateStdEnumFmtEtc, SHParseDisplayName};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR};

/// 在当前线程幂等初始化 OLE（供 `DoDragDrop` 使用）。
pub fn ensure_ole_initialized() {
    unsafe {
        let _ = OleInitialize(None);
    }
}

#[repr(C)]
struct SimpleDropSourceObj {
    vtbl: *const IDropSource_Vtbl,
    refs: AtomicU32,
}

static DROP_SOURCE_VTBL: IDropSource_Vtbl = IDropSource_Vtbl {
    base__: IUnknown_Vtbl {
        QueryInterface: ds_query_interface,
        AddRef: ds_add_ref,
        Release: ds_release,
    },
    QueryContinueDrag: ds_query_continue_drag,
    GiveFeedback: ds_give_feedback,
};

unsafe extern "system" fn ds_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    let iid = unsafe { *riid };
    if iid == IUnknown::IID || iid == IDropSource::IID {
        unsafe {
            *ppv = this;
            ds_add_ref(this);
        }
        S_OK
    } else {
        unsafe { *ppv = std::ptr::null_mut() };
        E_NOINTERFACE
    }
}

unsafe extern "system" fn ds_add_ref(this: *mut c_void) -> u32 {
    let obj = unsafe { &*(this as *const SimpleDropSourceObj) };
    obj.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn ds_release(this: *mut c_void) -> u32 {
    let obj = unsafe { &*(this as *const SimpleDropSourceObj) };
    let prev = obj.refs.fetch_sub(1, Ordering::Release);
    if prev == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        unsafe { drop(Box::from_raw(this as *mut SimpleDropSourceObj)) };
    }
    prev - 1
}

unsafe extern "system" fn ds_query_continue_drag(
    _this: *mut c_void,
    escape_pressed: BOOL,
    key_state: MODIFIERKEYS_FLAGS,
) -> HRESULT {
    if escape_pressed.as_bool() {
        return DRAGDROP_S_CANCEL;
    }
    if (key_state.0 & MK_LBUTTON.0) == 0 {
        return DRAGDROP_S_DROP;
    }
    S_OK
}

unsafe extern "system" fn ds_give_feedback(_this: *mut c_void, _effect: DROPEFFECT) -> HRESULT {
    DRAGDROP_S_USEDEFAULTCURSORS
}

fn new_drop_source() -> IDropSource {
    let raw = Box::into_raw(Box::new(SimpleDropSourceObj {
        vtbl: &DROP_SOURCE_VTBL,
        refs: AtomicU32::new(1),
    }));
    unsafe { IDropSource::from_raw(raw as *mut c_void) }
}

#[repr(C)]
struct UnicodeTextDataObj {
    vtbl: *const IDataObject_Vtbl,
    refs: AtomicU32,
    wide_null: Vec<u16>,
}

static TEXT_DATA_VTBL: IDataObject_Vtbl = IDataObject_Vtbl {
    base__: IUnknown_Vtbl {
        QueryInterface: td_query_interface,
        AddRef: td_add_ref,
        Release: td_release,
    },
    GetData: td_get_data,
    GetDataHere: td_get_data_here,
    QueryGetData: td_query_get_data,
    GetCanonicalFormatEtc: td_get_canonical,
    SetData: td_set_data,
    EnumFormatEtc: td_enum_format_etc,
    DAdvise: td_dadvise,
    DUnadvise: td_dunadvise,
    EnumDAdvise: td_enum_dadvise,
};

fn matches_unicode_text(fmt: *const FORMATETC) -> bool {
    if fmt.is_null() {
        return false;
    }
    unsafe {
        let f = &*fmt;
        f.cfFormat == CF_UNICODETEXT.0
            && (f.tymed & (TYMED_HGLOBAL.0 as u32)) != 0
            && f.dwAspect == DVASPECT_CONTENT.0
    }
}

unsafe extern "system" fn td_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    let iid = unsafe { *riid };
    if iid == IUnknown::IID || iid == IDataObject::IID {
        unsafe {
            *ppv = this;
            td_add_ref(this);
        }
        S_OK
    } else {
        unsafe { *ppv = std::ptr::null_mut() };
        E_NOINTERFACE
    }
}

unsafe extern "system" fn td_add_ref(this: *mut c_void) -> u32 {
    let obj = unsafe { &*(this as *const UnicodeTextDataObj) };
    obj.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn td_release(this: *mut c_void) -> u32 {
    let obj = unsafe { &*(this as *const UnicodeTextDataObj) };
    let prev = obj.refs.fetch_sub(1, Ordering::Release);
    if prev == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        unsafe { drop(Box::from_raw(this as *mut UnicodeTextDataObj)) };
    }
    prev - 1
}

unsafe extern "system" fn td_get_data(
    this: *mut c_void,
    pformatetcin: *const FORMATETC,
    pmedium: *mut STGMEDIUM,
) -> HRESULT {
    if pmedium.is_null() {
        return E_POINTER;
    }
    if !matches_unicode_text(pformatetcin) {
        return DV_E_FORMATETC;
    }
    let obj = unsafe { &*(this as *const UnicodeTextDataObj) };
    let byte_len = obj.wide_null.len() * std::mem::size_of::<u16>();
    unsafe {
        let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            return DV_E_FORMATETC;
        };
        let ptr = GlobalLock(hglobal) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return DV_E_FORMATETC;
        }
        std::ptr::copy_nonoverlapping(obj.wide_null.as_ptr(), ptr, obj.wide_null.len());
        let _ = GlobalUnlock(hglobal);
        *pmedium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hglobal },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
    }
    S_OK
}

unsafe extern "system" fn td_get_data_here(
    _this: *mut c_void,
    _pformatetc: *const FORMATETC,
    _pmedium: *mut STGMEDIUM,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn td_query_get_data(
    _this: *mut c_void,
    pformatetc: *const FORMATETC,
) -> HRESULT {
    if matches_unicode_text(pformatetc) {
        S_OK
    } else {
        DV_E_FORMATETC
    }
}

unsafe extern "system" fn td_get_canonical(
    _this: *mut c_void,
    _in: *const FORMATETC,
    _out: *mut FORMATETC,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn td_set_data(
    _this: *mut c_void,
    _fmt: *const FORMATETC,
    _med: *const STGMEDIUM,
    _release: BOOL,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn td_enum_format_etc(
    _this: *mut c_void,
    dwdirection: u32,
    ppenum: *mut *mut c_void,
) -> HRESULT {
    if ppenum.is_null() {
        return E_POINTER;
    }
    if dwdirection != DATADIR_GET.0 as u32 {
        unsafe { *ppenum = std::ptr::null_mut() };
        return E_NOTIMPL;
    }
    let fmt = FORMATETC {
        cfFormat: CF_UNICODETEXT.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    match unsafe { SHCreateStdEnumFmtEtc(&[fmt]) } {
        Ok(en) => {
            unsafe { *ppenum = en.into_raw() };
            S_OK
        }
        Err(e) => {
            unsafe { *ppenum = std::ptr::null_mut() };
            e.code()
        }
    }
}

unsafe extern "system" fn td_dadvise(
    _this: *mut c_void,
    _fmt: *const FORMATETC,
    _advf: u32,
    _sink: *mut c_void,
    _conn: *mut u32,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn td_dunadvise(_this: *mut c_void, _conn: u32) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn td_enum_dadvise(
    _this: *mut c_void,
    _ppenum: *mut *mut c_void,
) -> HRESULT {
    E_NOTIMPL
}

fn new_unicode_text_data_object(text: &str) -> IDataObject {
    let wide_null: Vec<u16> = OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let raw = Box::into_raw(Box::new(UnicodeTextDataObj {
        vtbl: &TEXT_DATA_VTBL,
        refs: AtomicU32::new(1),
        wide_null,
    }));
    unsafe { IDataObject::from_raw(raw as *mut c_void) }
}

fn drag_temp_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("dock-mapper-drag");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建拖出临时目录失败：{e}"))?;
    Ok(dir)
}

/// 将贴图 PNG 落盘为临时文件并发起 Windows 原生 `CF_HDROP` 文件拖出（`Ctrl+拖动`，P09）。
pub fn start_png_file_drag_out(png_bytes: &[u8], pin_id: &str) -> Result<bool, String> {
    let dir = drag_temp_dir()?;
    let safe_id: String = pin_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let file_path = dir.join(format!("{safe_id}_{ts}.png"));
    std::fs::write(&file_path, png_bytes).map_err(|e| format!("写入拖出临时图片失败：{e}"))?;
    start_file_path_drag_out(&file_path)
}

/// 针对任意本机文件路径发起 Windows 原生文件拖出（同时供 P09 图片拖出与 P13 文件贴图拖出复用）。
pub fn start_file_path_drag_out(path: &std::path::Path) -> Result<bool, String> {
    ensure_ole_initialized();
    let parent = path
        .parent()
        .ok_or_else(|| "无法解析拖出文件的父目录".to_string())?;
    let parent_w: Vec<u16> = OsStr::new(parent)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let full_w: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut folder_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        let mut full_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        SHParseDisplayName(PCWSTR(parent_w.as_ptr()), None, &mut folder_pidl, 0, None)
            .map_err(|e| format!("解析父目录 PIDL 失败：{e}"))?;
        if let Err(e) = SHParseDisplayName(PCWSTR(full_w.as_ptr()), None, &mut full_pidl, 0, None)
        {
            ILFree(Some(folder_pidl));
            return Err(format!("解析文件 PIDL 失败：{e}"));
        }
        let child_pidl = windows::Win32::UI::Shell::ILFindLastID(full_pidl);
        let child_slice = [child_pidl as *const ITEMIDLIST];
        let data_obj: windows::core::Result<IDataObject> =
            SHCreateDataObject(Some(folder_pidl), Some(&child_slice), None);
        ILFree(Some(full_pidl));
        ILFree(Some(folder_pidl));

        let data_obj = data_obj.map_err(|e| format!("创建 Shell 拖放数据对象失败：{e}"))?;
        let drop_source = new_drop_source();
        let mut effect = DROPEFFECT_NONE;
        let hr = DoDragDrop(&data_obj, &drop_source, DROPEFFECT_COPY, &mut effect);
        Ok(hr == DRAGDROP_S_DROP && effect != DROPEFFECT_NONE)
    }
}

/// 发起纯文本 `CF_UNICODETEXT` 拖出（P07：拖拽贴图内划选文字到其他软件）。
pub fn start_text_drag_out(text: &str) -> Result<bool, String> {
    if text.is_empty() {
        return Ok(false);
    }
    ensure_ole_initialized();
    let data_obj = new_unicode_text_data_object(text);
    let drop_source = new_drop_source();
    let mut effect = DROPEFFECT_NONE;
    let hr = unsafe { DoDragDrop(&data_obj, &drop_source, DROPEFFECT_COPY, &mut effect) };
    Ok(hr == DRAGDROP_S_DROP && effect != DROPEFFECT_NONE)
}
