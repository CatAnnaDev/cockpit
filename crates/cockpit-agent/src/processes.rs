use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::mem::{size_of, zeroed};
use std::time::Instant;

use cockpit_proto::Process;

const LISTED: usize = 12;

#[repr(C)]
struct Timebase {
    numerator: u32,
    denominator: u32,
}

unsafe extern "C" {
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

fn read_info(pid: i32) -> Option<libc::proc_taskallinfo> {
    let mut info: libc::proc_taskallinfo = unsafe { zeroed() };
    let size = size_of::<libc::proc_taskallinfo>() as i32;
    let read = unsafe {
        libc::proc_pidinfo(pid, libc::PROC_PIDTASKALLINFO, 0, (&raw mut info).cast::<c_void>(), size)
    };
    (read == size).then_some(info)
}

fn started_us(info: &libc::proc_taskallinfo) -> u64 {
    info.pbsd.pbi_start_tvsec * 1_000_000 + info.pbsd.pbi_start_tvusec
}

fn is_killable(pid: i32, info: &libc::proc_taskallinfo) -> bool {
    pid > 1
        && pid as u32 != std::process::id()
        && info.pbsd.pbi_uid == unsafe { libc::getuid() }
}

fn name(info: &libc::proc_taskallinfo) -> String {
    let long = unsafe { CStr::from_ptr(info.pbsd.pbi_name.as_ptr()) };
    let chosen = if long.is_empty() {
        unsafe { CStr::from_ptr(info.pbsd.pbi_comm.as_ptr()) }
    } else {
        long
    };
    chosen.to_string_lossy().into_owned()
}

pub fn terminate(pid: i32, expected_start_us: u64, force: bool) -> Result<(), &'static str> {
    let info = read_info(pid).ok_or("process is gone")?;
    if started_us(&info) != expected_start_us {
        return Err("pid was reused");
    }
    if !is_killable(pid, &info) {
        return Err("process is protected");
    }
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    if unsafe { libc::kill(pid, signal) } == 0 { Ok(()) } else { Err("kill failed") }
}

pub struct ProcessSampler {
    pids: Vec<i32>,
    previous: HashMap<(i32, u64), u64>,
    current: HashMap<(i32, u64), u64>,
    nanos_per_tick: f64,
    sampled_at: Instant,
}

impl ProcessSampler {
    pub fn new() -> Self {
        let mut timebase = Timebase { numerator: 1, denominator: 1 };
        unsafe { mach_timebase_info(&mut timebase) };
        let mut sampler = Self {
            pids: Vec::new(),
            previous: HashMap::new(),
            current: HashMap::new(),
            nanos_per_tick: f64::from(timebase.numerator) / f64::from(timebase.denominator),
            sampled_at: Instant::now(),
        };
        sampler.sample();
        sampler
    }

    fn list(&mut self) -> usize {
        let expected = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) }.max(0) as usize;
        self.pids.resize(expected + 64, 0);
        let bytes = (self.pids.len() * size_of::<i32>()) as i32;
        let count = unsafe { libc::proc_listallpids(self.pids.as_mut_ptr().cast(), bytes) };
        (count.max(0) as usize).min(self.pids.len())
    }

    pub fn sample(&mut self) -> Vec<Process> {
        let count = self.list();
        let now = Instant::now();
        let elapsed = now.duration_since(self.sampled_at).as_nanos() as f64;
        self.sampled_at = now;
        self.current.clear();
        let mut busiest: Vec<(f32, i32, libc::proc_taskallinfo)> = Vec::with_capacity(count);
        for &pid in &self.pids[..count] {
            let Some(info) = read_info(pid) else { continue };
            let identity = (pid, started_us(&info));
            let ticks = info.ptinfo.pti_total_user + info.ptinfo.pti_total_system;
            let spent = self.previous.get(&identity).map_or(0, |&before| ticks.saturating_sub(before));
            self.current.insert(identity, ticks);
            let cpu = (spent as f64 * self.nanos_per_tick / elapsed.max(1.0)) as f32;
            busiest.push((cpu, pid, info));
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        if busiest.len() > LISTED {
            busiest.select_nth_unstable_by(LISTED, |a, b| b.0.total_cmp(&a.0));
            busiest.truncate(LISTED);
        }
        busiest.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        busiest
            .iter()
            .map(|(cpu, pid, info)| Process {
                pid: *pid,
                started_us: started_us(info),
                name: name(info),
                cpu: *cpu,
                memory: info.ptinfo.pti_resident_size,
                killable: is_killable(*pid, info),
            })
            .collect()
    }
}
