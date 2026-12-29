// rdkern.h – the RustDesk connection core for the iPhone/iPad app (see src/lib.rs).
//
// One session = one connection to a RustDesk peer. Start it, ask for its status a few
// times a second, hand over a password or a 2FA code when asked, copy the newest
// picture and send mouse and keys. No call waits for the network, and every call may
// come from any thread.
#ifndef RDKERN_H
#define RDKERN_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RdkSession RdkSession;

// Where a session stands (rdk_status).
enum {
    RDK_CONNECTING = 0,
    RDK_NEED_PASSWORD = 1,
    RDK_NEED_2FA = 2,
    RDK_NEED_2FA_AGAIN = 3, // the last code was wrong
    RDK_CONNECTED = 4,
    RDK_FAILED = 5,
    RDK_CLOSED = 6, // was connected, then the link ended
};

// Modifier keys, as a bit mask.
enum {
    RDK_SHIFT = 1,
    RDK_CONTROL = 2,
    RDK_ALT = 4,
    RDK_META = 8,
};

// Special keys (RustDesk's own numbers).
enum {
    RDK_KEY_BACKSPACE = 2,
    RDK_KEY_DELETE = 5,
    RDK_KEY_DOWN = 6,
    RDK_KEY_END = 7,
    RDK_KEY_ESCAPE = 8,
    RDK_KEY_F1 = 9, // F2 … F12 follow: 10 … 20
    RDK_KEY_HOME = 21,
    RDK_KEY_LEFT = 22,
    RDK_KEY_META = 23,
    RDK_KEY_PAGE_DOWN = 25,
    RDK_KEY_PAGE_UP = 26,
    RDK_KEY_RETURN = 27,
    RDK_KEY_RIGHT = 28,
    RDK_KEY_SPACE = 30,
    RDK_KEY_TAB = 31,
    RDK_KEY_UP = 32,
    RDK_KEY_INSERT = 58,
};

// Whether this build can show the picture (the video decoder is linked in).
bool rdk_has_video(void);

// Starts a session. Empty rendezvous: RustDesk's public servers with `key`. `password`
// may be empty (then the session stops at RDK_NEED_PASSWORD). `name` is shown to the
// peer, `hwid` identifies this device for the 2FA trust of peers before 1.5.1, `trust`
// is what rdk_trust_take gave after an earlier login to this peer (empty = nothing
// kept). Free with rdk_free.
RdkSession *rdk_start(const char *rendezvous, const char *relay, const char *key, const char *peer,
                      const char *password, const char *name, const uint8_t *hwid, int32_t hwid_len,
                      const char *trust);

// The status and its text (the step being taken, or why it failed or ended).
int32_t rdk_status(const RdkSession *s, char *buf, int32_t cap);
// Whether the ID server vouched for the peer's identity and the link is encrypted with it:
// 0 not known yet, 1 yes, 2 no: the session waits, nothing was signed in, until rdk_go_on
// (or rdk_close), 3 no, and it goes on all the same. A peer given by its address instead of
// its ID is never vouched for: such a session waits from the start.
int32_t rdk_secured(const RdkSession *s);
void rdk_go_on(const RdkSession *s);
void rdk_password(const RdkSession *s, const char *password);
void rdk_code(const RdkSession *s, const char *code, bool trust);
// After a login with rdk_code(…, true): what the peer handed over so this device is let
// in without the code next time. A text (129 characters) to keep safely and pass to
// rdk_start for this peer; given out once, 0 when there is nothing new.
int32_t rdk_trust_take(const RdkSession *s, char *buf, int32_t cap);

// The newest picture's number (grows with every picture, 0 = none yet) and its size.
uint64_t rdk_frame_info(const RdkSession *s, int32_t *width, int32_t *height);
// Copies the newest picture (4 bytes a pixel: blue, green, red, 255) into dst; 0 if
// none or cap too small.
uint64_t rdk_frame_copy(const RdkSession *s, uint8_t *dst, int32_t cap);
// Waits until there is a newer picture than number `after`, the session ended or
// timeout_ms passed; returns the newest picture's number. For a thread of its own that
// shows the pictures – never the main thread.
uint64_t rdk_frame_wait(const RdkSession *s, uint64_t after, int32_t timeout_ms);
// The peer's mouse pointer; returns the number of its look (grows with every change,
// 0 = nothing heard yet). kind: 0 = the usual arrow, 2 = a shape: then width, height and
// the click point hot_x/hot_y are set and its RGBA (not premultiplied) is copied into
// dst when cap >= width * height * 4. Only with RustDesk's own library; the own core
// always says 0.
uint64_t rdk_cursor(const RdkSession *s, int32_t *kind, int32_t *width, int32_t *height,
                    int32_t *hot_x, int32_t *hot_y, uint8_t *dst, int32_t cap);
