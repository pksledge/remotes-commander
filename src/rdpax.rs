//! Embedded session: Windows' own RDP control (mstscax) in the tab, placed as a child
//! window over the session tab. The control is created
//! through the system's ATL host window class and driven by name through its automation
//! interface, so no type library or generated bindings are needed.

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::ptr::null_mut;
use windows::core::{GUID, PCWSTR, BSTR, HSTRING};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::*;

type Hr = i32;

const VT_EMPTY: u16 = 0;
const VT_I2: u16 = 2;
const VT_I4: u16 = 3;
const VT_BSTR: u16 = 8;
const VT_DISPATCH: u16 = 9;
const VT_BOOL: u16 = 11;

const DISPATCH_METHOD: u16 = 1;
const DISPATCH_PROPERTYGET: u16 = 2;
const DISPATCH_PROPERTYPUT: u16 = 4;
const DISPID_PROPERTYPUT: i32 = -3;

const IID_NULL: GUID = GUID::zeroed();
const IID_IDISPATCH: GUID = GUID::from_u128(0x00020400_0000_0000_c000_000000000046);
const IID_NON_SCRIPTABLE: GUID = GUID::from_u128(0xc1e6743a_41c1_4a74_832a_0dd06c1c7a0e);
const IID_EXTENDED_SETTINGS: GUID = GUID::from_u128(0x302d8188_0052_4807_806a_362b628f9ac5);

/// IMsRdpClient10 … IMsRdpClient, IMsTscAx: newest first.
const CLIENT_INTERFACES: [GUID; 11] = [
    GUID::from_u128(0x7ed92c39_eb38_4927_a70a_708ac5a59321),
    GUID::from_u128(0x28904001_04b6_436c_a55b_0af1a0883dc9),
    GUID::from_u128(0x4247e044_9271_43a9_bc49_e2ad9e855d62),
    GUID::from_u128(0xb2a5b5ce_3461_444a_91d4_add26d070638),
    GUID::from_u128(0xd43b7d80_8517_4b6d_9eac_96ad6800d7f2),
    GUID::from_u128(0x4eb5335b_6429_477d_b922_e06a28ecd8bf),
    GUID::from_u128(0x095e0738_d97d_488b_b9f6_dd0e8d66c0de),
    GUID::from_u128(0x91b7cbc5_a72e_4fa0_9300_d647d7e897ff),
    GUID::from_u128(0xe7e17dc4_3b71_4ba7_a8e6_281ffadca28f),
    GUID::from_u128(0x92b4a539_7115_4b7c_a5a9_e5d9efc2780a),
    GUID::from_u128(0x8c11efae_92c3_11d1_bc1e_00c04fa31489),
];

/// Control classes, newest first (the "not safe for scripting" ones accept every setting); the
/// first one this computer can create is used. Given by class id so the host never guesses.
///
/// First the control Windows' own Remote Desktop uses ("Microsoft RDP Client Control -
/// version 12"). On Windows 11 from spring 2026 it is the only one that still connects:
/// the "redistributable" classes and the older versions give up at once (disconnect
/// reason 1) without ever calling the server – found by trying each on build 26300.
const CONTROLS: [(&str, &str); 9] = [
    ("MsTscAx.MsTscAx.12", "{1DF7C823-B2D4-4B54-975A-F2AC5D7CF8B8}"),
    ("MsRDP.MsRDP.12", "{945EE98E-B376-4EC2-B2E5-64C9410F93B7}"),
    ("MsRDP.MsRDP.11", "{22A7E88C-5BF5-4DE6-B687-60F7331DF190}"),
    ("MsRDP.MsRDP.10", "{C0EFA91A-EEB7-41C7-97FA-F0ED645EFB24}"),
    ("MsRDP.MsRDP.9", "{301B94BA-5D25-4A12-BFFE-3B6E7A616585}"),
    ("MsRDP.MsRDP.8", "{5F681803-2900-4C43-A1CC-CF405404A676}"),
    ("MsRDP.MsRDP.7", "{A9D7038D-B5ED-472E-9C47-94BEA90A5910}"),
    ("MsTscAx.MsTscAx.11", "{A0C63C30-F08D-4AB4-907C-34905D770C7D}"),
    ("MsTscAx.MsTscAx.10", "{8B918B82-7985-4C24-89DF-C33AD2BBFBCD}"),
];

/// The control needs a single-threaded COM apartment on the window thread.
pub fn init_com() {
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Var {
    vt: u16,
    r: [u16; 3],
    v: u64,
    v2: u64,
}

impl Var {
    fn empty() -> Self {
        Var { vt: VT_EMPTY, r: [0; 3], v: 0, v2: 0 }
    }
    fn i4(n: i32) -> Self {
        Var { vt: VT_I4, v: n as u32 as u64, ..Self::empty() }
    }
    fn bool(b: bool) -> Self {
        Var { vt: VT_BOOL, v: if b { 0xFFFF } else { 0 }, ..Self::empty() }
    }
    fn str(s: &str) -> Self {
        let raw = BSTR::from(s).into_raw();
        Var { vt: VT_BSTR, v: raw as u64, ..Self::empty() }
    }
    fn as_i32(&self) -> Option<i32> {
        match self.vt {
            VT_I2 => Some(self.v as u16 as i16 as i32),
            VT_I4 => Some(self.v as u32 as i32),
            VT_BOOL => Some(if self.v as u16 != 0 { 1 } else { 0 }),
            _ => None,
        }
    }
    fn as_string(&self) -> Option<String> {
        if self.vt != VT_BSTR || self.v == 0 {
            return None;
        }
        let b = unsafe { BSTR::from_raw(self.v as *const u16) };
        let s = b.to_string();
        std::mem::forget(b);
        Some(s)
    }
    /// Frees what the variant owns (strings, interfaces).
    fn clear(&mut self) {
        unsafe {
            match self.vt {
                VT_BSTR if self.v != 0 => drop(BSTR::from_raw(self.v as *const u16)),
                VT_DISPATCH if self.v != 0 => release(self.v as *mut c_void),
                _ => {}
            }
        }
        *self = Var::empty();
    }
}

#[repr(C)]
struct DispParams {
    args: *mut Var,
    named: *mut i32,
    c_args: u32,
    c_named: u32,
}

#[repr(C)]
struct UnknownVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct DispatchVtbl {
    base: UnknownVtbl,
    get_type_info_count: usize,
    get_type_info: usize,
    get_ids_of_names:
        unsafe extern "system" fn(*mut c_void, *const GUID, *const *const u16, u32, u32, *mut i32) -> Hr,
    invoke: unsafe extern "system" fn(
        *mut c_void,
        i32,
        *const GUID,
        u32,
        u16,
        *const DispParams,
        *mut Var,
        *mut c_void,
        *mut u32,
    ) -> Hr,
}

/// put_ClearTextPassword is the first method after IUnknown.
#[repr(C)]
struct NonScriptableVtbl {
    base: UnknownVtbl,
    put_clear_text_password: unsafe extern "system" fn(*mut c_void, *const u16) -> Hr,
}

/// put_Property(name, value) is the first method after IUnknown.
#[repr(C)]
struct ExtendedSettingsVtbl {
    base: UnknownVtbl,
    put_property: unsafe extern "system" fn(*mut c_void, *const u16, *const Var) -> Hr,
}

unsafe fn vtbl<T>(this: *mut c_void) -> &'static T {
    unsafe { &**(this as *mut *const T) }
}

