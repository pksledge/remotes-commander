//! Windows Hello as the keeper of a key: a key pair that belongs to this Windows user
//! and that Windows uses only after the PIN, the face or the finger. protect.rs has it
//! sign a challenge and makes the key of the app's files from the signature – so the
//! files open through Windows' own confirmation and through nothing else.
//!
//! This is not the consent prompt of lock.rs (`UserConsentVerifier`): that one only
//! answers yes or no and binds nothing. Here the answer is a signature made with a
//! private key that never leaves Windows (the TPM where there is one, else Windows'
//! software store) – without the confirmation there is no signature.
//!
//! Windows only; elsewhere every call says so.

/// Windows Hello has no key pair of ours (any more): the PIN was reset, Hello was set
/// up anew, or the data came from another PC.
#[allow(dead_code)]
pub const GONE: &str = "Der Schlüssel in Windows Hello fehlt (PIN zurückgesetzt, Hello neu eingerichtet oder Daten von einem anderen PC). \
                        Die Daten dieses PCs lassen sich damit nicht mehr öffnen – der Abgleich oder ein Backup bringt sie zurück.";
/// The person closed Windows' prompt.
pub const CANCELED: &str = "Nicht bestätigt.";

#[cfg(windows)]
mod win {
    use super::{CANCELED, GONE};
    use windows::Security::Credentials::{KeyCredential, KeyCredentialCreationOption, KeyCredentialManager, KeyCredentialStatus as S};
    use windows::Security::Cryptography::CryptographicBuffer;
    use windows::core::HSTRING;

    fn init() {
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
    }

    fn text(e: windows::core::Error) -> String {
        tf!("Windows Hello nicht erreichbar: {}", "Windows Hello not reachable: {}", e.message())
    }

    fn refused(status: S) -> String {
        match status {
            S::UserCanceled => crate::i18n::tr(CANCELED).into(),
            S::NotFound => crate::i18n::tr(GONE).into(),
            S::UserPrefersPassword => t!("Windows Hello verlangt hier das Kennwort – bitte in Windows mit PIN, Gesicht oder Finger bestätigen.", "Windows Hello asks for the password here – please confirm in Windows with PIN, face or fingerprint.").into(),
            S::SecurityDeviceLocked => t!("Das Sicherheitsgerät (TPM) ist gesperrt – zu viele Fehlversuche. Bitte warten und erneut versuchen.", "The security device (TPM) is locked – too many failed attempts. Please wait and try again.").into(),
            other => tf!("Windows Hello hat abgelehnt (Status {}).", "Windows Hello declined (status {}).", other.0),
        }
    }

    /// Whether this user has Windows Hello set up (a PIN at least).
    pub fn supported() -> Result<bool, String> {
        init();
        KeyCredentialManager::IsSupportedAsync().and_then(|op| op.join()).map_err(text)
    }

    /// Opens our key pair; asks nothing. `None`: there is none.
    fn open(name: &str) -> Result<Option<KeyCredential>, String> {
        init();
        let found = KeyCredentialManager::OpenAsync(&HSTRING::from(name)).and_then(|op| op.join()).map_err(text)?;
        match found.Status().map_err(text)? {
            S::Success => found.Credential().map(Some).map_err(text),
            S::NotFound => Ok(None),
            other => Err(refused(other)),
        }
    }

    /// Makes sure the key pair exists; creating it brings up Windows' prompt. One that
    /// is there already is kept – other data folders are bound to it.
    pub fn ensure(name: &str) -> Result<(), String> {
        if !supported()? {
            return Err(super::missing().into());
        }
        if open(name)?.is_some() {
            return Ok(());
        }
        bring_prompt_forward();
        let made = KeyCredentialManager::RequestCreateAsync(&HSTRING::from(name), KeyCredentialCreationOption::FailIfExists).and_then(|op| op.join()).map_err(text)?;
        match made.Status().map_err(text)? {
            S::Success | S::CredentialAlreadyExists => Ok(()),
            other => Err(refused(other)),
        }
    }

