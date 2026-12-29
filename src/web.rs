//! A host's web page in a tab: Proxmox, a backup server, a router. On Windows the page
//! is shown by Windows' own WebView2 as a child of our window; the stored sign-in is
//! filled into the page's form. Elsewhere the page opens in the system's browser.
//!
//! The sign-in only ever goes to the page it was stored for (same scheme, host and
//! port); on any other page the script does nothing.

use crate::model::WebLogin;

/// The script that fills the sign-in form. It runs on every page of the tab and checks
/// the page's origin first. Pressing the button happens at most once per tab
/// (sessionStorage), so a wrong password can't lock the account by trying again and again.
pub fn login_script(w: &WebLogin) -> String {
    if !w.fill || (w.username.is_empty() && w.password.is_empty()) {
        return String::new();
    }
    let js = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(function() {{
  var ORIGIN = {origin}, USER = {user}, PASS = {pass}, SUBMIT = {submit};
  if (location.origin.toLowerCase() !== ORIGIN) return;
  if (window.top !== window) return;
  function visible(e) {{
    if (!e || e.disabled || e.readOnly) return false;
    var r = e.getBoundingClientRect();
    return r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== 'hidden';
  }}
  function put(e, v) {{
    var d = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value');
    e.focus();
    d.set.call(e, v);
    ['input', 'change', 'keyup'].forEach(function(n) {{ e.dispatchEvent(new Event(n, {{ bubbles: true }})); }});
  }}
  function userField(pw) {{
    var all = Array.prototype.slice.call(document.querySelectorAll('input'));
    var cand = all.filter(function(e) {{
      var t = (e.type || 'text').toLowerCase();
      return visible(e) && (t === 'text' || t === 'email' || t === 'tel' || t === '');
    }});
    var named = cand.filter(function(e) {{
      return /user|login|name|mail|account|benutzer|konto/i.test((e.name || '') + ' ' + (e.id || '') + ' ' + (e.autocomplete || ''));
    }});
    if (named.length) return named[0];
    var before = cand.filter(function(e) {{ return e.compareDocumentPosition(pw) & Node.DOCUMENT_POSITION_FOLLOWING; }});
    return before.length ? before[before.length - 1] : null;
  }}
  function button(pw) {{
    var form = pw.form || pw.closest('form') || document;
    var b = form.querySelector('button[type=submit], input[type=submit]');
    if (b && visible(b)) return b;
    var all = Array.prototype.slice.call(document.querySelectorAll('button, a.x-btn, [role=button], input[type=button]'));
    var hit = all.filter(function(e) {{
      return visible(e) && /^(anmelden|login|log in|sign in|einloggen|weiter)$/i.test((e.innerText || e.value || '').trim());
    }});
    return hit.length ? hit[0] : null;
  }}
  var tries = 0, done = false;
  function attempt() {{
    if (done || tries++ > 60) return;
    var pws = Array.prototype.slice.call(document.querySelectorAll('input[type=password]')).filter(visible);
    if (!pws.length) {{ setTimeout(attempt, 500); return; }}
    var pw = pws[0];
    var u = userField(pw);
    if (u && USER && !u.value) put(u, USER);
    if (PASS && !pw.value) put(pw, PASS);
    done = true;
    if (!SUBMIT || !PASS) return;
    var key = 'rc-signin-' + ORIGIN;
    try {{
      if (sessionStorage.getItem(key)) return;
      sessionStorage.setItem(key, '1');
    }} catch (e) {{ return; }}
    setTimeout(function() {{
      var b = button(pw);
      if (b) {{ b.click(); return; }}
      pw.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true }}));
      if (pw.form && pw.form.requestSubmit) pw.form.requestSubmit();
    }}, 350);
  }}
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', attempt); else attempt();
}})();"#,
        origin = js(&w.origin()),
        user = js(w.username.trim()),
        pass = js(&w.password),
        submit = if w.submit { "true" } else { "false" },
    )
}

/// Opens the page in the system's browser (the other way, and everywhere but Windows).
pub fn open_in_browser(url: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let mut c = std::process::Command::new(crate::app::windows_shell_path("rundll32.exe"));
        c.args(["url.dll,FileProtocolHandler", url]);
        c.spawn().map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn().map(|_| ())
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(url).spawn().map(|_| ())
    }
}

