use std::ffi::{CStr, c_char, c_void};
use std::mem::size_of;
use std::ptr;

use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef, CFMutableDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};

type Port = u32;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(main: Port, matching: CFDictionaryRef, out: *mut Port) -> i32;
    fn IOServiceGetMatchingService(main: Port, matching: CFDictionaryRef) -> Port;
    fn IOIteratorNext(iterator: Port) -> Port;
    fn IOObjectRelease(object: Port) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: Port,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;
    fn IOServiceOpen(service: Port, task: Port, kind: u32, out: *mut Port) -> i32;
    fn IOServiceClose(connection: Port) -> i32;
    fn IOConnectCallStructMethod(
        connection: Port,
        selector: u32,
        input: *const c_void,
        input_size: usize,
        output: *mut c_void,
        output_size: *mut usize,
    ) -> i32;
}

unsafe extern "C" {
    static mach_task_self_: Port;
}

pub struct Service(Port);

impl Drop for Service {
    fn drop(&mut self) {
        unsafe { IOObjectRelease(self.0) };
    }
}

impl Service {
    pub fn first(class: &CStr) -> Option<Self> {
        let port = unsafe { IOServiceGetMatchingService(0, IOServiceMatching(class.as_ptr())) };
        (port != 0).then_some(Self(port))
    }

    pub fn all(class: &CStr) -> Vec<Self> {
        let mut iterator = 0;
        let status = unsafe {
            IOServiceGetMatchingServices(0, IOServiceMatching(class.as_ptr()), &mut iterator)
        };
        if status != 0 {
            return Vec::new();
        }
        let iterator = Self(iterator);
        std::iter::from_fn(|| {
            let port = unsafe { IOIteratorNext(iterator.0) };
            (port != 0).then_some(Self(port))
        })
        .collect()
    }

    pub fn dictionary(&self, key: &CFString) -> Option<CFDictionary<CFString, CFType>> {
        let value = unsafe {
            IORegistryEntryCreateCFProperty(self.0, key.as_concrete_TypeRef(), ptr::null(), 0)
        };
        if value.is_null() {
            return None;
        }
        let value = unsafe { CFType::wrap_under_create_rule(value) };
        value.instance_of::<CFDictionary>().then(|| unsafe {
            CFDictionary::wrap_under_get_rule(value.as_CFTypeRef() as CFDictionaryRef)
        })
    }
}

pub fn integer(dictionary: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<i64> {
    dictionary.find(key)?.downcast::<CFNumber>()?.to_i64()
}

const SMC_CALL: u32 = 2;
const READ_BYTES: u8 = 5;
const READ_INDEX: u8 = 8;
const READ_INFO: u8 = 9;
const FLOAT: u32 = u32::from_be_bytes(*b"flt ");

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcParam {
    key: u32,
    version: [u8; 8],
    limits: [u32; 4],
    size: u32,
    kind: u32,
    attributes: u8,
    padding: [u8; 3],
    result: u8,
    status: u8,
    command: u8,
    index: u32,
    bytes: [u8; 32],
}

const _: () = assert!(size_of::<SmcParam>() == 80);

pub struct Smc(Port);

impl Drop for Smc {
    fn drop(&mut self) {
        unsafe { IOServiceClose(self.0) };
    }
}

impl Smc {
    pub fn open() -> Option<Self> {
        let service = Service::first(c"AppleSMCKeysEndpoint").or_else(|| Service::first(c"AppleSMC"))?;
        let mut connection = 0;
        let status = unsafe { IOServiceOpen(service.0, mach_task_self_, 0, &mut connection) };
        (status == 0).then_some(Self(connection))
    }

    fn call(&self, input: SmcParam) -> Option<SmcParam> {
        let mut output = SmcParam::default();
        let mut size = size_of::<SmcParam>();
        let status = unsafe {
            IOConnectCallStructMethod(
                self.0,
                SMC_CALL,
                (&raw const input).cast(),
                size,
                (&raw mut output).cast(),
                &mut size,
            )
        };
        (status == 0 && output.result == 0).then_some(output)
    }

    fn info(&self, key: u32) -> Option<SmcParam> {
        self.call(SmcParam { key, command: READ_INFO, ..Default::default() })
    }

    fn bytes(&self, key: u32, size: u32) -> Option<[u8; 32]> {
        self.call(SmcParam { key, size, command: READ_BYTES, ..Default::default() })
            .map(|output| output.bytes)
    }

    pub fn float(&self, key: u32) -> Option<f32> {
        let bytes = self.bytes(key, 4)?;
        let value = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        value.is_finite().then_some(value)
    }

    pub fn float_key(&self, name: &[u8; 4]) -> Option<u32> {
        let key = u32::from_be_bytes(*name);
        (self.info(key)?.kind == FLOAT).then_some(key)
    }

    pub fn float_keys(&self, accept: impl Fn([u8; 4]) -> bool) -> Vec<u32> {
        let counter = u32::from_be_bytes(*b"#KEY");
        let count = self
            .info(counter)
            .and_then(|info| self.bytes(counter, info.size))
            .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        (0..count)
            .filter_map(|index| {
                let key = self
                    .call(SmcParam { command: READ_INDEX, index, ..Default::default() })?
                    .key;
                (accept(key.to_be_bytes()) && self.info(key)?.kind == FLOAT).then_some(key)
            })
            .collect()
    }
}
