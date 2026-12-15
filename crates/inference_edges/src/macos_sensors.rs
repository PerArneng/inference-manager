#![allow(unsafe_code)]

//! macOS IOKit HID thermal sensor reader (Apple Silicon / macOS, rootless).
//!
//! Queries `IOHIDEventSystemClient` for Apple vendor thermal sensors
//! (`PrimaryUsagePage = 0xFF00`, `PrimaryUsage = 5`) and returns `(product_name, celsius)` pairs.

use std::ffi::{c_char, c_void, CStr};
use std::ptr;

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFStringRef = *const c_void;
type CFNumberRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFArrayRef = *const c_void;
type CFIndex = isize;
type CFStringEncoding = u32;
type CFTypeID = usize;

type IOHIDEventSystemClientRef = *const c_void;
type IOHIDServiceClientRef = *const c_void;
type IOHIDEventRef = *const c_void;

#[repr(C)]
struct CFDictionaryKeyCallBacks {
    _private: [u8; 0],
}

#[repr(C)]
struct CFDictionaryValueCallBacks {
    _private: [u8; 0],
}

const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;
const K_CF_NUMBER_SINT32_TYPE: CFIndex = 3;

const PRIMARY_USAGE_PAGE_APPLE_VENDOR: i32 = 0xFF00;
const PRIMARY_USAGE_TEMPERATURE: i32 = 5;

const K_IOHID_EVENT_TYPE_TEMPERATURE: u32 = 15;
const K_IOHID_EVENT_FIELD_TEMPERATURE_LEVEL: u32 = 15 << 16;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeDictionaryKeyCallBacks: CFDictionaryKeyCallBacks;
    static kCFTypeDictionaryValueCallBacks: CFDictionaryValueCallBacks;

    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: CFIndex,
        key_callbacks: *const CFDictionaryKeyCallBacks,
        value_callbacks: *const CFDictionaryValueCallBacks,
    ) -> CFDictionaryRef;

    fn CFStringCreateWithCString(
        allocator: CFAllocatorRef,
        c_str: *const c_char,
        encoding: CFStringEncoding,
    ) -> CFStringRef;

    fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: CFStringEncoding,
    ) -> u8;

    fn CFNumberCreate(
        allocator: CFAllocatorRef,
        the_type: CFIndex,
        value_ptr: *const c_void,
    ) -> CFNumberRef;

    fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> *const c_void;
    fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    fn CFStringGetTypeID() -> CFTypeID;
    fn CFRelease(cf: CFTypeRef);
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOHIDEventSystemClientCreate(allocator: CFAllocatorRef) -> IOHIDEventSystemClientRef;
    fn IOHIDEventSystemClientSetMatching(
        client: IOHIDEventSystemClientRef,
        match_dict: CFDictionaryRef,
    );
    fn IOHIDEventSystemClientCopyServices(client: IOHIDEventSystemClientRef) -> CFArrayRef;
    fn IOHIDServiceClientCopyProperty(
        service: IOHIDServiceClientRef,
        key: CFStringRef,
    ) -> CFTypeRef;
    fn IOHIDServiceClientCopyEvent(
        service: IOHIDServiceClientRef,
        event_type: u32,
        matching: IOHIDEventRef,
        options: u32,
    ) -> IOHIDEventRef;
    fn IOHIDEventGetFloatValue(event: IOHIDEventRef, field: u32) -> f64;
}

/// RAII guard for owned CoreFoundation objects returned by Create/Copy APIs.
struct CfOwned(CFTypeRef);

impl CfOwned {
    fn new(ptr: CFTypeRef) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is a non-null owned CoreFoundation reference created/copied
            // via a CF or IOKit Create/Copy function and released exactly once here.
            unsafe {
                CFRelease(self.0);
            }
        }
    }
}