unsafe fn release(this: *mut c_void) {
    unsafe {
        (vtbl::<UnknownVtbl>(this).release)(this);
    }
}

unsafe fn query(this: *mut c_void, iid: &GUID) -> Option<*mut c_void> {
    let mut out = null_mut();
    let hr = unsafe { (vtbl::<UnknownVtbl>(this).query_interface)(this, iid, &mut out) };
    (hr >= 0 && !out.is_null()).then_some(out)
}

/// One automation object; released when dropped.
struct Disp(*mut c_void);

impl Drop for Disp {
    fn drop(&mut self) {
        unsafe { release(self.0) }
    }
}

impl Disp {
    fn id(&self, name: &str) -> Option<i32> {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let names = [wide.as_ptr()];
        let mut id = 0;
        let hr = unsafe {
            (vtbl::<DispatchVtbl>(self.0).get_ids_of_names)(self.0, &IID_NULL, names.as_ptr(), 1, 0x0400, &mut id)
        };
        if hr < 0 && std::env::var_os("VM_DEBUG").is_some() {
            eprintln!("RDP-Baustein: Name {name}: 0x{:08X}", hr as u32);
        }
        (hr >= 0).then_some(id)
    }

    fn invoke(&self, name: &str, flags: u16, args: &mut [Var]) -> Result<Var, ()> {
        let Some(id) = self.id(name) else {
            if std::env::var_os("VM_DEBUG").is_some() {
                eprintln!("RDP-Baustein: {name} unbekannt");
            }
            return Err(());
        };
        // arguments go in reverse order
        args.reverse();
        let mut named = DISPID_PROPERTYPUT;
        let put = flags == DISPATCH_PROPERTYPUT;
        let params = DispParams {
            args: if args.is_empty() { null_mut() } else { args.as_mut_ptr() },
            named: if put { &mut named } else { null_mut() },
            c_args: args.len() as u32,
            c_named: if put { 1 } else { 0 },
        };
        let mut result = Var::empty();
        let hr = unsafe {
            (vtbl::<DispatchVtbl>(self.0).invoke)(
                self.0,
                id,
                &IID_NULL,
                0x0400,
                flags,
                &params,
                if put { null_mut() } else { &mut result },
                null_mut(),
                null_mut(),
            )
        };
        for a in args.iter_mut() {
            a.clear();
        }
        if hr >= 0 {
            Ok(result)
        } else {
            if flags != DISPATCH_PROPERTYPUT || std::env::var_os("VM_DEBUG").is_some() {
                eprintln!("RDP-Baustein: {name} fehlgeschlagen (0x{:08X})", hr as u32);
            }
            Err(())
        }
    }

    /// Sets a property; settings this control version doesn't know are skipped.
    fn put(&self, name: &str, value: Var) -> bool {
        self.invoke(name, DISPATCH_PROPERTYPUT, &mut [value]).is_ok()
    }

    fn get(&self, name: &str) -> Option<Var> {
        self.invoke(name, DISPATCH_PROPERTYGET, &mut []).ok()
    }

    fn get_i32(&self, name: &str) -> Option<i32> {
        let mut v = self.get(name)?;
        let n = v.as_i32();
        v.clear();
        n
    }

    fn get_string(&self, name: &str) -> Option<String> {
        let mut v = self.get(name)?;
        let s = v.as_string();
        v.clear();
        s
    }

    fn get_object(&self, name: &str) -> Option<Disp> {
        let v = self.get(name)?;
        (v.vt == VT_DISPATCH && v.v != 0).then(|| Disp(v.v as *mut c_void))
    }

    /// The newest of several versioned sub-objects (AdvancedSettings9, 8, ...).
    fn newest(&self, names: &[&str]) -> Option<Disp> {
        names.iter().find_map(|n| self.get_object(n))
    }

    fn call(&self, name: &str, mut args: Vec<Var>) -> bool {
        match self.invoke(name, DISPATCH_METHOD, &mut args) {
            Ok(mut r) => {
                r.clear();
                true
            }
            Err(_) => false,
        }
    }
}

// ── The control's events ─────────────────────────────────────────────────
// Without them a failed connection only says "disconnected": the reason comes with the
// OnDisconnected event. The sink is a plain IDispatch the control calls by number.

const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const IID_CONNECTION_POINT_CONTAINER: GUID = GUID::from_u128(0xb196b284_bab4_101a_b69c_00aa00341d07);
/// IMsTscAxEvents.
const IID_EVENTS: GUID = GUID::from_u128(0x336d5562_efa8_482e_8cb3_c5c0fc7a7db6);

/// What the control reported since it was created.
#[derive(Default)]
pub struct Events {
    pub connected: bool,
    pub login_complete: bool,
    /// discReason of OnDisconnected.
    pub disconnected: Option<i32>,
    pub fatal: Option<i32>,
    pub logon_error: Option<i32>,
    pub warning: Option<i32>,
    /// Windows is asking whether to trust the computer (its certificate).
    pub question: bool,
}

type Shared = std::sync::Arc<std::sync::Mutex<Events>>;

#[repr(C)]
struct SinkVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_type_info_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr,
    get_type_info: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> Hr,
    get_ids_of_names: unsafe extern "system" fn(*mut c_void, *const GUID, *const *const u16, u32, u32, *mut i32) -> Hr,
    invoke: unsafe extern "system" fn(*mut c_void, i32, *const GUID, u32, u16, *const DispParams, *mut Var, *mut c_void, *mut u32) -> Hr,
}

#[repr(C)]
struct Sink {
    vtbl: *const SinkVtbl,
    refs: std::sync::atomic::AtomicU32,
    events: Shared,
}

