//! Ensures only one instance of the player runs per user.
//!
//! The first instance holds an exclusive lock on a lock file and listens on a
//! Unix socket next to it. A second instance fails to get the lock, pokes the
//! socket so the running instance brings its window to the front, and exits.
//! The kernel drops the lock when the process ends, so a crash never leaves a
//! stale lock behind.

use eframe::egui;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

/// Held by the running (first) instance.
pub struct Instance {
    lock: Option<File>,
    listener: Option<UnixListener>,
}

pub enum Acquire {
    /// This is the only instance; keep the value alive for the process lifetime.
    First(Instance),
    /// Another instance is already running (and has been asked to show itself).
    AlreadyRunning,
}

fn base_dir() -> Option<PathBuf> {
    let dir = dirs::runtime_dir()
        .or_else(dirs::state_dir)
        .or_else(dirs::data_local_dir)?
        .join("simplemusicplayer");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

pub fn acquire() -> Acquire {
    // If we cannot even set up the lock, rather run than refuse to start.
    let Some(dir) = base_dir() else {
        return Acquire::First(Instance::none());
    };
    let socket_path = dir.join("instance.sock");
    let lock = match OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))
    {
        Ok(f) => f,
        Err(_) => return Acquire::First(Instance::none()),
    };

    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            if let Ok(mut stream) = UnixStream::connect(&socket_path) {
                let _ = stream.write_all(b"activate\n");
            }
            return Acquire::AlreadyRunning;
        }
        Err(TryLockError::Error(_)) => return Acquire::First(Instance::none()),
    }

    // We own the lock, so any existing socket file is a leftover.
    let _ = std::fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path).ok();
    Acquire::First(Instance {
        lock: Some(lock),
        listener,
    })
}

impl Instance {
    fn none() -> Self {
        Instance {
            lock: None,
            listener: None,
        }
    }

    /// Brings the window to the front whenever another instance is started.
    /// Keeps the lock alive for the rest of the process.
    pub fn serve(self, ctx: egui::Context) {
        let Instance { lock, listener } = self;
        let Some(listener) = listener else {
            std::mem::forget(lock);
            return;
        };
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                let _lock = lock;
                for stream in listener.incoming() {
                    if stream.is_err() {
                        continue;
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
            })
            .ok();
    }
}
