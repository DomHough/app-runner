//! A Windows job object per launched app: every descendant of the app joins it,
//! so stopping (or closing the launcher) takes the whole process tree down, even
//! processes that outlived their parent (e.g. a Python worker started by a shell).
//! On other platforms this is a no-op; process groups are used there instead.

#[cfg(windows)]
mod imp {
    use std::os::windows::io::RawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::*;

    pub struct Job(HANDLE);
    // A job handle is just a kernel object reference; safe to move across threads.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        /// Creates a kill-on-close job and puts the process in it. `None` if anything fails
        /// (the caller then falls back to `taskkill /T`).
        pub fn adopt(process: Option<RawHandle>) -> Option<Job> {
            let process = process?;
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 || AssignProcessToJobObject(job, process as HANDLE) == 0 {
                    CloseHandle(job);
                    return None;
                }
                Some(Job(job))
            }
        }

        pub fn terminate(&self) {
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // KILL_ON_JOB_CLOSE: closing the last handle terminates whatever is left.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct Job;
    impl Job {
        pub fn adopt(_process: Option<std::os::raw::c_int>) -> Option<Job> {
            None
        }
        pub fn terminate(&self) {}
    }
}

pub use imp::Job;
