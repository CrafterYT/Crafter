//! Windows Job Objects. All processes of a job end when the job does, also when Crafter crashes.
#![allow(unsafe_code)]

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::time::Duration;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOBOBJECTINFOCLASS, JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    /// For all processes of the job together, in bytes.
    pub memory: Option<usize>,
    pub processes: Option<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub cpu: Duration,
    pub peak_memory: usize,
    /// How many processes are running now.
    pub processes: u32,
}

#[derive(Debug)]
pub struct Job(OwnedHandle);

impl Job {
    pub fn new(limits: Limits) -> io::Result<Self> {
        // SAFETY: a new job without a name; the handle is owned from here on.
        let job = unsafe {
            let handle = CreateJobObjectW(None, None)?;
            Self(OwnedHandle::from_raw_handle(handle.0))
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let basic = &mut info.BasicLimitInformation;
        basic.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if let Some(memory) = limits.memory {
            basic.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
            info.JobMemoryLimit = memory;
        }
        if let Some(processes) = limits.processes {
            basic.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            basic.ActiveProcessLimit = processes;
        }
        // SAFETY: the pointer and the size describe `info`, which outlives the call.
        unsafe {
            SetInformationJobObject(
                job.handle(),
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )?;
        }
        Ok(job)
    }

    /// `process` must be a handle to a running process.
    pub fn add(&self, process: RawHandle) -> io::Result<()> {
        // SAFETY: both handles are open; a wrong one gives an error.
        unsafe { AssignProcessToJobObject(self.handle(), HANDLE(process)) }?;
        Ok(())
    }

    /// Ends every process of the job at once.
    pub fn end(&self) -> io::Result<()> {
        // SAFETY: the handle is open as long as `self` lives.
        unsafe { TerminateJobObject(self.handle(), 1) }?;
        Ok(())
    }

    pub fn usage(&self) -> io::Result<Usage> {
        let counts: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION =
            self.query(JobObjectBasicAccountingInformation)?;
        let limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION =
            self.query(JobObjectExtendedLimitInformation)?;
        let ticks = counts.TotalUserTime + counts.TotalKernelTime;
        Ok(Usage {
            cpu: Duration::from_nanos(ticks.unsigned_abs() * 100),
            peak_memory: limits.PeakJobMemoryUsed,
            processes: counts.ActiveProcesses,
        })
    }

    fn query<T: Default>(&self, class: JOBOBJECTINFOCLASS) -> io::Result<T> {
        let mut info = T::default();
        // SAFETY: only called above, with the structure that belongs to the class.
        unsafe {
            QueryInformationJobObject(
                Some(self.handle()),
                class,
                (&raw mut info).cast(),
                size_of::<T>() as u32,
                None,
            )?;
        }
        Ok(info)
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}