/// Our window (Windows: its handle; Mac: its view), set once by the frame loop. The
/// web pages become children of it.
pub static PARENT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn parent() -> isize {
    PARENT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Gives the keyboard back to our own window. A web page, a Remote Desktop control or
/// another program's window inside a tab takes the keyboard when it is clicked, and
/// kept it after its tab was hidden: the terminal shown instead got no keys any more.
pub fn focus_main_window() {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
        let p = parent();
        if p != 0 && focus_fix() {
            let main = HWND(p as *mut core::ffi::c_void);
            unsafe {
                if GetFocus() != main {
                    let before = GetFocus();
                    let res = SetFocus(Some(main));
                    if std::env::var_os("RC_FOCUS_TRACE").is_some() {
                        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
                        eprintln!("[fokus] vorher={before:?} main={main:?} SetFocus={res:?} danach={:?} vordergrund={:?} aktiv={:?}", GetFocus(), GetForegroundWindow(), windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow());
                    }
                }
            }
        }
    }
}

/// Whether our own window has the keyboard (Windows; for `--focus-test`).
pub fn main_window_has_focus() -> Option<bool> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
        let p = parent();
        if p == 0 {
            return None;
        }
        Some(unsafe { GetFocus() } == HWND(p as *mut core::ffi::c_void))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Who has the keyboard, for the trace of `--focus-test`.
pub fn focus_state() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus};
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        unsafe {
            let name = |h: windows::Win32::Foundation::HWND| {
                let mut buf = [0u16; 128];
                let n = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(h, &mut buf);
                let mut t = [0u16; 128];
                let m = windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(h, &mut t);
                format!("{:?}[{} / {}]", h.0, String::from_utf16_lossy(&buf[..n.max(0) as usize]), String::from_utf16_lossy(&t[..m.max(0) as usize]))
            };
            format!("fokus={} aktiv={} vordergrund={} main={:#x}", name(GetFocus()), name(GetActiveWindow()), name(GetForegroundWindow()), parent())
        }
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

/// `RC_NO_FOCUS_FIX=1` switches the hand-back off, to show the fault in `--focus-test`.
fn focus_fix() -> bool {
    std::env::var_os("RC_NO_FOCUS_FIX").is_none()
}

/// Whether this system shows web pages inside a tab.
pub const IN_TAB: bool = cfg!(any(windows, target_os = "macos"));

/// What the page reports back between frames.
#[derive(Default)]
pub struct PageState {
    pub title: String,
    pub url: String,
    pub loading: bool,
    /// The certificate this device remembers for the page (SHA-256), if any.
    pub cert_known: Option<String>,
    /// A certificate seen for the first time: to be remembered.
    pub cert_new: Option<String>,
    /// The page showed another certificate than the remembered one: (remembered, shown).
    /// The page was not loaded.
    pub cert_changed: Option<(String, String)>,
}

/// What to do with a certificate the browser doesn't accept by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertVerdict {
    /// Not the stored page, or the page isn't allowed its own certificate: the
    /// browser's own refusal stands.
    NotOurs,
    /// The stored page, seen for the first time: accept and remember.
    Remember,
    /// The stored page with the certificate remembered for it: accept.
    Known,
    /// The stored page with another certificate: don't load, ask.
    Changed,
}

/// The decision for one request. Only the page stored in the host (same host and
/// port, https) may bring its own certificate – not whatever else a page loads or
/// links to –, and only the certificate this device has seen for it before.
pub fn cert_verdict(login: &WebLogin, request_url: &str, fingerprint: &str, known: Option<&str>) -> CertVerdict {
    if !login.self_signed || fingerprint.is_empty() || !request_url.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        return CertVerdict::NotOurs;
    }
    let same = match (crate::check::web_target(&login.origin()), crate::check::web_target(request_url)) {
        (Some(a), Some(b)) => a.0.eq_ignore_ascii_case(&b.0) && a.1 == b.1,
        _ => false,
    };
    if !same || !login.origin().starts_with("https://") {
        return CertVerdict::NotOurs;
    }
    match known {
        None => CertVerdict::Remember,
        Some(k) if k.eq_ignore_ascii_case(fingerprint) => CertVerdict::Known,
        Some(_) => CertVerdict::Changed,
    }
}