    /// Has Windows sign `challenge` with our key pair: Windows asks for the PIN, the
    /// face or the finger first, and signs only then.
    pub fn sign(name: &str, challenge: &[u8]) -> Result<Vec<u8>, String> {
        if !supported()? {
            return Err(super::missing().into());
        }
        let key = open(name)?.ok_or_else(|| crate::i18n::tr(GONE).to_string())?;
        let data = CryptographicBuffer::CreateFromByteArray(challenge).map_err(text)?;
        bring_prompt_forward();
        let signed = key.RequestSignAsync(&data).and_then(|op| op.join()).map_err(text)?;
        match signed.Status().map_err(text)? {
            S::Success => {
                let buffer = signed.Result().map_err(text)?;
                let mut bytes = windows::core::Array::<u8>::new();
                CryptographicBuffer::CopyToByteArray(&buffer, &mut bytes).map_err(text)?;
                Ok(bytes.to_vec())
            }
            other => Err(refused(other)),
        }
    }

    /// Removes a key pair (only the one of `--tresor-check`).
    pub fn delete(name: &str) {
        init();
        let _ = KeyCredentialManager::DeleteAsync(&HSTRING::from(name)).and_then(|op| op.join());
    }

    /// Windows' prompt for a key pair belongs to no window of ours and likes to open
    /// behind them: for a few seconds, whenever it shows up, it is brought to the front.
    fn bring_prompt_forward() {
        std::thread::spawn(|| {
            use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow};
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(250));
                if let Ok(prompt) = unsafe { FindWindowW(windows::core::w!("Credential Dialog Xaml Host"), windows::core::PCWSTR::null()) } {
                    if !prompt.is_invalid() {
                        unsafe {
                            let _ = SetForegroundWindow(prompt);
                        }
                        return;
                    }
                }
            }
        });
    }
}

/// Windows Hello is not set up for this user.
#[allow(dead_code)]
pub const NOT_SET_UP: &str = "Windows Hello ist für dieses Windows-Konto nicht eingerichtet. In Windows unter Einstellungen → Konten → Anmeldeoptionen eine PIN \
                              (oder Gesicht/Fingerabdruck) einrichten – bis dahin bleiben die gespeicherten Daten gesperrt.";

/// Windows Hello does not exist in a Remote Desktop session, whatever is set up.
#[allow(dead_code)]
pub const REMOTE: &str = "Windows Hello geht nicht über Remotedesktop. Am PC selbst oder über RustDesk/NoMachine (Konsolensitzung) bestätigen – \
                          dort lässt sich in den Einstellungen auch ein Master-Kennwort für Remotedesktop festlegen.";

/// Why Windows Hello has nothing to offer: the session, or the setup.
#[allow(dead_code)]
pub fn missing() -> &'static str {
    if remote_session() { crate::i18n::tr(REMOTE) } else { crate::i18n::tr(NOT_SET_UP) }
}

/// This is a Remote Desktop session (RDP). `RC_FERNSITZUNG=1` says so for a check at
/// the PC itself.
#[cfg(windows)]
pub fn remote_session() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
    std::env::var("RC_FERNSITZUNG").is_ok_and(|v| v == "1") || unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0
}

#[cfg(not(windows))]
pub fn remote_session() -> bool {
    false
}

#[cfg(windows)]
pub use win::{delete, ensure, sign, supported};

#[cfg(not(windows))]
const ELSEWHERE: &str = "Windows Hello gibt es nur unter Windows.";

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn supported() -> Result<bool, String> {
    Ok(false)
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn ensure(_name: &str) -> Result<(), String> {
    Err(crate::i18n::tr(ELSEWHERE).into())
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn sign(_name: &str, _challenge: &[u8]) -> Result<Vec<u8>, String> {
    Err(crate::i18n::tr(ELSEWHERE).into())
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn delete(_name: &str) {}
