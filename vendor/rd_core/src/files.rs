//! RustDesk's file transfer, controlling side, after the public RustDesk source
//! (libs/base/protos/message.proto, libs/base/src/fs.rs, src/server/connection.rs):
//!
//! - A file session logs in with `LoginRequest.file_transfer` set.
//! - Listing: `FileAction.read_dir {path, include_hidden}` → `FileResponse.dir`.
//! - Download: `FileAction.send {id, path}` → the peer answers `FileResponse.dir` with the
//!   job's files (paths relative to `path`; one nameless entry = `path` is a file). For
//!   each file it sends `FileResponse.digest`, waits for `FileAction.send_confirm
//!   {offset_blk: 0}` (or `skip`), then `FileResponse.block`s of up to 128 KiB (zstd when
//!   `compressed`) and an empty block at the file's end; `FileResponse.done` at the end.
//! - Upload: `FileAction.receive {id, path, files, total_size}`; per file our
//!   `FileResponse.digest {is_upload}`, the peer's `FileAction.send_confirm`, our blocks,
//!   and at the end `FileResponse.done`, which the peer answers with `done`.

use crate::codec::{is_timeout, FrameReader};
use crate::proto::{self, Writer};
use crate::remote::Controller;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Duration;

const TEST_DELAY: u32 = 5;
const FILE_ACTION: u32 = 17;
const FILE_RESPONSE: u32 = 18;
const BLOCK: usize = 128 * 1024;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
}

pub enum Command {
    ReadDir(String),
    /// Remote path (file or folder) into a local folder.
    Download { remote: String, local_dir: PathBuf },
    /// Local files or folders into a remote folder.
    Upload { local: Vec<PathBuf>, remote_dir: String },
    Mkdir(String),
    RemoveFile(String),
    RemoveDir(String),
    Cancel(i32),
}

pub enum Event {
    Dir { path: String, entries: Vec<Entry> },
    /// Job id, bytes done, bytes in all.
    Progress(i32, u64, u64),
    Done(i32),
    Error(String),
    Closed(String),
}

/// The peer's path separator: Windows paths have a drive letter.
pub fn join_remote(dir: &str, name: &str) -> String {
    let sep = if dir.contains('\\') || dir.chars().nth(1) == Some(':') { '\\' } else { '/' };
    if dir.is_empty() {
        return name.to_string();
    }
    if dir.ends_with(sep) {
        format!("{dir}{name}")
    } else {
        format!("{dir}{sep}{name}")
    }
}

fn parse_entry(b: &[u8]) -> Option<Entry> {
    let f = proto::parse(b)?;
    let t = f.varint(1);
    Some(Entry { name: f.string(2), is_dir: matches!(t, 0 | 2 | 3), size: f.varint(4), modified: f.varint(5) })
}

fn action(ctl: &Controller, field: u32, inner: &Writer) {
    let mut a = Writer::new();
    a.always_bytes(field, &inner.buf);
    ctl.send(FILE_ACTION, &a);
}

fn response(ctl: &Controller, field: u32, inner: &Writer) {
    let mut r = Writer::new();
    r.always_bytes(field, &inner.buf);
    ctl.send(FILE_RESPONSE, &r);
}

struct Download {
    local_dir: PathBuf,
    remote: String,
    files: Vec<Entry>,
    out: Option<(usize, File, PathBuf)>,
    done: u64,
    total: u64,
}

struct Upload {
    files: Vec<(PathBuf, Entry)>,
    current: usize,
    reading: Option<File>,
    waiting: bool,
    done: u64,
    total: u64,
}

enum Job {
    Down(Download),
    Up(Upload),
}

fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

/// The files under the chosen local paths, with names relative to where they were picked.
fn collect(local: &[PathBuf]) -> Vec<(PathBuf, Entry)> {
    fn walk(base: &Path, p: &Path, out: &mut Vec<(PathBuf, Entry)>) {
        if p.is_dir() {
            if let Ok(rd) = std::fs::read_dir(p) {
                for e in rd.flatten() {
                    walk(base, &e.path(), out);
                }
            }
        } else if let Ok(m) = std::fs::metadata(p) {
            let rel = p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/");
            out.push((p.to_path_buf(), Entry { name: rel, is_dir: false, size: m.len(), modified: mtime(p) }));
        }
    }
    let mut out = Vec::new();
    for p in local {
        let base = p.parent().unwrap_or(Path::new(""));
        walk(base, p, &mut out);
    }
    out
}