/// SHA-256 of a certificate given as PEM text, in hex. None if that isn't one.
pub fn pem_fingerprint(pem: &str) -> Option<String> {
    use base64::prelude::{BASE64_STANDARD, Engine as _};
    use sha2::{Digest, Sha256};
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).flat_map(|l| l.chars()).filter(|c| !c.is_whitespace()).collect();
    let der = BASE64_STANDARD.decode(body).ok().filter(|d| !d.is_empty())?;
    Some(Sha256::digest(&der).iter().map(|b| format!("{b:02x}")).collect())
}

/// A fingerprint in groups of four, easier to compare by eye.
pub fn fingerprint_groups(hex: &str) -> String {
    hex.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
}

/// Has WebView2 ask us about every certificate it doesn't accept, and answers with
/// `cert_verdict`. This replaces the browser switch that ignored every certificate
/// error of every page in the profile.
#[cfg(windows)]
fn watch_certificate(view: &wry::WebView, login: &WebLogin, state: std::sync::Arc<std::sync::Mutex<PageState>>, ctx: eframe::egui::Context) -> Result<(), String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW, COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL,
        COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_DEFAULT, ICoreWebView2_14,
    };
    use webview2_com::{ServerCertificateErrorDetectedEventHandler, take_pwstr};
    use windows::core::{Interface, PWSTR};
    use wry::WebViewExtWindows;
    let core: ICoreWebView2_14 = view.webview().cast().map_err(|e| e.to_string())?;
    let login = login.clone();
    let handler = ServerCertificateErrorDetectedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let (url, fingerprint) = unsafe {
            let mut uri = PWSTR::null();
            args.RequestUri(&mut uri)?;
            let mut pem = PWSTR::null();
            args.ServerCertificate()?.ToPemEncoding(&mut pem)?;
            (take_pwstr(uri), pem_fingerprint(&take_pwstr(pem)).unwrap_or_default())
        };
        let action = {
            let mut s = state.lock().unwrap();
            match cert_verdict(&login, &url, &fingerprint, s.cert_known.as_deref()) {
                CertVerdict::NotOurs => COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_DEFAULT,
                CertVerdict::Known => COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW,
                CertVerdict::Remember => {
                    s.cert_known = Some(fingerprint.clone());
                    s.cert_new = Some(fingerprint);
                    COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW
                }
                CertVerdict::Changed => {
                    s.cert_changed = Some((s.cert_known.clone().unwrap_or_default(), fingerprint));
                    COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL
                }
            }
        };
        unsafe { args.SetAction(action)? };
        ctx.request_repaint();
        Ok(())
    }));
    let mut token = 0i64;
    unsafe { core.add_ServerCertificateErrorDetected(&handler, &mut token) }.map_err(|e| e.to_string())
}

/// The Mac's counterpart of `watch_certificate`. WebKit asks the web view's navigation
/// delegate about every server certificate; for the stored page this answers with
/// `cert_verdict`, for everything else WebKit's own decision stands. wry's delegate
/// doesn't answer that question, so the answer is added to its class once, and each
/// web view is told which page it shows.
#[cfg(target_os = "macos")]
mod mac_cert {
    use super::{CertVerdict, PageState, WebLogin, cert_verdict};
    use objc2::encode::{Encoding, RefEncode};
    use objc2::runtime::{AnyClass, AnyObject, Sel};
    use objc2::{class, msg_send, sel};
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::{Arc, Mutex};

    #[repr(C)]
    struct SecTrust([u8; 0]);
    unsafe impl RefEncode for SecTrust {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__SecTrust", &[]));
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecTrustEvaluateWithError(trust: *mut SecTrust, error: *mut *const c_void) -> bool;
        fn SecTrustGetCertificateCount(trust: *mut SecTrust) -> isize;
        fn SecTrustGetCertificateAtIndex(trust: *mut SecTrust, ix: isize) -> *const c_void;
        fn SecCertificateCopyData(cert: *const c_void) -> *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        fn CFDataGetLength(data: *const c_void) -> isize;
        fn CFRelease(cf: *const c_void);
    }

    /// NSURLSessionAuthChallengeDisposition.
    const USE_CREDENTIAL: isize = 0;
    const DEFAULT_HANDLING: isize = 1;
    const CANCEL: isize = 2;