const E_NOINTERFACE: Hr = 0x8000_4002u32 as i32;
const E_NOTIMPL: Hr = 0x8000_4001u32 as i32;

unsafe extern "system" fn sink_qi(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> Hr {
    unsafe {
        let iid = &*iid;
        if *iid == IID_IUNKNOWN || *iid == IID_IDISPATCH || *iid == IID_EVENTS {
            sink_add_ref(this);
            *out = this;
            0
        } else {
            *out = null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn sink_add_ref(this: *mut c_void) -> u32 {
    unsafe { (*(this as *mut Sink)).refs.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1 }
}

unsafe extern "system" fn sink_release(this: *mut c_void) -> u32 {
    unsafe {
        let left = (*(this as *mut Sink)).refs.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) - 1;
        if left == 0 {
            drop(Box::from_raw(this as *mut Sink));
        }
        left
    }
}

unsafe extern "system" fn sink_type_info_count(_this: *mut c_void, n: *mut u32) -> Hr {
    unsafe {
        if !n.is_null() {
            *n = 0;
        }
    }
    0
}

unsafe extern "system" fn sink_type_info(_this: *mut c_void, _i: u32, _lcid: u32, _out: *mut *mut c_void) -> Hr {
    E_NOTIMPL
}

unsafe extern "system" fn sink_ids(_this: *mut c_void, _iid: *const GUID, _names: *const *const u16, _n: u32, _lcid: u32, _ids: *mut i32) -> Hr {
    E_NOTIMPL
}

unsafe extern "system" fn sink_invoke(
    this: *mut c_void,
    id: i32,
    _iid: *const GUID,
    _lcid: u32,
    _flags: u16,
    params: *const DispParams,
    _result: *mut Var,
    _excep: *mut c_void,
    _arg_err: *mut u32,
) -> Hr {
    unsafe {
        let sink = &*(this as *mut Sink);
        // The first declared argument is the last in the array.
        let first = || -> Option<i32> {
            let p = params.as_ref()?;
            if p.c_args == 0 || p.args.is_null() {
                return None;
            }
            (*p.args.add(p.c_args as usize - 1)).as_i32()
        };
        let Ok(mut e) = sink.events.lock() else { return 0 };
        match id {
            2 => e.connected = true,
            3 => e.login_complete = true,
            4 => {
                e.disconnected = Some(first().unwrap_or(0));
                e.question = false;
            }
            10 => e.fatal = first(),
            11 => e.warning = first(),
            18 => e.question = true,
            19 => e.question = false,
            22 => e.logon_error = first(),
            _ => {}
        }
        // 18 and 19: Windows' question about the computer's certificate came up and is answered.
        if matches!(id, 2 | 3 | 4 | 10 | 11 | 18 | 19 | 22) || std::env::var_os("VM_DEBUG").is_some() {
            crate::embed::log_line(&format!("RDP-Ereignis {id} ({:?})", first()));
        }
    }
    0
}

static SINK_VTBL: SinkVtbl = SinkVtbl {
    query_interface: sink_qi,
    add_ref: sink_add_ref,
    release: sink_release,
    get_type_info_count: sink_type_info_count,
    get_type_info: sink_type_info,
    get_ids_of_names: sink_ids,
    invoke: sink_invoke,
};

#[repr(C)]
struct ContainerVtbl {
    base: UnknownVtbl,
    enum_points: usize,
    find: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr,
}

#[repr(C)]
struct PointVtbl {
    base: UnknownVtbl,
    get_interface: usize,
    get_container: usize,
    advise: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> Hr,
    unadvise: unsafe extern "system" fn(*mut c_void, u32) -> Hr,
}

/// Hooks a sink up to the control. The control holds the sink from then on.
unsafe fn listen(control: *mut c_void, events: Shared) -> bool {
    unsafe {
        let Some(container) = query(control, &IID_CONNECTION_POINT_CONTAINER) else { return false };
        let mut point = null_mut();
        let hr = (vtbl::<ContainerVtbl>(container).find)(container, &IID_EVENTS, &mut point);
        release(container);
        if hr < 0 || point.is_null() {
            return false;
        }
        let sink = Box::into_raw(Box::new(Sink { vtbl: &SINK_VTBL, refs: std::sync::atomic::AtomicU32::new(1), events })) as *mut c_void;
        let mut cookie = 0u32;
        let hr = (vtbl::<PointVtbl>(point).advise)(point, sink, &mut cookie);
        sink_release(sink);
        release(point);
        hr >= 0
    }
}

/// Whether a disconnect reason means the sign-in was the problem.
pub fn is_sign_in_reason(code: i32) -> bool {
    matches!(code, 2055 | 2567 | 2823 | 2825 | 3335 | 3591 | 3847 | 4360 | 4615 | 7943 | 8455 | 9479 | 9732)
}

/// What a disconnect reason of the control means, for the ones a person can act on.
pub fn reason_text(code: i32) -> Option<&'static str> {
    Some(match code {
        1 | 2 => t!("Die Sitzung wurde beendet.", "The session has ended."),
        3 => t!("Der entfernte Rechner hat die Sitzung beendet.", "The remote computer ended the session."),
        260 | 520 => t!("Der Name des Rechners wurde nicht gefunden (DNS).", "The computer's name was not found (DNS)."),
        263 => t!("Nicht verbunden: Dem Zertifikat des Rechners wurde nicht vertraut.", "Not connected: the computer's certificate was not trusted."),
        264 | 516 | 772 | 1028 => t!("Der Rechner antwortet nicht auf dem Remotedesktop-Port. Ist Remotedesktop dort eingeschaltet und die Adresse richtig?", "The computer does not respond on the Remote Desktop port. Is Remote Desktop enabled there and the address correct?"),
        262 | 518 | 774 => t!("Zu wenig Arbeitsspeicher.", "Not enough memory."),
        1030 | 2056 | 3334 => t!("Sicherheitsfehler beim Aufbau der Verbindung (Verschlüsselung).", "Security error while establishing the connection (encryption)."),
        2055 | 2567 | 2823 | 3335 | 3591 | 3847 | 7943 => t!("Benutzername oder Kennwort wurden nicht angenommen.", "Username or password was not accepted."),
        1800 | 2311 => t!("Das Konto ist gesperrt, abgelaufen oder darf sich zu dieser Zeit nicht anmelden.", "The account is locked, expired or not allowed to sign in at this time."),
        2308 | 3080 => t!("Die Verbindung ist abgerissen.", "The connection was lost."),
        2825 => t!("Der Rechner verlangt die Anmeldung auf Netzwerkebene (NLA), die nicht zustande kam – meist stimmen Benutzer oder Kennwort nicht, oder der Benutzer fehlt (lokales Konto: RECHNERNAME\\benutzer).", "The computer requires Network Level Authentication (NLA), which failed – usually the user or password is wrong, or the user is missing (local account: COMPUTERNAME\\user)."),
        3078 | 3079 => t!("Verschlüsselungsfehler in der laufenden Sitzung.", "Encryption error in the running session."),
        4360 | 4615 => t!("Das Kennwort ist abgelaufen oder muss geändert werden.", "The password has expired or must be changed."),
        5639 | 5895 | 6151 | 7175 => t!("Das Zertifikat des Rechners wurde nicht angenommen.", "The computer's certificate was not accepted."),
        6919 => t!("Das Zertifikat des Rechners ist abgelaufen oder ungültig.", "The computer's certificate has expired or is invalid."),
        7431 => t!("Die Uhren beider Rechner weichen zu stark voneinander ab.", "The clocks of the two computers differ too much."),
        8455 | 9479 | 9732 => t!("Das Konto darf sich nicht anmelden (leeres Kennwort oder Richtlinie).", "The account is not allowed to sign in (empty password or policy)."),
        _ => return None,
    })
}

// ── What the control may ask on its own ──────────────────────────────────
// IMsRdpClientNonScriptable3: where the control puts its dialogs, and which ones it shows.
// Hosted in another program it has no window to put them on, shows none and gives up
// ("disconnected, reason 1") – so it gets our window, and the questions this program
// answers itself (the sign-in) or settles by its settings are switched off.

const IID_NON_SCRIPTABLE3: GUID = GUID::from_u128(0xb3378d90_0728_45c7_8ed7_b6159fb92219);

/// Method numbers in the interface (IUnknown takes 0 to 2).
const NS_PUT_UI_PARENT: usize = 15;
const NS_GET_UI_PARENT: usize = 16;
const NS_PUT_SHOW_REDIRECTION_WARNING: usize = 17;
const NS_GET_SHOW_REDIRECTION_WARNING: usize = 18;
const NS_PUT_PROMPT_FOR_CREDENTIALS: usize = 19;
const NS_GET_PROMPT_FOR_CREDENTIALS: usize = 20;
const NS_PUT_WARN_SENDING_CREDENTIALS: usize = 31;
const NS_PUT_WARN_CLIPBOARD: usize = 33;

unsafe fn slot(this: *mut c_void, n: usize) -> *const c_void {
    unsafe { *(*(this as *mut *const *const c_void)).add(n) }
}

unsafe fn ns_put_bool(this: *mut c_void, n: usize, v: bool) -> Hr {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, i16) -> Hr = std::mem::transmute(slot(this, n));
        f(this, if v { -1 } else { 0 })
    }
}