// A session without a peer that shows a moving test pattern (for trying the display).
RdkSession *rdk_start_pattern(int32_t width, int32_t height, int32_t fps);

// The shown display's place among the peer's displays and its size; mouse positions
// are in these coordinates.
void rdk_display(const RdkSession *s, int32_t *x, int32_t *y, int32_t *width, int32_t *height);
int32_t rdk_displays(const RdkSession *s, int32_t *current);
void rdk_switch_display(const RdkSession *s, int32_t index);

int32_t rdk_peer(const RdkSession *s, char *buf, int32_t cap);
int32_t rdk_stats(const RdkSession *s, char *buf, int32_t cap);

// kind: 0 move, 1 button down, 2 button up; button: 1 left, 2 right, 4 middle (0 with move).
void rdk_mouse(const RdkSession *s, int32_t kind, int32_t button, int32_t x, int32_t y, int32_t mods);
void rdk_wheel(const RdkSession *s, int32_t dx, int32_t dy);
void rdk_text(const RdkSession *s, const char *utf8);
void rdk_key(const RdkSession *s, int32_t key, int32_t mods);
void rdk_char(const RdkSession *s, uint32_t ch, int32_t mods);
void rdk_ctrl_alt_del(const RdkSession *s);

void rdk_clipboard_send(const RdkSession *s, const char *utf8);
int32_t rdk_clipboard_take(const RdkSession *s, char *buf, int32_t cap);

// Ends the session; the handle stays valid until rdk_free.
void rdk_close(const RdkSession *s);
void rdk_free(RdkSession *s);

// ── RustDesk file session (only with RustDesk's own library; the own core returns NULL)
//
// A connection of its own to the peer's files. Signing in as with rdk_start (rdk_status,
// rdk_password, rdk_code); closed and freed with rdk_close / rdk_free. Requests are
// answered asynchronously: a listing by its number, everything else by a job number.
RdkSession *rdk_files_start(const char *rendezvous, const char *relay, const char *key,
                            const char *peer, const char *password, const char *name);
// Asks for a folder's entries; "/" on a Windows peer lists its drives.
void rdk_files_list(const RdkSession *s, const char *path);
// The newest listing as JSON {"n","path","error","entries":[{"name","type","hidden",
// "size","time"}]}; type 0 folder, 2 folder link, 3 drive, 4 file, 5 file link. Returns
// the length; not less than cap = too small, call again with a larger buffer.
int32_t rdk_files_listing(const RdkSession *s, char *buf, int32_t cap);
// Full paths on both sides. Return the job's number.
int32_t rdk_files_download(const RdkSession *s, const char *remote, const char *local);
int32_t rdk_files_upload(const RdkSession *s, const char *local, const char *remote, bool replace);
int32_t rdk_files_mkdir(const RdkSession *s, const char *path);
int32_t rdk_files_remove(const RdkSession *s, const char *path, bool folder);
int32_t rdk_files_rename(const RdkSession *s, const char *path, const char *name);
// 0 running, 1 done, 2 failed (reason in buf); bytes done and in all (0 = not known yet).
int32_t rdk_files_job(const RdkSession *s, int32_t id, uint64_t *done, uint64_t *total, char *buf, int32_t cap);
void rdk_files_cancel(const RdkSession *s, int32_t id);

// ───────────────────────────────────────────────────────────── Remote Desktop (RDP)
//
// One session = one connection to a Windows machine (vendor/rdp_core). The sign-in
// happens while connecting (NLA): user and password go in at the start. The machine's
// certificate is pinned by the app: it passes the remembered fingerprint in
// (known_cert, empty = none yet) and reads the shown one back with rdp_certificate.

typedef struct RdpSession RdpSession;

// Where a session stands (rdp_status).
enum {
    RDP_CONNECTING = 0,
    RDP_CONNECTED = 1,
    RDP_FAILED = 2,
    RDP_CERT_CHANGED = 3, // another certificate than the remembered one; nothing was signed in
    RDP_SIGN_IN = 4,      // user or password refused, or no right to sign in remotely
    RDP_CLOSED = 5,       // was connected, then the session ended
};

