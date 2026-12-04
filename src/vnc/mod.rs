//! VNC for Remotes! Commander:
//! a host's VNC settings, starting RealVNC Connect, and a viewer that shows the screen
//! inside a tab. Added here: Apple's own sign-in (RFB security type 30) for a Mac's
//! Screen Sharing / Remote Management, with the Mac's user name and password.

pub mod ard;
pub mod des;
pub mod keysym;
pub mod mslogon;
pub mod realvnc;
pub mod rfb;
pub mod settings;
pub mod ultravnc;
pub mod viewer;