unsafe fn ns_get_bool(this: *mut c_void, n: usize) -> Option<bool> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut i16) -> Hr = std::mem::transmute(slot(this, n));
        let mut v: i16 = 0x55;
        (f(this, &mut v) >= 0 && (v == 0 || v == -1)).then_some(v != 0)
    }
}

/// Gives the control our window for its dialogs and switches its own questions off.
/// Returns what was done, for the log.
unsafe fn settle_dialogs(control: *mut c_void, top: HWND, ask_sign_in: bool) -> String {
    unsafe {
        let Some(ns) = query(control, &IID_NON_SCRIPTABLE3) else { return t!("Dialog-Schnittstelle fehlt", "Dialog interface missing").into() };
        // The two getters first: they only answer sensibly if the method numbers are right.
        let get_parent: unsafe extern "system" fn(*mut c_void, *mut isize) -> Hr = std::mem::transmute(slot(ns, NS_GET_UI_PARENT));
        let mut before: isize = -1;
        let hr_parent = get_parent(ns, &mut before);
        let warn = ns_get_bool(ns, NS_GET_SHOW_REDIRECTION_WARNING);
        let prompt = ns_get_bool(ns, NS_GET_PROMPT_FOR_CREDENTIALS);
        if hr_parent < 0 || warn.is_none() || prompt.is_none() {
            release(ns);
            return tf!("Dialog-Schnittstelle antwortet unerwartet (0x{:08X}, {warn:?}, {prompt:?}) – nichts geändert", "Dialog interface responds unexpectedly (0x{:08X}, {warn:?}, {prompt:?}) – nothing changed", hr_parent as u32);
        }
        let put_parent: unsafe extern "system" fn(*mut c_void, isize) -> Hr = std::mem::transmute(slot(ns, NS_PUT_UI_PARENT));
        let a = put_parent(ns, top.0 as isize);
        let b = ns_put_bool(ns, NS_PUT_SHOW_REDIRECTION_WARNING, false);
        let c = ns_put_bool(ns, NS_PUT_PROMPT_FOR_CREDENTIALS, ask_sign_in);
        let d = ns_put_bool(ns, NS_PUT_WARN_SENDING_CREDENTIALS, false);
        let e = ns_put_bool(ns, NS_PUT_WARN_CLIPBOARD, false);
        release(ns);
        tf!(
            "Dialoge: Fenster 0x{:x} (vorher 0x{before:x}), Umleitungswarnung {warn:?}→aus, Anmeldeabfrage {prompt:?}→{ask_sign_in}; Ergebnisse {:08X} {:08X} {:08X} {:08X} {:08X}", "Dialogs: window 0x{:x} (before 0x{before:x}), redirect warning {warn:?}→off, sign-in prompt {prompt:?}→{ask_sign_in}; results {:08X} {:08X} {:08X} {:08X} {:08X}",
            top.0 as isize, a as u32, b as u32, c as u32, d as u32, e as u32
        )
    }
}

type AtlInit = unsafe extern "system" fn() -> i32;
type AtlGetControl = unsafe extern "system" fn(HWND, *mut *mut c_void) -> Hr;

struct Atl {
    get_control: AtlGetControl,
}

fn atl() -> Option<&'static Atl> {
    static ATL: std::sync::OnceLock<Option<Atl>> = std::sync::OnceLock::new();
    ATL.get_or_init(|| unsafe {
        let lib = LoadLibraryW(&HSTRING::from("atl.dll")).ok()?;
        let init: AtlInit = std::mem::transmute(GetProcAddress(lib, windows::core::s!("AtlAxWinInit"))?);
        let get_control: AtlGetControl =
            std::mem::transmute(GetProcAddress(lib, windows::core::s!("AtlAxGetControl"))?);
        init();
        Some(Atl { get_control })
    })
    .as_ref()
}