// Keys by scan code (set 1; extended keys with 0xE000 added).
enum {
    RDP_KEY_ESCAPE = 0x01,
    RDP_KEY_BACKSPACE = 0x0E,
    RDP_KEY_TAB = 0x0F,
    RDP_KEY_RETURN = 0x1C,
    RDP_KEY_SPACE = 0x39,
    RDP_KEY_F1 = 0x3B, // F2 … F10 follow: 0x3C … 0x44
    RDP_KEY_F11 = 0x57,
    RDP_KEY_F12 = 0x58,
    RDP_KEY_HOME = 0xE047,
    RDP_KEY_UP = 0xE048,
    RDP_KEY_PAGE_UP = 0xE049,
    RDP_KEY_LEFT = 0xE04B,
    RDP_KEY_RIGHT = 0xE04D,
    RDP_KEY_END = 0xE04F,
    RDP_KEY_DOWN = 0xE050,
    RDP_KEY_PAGE_DOWN = 0xE051,
    RDP_KEY_INSERT = 0xE052,
    RDP_KEY_DELETE = 0xE053,
    RDP_KEY_WINDOWS = 0xE05B,
};

// port 0 = 3389; domain may be empty; width/height: the desktop size to ask for.
RdpSession *rdp_start(const char *host, int32_t port, const char *user, const char *password,
                      const char *domain, int32_t width, int32_t height, const char *known_cert,
                      const char *name);
// As rdp_start, and: scale = how much larger the machine draws, in percent (200 with a
// Retina screen's real pixels as width/height; 0 = as usual); audio 1 = sound comes here.
RdpSession *rdp_start2(const char *host, int32_t port, const char *user, const char *password,
                       const char *domain, int32_t width, int32_t height, const char *known_cert,
                       const char *name, int32_t scale, int32_t audio);
// The other side's sound: frames × channels floats at rate into out (silence where
// none); returns the frames that had sound. From the loudspeaker's own thread.
int32_t rdp_audio_pull(const RdpSession *s, float *out, int32_t frames, int32_t rate, int32_t channels);
int32_t rdp_status(const RdpSession *s, char *buf, int32_t cap);
// The certificate the machine showed (SHA-256 in hex), as soon as it is known.
int32_t rdp_certificate(const RdpSession *s, char *buf, int32_t cap);

uint64_t rdp_frame_info(const RdpSession *s, int32_t *width, int32_t *height);
// Red, green, blue, 255 – the other order than RustDesk's pictures.
uint64_t rdp_frame_copy(const RdpSession *s, uint8_t *dst, int32_t cap);
// As rdk_frame_wait.
uint64_t rdp_frame_wait(const RdpSession *s, uint64_t after, int32_t timeout_ms);

// kind: 0 move, 1 button down, 2 button up; button: 1 left, 2 right, 4 middle (0 with move).
void rdp_mouse(const RdpSession *s, int32_t kind, int32_t button, int32_t x, int32_t y);
// dy positive = up, dx positive = right.
void rdp_wheel(const RdpSession *s, int32_t dx, int32_t dy);
void rdp_text(const RdpSession *s, const char *utf8);
// mods: the RDK_SHIFT … RDK_META bits (RDK_META = the Windows key).
void rdp_key(const RdpSession *s, int32_t scancode, int32_t mods);
// A letter or digit by its US key position, for shortcuts like Ctrl+C.
void rdp_char(const RdpSession *s, uint32_t ch, int32_t mods);
void rdp_ctrl_alt_del(const RdpSession *s);

// Text only. send: offer this text as the clipboard over there (empty = none).
// take: text copied over there since the last call; its length, 0 for none.
void rdp_clipboard_send(const RdpSession *s, const char *utf8);
int32_t rdp_clipboard_take(const RdpSession *s, char *buf, int32_t cap);
// 1 when the machine takes another desktop size while connected (a moment after
// connecting); resize asks for one, rdp_frame_info reports it once it is there.
int32_t rdp_resizable(const RdpSession *s);
void rdp_resize(const RdpSession *s, int32_t width, int32_t height);

// The other side's mouse pointer; returns the number of its look (grows with every
// change, 0 = nothing heard yet). kind: 0 = the usual arrow, 1 = hidden, 2 = a shape:
// then width, height and the click point hot_x/hot_y (pixels of the shape) are set and
// its RGBA (not premultiplied) is copied into dst when cap >= width * height * 4.
uint64_t rdp_pointer(const RdpSession *s, int32_t *kind, int32_t *width, int32_t *height,
                     int32_t *hot_x, int32_t *hot_y, uint8_t *dst, int32_t cap);

void rdp_close(const RdpSession *s);
void rdp_free(RdpSession *s);

// Argon2id (version 0x13): 32 bytes into out. False when the values don't fit.
bool rdk_argon2id(const uint8_t *password, size_t password_len, const uint8_t *salt, size_t salt_len,
                  uint32_t memory_kib, uint32_t rounds, uint32_t lanes, uint8_t *out);

#ifdef __cplusplus
}
#endif

#endif
