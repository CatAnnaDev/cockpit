use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::mem::{size_of, zeroed};
use std::ptr;
use std::slice;
use std::time::Instant;

use cockpit_proto::{Host, Stats, Thermals, VERSION};
use core_foundation::string::CFString;

use crate::energy::GpuEnergy;
use crate::iokit::{Service, Smc, integer};

const CPU_STATES: usize = 4;
const IDLE: usize = 2;
const PROCESSOR_CPU_LOAD_INFO: i32 = 2;
const HOST_VM_INFO64: i32 = 4;

unsafe extern "C" {
    fn mach_host_self() -> u32;
    static mach_task_self_: u32;
    fn host_processor_info(
        host: u32,
        flavor: i32,
        count: *mut u32,
        info: *mut *mut i32,
        info_count: *mut u32,
    ) -> i32;
    fn host_statistics64(host: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    fn vm_deallocate(task: u32, address: usize, size: usize) -> i32;
}

fn sysctl_value<T: Copy>(name: &CStr) -> Option<T> {
    let mut value: T = unsafe { zeroed() };
    let mut size = size_of::<T>();
    let status = unsafe {
        libc::sysctlbyname(name.as_ptr(), (&raw mut value).cast(), &mut size, ptr::null_mut(), 0)
    };
    (status == 0 && size == size_of::<T>()).then_some(value)
}

fn sysctl_text(name: &CStr) -> String {
    let mut buffer = [0u8; 256];
    let mut size = buffer.len();
    let status = unsafe {
        libc::sysctlbyname(name.as_ptr(), buffer.as_mut_ptr().cast(), &mut size, ptr::null_mut(), 0)
    };
    if status != 0 {
        return String::new();
    }
    CStr::from_bytes_until_nul(&buffer).map_or_else(|_| String::new(), |s| s.to_string_lossy().into_owned())
}

pub fn host() -> Host {
    let cores = |name| sysctl_value::<i32>(name).unwrap_or(0) as u8;
    Host {
        version: VERSION,
        name: sysctl_text(c"kern.hostname").trim_end_matches(".local").to_owned(),
        chip: sysctl_text(c"machdep.cpu.brand_string"),
        efficiency_cores: cores(c"hw.perflevel1.logicalcpu"),
        performance_cores: cores(c"hw.perflevel0.logicalcpu"),
        memory_bytes: sysctl_value(c"hw.memsize").unwrap_or(0),
    }
}

struct CoreLoad {
    host: u32,
    previous: Vec<[u32; CPU_STATES]>,
}

impl CoreLoad {
    fn read(&mut self, usage: &mut Vec<f32>) {
        let (mut count, mut info, mut info_count) = (0, ptr::null_mut(), 0);
        let status = unsafe {
            host_processor_info(
                self.host,
                PROCESSOR_CPU_LOAD_INFO,
                &mut count,
                &mut info,
                &mut info_count,
            )
        };
        if status != 0 {
            return;
        }
        let ticks =
            unsafe { slice::from_raw_parts(info.cast::<[u32; CPU_STATES]>(), count as usize) };
        self.previous.resize(ticks.len(), [0; CPU_STATES]);
        usage.extend(ticks.iter().zip(&mut self.previous).map(|(now, before)| {
            let delta: [u32; CPU_STATES] =
                std::array::from_fn(|state| now[state].wrapping_sub(before[state]));
            *before = *now;
            let total: u64 = delta.iter().map(|&t| u64::from(t)).sum();
            if total == 0 { 0.0 } else { 1.0 - delta[IDLE] as f32 / total as f32 }
        }));
        unsafe {
            vm_deallocate(mach_task_self_, info as usize, info_count as usize * size_of::<i32>())
        };
    }
}

fn memory_used(host: u32, page: u64) -> u64 {
    let mut vm: libc::vm_statistics64 = unsafe { zeroed() };
    let mut count = (size_of::<libc::vm_statistics64>() / size_of::<i32>()) as u32;
    let status =
        unsafe { host_statistics64(host, HOST_VM_INFO64, (&raw mut vm).cast(), &mut count) };
    if status != 0 {
        return 0;
    }
    let application =
        u64::from(vm.internal_page_count).saturating_sub(u64::from(vm.purgeable_count));
    (application + u64::from(vm.wire_count) + u64::from(vm.compressor_page_count)) * page
}

#[derive(Default)]
struct Network {
    buffer: Vec<u8>,
    physical: HashMap<u16, bool>,
}

fn is_physical(index: u16) -> bool {
    let mut name = [0; libc::IF_NAMESIZE];
    let found = unsafe { libc::if_indextoname(u32::from(index), name.as_mut_ptr()) };
    !found.is_null() && unsafe { CStr::from_ptr(found) }.to_bytes().starts_with(b"en")
}

impl Network {
    fn totals(&mut self) -> Option<(u64, u64)> {
        let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
        let mut size = 0;
        let mut query = |buffer: *mut c_void, size: &mut usize| unsafe {
            libc::sysctl(mib.as_mut_ptr(), mib.len() as u32, buffer, size, ptr::null_mut(), 0) == 0
        };
        if !query(ptr::null_mut(), &mut size) {
            return None;
        }
        self.buffer.resize(size + 4096, 0);
        size = self.buffer.len();
        if !query(self.buffer.as_mut_ptr().cast(), &mut size) {
            return None;
        }
        let mut rest = &self.buffer[..size];
        let (mut down, mut up) = (0, 0);
        while rest.len() >= 4 {
            let length = usize::from(u16::from_ne_bytes([rest[0], rest[1]]));
            if length < 4 || length > rest.len() {
                break;
            }
            if i32::from(rest[3]) == libc::RTM_IFINFO2 && length >= size_of::<libc::if_msghdr2>() {
                let message =
                    unsafe { ptr::read_unaligned(rest.as_ptr().cast::<libc::if_msghdr2>()) };
                let index = message.ifm_index;
                if *self.physical.entry(index).or_insert_with(|| is_physical(index)) {
                    down += message.ifm_data.ifi_ibytes;
                    up += message.ifm_data.ifi_obytes;
                }
            }
            rest = &rest[length..];
        }
        Some((down, up))
    }
}

struct Keys {
    statistics: CFString,
    read: CFString,
    written: CFString,
    performance: CFString,
    utilization: CFString,
}

struct Rate {
    previous: Option<(u64, u64)>,
}

impl Rate {
    fn update(&mut self, current: Option<(u64, u64)>, seconds: f32) -> (f32, f32) {
        let previous = std::mem::replace(&mut self.previous, current);
        match (previous, current) {
            (Some(before), Some(now)) if seconds > 0.0 => (
                now.0.saturating_sub(before.0) as f32 / seconds,
                now.1.saturating_sub(before.1) as f32 / seconds,
            ),
            _ => (0.0, 0.0),
        }
    }
}

pub struct StatsSampler {
    cores: CoreLoad,
    network: Network,
    keys: Keys,
    disks: Vec<Service>,
    gpu: Option<Service>,
    smc: Option<Smc>,
    power_key: Option<u32>,
    page: u64,
    net_rate: Rate,
    disk_rate: Rate,
    sampled_at: Instant,
}

impl StatsSampler {
    pub fn new() -> Self {
        let smc = Smc::open();
        let mut sampler = Self {
            cores: CoreLoad { host: unsafe { mach_host_self() }, previous: Vec::new() },
            network: Network::default(),
            keys: Keys {
                statistics: CFString::from_static_string("Statistics"),
                read: CFString::from_static_string("Bytes (Read)"),
                written: CFString::from_static_string("Bytes (Write)"),
                performance: CFString::from_static_string("PerformanceStatistics"),
                utilization: CFString::from_static_string("Device Utilization %"),
            },
            disks: Service::all(c"IOBlockStorageDriver"),
            gpu: Service::first(c"IOAccelerator"),
            power_key: smc.as_ref().and_then(|smc| smc.float_key(b"PSTR")),
            smc,
            page: unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64,
            net_rate: Rate { previous: None },
            disk_rate: Rate { previous: None },
            sampled_at: Instant::now(),
        };
        sampler.sample();
        sampler
    }

    fn disk_totals(&self) -> (u64, u64) {
        self.disks
            .iter()
            .filter_map(|disk| disk.dictionary(&self.keys.statistics))
            .fold((0, 0), |(read, written), stats| {
                let bytes = |key| integer(&stats, key).unwrap_or(0) as u64;
                (read + bytes(&self.keys.read), written + bytes(&self.keys.written))
            })
    }

    fn gpu_usage(&self) -> Option<f32> {
        let stats = self.gpu.as_ref()?.dictionary(&self.keys.performance)?;
        Some(integer(&stats, &self.keys.utilization)? as f32 / 100.0)
    }

    pub fn sample(&mut self) -> Stats {
        let now = Instant::now();
        let seconds = now.duration_since(self.sampled_at).as_secs_f32();
        self.sampled_at = now;
        let mut cores = Vec::with_capacity(self.cores.previous.len());
        self.cores.read(&mut cores);
        let network = self.network.totals();
        let (net_down, net_up) = self.net_rate.update(network, seconds);
        let disk = self.disk_totals();
        let (disk_read, disk_write) = self.disk_rate.update(Some(disk), seconds);
        Stats {
            cores,
            gpu: self.gpu_usage().unwrap_or(0.0),
            memory_used: memory_used(self.cores.host, self.page),
            swap_used: sysctl_value::<libc::xsw_usage>(c"vm.swapusage").map_or(0, |s| s.xsu_used),
            net_down,
            net_up,
            disk_read,
            disk_write,
            system_watts: self.smc.as_ref().zip(self.power_key).and_then(|(smc, key)| smc.float(key)),
        }
    }
}

pub struct ThermalSampler {
    smc: Option<Smc>,
    cpu_keys: Vec<u32>,
    gpu_keys: Vec<u32>,
    fan_key: Option<u32>,
    energy: Option<GpuEnergy>,
}

impl ThermalSampler {
    pub fn new() -> Self {
        let smc = Smc::open();
        let (gpu_keys, cpu_keys) = smc
            .as_ref()
            .map(|smc| smc.float_keys(|key| matches!(&key[..2], b"Tp" | b"Te" | b"Tg")))
            .unwrap_or_default()
            .into_iter()
            .partition(|key| key.to_be_bytes()[1] == b'g');
        Self {
            fan_key: smc.as_ref().and_then(|smc| smc.float_key(b"F0Ac")),
            smc,
            cpu_keys,
            gpu_keys,
            energy: GpuEnergy::open(),
        }
    }

    fn hottest(&self, keys: &[u32]) -> Option<f32> {
        let smc = self.smc.as_ref()?;
        keys.iter()
            .filter_map(|&key| smc.float(key))
            .filter(|celsius| (10.0..130.0).contains(celsius))
            .reduce(f32::max)
    }

    pub fn sample(&mut self) -> Thermals {
        Thermals {
            cpu_celsius: self.hottest(&self.cpu_keys),
            gpu_celsius: self.hottest(&self.gpu_keys),
            gpu_watts: self.energy.as_mut().and_then(GpuEnergy::watts),
            fan_rpm: self.smc.as_ref().zip(self.fan_key).and_then(|(smc, key)| smc.float(key)),
        }
    }
}