/// Runs the file session until the link ends: commands in, events out.
pub fn run(mut reader: FrameReader, ctl: Controller, commands: Receiver<Command>, events: Sender<Event>, repaint: impl Fn() + Send + 'static) {
    let mut jobs: HashMap<i32, Job> = HashMap::new();
    let mut next_id: i32 = 1;
    let send = |e: Event| {
        let _ = events.send(e);
        repaint();
    };
    loop {
        // Commands from the window.
        loop {
            match commands.try_recv() {
                Ok(cmd) => match cmd {
                    Command::ReadDir(path) => {
                        let mut w = Writer::new();
                        w.string(1, &path).bool(2, true);
                        action(&ctl, 1, &w);
                    }
                    Command::Download { remote, local_dir } => {
                        let id = next_id;
                        next_id += 1;
                        let mut w = Writer::new();
                        w.uint(1, id as u64).string(2, &remote).bool(3, true);
                        action(&ctl, 2, &w);
                        jobs.insert(id, Job::Down(Download { local_dir, remote, files: Vec::new(), out: None, done: 0, total: 0 }));
                    }
                    Command::Upload { local, remote_dir } => {
                        let files = collect(&local);
                        if files.is_empty() {
                            send(Event::Error("Nichts zum Hochladen gefunden".into()));
                            continue;
                        }
                        let id = next_id;
                        next_id += 1;
                        let total: u64 = files.iter().map(|f| f.1.size).sum();
                        let mut w = Writer::new();
                        w.uint(1, id as u64).string(2, &remote_dir);
                        for (_, e) in &files {
                            let mut fe = Writer::new();
                            fe.uint(1, 4).string(2, &e.name).uint(4, e.size).uint(5, e.modified);
                            w.always_bytes(3, &fe.buf);
                        }
                        w.uint(5, total);
                        action(&ctl, 3, &w);
                        jobs.insert(id, Job::Up(Upload { files, current: 0, reading: None, waiting: false, done: 0, total }));
                        if let Some(Job::Up(u)) = jobs.get_mut(&id) {
                            send_digest(&ctl, id, u);
                        }
                    }
                    Command::Mkdir(path) => {
                        let mut w = Writer::new();
                        w.uint(1, 0).string(2, &path);
                        action(&ctl, 4, &w);
                    }
                    Command::RemoveDir(path) => {
                        let mut w = Writer::new();
                        w.uint(1, 0).string(2, &path).bool(3, true);
                        action(&ctl, 5, &w);
                    }
                    Command::RemoveFile(path) => {
                        let mut w = Writer::new();
                        w.uint(1, 0).string(2, &path).sint(3, 0);
                        action(&ctl, 6, &w);
                    }
                    Command::Cancel(id) => {
                        let mut w = Writer::new();
                        w.uint(1, id as u64);
                        action(&ctl, 8, &w);
                        jobs.remove(&id);
                    }
                },
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    ctl.close();
                    return;
                }
            }
        }

        // Uploads send one block per round, so answers keep flowing.
        let sending = jobs.values().any(|j| matches!(j, Job::Up(u) if !u.waiting && u.current < u.files.len()));
        let ids: Vec<i32> = jobs.keys().copied().collect();
        for id in ids {
            if let Some(Job::Up(u)) = jobs.get_mut(&id) {
                if u.waiting || u.current >= u.files.len() {
                    continue;
                }
                match send_block(&ctl, id, u) {
                    Ok(true) => send(Event::Progress(id, u.done, u.total)),
                    Ok(false) => {
                        // That file is through; the next one asks first, or the job ends.
                        u.current += 1;
                        u.reading = None;
                        if u.current < u.files.len() {
                            send_digest(&ctl, id, u);
                        } else {
                            let mut d = Writer::new();
                            d.uint(1, id as u64).sint(2, (u.files.len() - 1) as i32);
                            response(&ctl, 4, &d);
                        }
                    }
                    Err(e) => {
                        send(Event::Error(format!("Hochladen: {e}")));
                        jobs.remove(&id);
                    }
                }
            }
        }

        // The peer's messages.
        let wait = if sending { Duration::from_millis(1) } else { Duration::from_millis(200) };
        let b = match reader.recv(Some(wait)) {
            Ok(b) => b,
            Err(e) if is_timeout(&e) => continue,
            Err(e) => {
                send(Event::Closed(format!("Verbindung beendet: {e}")));
                return;
            }
        };
        let Some(f) = proto::parse(&b) else { continue };
        if f.bytes(TEST_DELAY).is_some() {
            ctl.send_raw(&b);
            continue;
        }
        if let Some(fa) = f.bytes(FILE_ACTION).and_then(proto::parse) {
            // The peer's confirm for one of our uploads.
            if let Some(c) = fa.bytes(9).and_then(proto::parse) {
                let id = c.varint(1) as i32;
                if let Some(Job::Up(u)) = jobs.get_mut(&id) {
                    if c.varint(3) == 1 {
                        u.done += u.files.get(u.current).map(|f| f.1.size).unwrap_or(0);
                        u.current += 1;
                        if u.current < u.files.len() {
                            send_digest(&ctl, id, u);
                        } else {
                            let mut d = Writer::new();
                            d.uint(1, id as u64).sint(2, (u.files.len() - 1) as i32);
                            response(&ctl, 4, &d);
                        }
                    } else {
                        u.waiting = false;
                    }
                }
            }
            continue;
        }
        let Some(fr) = f.bytes(FILE_RESPONSE).and_then(proto::parse) else { continue };
        if let Some(d) = fr.bytes(1).and_then(proto::parse) {
            let id = d.varint(1) as i32;
            let path = d.string(2);
            let entries: Vec<Entry> = d.all_bytes(3).into_iter().filter_map(parse_entry).collect();
            match jobs.get_mut(&id) {
                Some(Job::Down(job)) if id != 0 => {
                    job.total = entries.iter().map(|e| e.size).sum();
                    job.files = entries;
                }
                _ => send(Event::Dir { path, entries }),
            }
        } else if let Some(dg) = fr.bytes(5).and_then(proto::parse) {
            // A file of a download is about to come: take it from the start.
            let id = dg.varint(1) as i32;
            let num = dg.sint(2);
            if matches!(jobs.get(&id), Some(Job::Down(_))) {
                let mut c = Writer::new();
                c.uint(1, id as u64).sint(2, num).always_uint(4, 0);
                action(&ctl, 9, &c);
            }
        } else if let Some(bl) = fr.bytes(2).and_then(proto::parse) {
            let id = bl.varint(1) as i32;
            let num = bl.sint(2).max(0) as usize;
            let compressed = bl.varint(4) == 1;
            let data = bl.vec(3);
            if let Some(Job::Down(job)) = jobs.get_mut(&id) {
                if let Err(e) = write_block(job, num, &data, compressed) {
                    send(Event::Error(format!("Herunterladen: {e}")));
                    jobs.remove(&id);
                    continue;
                }
                send(Event::Progress(id, job.done, job.total));
            }
        } else if let Some(dn) = fr.bytes(4).and_then(proto::parse) {
            let id = dn.varint(1) as i32;
            if let Some(Job::Down(job)) = jobs.get_mut(&id) {
                finish_file(job);
            }
            jobs.remove(&id);
            send(Event::Done(id));
        } else if let Some(er) = fr.bytes(3).and_then(proto::parse) {
            let id = er.varint(1) as i32;
            jobs.remove(&id);
            send(Event::Error(er.string(2)));
        }
    }
}

