use std::ffi::c_void;
use std::ptr;
use std::time::Instant;

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::{
    CFDictionary, CFDictionaryRef, CFMutableDictionary, CFMutableDictionaryRef,
};
use core_foundation::string::{CFString, CFStringRef};

#[link(name = "IOReport")]
unsafe extern "C" {
    fn IOReportCopyChannelsInGroup(
        group: CFStringRef,
        subgroup: CFStringRef,
        a: u64,
        b: u64,
        c: u64,
    ) -> CFDictionaryRef;
    fn IOReportCreateSubscription(
        allocator: *const c_void,
        desired: CFMutableDictionaryRef,
        subscribed: *mut CFMutableDictionaryRef,
        id: u64,
        options: CFTypeRef,
    ) -> CFTypeRef;
    fn IOReportCreateSamples(
        subscription: CFTypeRef,
        channels: CFMutableDictionaryRef,
        options: CFTypeRef,
    ) -> CFDictionaryRef;
    fn IOReportCreateSamplesDelta(
        previous: CFDictionaryRef,
        current: CFDictionaryRef,
        options: CFTypeRef,
    ) -> CFDictionaryRef;
    fn IOReportChannelGetChannelName(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportChannelGetUnitLabel(channel: CFDictionaryRef) -> CFStringRef;
    fn IOReportSimpleGetIntegerValue(channel: CFDictionaryRef, index: i32) -> i64;
}

type Channels = CFDictionary<CFString, CFType>;

pub struct GpuEnergy {
    subscription: CFType,
    channels: CFMutableDictionary,
    previous: Channels,
    sampled_at: Instant,
    joules_per_unit: f64,
}

fn channel_list(channels: &Channels) -> Option<CFArray<CFType>> {
    let list = channels.find(CFString::from_static_string("IOReportChannels"))?;
    Some(unsafe { CFArray::wrap_under_get_rule(list.as_CFTypeRef() as CFArrayRef) })
}

unsafe fn text(value: CFStringRef) -> String {
    if value.is_null() {
        String::new()
    } else {
        unsafe { CFString::wrap_under_get_rule(value) }.to_string()
    }
}

fn sample(subscription: &CFType, channels: &CFMutableDictionary) -> Option<Channels> {
    let raw = unsafe {
        IOReportCreateSamples(
            subscription.as_CFTypeRef(),
            channels.as_concrete_TypeRef(),
            ptr::null(),
        )
    };
    (!raw.is_null()).then(|| unsafe { CFDictionary::wrap_under_create_rule(raw) })
}

impl GpuEnergy {
    pub fn open() -> Option<Self> {
        let group = CFString::from_static_string("Energy Model");
        let raw = unsafe {
            IOReportCopyChannelsInGroup(group.as_concrete_TypeRef(), ptr::null(), 0, 0, 0)
        };
        if raw.is_null() {
            return None;
        }
        let all: Channels = unsafe { CFDictionary::wrap_under_create_rule(raw) };
        let list = channel_list(&all)?;
        let gpu = list.iter().find(|channel| unsafe {
            text(IOReportChannelGetChannelName(channel.as_CFTypeRef() as CFDictionaryRef))
                == "GPU Energy"
        })?;
        let unit =
            unsafe { text(IOReportChannelGetUnitLabel(gpu.as_CFTypeRef() as CFDictionaryRef)) };
        let joules_per_unit = match unit.trim() {
            "nJ" => 1e-9,
            "uJ" => 1e-6,
            "mJ" => 1e-3,
            _ => return None,
        };
        let only_gpu = CFArray::from_CFTypes(&[gpu.clone()]);
        let mut desired: CFMutableDictionary<CFString, CFType> = CFMutableDictionary::from(&all);
        desired.set(CFString::from_static_string("IOReportChannels"), only_gpu.as_CFType());

        let mut subscribed = ptr::null_mut();
        let subscription = unsafe {
            IOReportCreateSubscription(
                ptr::null(),
                desired.as_concrete_TypeRef(),
                &mut subscribed,
                0,
                ptr::null(),
            )
        };
        if subscription.is_null() || subscribed.is_null() {
            return None;
        }
        let subscription = unsafe { CFType::wrap_under_create_rule(subscription) };
        let channels = unsafe { CFMutableDictionary::wrap_under_create_rule(subscribed) };
        let previous = sample(&subscription, &channels)?;
        Some(Self { subscription, channels, previous, sampled_at: Instant::now(), joules_per_unit })
    }

    pub fn watts(&mut self) -> Option<f32> {
        let current = sample(&self.subscription, &self.channels)?;
        let now = Instant::now();
        let elapsed = now.duration_since(self.sampled_at).as_secs_f64();
        let raw = unsafe {
            IOReportCreateSamplesDelta(
                self.previous.as_concrete_TypeRef(),
                current.as_concrete_TypeRef(),
                ptr::null(),
            )
        };
        self.previous = current;
        self.sampled_at = now;
        if raw.is_null() || elapsed <= 0.0 {
            return None;
        }
        let delta: Channels = unsafe { CFDictionary::wrap_under_create_rule(raw) };
        let list = channel_list(&delta)?;
        let channel = list.get(0)?;
        let units =
            unsafe { IOReportSimpleGetIntegerValue(channel.as_CFTypeRef() as CFDictionaryRef, 0) };
        Some((units as f64 * self.joules_per_unit / elapsed) as f32)
    }
}