    type Handler = block2::Block<dyn Fn(isize, *mut AnyObject)>;

    /// A web view (by its address) and the page stored for it.
    struct Watch {
        view: usize,
        login: WebLogin,
        state: Arc<Mutex<PageState>>,
        ctx: eframe::egui::Context,
    }

    static WATCHED: Mutex<Vec<Watch>> = Mutex::new(Vec::new());

    fn address(view: &wry::WebView) -> *mut AnyObject {
        use wry::WebViewExtMacOS;
        objc2::rc::Retained::as_ptr(&view.webview()) as *mut AnyObject
    }

    pub(super) fn watch(view: &wry::WebView, login: &WebLogin, state: Arc<Mutex<PageState>>, ctx: eframe::egui::Context) -> Result<(), String> {
        let web_view = address(view);
        unsafe {
            let delegate: *mut AnyObject = msg_send![web_view, navigationDelegate];
            if delegate.is_null() {
                return Err(t!("die Webansicht hat keinen Navigations-Delegaten", "the web view has no navigation delegate").into());
            }
            let class: *const AnyClass = (*delegate).class();
            let answer: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject, *mut Handler) = challenge;
            let imp: objc2::runtime::Imp = std::mem::transmute(answer);
            // False when the class already answers (a second web view): nothing to do.
            let _ = objc2::ffi::class_addMethod(
                class as *mut AnyClass,
                sel!(webView:didReceiveAuthenticationChallenge:completionHandler:),
                imp,
                c"v@:@@@?".as_ptr(),
            );
            // WebKit notes what a delegate answers when it is set: set it once more.
            let nothing: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![web_view, setNavigationDelegate: nothing];
            let _: () = msg_send![web_view, setNavigationDelegate: delegate];
        }
        let mut w = WATCHED.lock().unwrap();
        w.retain(|x| x.view != web_view as usize);
        w.push(Watch { view: web_view as usize, login: login.clone(), state, ctx });
        Ok(())
    }

    pub(super) fn forget(view: &wry::WebView) {
        let web_view = address(view) as usize;
        WATCHED.lock().unwrap().retain(|x| x.view != web_view);
    }

    unsafe extern "C-unwind" fn challenge(_this: *mut AnyObject, _cmd: Sel, web_view: *mut AnyObject, challenge: *mut AnyObject, handler: *mut Handler) {
        let (disposition, credential) = unsafe { decide(web_view, challenge) };
        if let Some(h) = unsafe { handler.as_ref() } {
            h.call((disposition, credential));
        }
    }

    unsafe fn text(s: *mut AnyObject) -> String {
        if s.is_null() {
            return String::new();
        }
        let p: *const c_char = unsafe { msg_send![s, UTF8String] };
        if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
    }

    /// SHA-256 of the server's own certificate (the first of the chain), in hex.
    unsafe fn fingerprint(trust: *mut SecTrust) -> String {
        use sha2::{Digest, Sha256};
        unsafe {
            if SecTrustGetCertificateCount(trust) < 1 {
                return String::new();
            }
            let cert = SecTrustGetCertificateAtIndex(trust, 0);
            if cert.is_null() {
                return String::new();
            }
            let data = SecCertificateCopyData(cert);
            if data.is_null() {
                return String::new();
            }
            let der = std::slice::from_raw_parts(CFDataGetBytePtr(data), CFDataGetLength(data).max(0) as usize);
            let hex = Sha256::digest(der).iter().map(|b| format!("{b:02x}")).collect();
            CFRelease(data);
            hex
        }
    }

    /// Whether the system accepts the certificate by itself (a public one).
    unsafe fn trusted(trust: *mut SecTrust) -> bool {
        let mut error: *const c_void = std::ptr::null();
        let ok = unsafe { SecTrustEvaluateWithError(trust, &mut error) };
        if !error.is_null() {
            unsafe { CFRelease(error) };
        }
        ok
    }

    unsafe fn decide(web_view: *mut AnyObject, challenge: *mut AnyObject) -> (isize, *mut AnyObject) {
        let default = (DEFAULT_HANDLING, std::ptr::null_mut());
        unsafe {
            let space: *mut AnyObject = msg_send![challenge, protectionSpace];
            if space.is_null() || text(msg_send![space, authenticationMethod]) != "NSURLAuthenticationMethodServerTrust" {
                return default;
            }
            let trust: *mut SecTrust = msg_send![space, serverTrust];
            if trust.is_null() {
                return default;
            }
            let watched = WATCHED.lock().unwrap();
            let Some(watch) = watched.iter().find(|x| x.view == web_view as usize) else { return default };
            if !watch.login.self_signed {
                return default;
            }
            let host = text(msg_send![space, host]);
            let port: isize = msg_send![space, port];
            let host = if host.contains(':') { format!("[{host}]") } else { host };
            let url = if port > 0 { format!("https://{host}:{port}/") } else { format!("https://{host}/") };
            let fingerprint = fingerprint(trust);
            let mut s = watch.state.lock().unwrap();
            let verdict = cert_verdict(&watch.login, &url, &fingerprint, s.cert_known.as_deref());
            // Not the stored page, or a certificate the system accepts anyway (renewed
            // every few weeks, nothing to remember): WebKit decides as it always does.
            if verdict == CertVerdict::NotOurs || trusted(trust) {
                return default;
            }
            let answer = match verdict {
                CertVerdict::NotOurs => default,
                CertVerdict::Known => (USE_CREDENTIAL, msg_send![class!(NSURLCredential), credentialForTrust: trust]),
                CertVerdict::Remember => {
                    s.cert_known = Some(fingerprint.clone());
                    s.cert_new = Some(fingerprint);
                    (USE_CREDENTIAL, msg_send![class!(NSURLCredential), credentialForTrust: trust])
                }
                CertVerdict::Changed => {
                    s.cert_changed = Some((s.cert_known.clone().unwrap_or_default(), fingerprint));
                    (CANCEL, std::ptr::null_mut())
                }
            };
            watch.ctx.request_repaint();
            answer
        }
    }
}


