use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use cockpit_proto::{Audio, AudioDevice, Channel};
use core_foundation::base::TCFType;
use core_foundation::string::{CFString, CFStringRef};

const fn code(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

const SYSTEM: u32 = 1;
const GLOBAL: u32 = code(b"glob");
const NAME: u32 = code(b"lnam");
const VOLUME: u32 = code(b"vmvc");
const MUTE: u32 = code(b"mute");

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
    fn AudioObjectSetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> i32;
    fn AudioObjectIsPropertySettable(object: u32, address: *const Address, out: *mut u8) -> i32;
}

fn read<T: Copy>(object: u32, selector: u32, scope: u32, mut value: T) -> Option<T> {
    let address = Address { selector, scope, element: 0 };
    let mut size = size_of::<T>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &address,
            0,
            ptr::null(),
            &mut size,
            (&raw mut value).cast(),
        )
    };
    (status == 0).then_some(value)
}

fn write<T: Copy>(object: u32, selector: u32, scope: u32, value: T) -> bool {
    let address = Address { selector, scope, element: 0 };
    let size = size_of::<T>() as u32;
    unsafe {
        AudioObjectSetPropertyData(object, &address, 0, ptr::null(), size, (&raw const value).cast())
            == 0
    }
}

fn is_settable(object: u32, selector: u32, scope: u32) -> bool {
    let address = Address { selector, scope, element: 0 };
    let mut settable = 0;
    unsafe { AudioObjectIsPropertySettable(object, &address, &mut settable) == 0 && settable != 0 }
}

fn default_device(channel: Channel) -> Option<(u32, u32)> {
    let (selector, scope) = match channel {
        Channel::Output => (code(b"dOut"), code(b"outp")),
        Channel::Input => (code(b"dIn "), code(b"inpt")),
    };
    read(SYSTEM, selector, GLOBAL, 0).filter(|&device| device != 0).map(|device| (device, scope))
}

fn describe(channel: Channel) -> AudioDevice {
    let Some((device, scope)) = default_device(channel) else { return AudioDevice::default() };
    let name = read::<CFStringRef>(device, NAME, GLOBAL, ptr::null())
        .filter(|name| !name.is_null())
        .map(|name| unsafe { CFString::wrap_under_create_rule(name) }.to_string())
        .unwrap_or_default();
    AudioDevice {
        name,
        level: is_settable(device, VOLUME, scope)
            .then(|| read(device, VOLUME, scope, 0.0))
            .flatten(),
        muted: is_settable(device, MUTE, scope)
            .then(|| read(device, MUTE, scope, 0u32))
            .flatten()
            .map(|muted| muted != 0),
    }
}

pub fn snapshot() -> Audio {
    Audio { output: describe(Channel::Output), input: describe(Channel::Input) }
}

pub fn set_level(channel: Channel, level: f32) -> bool {
    level.is_finite()
        && default_device(channel)
            .is_some_and(|(device, scope)| write(device, VOLUME, scope, level.clamp(0.0, 1.0)))
}

pub fn set_muted(channel: Channel, muted: bool) -> bool {
    default_device(channel)
        .is_some_and(|(device, scope)| write(device, MUTE, scope, u32::from(muted)))
}
