use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, IsProcessInJob, JOB_OBJECT_CPU_RATE_CONTROL, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE,
    JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0, JobObjectCpuRateControlInformation, SetInformationJobObject,
};
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetProcessAffinityMask, MEMORY_PRIORITY_INFORMATION,
    MEMORY_PRIORITY_NORMAL, MEMORY_PRIORITY_VERY_LOW, NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA,
    ProcessMemoryPriority, ProcessPowerThrottling, SetPriorityClass, SetProcessAffinityMask, SetProcessInformation,
};
use windows::core::{BOOL, Owned, PCWSTR};

use super::clamp_affinity;
use super::{Job, Tier, client, failed};
use crate::error::AppError;
use crate::error::Result;

#[link(name = "gdi32")]
unsafe extern "system" {
    fn D3DKMTSetProcessSchedulingPriorityClass(process: HANDLE, priority: i32) -> i32;
    #[cfg(test)]
    pub(super) fn D3DKMTGetProcessSchedulingPriorityClass(process: HANDLE, priority: *mut i32) -> i32;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSetInformationProcess(process: HANDLE, class: u32, info: *const std::ffi::c_void, len: u32) -> i32;
}

pub(super) const GPU_BELOW_NORMAL: i32 = 1;
pub(super) const GPU_NORMAL: i32 = 2;
pub(super) const GPU_ABOVE_NORMAL: i32 = 3;
pub(super) const PROCESS_IO_PRIORITY: u32 = 33;
pub(super) const IO_LOW: u32 = 1;
pub(super) const IO_NORMAL: u32 = 2;

pub fn reset_followed(pid: u32, t0: u64) -> bool {
    if let Err(e) = set_tier(pid, t0, Tier::Normal).and_then(|()| set_affinity(pid, t0, None)) {
        log::warn!("could not reset the limits of client {pid}: {e}");
    }
    let Ok(h) = client(pid, t0, PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
    let mut inside = BOOL(0);
    let inside = unsafe { IsProcessInJob(*h, None, &mut inside) }.is_ok() && inside.as_bool();
    if inside {
        log::info!(
            "client {pid} is already in a job: a CPU cap from before RoALT restarted may stay on until it closes"
        );
    }
    inside
}

pub fn trim(pid: u32, t0: u64) -> Result<()> {
    let h = client(pid, t0, PROCESS_SET_QUOTA)?;
    unsafe { K32EmptyWorkingSet(*h) }.ok().map_err(|e| {
        AppError::Internal(tr!("Could not trim Roblox (process {pid}): {why}", pid = pid, why = e.message()))
    })
}

pub(super) fn set_affinity(pid: u32, t0: u64, mask: Option<u64>) -> Result<()> {
    let h = client(pid, t0, PROCESS_SET_INFORMATION)?;
    let (mut own, mut system) = (0usize, 0usize);
    unsafe { GetProcessAffinityMask(*h, &mut own, &mut system) }.map_err(|e| failed(pid, e))?;
    if system == 0 {
        log::info!("client {pid}: its threads are in several processor groups, so its cores are left alone");
        return Ok(());
    }
    let mask = match mask {
        Some(m) => clamp_affinity(m, system as u64)
            .ok_or_else(|| AppError::Invalid(tr!("None of those CPU cores exist here.")))?,
        None => system as u64,
    };
    unsafe { SetProcessAffinityMask(*h, mask as usize) }.map_err(|e| failed(pid, e))
}

pub(crate) fn new_job() -> Result<Job> {
    unsafe { CreateJobObjectW(None, PCWSTR::null()) }
        .map(|h| Job(unsafe { Owned::new(h) }))
        .map_err(|e| AppError::Internal(e.message()))
}

pub(crate) fn set_cap(job: &Job, cap: Option<u8>) -> Result<()> {
    let info = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
        ControlFlags: match cap {
            Some(_) => JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
            None => JOB_OBJECT_CPU_RATE_CONTROL(0),
        },
        Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: u32::from(cap.unwrap_or(100)) * 100 },
    };
    unsafe {
        SetInformationJobObject(
            *job.0,
            JobObjectCpuRateControlInformation,
            (&raw const info).cast(),
            size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
        )
    }
    .map_err(|e| AppError::Internal(tr!("Could not set the CPU limit: {why}", why = e.message())))
}

pub(super) fn set_tier(pid: u32, t0: u64, tier: Tier) -> Result<()> {
    let h = client(pid, t0, PROCESS_SET_INFORMATION)?;
    let throttling = |control: u32, state: u32| {
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: control,
            StateMask: state,
        };
        unsafe {
            SetProcessInformation(
                *h,
                ProcessPowerThrottling,
                (&raw const state).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        }
    };
    let eco = tier == Tier::Eco;
    let memory = MEMORY_PRIORITY_INFORMATION {
        MemoryPriority: if eco { MEMORY_PRIORITY_VERY_LOW } else { MEMORY_PRIORITY_NORMAL },
    };
    let memory = unsafe {
        SetProcessInformation(
            *h,
            ProcessMemoryPriority,
            (&raw const memory).cast(),
            size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        )
    };
    match memory {
        Err(e) if eco => return Err(failed(pid, e)),
        Err(e) => log::warn!("process {pid}: memory priority not put back: {e}"),
        Ok(()) => {}
    }
    let both = |mask: u32| throttling(mask, mask);
    let done = match tier {
        Tier::Eco => both(PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION)
            .or_else(|e| {
                log::debug!("process {pid}: timer resolution requests not ignored: {e}");
                both(PROCESS_POWER_THROTTLING_EXECUTION_SPEED)
            }),
        Tier::Normal => both(0),
        Tier::Boost => throttling(PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0),
    };
    if let Err(e) = done {
        log::debug!("process {pid}: power throttling not set: {e}");
    }
    let (class, gpu, io) = match tier {
        Tier::Eco => (BELOW_NORMAL_PRIORITY_CLASS, GPU_BELOW_NORMAL, IO_LOW),
        Tier::Normal => (NORMAL_PRIORITY_CLASS, GPU_NORMAL, IO_NORMAL),
        Tier::Boost => (ABOVE_NORMAL_PRIORITY_CLASS, GPU_ABOVE_NORMAL, IO_NORMAL),
    };
    unsafe { SetPriorityClass(*h, class) }.map_err(|e| failed(pid, e))?;
    let st = unsafe { D3DKMTSetProcessSchedulingPriorityClass(*h, gpu) };
    if st < 0 {
        log::debug!("process {pid}: GPU priority not set: {st:#x}");
    }
    let st = set_io_priority(*h, io);
    if st < 0 {
        log::debug!("process {pid}: disk priority not set: {st:#x}");
    }
    Ok(())
}

pub(super) fn set_io_priority(h: HANDLE, priority: u32) -> i32 {
    unsafe { NtSetInformationProcess(h, PROCESS_IO_PRIORITY, (&raw const priority).cast(), size_of::<u32>() as u32) }
}