pub struct WebTab {
    pub login: WebLogin,
    pub state: std::sync::Arc<std::sync::Mutex<PageState>>,
    pub error: Option<String>,
    #[cfg(any(windows, target_os = "macos"))]
    view: Option<wry::WebView>,
    #[cfg(any(windows, target_os = "macos"))]
    last: Option<(i32, i32, i32, i32, bool)>,
}

impl WebTab {
    pub fn new(login: &WebLogin) -> WebTab {
        WebTab {
            login: login.clone(),
            state: Default::default(),
            error: None,
            #[cfg(any(windows, target_os = "macos"))]
            view: None,
            #[cfg(any(windows, target_os = "macos"))]
            last: None,
        }
    }

    pub fn is_live(&self) -> bool {
        self.error.is_none()
    }

    /// Where the page sits in our window (x, y, width, height in pixels) and whether
    /// it is shown; None before it was created.
    pub fn placed(&self) -> Option<(i32, i32, i32, i32, bool)> {
        #[cfg(any(windows, target_os = "macos"))]
        {
            self.last
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            None
        }
    }

    pub fn url(&self) -> String {
        let u = self.state.lock().unwrap().url.clone();
        if u.is_empty() { self.login.full_url() } else { u }
    }

    pub fn loading(&self) -> bool {
        self.state.lock().unwrap().loading
    }

