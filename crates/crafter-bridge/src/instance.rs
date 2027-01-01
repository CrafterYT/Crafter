//! One running Crafter per user (build spec, section 27.4). The first one opens a pipe and
//! keeps it; a later start leaves a small message there and ends.
//!
//! Only the same Windows user can open the pipe, and all it understands is "show yourself"
//! and "open this folder". It can never approve anything or change a setting.

#![allow(unsafe_code)] // Named pipes are made and served through Windows itself.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::time::{Duration, Instant};

use crafter_core::{CrafterError, Result};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, ReadFile,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
    PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows::core::HSTRING;

use crate::security::OnlyMe;

/// The longest path Windows knows has 32,767 characters, each up to three bytes here.
const MAX_MESSAGE: usize = 100 * 1024;
/// How long a start waits while the pipe serves another one.
const PATIENCE: Duration = Duration::from_secs(3);

/// What a second start wants from the running Crafter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Handoff {
    Show,
    Quick,
    Open(String),
}

/// The pipe of the first Crafter. It exists as long as this does.
pub struct Listener(HANDLE);

// SAFETY: A pipe handle may be used from any thread, and only the listener owns this one.
unsafe impl Send for Listener {}

/// Becomes the one running Crafter for this data folder, or says that there is one already.
pub fn claim(folder: &Path) -> Result<Option<Listener>> {
    let failed = |e: windows::core::Error| {
        CrafterError::app("Crafter could not find out whether it is already open.").with_source(e)
    };
    let security = OnlyMe::new().map_err(failed)?;
    // SAFETY: Name and security attributes live until the call returns.
    let pipe = unsafe {
        CreateNamedPipeW(
            &HSTRING::from(pipe_name(folder)),
            // Windows refuses this if the pipe exists, so there can be only one.
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            MAX_MESSAGE as u32,
            0,
            Some(&security.attributes()),
        )
    };
    let error = windows::core::Error::from_thread();
    if !pipe.is_invalid() {
        return Ok(Some(Listener(pipe)));
    }
    // Which of the two it is depends on whether someone is connected right now.
    let taken = [ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY].map(|code| code.to_hresult());
    if taken.contains(&error.code()) {
        return Ok(None);
    }
    Err(failed(error))
}

impl Listener {
    /// Passes on every message, on a thread of its own, until the process ends.
    pub fn listen(self, mut received: impl FnMut(Handoff) + Send + 'static) -> Result<()> {
        std::thread::Builder::new()
            .name("crafter-instance".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut buffer = vec![0; MAX_MESSAGE];
                loop {
                    match self.next(&mut buffer) {
                        Ok(message) => match serde_json::from_slice(message) {
                            Ok(message) => received(message),
                            Err(error) => tracing::warn!(%error, "message ignored"),
                        },
                        // Someone looked at the pipe and left. The pause keeps a broken pipe
                        // from using the processor.
                        Err(error) => {
                            tracing::debug!(%error, "no message from another start");
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
            })
            .map(drop)
            .map_err(|e| CrafterError::app("Crafter could not start its workers.").with_source(e))
    }

    fn next<'a>(&self, buffer: &'a mut [u8]) -> windows::core::Result<&'a [u8]> {
        let mut length = 0;
        // SAFETY: The handle is open as long as `self`, and Windows writes no more than fits
        // in `buffer`. A longer message is an error.
        let read = unsafe {
            // Someone who came between two calls is reported as an error, but is connected.
            let _ = ConnectNamedPipe(self.0, None);
            let read = ReadFile(self.0, Some(buffer), Some(&mut length), None);
            let _ = DisconnectNamedPipe(self.0);
            read
        };
        read.map(|()| &buffer[..length as usize])
    }
}

/// Hands a message to the running Crafter. `false` if none runs.
pub fn send(folder: &Path, message: &Handoff) -> Result<bool> {
    let failed = |e: std::io::Error| {
        CrafterError::app("Crafter is open but does not answer.").with_source(e)
    };
    let text = serde_json::to_vec(message).map_err(|e| failed(e.into()))?;
    let deadline = Instant::now() + PATIENCE;
    let mut pipe = loop {
        match OpenOptions::new().write(true).open(pipe_name(folder)) {
            Ok(pipe) => break pipe,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e)
                if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(failed(e)),
        }
    };
    let mut process = 0;
    // SAFETY: The handle is open, and `process` is written before it is read. The user started
    // this process, so it may pass on the right to come to the front.
    unsafe {
        if GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut process).is_ok() {
            let _ = AllowSetForegroundWindow(process);
        }
    }
    pipe.write_all(&text).map_err(failed)?;
    Ok(true)
}

/// Each data folder has its own Crafter, so a portable copy runs beside an installed one.
/// The folder is inside the user's profile, so users do not meet either.
fn pipe_name(folder: &Path) -> String {
    let folder = folder.to_string_lossy().to_lowercase();
    // FNV-1a: the same in every version, unlike the standard library's hash.
    let hash = folder
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!(r"\\.\pipe\crafter-{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_second_start_reaches_the_first() {
        let folder = tempfile::tempdir().unwrap();
        let first = claim(folder.path()).unwrap().unwrap();
        assert!(claim(folder.path()).unwrap().is_none());

        let (sender, receiver) = mpsc::channel();
        first.listen(move |m| sender.send(m).unwrap()).unwrap();
        // Whoever opens the pipe and says nothing or nonsense changes nothing.
        let pipe = || {
            OpenOptions::new()
                .write(true)
                .open(pipe_name(folder.path()))
        };
        drop(pipe().unwrap());
        while pipe().is_err() {}

        let paths = [
            r"D:\My folder & 100% 'real'",
            r"\\server\share\Übung",
            &format!(r"D:\{}", "long".repeat(8000)),
        ];
        let starts = paths.map(|path| {
            let (folder, message) = (folder.path().to_owned(), Handoff::Open(path.into()));
            std::thread::spawn(move || send(&folder, &message).unwrap())
        });
        let mut got: Vec<_> = (0..3)
            .map(|_| receiver.recv_timeout(Duration::from_secs(5)).unwrap())
            .collect();
        assert!(starts.into_iter().all(|start| start.join().unwrap()));
        for path in paths {
            let at = got.iter().position(|m| *m == Handoff::Open(path.into()));
            got.remove(at.unwrap());
        }
    }

    #[test]
    fn without_a_running_crafter_nobody_answers() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!send(folder.path(), &Handoff::Show).unwrap());
    }
}