fn send_digest(ctl: &Controller, id: i32, u: &mut Upload) {
    let (_, e) = &u.files[u.current];
    let mut d = Writer::new();
    d.uint(1, id as u64).sint(2, u.current as i32).uint(3, e.modified).uint(4, e.size).bool(5, true);
    response(ctl, 5, &d);
    u.waiting = true;
}

/// One block of the current upload file; Ok(false) once the file is through (the empty
/// closing block is sent then).
fn send_block(ctl: &Controller, id: i32, u: &mut Upload) -> std::io::Result<bool> {
    if u.reading.is_none() {
        u.reading = Some(File::open(&u.files[u.current].0)?);
    }
    let mut buf = vec![0u8; BLOCK];
    let mut n = 0;
    let file = u.reading.as_mut().unwrap();
    while n < BLOCK {
        let k = file.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    buf.truncate(n);
    let mut compressed = false;
    if n > 0 {
        if let Ok(z) = zstd::encode_all(&buf[..], 3) {
            if z.len() < buf.len() {
                buf = z;
                compressed = true;
            }
        }
    }
    let mut w = Writer::new();
    w.uint(1, id as u64).sint(2, u.current as i32).always_bytes(3, &buf).bool(4, compressed);
    response(ctl, 2, &w);
    u.done += n as u64;
    Ok(n > 0)
}

fn finish_file(job: &mut Download) {
    if let Some((_, f, path)) = job.out.take() {
        drop(f);
        let fin = path.with_extension("");
        let real = path.to_string_lossy().strip_suffix(".download").map(PathBuf::from).unwrap_or(fin);
        let _ = std::fs::rename(&path, real);
    }
}

fn write_block(job: &mut Download, num: usize, data: &[u8], compressed: bool) -> std::io::Result<()> {
    if job.out.as_ref().map(|o| o.0) != Some(num) {
        finish_file(job);
        let name = job.files.get(num).map(|e| e.name.clone()).unwrap_or_default();
        // One nameless entry: the remote path was a single file.
        let name = if name.is_empty() {
            job.remote.rsplit(['/', '\\']).next().unwrap_or("datei").to_string()
        } else {
            name
        };
        let rel: PathBuf = name.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".." && *p != ".").collect();
        let target = job.local_dir.join(rel);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = PathBuf::from(format!("{}.download", target.to_string_lossy()));
        job.out = Some((num, File::create(&tmp)?, tmp));
    }
    if data.is_empty() {
        finish_file(job);
        return Ok(());
    }
    let plain = if compressed { zstd::decode_all(data)? } else { data.to_vec() };
    if let Some((_, f, _)) = job.out.as_mut() {
        f.write_all(&plain)?;
    }
    job.done += plain.len() as u64;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::join_remote;

    #[test]
    fn remote_paths_keep_the_peer_separator() {
        assert_eq!(join_remote("C:\\Users", "a.txt"), "C:\\Users\\a.txt");
        assert_eq!(join_remote("/home/p/", "a.txt"), "/home/p/a.txt");
        assert_eq!(join_remote("/home/p", "a.txt"), "/home/p/a.txt");
    }
}