    /// Places the page over `rect` (pixels in our window), creating it the first time.
    /// `None` hides it: the tab isn't the one shown.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn drive(&mut self, parent: isize, rect: Option<(i32, i32, i32, i32)>, ctx: &eframe::egui::Context) {
        use wry::dpi::{PhysicalPosition, PhysicalSize};
        let Some((x, y, w, h)) = rect else {
            if let Some(v) = &self.view {
                if self.last.is_some_and(|l| l.4) {
                    let _ = v.set_visible(false);
                    // A hidden page must not keep the keyboard (Windows: SetFocus on our
                    // window, Mac: our view becomes first responder again).
                    if focus_fix() {
                        let _ = v.focus_parent();
                    }
                    if let Some(l) = &mut self.last {
                        l.4 = false;
                    }
                }
            }
            return;
        };
        if parent == 0 || self.error.is_some() || w < 8 || h < 8 {
            return;
        }
        let bounds = wry::Rect { position: PhysicalPosition::new(x, y).into(), size: PhysicalSize::new(w as u32, h as u32).into() };
        if self.view.is_none() {
            match self.create(parent, bounds, ctx) {
                Ok(v) => {
                    self.view = Some(v);
                    self.last = Some((x, y, w, h, true));
                }
                Err(e) => self.error = Some(e),
            }
            return;
        }
        let want = (x, y, w, h, true);
        if self.last != Some(want) {
            if let Some(v) = &self.view {
                let _ = v.set_bounds(bounds);
                if !self.last.is_some_and(|l| l.4) {
                    let _ = v.set_visible(true);
                }
            }
            self.last = Some(want);
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn create(&self, parent: isize, bounds: wry::Rect, ctx: &eframe::egui::Context) -> Result<wry::WebView, String> {
        use wry::WebViewBuilder;
        #[cfg(windows)]
        use wry::WebViewBuilderExtWindows;
        // Pages with their own certificate keep the profile of their own they always
        // had (their sign-ins live there). The profile no longer ignores certificate
        // errors as a whole: each one is put to `watch_certificate`.
        let name = if self.login.self_signed { "web-eigenes-zertifikat" } else { "web" };
        let dir = crate::model::data_dir().map(|d| d.join(name));
        let mut context = wry::WebContext::new(dir);
        #[cfg(windows)]
        // SmartScreen (Microsoft's warning about dangerous pages) stays on unless switched off.
        let args = format!("--disable-features=msWebOOUI,msPdfOOUI{}", if crate::safety::now().web_unchecked { ",msSmartScreenProtection" } else { "" });
        let title_state = self.state.clone();
        let load_state = self.state.clone();
        let (c1, c2) = (ctx.clone(), ctx.clone());
        let mut b = WebViewBuilder::new_with_web_context(&mut context)
            .with_url(self.login.full_url())
            .with_bounds(bounds)
            .with_document_title_changed_handler(move |t| {
                title_state.lock().unwrap().title = t;
                c1.request_repaint();
            })
            .with_on_page_load_handler(move |ev, url| {
                let mut s = load_state.lock().unwrap();
                s.loading = matches!(ev, wry::PageLoadEvent::Started);
                s.url = url;
                c2.request_repaint();
            });
        #[cfg(windows)]
        {
            b = b.with_additional_browser_args(args);
        }
        let script = login_script(&self.login);
        if !script.is_empty() {
            b = b.with_initialization_script(script);
        }
        let window = Parent(parent);
        let view = b.build_as_child(&window).map_err(|e| tf!("Die Seite konnte nicht geöffnet werden: {e}", "The page could not be opened: {e}"))?;
        // Before the first answer of the page can arrive: who decides about its certificate.
        #[cfg(windows)]
        if self.login.self_signed {
            watch_certificate(&view, &self.login, self.state.clone(), ctx.clone())
                .map_err(|e| tf!("Das Zertifikat der Seite lässt sich mit diesem WebView2 nicht prüfen ({e}). „Im Browser“ öffnet die Seite im Browser des Systems.", "The site's certificate cannot be verified with this WebView2 ({e}). “In browser” opens the page in the system browser."))?;
        }
        #[cfg(target_os = "macos")]
        if self.login.self_signed {
            mac_cert::watch(&view, &self.login, self.state.clone(), ctx.clone())
                .map_err(|e| tf!("Das Zertifikat der Seite lässt sich hier nicht prüfen ({e}). „Im Browser“ öffnet die Seite im Browser des Systems.", "The site's certificate cannot be verified here ({e}). “In browser” opens the page in the system browser."))?;
        }
        Ok(view)
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    pub fn drive(&mut self, _parent: isize, _rect: Option<(i32, i32, i32, i32)>, _ctx: &eframe::egui::Context) {}

    pub fn reload(&self) {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(v) = &self.view {
            let _ = v.reload();
        }
    }

    pub fn home(&self) {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(v) = &self.view {
            let _ = v.load_url(&self.login.full_url());
        }
    }

    pub fn back(&self) {
        self.run("history.back()");
    }

    pub fn forward(&self) {
        self.run("history.forward()");
    }

    /// Fills the sign-in again, e.g. after signing out.
    pub fn fill_again(&self) {
        let mut l = self.login.clone();
        l.fill = true;
        l.submit = false;
        self.run(&login_script(&l));
    }

    fn run(&self, js: &str) {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(v) = &self.view {
            let _ = v.evaluate_script(js);
        }
        let _ = js;
    }

    pub fn focus(&self) {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(v) = &self.view {
            let _ = v.focus();
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for WebTab {
    fn drop(&mut self) {
        if let Some(v) = &self.view {
            mac_cert::forget(v);
        }
    }
}

/// Our window, for the web view to become a child of.
#[cfg(any(windows, target_os = "macos"))]
struct Parent(isize);

#[cfg(any(windows, target_os = "macos"))]
impl raw_window_handle::HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        #[cfg(windows)]
        let raw = {
            let hwnd = std::num::NonZeroIsize::new(self.0).ok_or(raw_window_handle::HandleError::Unavailable)?;
            raw_window_handle::RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(hwnd))
        };
        #[cfg(target_os = "macos")]
        let raw = {
            let view = std::ptr::NonNull::new(self.0 as *mut std::ffi::c_void).ok_or(raw_window_handle::HandleError::Unavailable)?;
            raw_window_handle::RawWindowHandle::AppKit(raw_window_handle::AppKitWindowHandle::new(view))
        };
        // The window lives as long as the program; the handle is only used during the call.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_is_bound_to_the_page_it_was_stored_for() {
        let w = WebLogin {
            url: "198.51.100.43:8006/#v1:0".into(),
            username: "root@pam".into(),
            password: "a\"b</script>".into(),
            fill: true,
            ..Default::default()
        };
        assert_eq!(w.origin(), "https://198.51.100.43:8006");
        let s = login_script(&w);
        assert!(s.contains("var ORIGIN = \"https://198.51.100.43:8006\""));
        // The password is a JSON string: quotes can't break out of it.
        assert!(s.contains(r#"PASS = "a\"b</script>""#));
        assert!(s.contains("SUBMIT = false"));
    }

    #[test]
    fn nothing_is_filled_unless_asked() {
        let w = WebLogin { url: "http://router".into(), password: "x".into(), ..Default::default() };
        assert!(login_script(&w).is_empty());
    }
}

#[cfg(test)]
mod cert_tests {
    use super::*;

    fn page(url: &str, own: bool) -> WebLogin {
        WebLogin { url: url.into(), self_signed: own, ..Default::default() }
    }

    #[test]
    fn only_the_stored_page_may_bring_its_own_certificate() {
        let pve = page("https://pve.example:8006/", true);
        use CertVerdict::*;
        // First time: remembered. Same one again: fine. Another one: ask.
        assert_eq!(cert_verdict(&pve, "https://pve.example:8006/api2/json", "aa11", None), Remember);
        assert_eq!(cert_verdict(&pve, "https://PVE.example:8006/", "AA11", Some("aa11")), Known);
        assert_eq!(cert_verdict(&pve, "https://pve.example:8006/", "bb22", Some("aa11")), Changed);
        // Anything else the page loads or leads to gets no exception: other host, other port.
        assert_eq!(cert_verdict(&pve, "https://other.example:8006/", "aa11", Some("aa11")), NotOurs);
        assert_eq!(cert_verdict(&pve, "https://pve.example/", "aa11", Some("aa11")), NotOurs);
        assert_eq!(cert_verdict(&pve, "https://pve.example:8006.other.example/", "aa11", None), NotOurs);
        // A page not marked as bringing its own certificate, or no certificate to look at.
        assert_eq!(cert_verdict(&page("https://pve.example:8006/", false), "https://pve.example:8006/", "aa11", None), NotOurs);
        assert_eq!(cert_verdict(&pve, "https://pve.example:8006/", "", None), NotOurs);
        // The standard port, written or not.
        let nas = page("https://nas.example", true);
        assert_eq!(cert_verdict(&nas, "https://nas.example:443/login", "cc33", None), Remember);
    }

    #[test]
    fn the_fingerprint_is_the_sha256_of_the_certificate() {
        // "abc" in a PEM frame: SHA-256("abc") is the well-known test value.
        let pem = "-----BEGIN CERTIFICATE-----\r\nYW\r\nJj\r\n-----END CERTIFICATE-----\r\n";
        assert_eq!(pem_fingerprint(pem).as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert_eq!(pem_fingerprint("-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----"), None);
        assert_eq!(pem_fingerprint("kein Zertifikat!"), None);
        assert_eq!(fingerprint_groups("ba7816bf8f01"), "ba78 16bf 8f01");
    }
}