/// Lets the main window keep its drawing off the session windows.
pub fn prepare_parent(parent: isize) {
    unsafe {
        let hwnd = HWND(parent as *mut c_void);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        if style & WS_CLIPCHILDREN.0 as isize == 0 {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_CLIPCHILDREN.0 as isize);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Disconnected,
    Connected,
    Connecting,
}

pub struct EmbeddedSession {
    hwnd: HWND,
    control: Disp,
    pub control_name: &'static str,
    rect: (i32, i32, i32, i32),
    visible: bool,
    pub ever_connected: bool,
    pub last_reason: Option<String>,
    /// What the control's events said (None when they couldn't be hooked up).
    pub events: Shared,
    pub listening: bool,
    /// The reason number of the last disconnect.
    pub last_code: Option<i32>,
}

impl EmbeddedSession {
    /// Creates the control inside `parent` (hidden until placed).
    pub fn create(parent: isize) -> Result<Self, String> {
        let atl = atl().ok_or(t!("Die Windows-Komponente zum Einbetten (atl.dll) fehlt.", "The Windows component for embedding (atl.dll) is missing."))?;
        let parent = HWND(parent as *mut c_void);
        let instance = unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|e| e.to_string())?;
        for (name, clsid) in CONTROLS {
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    &HSTRING::from("AtlAxWin"),
                    &HSTRING::from(clsid),
                    WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                    0,
                    0,
                    800,
                    600,
                    Some(parent),
                    None,
                    Some(instance.into()),
                    None,
                )
            };
            let Ok(hwnd) = hwnd else { continue };
            let mut unk = null_mut();
            let hr = unsafe { (atl.get_control)(hwnd, &mut unk) };
            if hr >= 0 && !unk.is_null() {
                // the control's plain IDispatch doesn't know the client members; its versioned
                // client interfaces (dual, so also IDispatch) do
                let found = CLIENT_INTERFACES.iter().enumerate().find_map(|(i, iid)| unsafe { query(unk, iid) }.map(|p| (i, p)));
                if std::env::var_os("VM_DEBUG").is_some() {
                    eprintln!("RDP-Baustein: {name} erstellt, Client-Schnittstelle {:?}", found.map(|f| f.0));
                }
                // anything else (the host falls back to a web page for names it can't resolve) is
                // not the Remote Desktop client
                let disp = found.map(|f| f.1);
                unsafe { release(unk) };
                if let Some(disp) = disp {
                    let events: Shared = Default::default();
                    let listening = unsafe { listen(disp, events.clone()) };
                    crate::embed::log_line(&tf!("RDP-Steuerelement {name} erstellt, Ereignisse: {}", "RDP control {name} created, events: {}", if listening { "ja" } else { "nein" }));
                    return Ok(Self {
                        events,
                        listening,
                        last_code: None,
                        hwnd,
                        control: Disp(disp),
                        control_name: name,
                        rect: (0, 0, 0, 0),
                        visible: false,
                        ever_connected: false,
                        last_reason: None,
                    });
                }
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        Err(t!("Der Windows-Remotedesktop-Baustein konnte nicht erstellt werden.", "The Windows Remote Desktop component could not be created.").into())
    }

    /// Applies the connection's settings to the control.
    pub fn configure(&self, name: &str, s: &RdpSettings, cred: &EffectiveCredential, area: (i32, i32)) {
        let c = &self.control;
        if !c.put("Server", Var::str(s.server.trim())) {
            crate::embed::log_line("RDP: Server konnte nicht gesetzt werden");
        }
        // Only with a stored password is the stored user given as well. Without one
        // Windows uses the sign-in it has saved for this computer (as its own Remote
        // Desktop does) or asks; a user name alone would keep it from finding that.
        let (domain, user) = split_user(&cred.username);
        if !cred.password.is_empty() {
            if !user.is_empty() {
                c.put("UserName", Var::str(&user));
            }
            if !domain.is_empty() {
                c.put("Domain", Var::str(&domain));
            }
        }
        // `RC_RDP_STEP` stops the configuration after a number of steps (fault finding).
        let step: u32 = std::env::var("RC_RDP_STEP").ok().and_then(|v| v.parse().ok()).unwrap_or(99);
        if step < 1 {
            return;
        }
        let (w, h) = if s.desktop_width > 0 && s.desktop_height > 0 {
            (s.desktop_width as i32, s.desktop_height as i32)
        } else {
            (area.0.max(200), area.1.max(200))
        };
        let (w, h) = ((w.clamp(200, 8192)) & !1, h.clamp(200, 8192));
        c.put("DesktopWidth", Var::i4(w));
        c.put("DesktopHeight", Var::i4(h));
        c.put("ColorDepth", Var::i4(s.snapped_color_depth() as i32));
        c.put("ConnectingText", Var::str(&tf!("Verbinde mit {name} …", "Connecting to {name} …")));
        c.put("DisconnectedText", Var::str(t!("Getrennt", "Disconnected")));
        c.put("ConnectedStatusText", Var::str(name));

        if step < 2 {
            return;
        }
        if let Some(a) = c.newest(&[
            "AdvancedSettings9",
            "AdvancedSettings8",
            "AdvancedSettings7",
            "AdvancedSettings6",
            "AdvancedSettings5",
            "AdvancedSettings4",
            "AdvancedSettings3",
            "AdvancedSettings2",
        ]) {
            a.put("RDPPort", Var::i4(s.port as i32));
            a.put("EnableCredSspSupport", Var::bool(s.nla));
            a.put("Compress", Var::i4(s.compression as i32));
            a.put("SmartSizing", Var::bool(s.smart_sizing));
            a.put("DisplayConnectionBar", Var::bool(!s.hide_connection_bar));
            a.put("PinConnectionBar", Var::bool(s.pin_connection_bar));
            a.put("ConnectionBarText", Var::str(name));
            a.put("AuthenticationLevel", Var::i4(s.authentication_level as i32));
            a.put("EnableAutoReconnect", Var::bool(s.auto_reconnect));
            a.put("MaxReconnectAttempts", Var::i4(s.max_reconnect_attempts as i32));
            if s.keep_alive_interval > 0 {
                a.put("keepAliveInterval", Var::i4((s.keep_alive_interval * 1000) as i32));
            }
            a.put("PerformanceFlags", Var::i4(s.performance_flags()));
            a.put("BitmapPersistence", Var::i4(s.bitmap_caching as i32));
            a.put("BandwidthDetection", Var::bool(s.bandwidth_detection));
            if s.network_connection_type > 0 {
                a.put("NetworkConnectionType", Var::i4(s.network_connection_type as i32));
            }
            a.put("RedirectPrinters", Var::bool(s.redirect_printers));
            a.put("RedirectClipboard", Var::bool(s.redirect_clipboard));
            a.put("RedirectSmartCards", Var::bool(s.redirect_smartcards));
            a.put("RedirectPorts", Var::bool(s.redirect_ports));
            a.put("RedirectDevices", Var::bool(s.redirect_devices));
            a.put("RedirectPOSDevices", Var::bool(s.redirect_pos_devices));
            a.put("RedirectDrives", Var::bool(s.redirect_drives));
            a.put("AudioCaptureRedirectionMode", Var::bool(s.audio_capture));
            a.put("ConnectToAdministerServer", Var::bool(s.console_session));
            a.put("PublicMode", Var::bool(s.public_mode));
            a.put("GrabFocusOnConnect", Var::bool(s.focus_on_connect));
            a.put("allowBackgroundInput", Var::i4(s.background_input as i32));
            a.put("EnableWindowsKey", Var::i4(s.windows_keys as i32));
            a.put("AcceleratorPassthrough", Var::i4(s.accelerator_passthrough as i32));
            a.put("RelativeMouseMode", Var::bool(false));
            if !s.load_balance_info.trim().is_empty() {
                a.put("LoadBalanceInfo", Var::str(s.load_balance_info.trim()));
            }
            if !s.keyboard_layout.trim().is_empty() {
                a.put("KeyBoardLayoutStr", Var::str(s.keyboard_layout.trim()));
            }
            a.put("EnableHardwareMode", Var::bool(s.hardware_mode));
            a.put("singleConnectionTimeout", Var::i4(s.tcp_connect_timeout as i32));
        }

        if step < 3 {
            return;
        }
        if let Some(sec) = c.newest(&["SecuredSettings3", "SecuredSettings2", "SecuredSettings"]) {
            if !s.start_program.trim().is_empty() {
                sec.put("StartProgram", Var::str(s.start_program.trim()));
                sec.put("WorkDir", Var::str(s.work_dir.trim()));
            }
            sec.put("AudioRedirectionMode", Var::i4(s.audio_mode.code()));
            sec.put("KeyboardHookMode", Var::i4(if s.windows_keys { 2 } else { 0 }));
        }

        if s.gateway_usage > 0 && !s.gateway_host.trim().is_empty() {
            if let Some(t) = c.newest(&["TransportSettings4", "TransportSettings3", "TransportSettings2", "TransportSettings"]) {
                t.put("GatewayHostname", Var::str(s.gateway_host.trim()));
                t.put("GatewayUsageMethod", Var::i4(s.gateway_usage as i32));
                t.put("GatewayProfileUsageMethod", Var::i4(1));
                t.put("GatewayCredsSource", Var::i4(4));
                t.put("GatewayCredSharing", Var::i4(s.gateway_credential_sharing as i32));
                let (gu, gp) = if s.gateway_credential_sharing {
                    (cred.username.clone(), cred.password.clone())
                } else {
                    (s.gateway_username.clone(), s.gateway_password.clone())
                };
                if !gu.is_empty() {
                    t.put("GatewayUsername", Var::str(&gu));
                }
                if !gp.is_empty() {
                    t.put("GatewayPassword", Var::str(&gp));
                }
            }
        }

        if step < 4 {
            return;
        }
        unsafe {
            if let Some(ext) = query(c.0, &IID_EXTENDED_SETTINGS) {
                let put = |n: &str, v: bool| {
                    let name: Vec<u16> = n.encode_utf16().chain(Some(0)).collect();
                    let var = Var::bool(v);
                    (vtbl::<ExtendedSettingsVtbl>(ext).put_property)(ext, name.as_ptr(), &var);
                };
                if s.disable_udp {
                    put("DisableUDPTransport", true);
                }
                if s.restricted_admin {
                    put("RestrictedLogon", true);
                    put("DisableCredentialsDelegation", true);
                } else if s.remote_guard {
                    put("DisableCredentialsDelegation", true);
                    put("RedirectedAuthentication", true);
                }
                release(ext);
            }
            if !cred.password.is_empty() {
                if let Some(ns) = query(c.0, &IID_NON_SCRIPTABLE) {
                    let pw = BSTR::from(cred.password.as_str());
                    (vtbl::<NonScriptableVtbl>(ns).put_clear_text_password)(ns, pw.as_ptr());
                    release(ns);
                }
            }
        }
    }

    /// What the control says it will bring along, read back after `configure`.
    pub fn readback(&self) -> String {
        let mut out = vec![format!("Steuerelement {} Version {}", self.control_name, self.version().unwrap_or_default())];
        if let Some(a) = self.control.newest(&["AdvancedSettings9", "AdvancedSettings8", "AdvancedSettings7", "AdvancedSettings6", "AdvancedSettings5", "AdvancedSettings4", "AdvancedSettings3", "AdvancedSettings2"]) {
            for name in ["RedirectClipboard", "RedirectDrives", "RedirectSmartCards", "RedirectPrinters", "RedirectDevices", "RedirectPorts", "EnableCredSspSupport", "SmartSizing", "AuthenticationLevel", "RDPPort"] {
                let v = a.get_i32(name).map(|v| v.to_string()).unwrap_or_else(|| t!("nicht lesbar", "not readable").into());
                out.push(format!("  {name} = {v}"));
            }
        }
        out.join("
")
    }

    /// Call before `connect`: `top` is our main window.
    pub fn settle_dialogs(&self, top: isize, ask_sign_in: bool) {
        let text = unsafe { settle_dialogs(self.control.0, HWND(top as *mut c_void), ask_sign_in) };
        crate::embed::log_line(&format!("RDP {text}"));
    }

    /// True while Windows asks whether to trust the computer – and sees to it that the
    /// question is on the screen: Windows shows such a dialog only once no message waits
    /// for the program, which never happens while something in our window keeps moving.
    /// The main window is blocked by then, so an unseen question looks like a hang.
    pub fn question_shown(&self, top: isize) -> bool {
        if !self.events.lock().map(|e| e.question).unwrap_or(false) {
            return false;
        }
        unsafe {
            let main = HWND(top as *mut c_void);
            let dialog = GetLastActivePopup(main);
            if dialog != main && !dialog.is_invalid() && !IsWindowVisible(dialog).as_bool() {
                let mut class = [0u16; 16];
                let n = GetClassNameW(dialog, &mut class).max(0) as usize;
                if String::from_utf16_lossy(&class[..n]) == "#32770" {
                    let _ = ShowWindow(dialog, SW_SHOW);
                    crate::embed::log_line("RDP Zertifikatsfrage sichtbar gemacht");
                }
            }
        }
        true
    }

    pub fn connect(&mut self) -> bool {
        self.last_reason = None;
        *self.events.lock().unwrap() = Events::default();
        let ok = self.control.call("Connect", vec![]);
        crate::embed::log_line(&format!("RDP Connect: {}", if ok { "gestartet" } else { "abgelehnt" }));
        ok
    }

    pub fn disconnect(&self) {
        self.control.call("Disconnect", vec![]);
    }

    pub fn state(&mut self) -> State {
        let s = match self.control.get_i32("Connected") {
            Some(1) => State::Connected,
            Some(2) => State::Connecting,
            _ => State::Disconnected,
        };
        if s == State::Connected {
            self.ever_connected = true;
        }
        s
    }

    /// The control's own text for the last disconnect, when it has one.
    pub fn disconnect_reason(&mut self) -> Option<String> {
        let code = self.control.get_i32("ExtendedDisconnectReason").unwrap_or(0);
        let (disc, fatal, logon) = {
            let e = self.events.lock().unwrap();
            (e.disconnected, e.fatal, e.logon_error)
        };
        crate::embed::log_line(&tf!("RDP getrennt: Grund {disc:?}, erweitert {code}, schwerer Fehler {fatal:?}, Anmeldefehler {logon:?}", "RDP disconnected: reason {disc:?}, extended {code}, fatal error {fatal:?}, logon error {logon:?}"));
        self.last_code = disc;
        if let Some(d) = disc.filter(|d| !matches!(d, 0 | 1 | 2) || !self.ever_connected) {
            // The control's own words for the reason, when it has some.
            let own = self
                .control
                .id("GetErrorDescription")
                .and_then(|_| {
                    let mut args = vec![Var::i4(d), Var::i4(code)];
                    self.control.invoke("GetErrorDescription", DISPATCH_METHOD, &mut args).ok()
                })
                .and_then(|mut v| {
                    let s = v.as_string();
                    v.clear();
                    s
                })
                .filter(|s| !s.trim().is_empty());
            let text = match (reason_text(d), own) {
                (Some(t), _) => tf!("{t} (Grund {d})", "{t} (reason {d})"),
                (None, Some(o)) => tf!("{} (Grund {d})", "{} (reason {d})", o.trim()),
                (None, None) => tf!("Die Verbindung wurde getrennt (Grund {d}).", "The connection was disconnected (reason {d})."),
            };
            self.last_reason = Some(text.clone());
            return Some(text);
        }
        // GetErrorDescription needs the disconnect reason from the control's event, which
        // isn't listened to here; with 0 it only ever says "an error occurred". The extended
        // reason has a documented meaning of its own, so that is shown instead.
        let known = extended_reason_text(code);
        crate::embed::log_line(&tf!("RDP-Steuerelement getrennt, ExtendedDisconnectReason {code}", "RDP control disconnected, ExtendedDisconnectReason {code}"));
        if let Some(t) = known {
            self.last_reason = Some(t.clone());
            return Some(t);
        }
        if code == 0 {
            return None;
        }
        let text = self
            .control
            .id("GetErrorDescription")
            .and_then(|_| {
                let mut args = vec![Var::i4(0), Var::i4(code)];
                self.control.invoke("GetErrorDescription", DISPATCH_METHOD, &mut args).ok()
            })
            .and_then(|mut v| {
                let s = v.as_string();
                v.clear();
                s
            })
            .filter(|s| !s.trim().is_empty());
        self.last_reason = text.clone();
        text
    }

    pub fn full_screen(&self, on: bool) {
        self.control.put("FullScreen", Var::bool(on));
    }

    /// Tells a running session the visible area changed (dynamic resolution).
    pub fn update_resolution(&self, w: i32, h: i32) -> bool {
        self.control.call(
            "UpdateSessionDisplaySettings",
            vec![Var::i4(w), Var::i4(h), Var::i4(w), Var::i4(h), Var::i4(0), Var::i4(100), Var::i4(100)],
        )
    }

    pub fn reconnect_with_size(&self, w: i32, h: i32) -> bool {
        let mut args = vec![Var::i4(w), Var::i4(h)];
        self.control.invoke("Reconnect", DISPATCH_METHOD, &mut args).is_ok()
    }

    pub fn version(&self) -> Option<String> {
        self.control.get_string("Version")
    }

    /// Moves the session window over the tab (physical pixels) and shows or hides it.
    pub fn place(&mut self, rect: (i32, i32, i32, i32), visible: bool) {
        unsafe {
            if visible && rect != self.rect {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), rect.0, rect.1, rect.2, rect.3, SWP_NOACTIVATE);
                self.rect = rect;
            }
            if visible != self.visible {
                let _ = ShowWindow(self.hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
                self.visible = visible;
            }
        }
    }

    pub fn size(&self) -> (i32, i32) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        (r.right - r.left, r.bottom - r.top)
    }
}