/// Read live macOS IOKit HID thermal sensors as `(sensor_name, temperature_celsius)` pairs.
///
/// Returns an empty `Vec` if IOKit HID services are unavailable (e.g. restricted sandbox)
/// or no thermal sensors are reported.
pub fn read_thermal_sensors() -> Vec<(String, f64)> {
    read_thermal_sensors_inner().unwrap_or_default()
}

fn read_thermal_sensors_inner() -> Option<Vec<(String, f64)>> {
    // SAFETY: All CoreFoundation and IOKit calls check returned pointers for null and
    // wrap every owned object in `CfOwned` so `CFRelease` runs on every exit path.
    unsafe {
        let client = CfOwned::new(IOHIDEventSystemClientCreate(ptr::null()))?;

        let page_key = CfOwned::new(CFStringCreateWithCString(
            ptr::null(),
            c"PrimaryUsagePage".as_ptr(),
            K_CF_STRING_ENCODING_UTF8,
        ))?;
        let usage_key = CfOwned::new(CFStringCreateWithCString(
            ptr::null(),
            c"PrimaryUsage".as_ptr(),
            K_CF_STRING_ENCODING_UTF8,
        ))?;
        let page_val = PRIMARY_USAGE_PAGE_APPLE_VENDOR;
        let usage_val = PRIMARY_USAGE_TEMPERATURE;
        let page_num = CfOwned::new(CFNumberCreate(
            ptr::null(),
            K_CF_NUMBER_SINT32_TYPE,
            (&page_val as *const i32).cast::<c_void>(),
        ))?;
        let usage_num = CfOwned::new(CFNumberCreate(
            ptr::null(),
            K_CF_NUMBER_SINT32_TYPE,
            (&usage_val as *const i32).cast::<c_void>(),
        ))?;

        let keys = [page_key.as_ptr(), usage_key.as_ptr()];
        let values = [page_num.as_ptr(), usage_num.as_ptr()];
        let matching_dict = CfOwned::new(CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            keys.len() as CFIndex,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        ))?;

        IOHIDEventSystemClientSetMatching(client.as_ptr(), matching_dict.as_ptr());

        let services = CfOwned::new(IOHIDEventSystemClientCopyServices(client.as_ptr()))?;
        let product_key = CfOwned::new(CFStringCreateWithCString(
            ptr::null(),
            c"Product".as_ptr(),
            K_CF_STRING_ENCODING_UTF8,
        ))?;

        let string_type_id = CFStringGetTypeID();
        let count = CFArrayGetCount(services.as_ptr());
        if count <= 0 {
            return Some(Vec::new());
        }

        let mut readings = Vec::with_capacity(count as usize);
        let mut buf = [0_u8; 256];

        for idx in 0..count {
            let service = CFArrayGetValueAtIndex(services.as_ptr(), idx);
            if service.is_null() {
                continue;
            }

            let Some(product_cf) = CfOwned::new(IOHIDServiceClientCopyProperty(
                service,
                product_key.as_ptr(),
            )) else {
                continue;
            };

            if CFGetTypeID(product_cf.as_ptr()) != string_type_id {
                continue;
            }

            let ok = CFStringGetCString(
                product_cf.as_ptr(),
                buf.as_mut_ptr().cast::<c_char>(),
                buf.len() as CFIndex,
                K_CF_STRING_ENCODING_UTF8,
            );
            if ok == 0 {
                continue;
            }

            let name = CStr::from_ptr(buf.as_ptr().cast::<c_char>())
                .to_string_lossy()
                .into_owned();

            let Some(event) = CfOwned::new(IOHIDServiceClientCopyEvent(
                service,
                K_IOHID_EVENT_TYPE_TEMPERATURE,
                ptr::null(),
                0,
            )) else {
                continue;
            };

            let temp =
                IOHIDEventGetFloatValue(event.as_ptr(), K_IOHID_EVENT_FIELD_TEMPERATURE_LEVEL);
            readings.push((name, temp));
        }

        Some(readings)
    }
}
