#![allow(unsafe_code)]

use std::ffi::OsString;
use std::io;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED,
    OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
};

use crate::{Job, Limits, Usage};

/// What most programs need to work. Everything else has to be asked for.
const ENVIRONMENT: &[&str] = &[
    "ALLUSERSPROFILE",
    "APPDATA",
    "COMSPEC",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "NUMBER_OF_PROCESSORS",
    "OS",
    "PATH",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "TMP",
    "USERNAME",
    "USERPROFILE",
    "WINDIR",
];

pub fn minimal_env() -> Vec<(String, OsString)> {
    ENVIRONMENT
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), std::env::var_os(name)?)))
        .collect()
}

#[derive(Debug, Clone)]
pub struct Launch {
    /// The full path. It is never looked up, and no shell is involved.
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    /// The whole environment: nothing is inherited.
    pub env: Vec<(String, OsString)>,
    pub limits: Limits,
    /// For background work, so that it never makes the PC feel slow.
    pub low_priority: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// It ended by itself after its input was closed.
    Graceful,
    Terminated,
    AlreadyExited,
}

#[derive(Debug)]
pub struct Process {
    child: Child,
    job: Arc<Job>,
}

impl Launch {
    /// The process waits until it is in its job, so nothing it starts can escape.
    pub fn start(&self) -> io::Result<Process> {
        if !self.program.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the program needs its full path",
            ));
        }
        let job = Job::new(self.limits)?;
        let mut flags = CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW | CREATE_SUSPENDED;
        if self.low_priority {
            flags |= BELOW_NORMAL_PRIORITY_CLASS;
        }
        let child = Command::new(&self.program)
            .args(&self.args)
            .current_dir(&self.cwd)
            .env_clear()
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(flags.0)
            .kill_on_drop(true)
            .spawn()?;
        let gone = || io::Error::other("the program ended at once");
        job.add(child.raw_handle().ok_or_else(gone)?)?;
        resume(child.id().ok_or_else(gone)?)?;
        Ok(Process {
            child,
            job: Arc::new(job),
        })
    }
}

impl Process {
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    /// Input, output and error output. Each can be taken once.
    pub fn pipes(&mut self) -> (Option<ChildStdin>, Option<ChildStdout>, Option<ChildStderr>) {
        let child = &mut self.child;
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    }

    pub fn job(&self) -> Arc<Job> {
        Arc::clone(&self.job)
    }

    pub fn usage(&self) -> io::Result<Usage> {
        self.job.usage()
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }

    /// Waits for a program whose input has been closed, then ends it and all it started.
    ///
    /// Ctrl+Break is not used: without a console of its own, a program never gets it.
    pub async fn stop(&mut self, grace: Duration) -> Stopped {
        let outcome = if matches!(self.child.try_wait(), Ok(Some(_))) {
            Stopped::AlreadyExited
        } else {
            drop(self.child.stdin.take());
            match tokio::time::timeout(grace, self.child.wait()).await {
                Ok(Ok(_)) => Stopped::Graceful,
                _ => Stopped::Terminated,
            }
        };
        // Programs it left behind end here in any case.
        let _ = self.job.end();
        let _ = self.child.wait().await;
        outcome
    }
}

/// Lets a suspended process go. It has only its first thread so far.
fn resume(process: u32) -> io::Result<()> {
    // SAFETY: plain system calls. Every handle is owned, and `entry` carries its own size.
    unsafe {
        let threads = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)?;
        let _threads = OwnedHandle::from_raw_handle(threads.0);
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut next = Thread32First(threads, &mut entry);
        while next.is_ok() {
            if entry.th32OwnerProcessID == process {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID)?;
                let _thread = OwnedHandle::from_raw_handle(thread.0);
                if ResumeThread(thread) == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }
            next = Thread32Next(threads, &mut entry);
        }
    }
    Err(io::Error::other("the program has no thread to start"))
}