impl Drop for EmbeddedSession {
    fn drop(&mut self) {
        if self.control.get_i32("Connected").unwrap_or(0) != 0 {
            self.disconnect();
        }
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// What ExtendedDisconnectReason codes mean (Microsoft's ExtendedDisconnectReasonCode list).
fn extended_reason_text(code: i32) -> Option<String> {
    let t = match code {
        1 => t!("Die Sitzung wurde vom Programm getrennt.", "The session was disconnected by the program."),
        2 => t!("Abgemeldet.", "Signed out."),
        3 => t!("Die Sitzung war zu lange untätig.", "The session was idle for too long."),
        4 => t!("Die Anmeldung hat zu lange gedauert.", "Login took too long."),
        5 => t!("Eine andere Verbindung hat diese Sitzung übernommen.", "Another connection has taken over this session."),
        6 => t!("Dem entfernten Rechner fehlt Arbeitsspeicher.", "The remote computer is out of memory."),
        7 => t!("Der entfernte Rechner hat die Verbindung abgelehnt.", "The remote computer rejected the connection."),
        9 => t!("Diesem Konto fehlt die Berechtigung für Remotedesktop (Gruppe „Remotedesktopbenutzer“).", "This account lacks permission for Remote Desktop (group “Remote Desktop Users”)."),
        11 => t!("Vom Benutzer abgemeldet.", "Logged off by the user."),
        12..=15 | 256..=279 => t!("Lizenzproblem auf dem entfernten Rechner (Remotedesktop-Lizenzen).", "Licensing problem on the remote computer (Remote Desktop licenses)."),
        _ => return None,
    };
    Some(format!("{t} (Code {code})"))
}

/// `DOMAIN\user` → (DOMAIN, user); `user@domain` stays whole as the user name.
pub fn split_user(full: &str) -> (String, String) {
    match full.split_once('\\') {
        Some((d, u)) => (d.to_string(), u.to_string()),
        None => (String::new(), full.to_string()),
    }
}

/// Username and password for one connection.
#[derive(Clone, Debug, Default)]
pub struct EffectiveCredential {
    pub username: String,
    pub password: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioMode {
    ThisComputer,
}

impl AudioMode {
    pub fn code(self) -> i32 {
        0
    }
}

/// The RDP options this program sets, with common defaults and what the person asked for: clipboard, drives, smart cards (YubiKey)
/// and devices come along.
#[derive(Clone, Debug)]
pub struct RdpSettings {
    pub server: String,
    pub port: u16,
    pub color_depth: u32,
    pub desktop_width: u32,
    pub desktop_height: u32,
    pub smart_sizing: bool,
    pub smart_reconnect: bool,
    pub pin_connection_bar: bool,
    pub hide_connection_bar: bool,
    pub start_program: String,
    pub work_dir: String,
    pub audio_mode: AudioMode,
    pub audio_capture: bool,
    pub redirect_printers: bool,
    pub redirect_clipboard: bool,
    pub redirect_smartcards: bool,
    pub redirect_ports: bool,
    pub redirect_devices: bool,
    pub redirect_pos_devices: bool,
    pub redirect_drives: bool,
    pub network_connection_type: u32,
    pub bitmap_caching: bool,
    pub bandwidth_detection: bool,
    pub hardware_mode: bool,
    pub windows_keys: bool,
    pub accelerator_passthrough: bool,
    pub keyboard_layout: String,
    pub gateway_usage: u32,
    pub gateway_host: String,
    pub gateway_credential_sharing: bool,
    pub gateway_username: String,
    pub gateway_password: String,
    pub console_session: bool,
    pub nla: bool,
    pub compression: bool,
    pub auto_reconnect: bool,
    pub max_reconnect_attempts: u32,
    pub authentication_level: u32,
    pub public_mode: bool,
    pub restricted_admin: bool,
    pub remote_guard: bool,
    pub disable_udp: bool,
    pub load_balance_info: String,
    pub keep_alive_interval: u32,
    pub background_input: bool,
    pub focus_on_connect: bool,
    pub tcp_connect_timeout: u32,
}

/// AuthenticationLevel 2: a computer that can't prove who it is (its certificate isn't
/// trusted here) gets the password only after the person said yes in Windows' own
/// question. (NLA's handshake runs before the question; that order is Windows' own.)
/// 0 would connect without a word, 1 refuses every self-signed certificate.
const ASK_WHEN_UNPROVEN: u32 = 2;

impl Default for RdpSettings {
    fn default() -> Self {
        Self {
            server: String::new(),
            port: 3389,
            color_depth: 32,
            desktop_width: 0,
            desktop_height: 0,
            smart_sizing: false,
            smart_reconnect: true,
            pin_connection_bar: true,
            hide_connection_bar: false,
            start_program: String::new(),
            work_dir: String::new(),
            audio_mode: AudioMode::ThisComputer,
            audio_capture: false,
            redirect_printers: false,
            redirect_clipboard: true,
            redirect_smartcards: true,
            redirect_ports: false,
            redirect_devices: true,
            redirect_pos_devices: false,
            redirect_drives: true,
            network_connection_type: 0,
            bitmap_caching: true,
            bandwidth_detection: true,
            hardware_mode: false,
            windows_keys: true,
            accelerator_passthrough: true,
            keyboard_layout: String::new(),
            gateway_usage: 0,
            gateway_host: String::new(),
            gateway_credential_sharing: false,
            gateway_username: String::new(),
            gateway_password: String::new(),
            console_session: false,
            nla: true,
            compression: true,
            auto_reconnect: true,
            max_reconnect_attempts: 3,
            authentication_level: ASK_WHEN_UNPROVEN,
            public_mode: false,
            restricted_admin: false,
            remote_guard: false,
            disable_udp: false,
            load_balance_info: String::new(),
            keep_alive_interval: 0,
            background_input: false,
            focus_on_connect: true,
            tcp_connect_timeout: 15,
        }
    }
}

impl RdpSettings {
    /// `RC_RDP_OFF` (a list of words) switches parts off, to find what a server trips over.
    pub fn for_test(mut s: RdpSettings) -> RdpSettings {
        let off = std::env::var("RC_RDP_OFF").unwrap_or_default();
        let has = |w: &str| off.split(',').any(|x| x.trim() == w);
        if has("redirect") {
            s.redirect_clipboard = false;
            s.redirect_smartcards = false;
            s.redirect_devices = false;
            s.redirect_drives = false;
        }
        if has("drives") {
            s.redirect_drives = false;
            s.redirect_devices = false;
        }
        if has("nla") {
            s.nla = false;
        }
        if has("keys") {
            s.windows_keys = false;
            s.accelerator_passthrough = false;
        }
        if has("reconnect") {
            s.auto_reconnect = false;
        }
        if has("timeout") {
            s.tcp_connect_timeout = 0;
        }
        if has("bandwidth") {
            s.bandwidth_detection = false;
        }
        s
    }

    /// All visual effects allowed: only font smoothing (0x80) and composition (0x100) set.
    pub fn performance_flags(&self) -> i32 {
        0x180
    }

    pub fn snapped_color_depth(&self) -> u32 {
        match self.color_depth {
            8 | 15 | 16 | 24 => self.color_depth,
            _ => 32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A computer that can't prove who it is gets no password without the person's yes.
    /// (The control does not give the value back; that it works shows in its event 18.)
    #[test]
    fn an_unproven_computer_is_asked_about() {
        assert_eq!(RdpSettings::default().authentication_level, 2);
        assert_eq!(RdpSettings::for_test(RdpSettings::default()).authentication_level, 2);
    }

    /// "No" to the question ends the tab with a reason a person understands, and does not
    /// open the sign-in form again (which would lead straight back to the same computer).
    #[test]
    fn no_to_the_question_is_no_refused_sign_in() {
        assert!(reason_text(263).is_some_and(|t| t.contains("vertraut") || t.contains("trusted")));
        assert!(!is_sign_in_reason(263));
    }
}
