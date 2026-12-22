use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::{self, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::ptr;
use std::time::Duration;

use cockpit_proto::{LAUNCHED, LAUNCHER_PORT};

const APPLICATION: &CStr = c"dev.catanna.cockpit";
const FRAMEWORK: &CStr =
    c"/System/Library/PrivateFrameworks/SpringBoardServices.framework/SpringBoardServices";
const UTF8: u32 = 0x0800_0100;
const RTLD_NOW: c_int = 2;

type Launch = unsafe extern "C" fn(*const c_void, u8) -> c_int;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> *const c_void;
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

fn resolve_launch() -> io::Result<Launch> {
    let symbol = unsafe {
        let library = dlopen(FRAMEWORK.as_ptr(), RTLD_NOW);
        if library.is_null() {
            ptr::null_mut()
        } else {
            dlsym(library, c"SBSLaunchApplicationWithIdentifier".as_ptr())
        }
    };
    if symbol.is_null() {
        return Err(io::Error::other("SpringBoardServices is unavailable"));
    }
    Ok(unsafe { std::mem::transmute::<*mut c_void, Launch>(symbol) })
}

pub fn run() -> io::Result<()> {
    let launch = resolve_launch()?;
    let identifier = unsafe { CFStringCreateWithCString(ptr::null(), APPLICATION.as_ptr(), UTF8) };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, LAUNCHER_PORT))?;
    loop {
        let (mut stream, _) = listener.accept()?;
        let code = unsafe { launch(identifier, 0) };
        let status = if code == 0 { LAUNCHED } else { code.clamp(1, 255) as u8 };
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = stream.write_all(&[status]);
    }
}
