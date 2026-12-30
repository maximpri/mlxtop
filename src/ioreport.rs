// SPDX-License-Identifier: MIT
//! The Apple GPU's power and clock, and the CPU clusters' clocks, from the
//! kernel's IOReport channels, read without sudo.
//!
//! mlxtop does not link Apple's private `libIOReport`. That library is a thin
//! client of the public `IOReportHub` IOKit service, and this module talks to
//! the service the same way, through public IOKit and CoreFoundation calls:
//!
//! - Each driver lists its channels in an `IOReportLegend` registry property:
//!   group, subgroup, name, channel id, channel type and unit.
//! - The samples are `IOReportElement` records, 64 bytes each, laid out in
//!   the public `Kernel.framework/Headers/IOKit/IOReportTypes.h`. The units
//!   are encoded as that header describes.
//! - The CPU and GPU clock for each performance state is in the device tree,
//!   in `pmgr`'s `voltage-states*` properties.
//!
//! Apple does not document the `IOReportUserClient` selectors. They were
//! recorded by intercepting the IOKit calls `libIOReport` makes (2026-12,
//! macOS 27 on M4 and M4 Max):
//!
//! - 0 opens a session;
//! - 2 subscribes to an `IOReportInterestList`, returning a subscription id;
//! - memory type 0 maps the element buffer;
//! - 3, with the subscription id, refreshes it.
//!
//! If a call fails, the reading stays off for the run.
//!
//! The power manager's own "Energy Model" totals (CPU, ANE, DRAM) never
//! change for a process without root, so only the GPU driver's
//! "GPU Energy" channel gives power.

// Off macOS nothing reads the chip, so only the tests build these types.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::time::{Duration, Instant};

/// Time spent in each performance state of one block: the GPU, or one CPU
/// cluster. Each entry is a state's name and its cumulative ticks, in the
/// order the driver numbers them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct States {
    pub(crate) states: Vec<(String, u64)>,
}

/// Cumulative counters at one moment, with the clock tables they are read
/// against.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Snapshot {
    pub(crate) at: Instant,
    /// Energy the GPU has used, in nanojoules.
    pub(crate) gpu_energy_nj: Option<u64>,
    pub(crate) gpu: Option<States>,
    /// One entry per efficiency or performance cluster: M4 Max has two P
    /// clusters, M4 one.
    pub(crate) efficiency: Vec<States>,
    pub(crate) performance: Vec<States>,
    pub(crate) tables: ClockTables,
}

/// The clock, in MHz, of each working state, lowest state first.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ClockTables {
    pub(crate) gpu: Vec<u32>,
    pub(crate) efficiency: Vec<u32>,
    pub(crate) performance: Vec<u32>,
}

/// How busy a block was over the interval, and how fast it ran while busy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Activity {
    /// The share of the interval spent in a working state, in percent.
    pub(crate) busy: u8,
    /// The average clock while working, in MHz; `None` when the block did
    /// not work or its clock table does not match its states.
    pub(crate) mhz: Option<u32>,
    pub(crate) max_mhz: Option<u32>,
}

/// What the chip did between two snapshots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct SocReading {
    /// The GPU's average power, in milliwatts.
    pub(crate) gpu_mw: Option<u64>,
    pub(crate) gpu: Option<Activity>,
    pub(crate) efficiency: Option<Activity>,
    pub(crate) performance: Option<Activity>,
}

impl SocReading {
    /// The GPU's clock while it worked, once it worked a fifth of the
    /// interval: below that the clock is the desktop's, not the model's,
    /// and only a working GPU's clock can be held back.
    pub(crate) fn gpu_clock(&self) -> Option<(u32, Option<u32>)> {
        let gpu = self.gpu.filter(|gpu| gpu.busy >= CLOCK_MIN_BUSY)?;
        Some((gpu.mhz?, gpu.max_mhz))
    }

    /// The GPU's clock and its highest while it is held back: at least
    /// `HELD_MIN_BUSY`% busy, yet below `HELD_SHARE`% of its highest clock.
    /// A lightly loaded GPU at a low clock is only saving power, never held.
    pub(crate) fn held_clock(&self) -> Option<(u32, u32)> {
        let gpu = self.gpu.filter(|gpu| gpu.busy >= HELD_MIN_BUSY)?;
        let (mhz, max) = (gpu.mhz?, gpu.max_mhz?);
        (u64::from(mhz) * 100 < u64::from(max) * HELD_SHARE).then_some((mhz, max))
    }
}

/// How busy the GPU must be for a low clock to mean it is held back.
const HELD_MIN_BUSY: u8 = 90;
/// The share of its highest clock, in percent, below which a busy GPU is
/// held back.
const HELD_SHARE: u64 = 90;

/// An Apple GPU's power: tenths of a watt below 10 W, where it spends
/// most of its time (`0.3 W`, `8.5 W`), whole watts above (`21 W`).
pub(crate) fn watts_label(milliwatts: u64) -> String {
    if milliwatts < 9_950 {
        format!("{:.1} W", milliwatts as f64 / 1000.0)
    } else {
        format!("{} W", (milliwatts + 500) / 1000)
    }
}

/// Below this share of busy time the average clock is not shown.
const CLOCK_MIN_BUSY: u8 = 20;

/// States in which a block does no work.
fn idle(name: &str) -> bool {
    matches!(name, "IDLE" | "OFF" | "DOWN")
}

/// What happened between `previous` and `current`: `None` when no time
/// passed or nothing could be compared.
pub(crate) fn reading(previous: &Snapshot, current: &Snapshot) -> Option<SocReading> {
    let elapsed = current.at.checked_duration_since(previous.at)?;
    if elapsed.is_zero() {
        return None;
    }
    let reading = SocReading {
        gpu_mw: power_mw(previous.gpu_energy_nj, current.gpu_energy_nj, elapsed),
        gpu: activity(
            previous.gpu.as_slice(),
            current.gpu.as_slice(),
            &current.tables.gpu,
        ),
        efficiency: activity(
            &previous.efficiency,
            &current.efficiency,
            &current.tables.efficiency,
        ),
        performance: activity(
            &previous.performance,
            &current.performance,
            &current.tables.performance,
        ),
    };
    (reading != SocReading::default()).then_some(reading)
}

fn power_mw(previous: Option<u64>, current: Option<u64>, elapsed: Duration) -> Option<u64> {
    let used = current?.checked_sub(previous?)?;
    let milliwatts = used as f64 / elapsed.as_nanos() as f64 * 1000.0;
    Some(milliwatts.round() as u64)
}

/// Busy share and average clock over one or more blocks of a kind (the GPU,
/// or every efficiency cluster), from the change in their state times. A
/// block whose states changed shape, or whose counters went backwards, is
/// not compared.
fn activity(previous: &[States], current: &[States], table: &[u32]) -> Option<Activity> {
    if previous.len() != current.len() {
        return None;
    }
    let (mut total, mut busy, mut weighted, mut timed) = (0_u64, 0_u64, 0_u128, 0_u64);
    let mut clock_known = !table.is_empty();
    for (before, after) in previous.iter().zip(current) {
        if before.states.len() != after.states.len() {
            return None;
        }
        let working: Vec<u64> = after
            .states
            .iter()
            .zip(&before.states)
            .map(|((name, now), (_, then))| now.checked_sub(*then).map(|ticks| (name, ticks)))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .filter_map(|(name, ticks)| {
                total += ticks;
                (!idle(name)).then_some(ticks)
            })
            .collect();
        busy += working.iter().sum::<u64>();
        if working.len() == table.len() {
            for (ticks, mhz) in working.iter().zip(table) {
                weighted += u128::from(*ticks) * u128::from(*mhz);
                timed += ticks;
            }
        } else {
            clock_known = false;
        }
    }
    if total == 0 {
        return None;
    }
    let mhz = (clock_known && timed > 0).then(|| (weighted / u128::from(timed)) as u32);
    Some(Activity {
        busy: (busy * 100 / total) as u8,
        mhz,
        max_mhz: clock_known.then(|| table.iter().copied().max()).flatten(),
    })
}

/// A device-tree `voltage-states*` property as clocks in MHz: pairs of
/// little-endian u32 (clock, voltage), with off states (clock 0) dropped.
/// Some chips give the clock in Hz, others in kHz; no Apple clock reaches
/// 10 GHz, nor falls under 10 MHz, so the size tells them apart.
pub(crate) fn clock_table(bytes: &[u8]) -> Vec<u32> {
    let clocks: Vec<u32> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|pair| u32::from_le_bytes([pair[0], pair[1], pair[2], pair[3]]))
        .filter(|clock| *clock > 0)
        .collect();
    let divisor = if clocks.iter().any(|clock| *clock >= 10_000_000) {
        1_000_000
    } else {
        1_000
    };
    clocks.into_iter().map(|clock| clock / divisor).collect()
}

/// A state's 8-character code, as `IOREPORT_MAKEID` packs it: `P15`,
/// `V19P0`, `IDLE`.
pub(crate) fn state_name(id: u64) -> String {
    id.to_be_bytes()
        .iter()
        .filter(|byte| byte.is_ascii_graphic())
        .map(|byte| char::from(*byte))
        .collect()
}

/// The factor that turns a channel's energy values into nanojoules, from
/// its IOReport unit: `None` for a unit that is not energy.
pub(crate) fn nanojoules_per_unit(unit: u64) -> Option<f64> {
    const ENERGY: u64 = 3;
    if unit >> 56 != ENERGY {
        return None;
    }
    let exponent = ((unit >> 32) & 0xff) as i32 - 127;
    Some(10_f64.powi(exponent + 9))
}

/// The latest counters, from a reader opened on first use; `None` where
/// IOReport cannot be read.
#[cfg(target_os = "macos")]
pub(crate) fn snapshot() -> Option<Snapshot> {
    use std::sync::Mutex;
    enum State {
        Untried,
        Off,
        On(Box<native::Reader>),
    }
    static READER: Mutex<State> = Mutex::new(State::Untried);
    let mut state = READER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if matches!(*state, State::Untried) {
        *state = match native::Reader::open() {
            Some(reader) => State::On(Box::new(reader)),
            None => State::Off,
        };
    }
    match &*state {
        State::On(reader) => reader.snapshot(),
        _ => None,
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) fn temperatures() -> crate::host::AppleTemperatures {
    native::temperatures()
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) use native::{ane_active, gpu_stats, gpu_times, system_power_mw};

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod native {
    //! The IOKit side: find the channels, subscribe, and read samples.
    use super::{clock_table, nanojoules_per_unit, state_name, ClockTables, Snapshot, States};
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::time::Instant;

    type CFTypeRef = *const c_void;
    type KernReturn = i32;
    type MachPort = u32;

    const UTF8: u32 = 0x0800_0100;
    const SINT64: isize = 4;
    const ITERATE_RECURSIVELY: u32 = 1;
    const MAP_ANYWHERE: u32 = 1;
    const ELEMENT_BYTES: usize = 64;
    const FORMAT_SIMPLE: u8 = 1;
    const FORMAT_STATE: u8 = 2;
    // `IOReportUserClient` selectors and memory type, recorded from
    // `libIOReport`'s calls (see the module comment).
    const OPEN: u32 = 0;
    const SUBSCRIBE: u32 = 2;
    const UPDATE: u32 = 3;
    const ELEMENTS: u32 = 0;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        static mach_task_self_: MachPort;
        fn IOServiceMatching(name: *const c_char) -> *mut c_void;
        fn IOServiceGetMatchingService(main: MachPort, matching: *mut c_void) -> MachPort;
        fn IOServiceOpen(
            service: MachPort,
            task: MachPort,
            kind: u32,
            connect: *mut MachPort,
        ) -> KernReturn;
        fn IOServiceClose(connect: MachPort) -> KernReturn;
        fn IOObjectRelease(object: MachPort) -> KernReturn;
        fn IORegistryCreateIterator(
            main: MachPort,
            plane: *const c_char,
            options: u32,
            iterator: *mut MachPort,
        ) -> KernReturn;
        fn IOIteratorNext(iterator: MachPort) -> MachPort;
        #[cfg(target_arch = "aarch64")]
        fn IOIteratorIsValid(iterator: MachPort) -> u32;
        #[cfg(target_arch = "aarch64")]
        fn IORegistryEntryGetChildIterator(
            entry: MachPort,
            plane: *const c_char,
            iterator: *mut MachPort,
        ) -> KernReturn;
        #[cfg(target_arch = "aarch64")]
        fn IOObjectConformsTo(entry: MachPort, class: *const c_char) -> u32;
        fn IORegistryEntryFromPath(main: MachPort, path: *const c_char) -> MachPort;
        fn IORegistryEntryCreateCFProperty(
            entry: MachPort,
            key: CFTypeRef,
            allocator: CFTypeRef,
            options: u32,
        ) -> CFTypeRef;
        fn IORegistryEntryGetRegistryEntryID(entry: MachPort, id: *mut u64) -> KernReturn;
        fn IOConnectCallScalarMethod(
            connect: MachPort,
            selector: u32,
            input: *const u64,
            input_count: u32,
            output: *mut u64,
            output_count: *mut u32,
        ) -> KernReturn;
        fn IOConnectCallMethod(
            connect: MachPort,
            selector: u32,
            input: *const u64,
            input_count: u32,
            input_struct: *const c_void,
            input_struct_size: usize,
            output: *mut u64,
            output_count: *mut u32,
            output_struct: *mut c_void,
            output_struct_size: *mut usize,
        ) -> KernReturn;
        fn IOConnectMapMemory64(
            connect: MachPort,
            kind: u32,
            task: MachPort,
            address: *mut u64,
            size: *mut u64,
            options: u32,
        ) -> KernReturn;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(
            allocator: CFTypeRef,
            text: *const c_char,
            encoding: u32,
        ) -> CFTypeRef;
        fn CFStringGetCString(
            string: CFTypeRef,
            buffer: *mut c_char,
            size: isize,
            encoding: u32,
        ) -> u8;
        fn CFGetTypeID(object: CFTypeRef) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFArrayGetTypeID() -> usize;
        fn CFDictionaryGetTypeID() -> usize;
        fn CFDataGetTypeID() -> usize;
        fn CFNumberGetValue(number: CFTypeRef, kind: isize, value: *mut c_void) -> u8;
        fn CFArrayGetCount(array: CFTypeRef) -> isize;
        fn CFArrayGetValueAtIndex(array: CFTypeRef, index: isize) -> CFTypeRef;
        fn CFDictionaryGetValue(dictionary: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        fn CFDataGetLength(data: CFTypeRef) -> isize;
        fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
        fn CFRelease(object: CFTypeRef);
    }

    /// A CoreFoundation object this module created, released on drop.
    struct Owned(CFTypeRef);

    impl Owned {
        fn new(object: CFTypeRef) -> Option<Self> {
            // Lazily: a wrapper built for a null object would release it.
            (!object.is_null()).then(|| Self(object))
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: the object came from a Create/Copy call and is
            // released once.
            unsafe { CFRelease(self.0) }
        }
    }

    // Read a single float sensor. Selector 2 receives an 80-byte SMC
    // packet. Only key information (9) and read (5) are requested.
    #[cfg(target_arch = "aarch64")]
    fn smc_float(port: MachPort, key: [u8; 4], present: &mut bool) -> Option<f32> {
        let mut request = [0u8; 80];
        request[..4].copy_from_slice(&u32::from_be_bytes(key).to_ne_bytes());
        for op in [9, 5] {
            request[42] = op;
            let mut reply = [0u8; 80];
            let mut len = reply.len();
            // SAFETY: the caller holds the open client. Both byte arrays
            // live through the call. No scalar inputs or outputs are used.
            let status = unsafe {
                IOConnectCallMethod(
                    port,
                    2,
                    std::ptr::null(),
                    0,
                    request.as_ptr().cast(),
                    request.len(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    reply.as_mut_ptr().cast(),
                    &mut len,
                )
            };
            if status != 0 || len != reply.len() || reply[40] != 0 {
                return None;
            }
            if op == 9 {
                if reply[28..32] != 4u32.to_ne_bytes()
                    || reply[32..36] != u32::from_be_bytes(*b"flt ").to_ne_bytes()
                {
                    return None;
                }
                // An idle GPU can return no usable value for a valid key.
                // Remember its presence before attempting to read it.
                *present = true;
                request[28..40].copy_from_slice(&reply[28..40]);
            } else {
                return Some(f32::from_le_bytes(reply[48..52].try_into().ok()?));
            }
        }
        None
    }
    #[cfg(target_arch = "aarch64")]
    pub(super) fn temperatures() -> crate::host::AppleTemperatures {
        // SAFETY: matching consumes the dictionary. The returned service
        // and client each have one matching release on every success path.
        let service = unsafe {
            IOServiceGetMatchingService(0, IOServiceMatching(c"AppleSMCKeysEndpoint".as_ptr()))
        };
        if service == 0 {
            return crate::host::AppleTemperatures::default();
        }
        let mut port = 0;
        let opened = unsafe { IOServiceOpen(service, mach_task_self_, 0, &raw mut port) };
        unsafe { IOObjectRelease(service) };
        if opened != 0 {
            return crate::host::AppleTemperatures::default();
        }
        // Sensor names vary by chip. Ignore parked sensors and missing keys.
        let hottest = |keys: &[&[u8; 4]]| {
            let mut present = false;
            let value = keys
                .iter()
                .filter_map(|k| smc_float(port, **k, &mut present))
                .filter(|v| (10.0..=125.0).contains(v))
                .map(|v| v.round() as u64)
                .max();
            (value, present)
        };
        let (cpu, _) = hottest(&[
            b"Tp00", b"Tp04", b"Tp08", b"Tp0C", b"Tp0G", b"Tp0K", b"Tp0O", b"Tp0S", b"Tp1A",
            b"Tp1E", b"Te04", b"Te0R",
        ]);
        let (gpu, gpu_sensor) = hottest(&[
            b"Tg04", b"Tg0C", b"Tg0G", b"Tg0K", b"Tg0R", b"Tg0X", b"Tg0d", b"Tg0j", b"Tg1E",
            b"Tg1U", b"Tg2H", b"Tg2P",
        ]);
        unsafe { IOServiceClose(port) };
        crate::host::AppleTemperatures {
            cpu,
            gpu,
            gpu_sensor,
        }
    }
    fn cf_string(text: &str) -> Option<Owned> {
        let text = CString::new(text).ok()?;
        // SAFETY: a NUL-terminated string; the result is owned.
        Owned::new(unsafe { CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), UTF8) })
    }

    fn is(object: CFTypeRef, type_id: unsafe extern "C" fn() -> usize) -> bool {
        // SAFETY: a non-null CoreFoundation object.
        !object.is_null() && unsafe { CFGetTypeID(object) == type_id() }
    }

    fn string(object: CFTypeRef) -> Option<String> {
        if !is(object, CFStringGetTypeID) {
            return None;
        }
        let mut buffer = [0 as c_char; 256];
        // SAFETY: the buffer's size is passed; the result is NUL-terminated.
        let ok =
            unsafe { CFStringGetCString(object, buffer.as_mut_ptr(), buffer.len() as isize, UTF8) };
        // SAFETY: as above.
        (ok != 0).then(|| {
            unsafe { CStr::from_ptr(buffer.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        })
    }

    fn number(object: CFTypeRef) -> Option<u64> {
        if !is(object, CFNumberGetTypeID) {
            return None;
        }
        let mut value = 0_i64;
        // SAFETY: an i64 receives a SInt64 value. Channel ids use all 64
        // bits, so the bits are kept as they are.
        let ok = unsafe { CFNumberGetValue(object, SINT64, (&raw mut value).cast()) };
        (ok != 0).then_some(value as u64)
    }

    fn array(object: CFTypeRef) -> Vec<CFTypeRef> {
        if !is(object, CFArrayGetTypeID) {
            return Vec::new();
        }
        // SAFETY: a CFArray; indices are within its count.
        let count = unsafe { CFArrayGetCount(object) };
        (0..count)
            .map(|index| unsafe { CFArrayGetValueAtIndex(object, index) })
            .collect()
    }

    fn get(dictionary: CFTypeRef, key: &str) -> CFTypeRef {
        if !is(dictionary, CFDictionaryGetTypeID) {
            return std::ptr::null();
        }
        match cf_string(key) {
            // SAFETY: a CFDictionary and a CFString key.
            Some(key) => unsafe { CFDictionaryGetValue(dictionary, key.0) },
            None => std::ptr::null(),
        }
    }

    fn property(entry: MachPort, key: &str) -> Option<Owned> {
        let key = cf_string(key)?;
        // SAFETY: a registry entry and a CFString key; the copy is owned.
        Owned::new(unsafe { IORegistryEntryCreateCFProperty(entry, key.0, std::ptr::null(), 0) })
    }

    #[cfg(target_arch = "aarch64")]
    struct RegistryObject(MachPort);

    #[cfg(target_arch = "aarch64")]
    impl Drop for RegistryObject {
        fn drop(&mut self) {
            // SAFETY: one owned service, entry or iterator from IOKit.
            unsafe { IOObjectRelease(self.0) };
        }
    }

    #[cfg(target_arch = "aarch64")]
    fn service(class: &CStr) -> Option<RegistryObject> {
        // SAFETY: class is NUL terminated. Matching consumes the dictionary.
        let matching = unsafe { IOServiceMatching(class.as_ptr()) };
        if matching.is_null() {
            return None;
        }
        let port = unsafe { IOServiceGetMatchingService(0, matching) };
        (port != 0).then(|| RegistryObject(port))
    }

    // Copy just the requested dictionary instead of formatting the whole
    // registry in an ioreg child process.
    #[cfg(target_arch = "aarch64")]
    fn service_property(class: &CStr, key: &str) -> Option<Owned> {
        property(service(class)?.0, key)
    }

    /// Sum Metal queues per process, as in parse_agx_gpu_times. An
    /// incomplete traversal needs a fresh listing, not partial counters.
    #[cfg(target_arch = "aarch64")]
    pub(crate) fn gpu_times() -> Option<std::collections::HashMap<u32, u64>> {
        let gpu = service(c"IOAccelerator")?;
        let mut iter = 0;
        // SAFETY: live GPU service, NUL-terminated plane and writable output.
        if unsafe { IORegistryEntryGetChildIterator(gpu.0, c"IOService".as_ptr(), &raw mut iter) }
            != 0
            || iter == 0
        {
            return None;
        }
        let iter = RegistryObject(iter);
        let mut totals = std::collections::HashMap::<u32, u64>::new();
        loop {
            // SAFETY: live iterator. Each non-null result is owned.
            let entry = unsafe { IOIteratorNext(iter.0) };
            if entry == 0 {
                break;
            }
            let client = RegistryObject(entry);
            // SAFETY: live entry and NUL-terminated class name.
            if unsafe { IOObjectConformsTo(client.0, c"AGXDeviceUserClient".as_ptr()) } == 0 {
                continue;
            }
            let usage = property(client.0, "AppUsage")?;
            let queues = array(usage.0);
            if queues.is_empty() {
                continue;
            }
            let creator = string(property(client.0, "IOUserClientCreator")?.0)?;
            let pid = crate::platform::agx_pid(&creator)?;
            for queue in queues {
                let time = number(get(queue, "accumulatedGPUTime"))?;
                let total = totals.entry(pid).or_default();
                *total = total.saturating_add(time);
            }
        }
        // SAFETY: the iterator is still owned here.
        (unsafe { IOIteratorIsValid(iter.0) } != 0 && !totals.is_empty()).then_some(totals)
    }

    #[cfg(target_arch = "aarch64")]
    pub(crate) fn gpu_stats() -> Option<crate::host::AppleGpu> {
        let stats = service_property(c"IOAccelerator", "PerformanceStatistics")?;
        let read = |key| number(get(stats.0, key));
        let percent = |key| read(key).filter(|v| *v <= 100).map(|v| v as u8);
        let renderer = percent("Renderer Utilization %");
        Some(crate::host::AppleGpu {
            utilization: percent("Device Utilization %").or(renderer)?,
            allocated: read("Alloc system memory")?,
            in_use: read("In use system memory")?,
            renderer,
            tiler: percent("Tiler Utilization %"),
        })
    }

    #[cfg(target_arch = "aarch64")]
    pub(crate) fn system_power_mw() -> Option<u64> {
        let telemetry = service_property(c"AppleSmartBattery", "PowerTelemetryData")?;
        number(get(telemetry.0, "SystemPowerIn"))
    }

    #[cfg(target_arch = "aarch64")]
    pub(crate) fn ane_active() -> Option<bool> {
        let power = service_property(c"H11ANEIn", "IOPowerManagement")?;
        number(get(power.0, "CurrentPowerState")).map(|v| v > 0)
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Block {
        GpuEnergy,
        Gpu,
        Efficiency,
        Performance,
    }

    /// One subscribed channel.
    struct Channel {
        provider: u64,
        id: u64,
        kind: u64,
        block: Block,
        /// Which cluster of its kind, for CPU clusters.
        cluster: usize,
        nanojoules: f64,
    }

    /// Which block a legend group's channel belongs to, if it is one this
    /// module reads.
    fn block(group: &str, subgroup: &str, name: &str) -> Option<Block> {
        match (group, subgroup) {
            ("Energy Model", _) if name == "GPU Energy" => Some(Block::GpuEnergy),
            ("GPU Stats", "GPU Performance States") => Some(Block::Gpu),
            ("CPU Stats", "CPU Complex Performance States") if name.starts_with("ECPU") => {
                Some(Block::Efficiency)
            }
            ("CPU Stats", "CPU Complex Performance States") if name.starts_with("PCPU") => {
                Some(Block::Performance)
            }
            _ => None,
        }
    }

    /// The channels this module reads, from every driver's legend.
    fn channels() -> Vec<Channel> {
        let mut channels = Vec::new();
        let mut iterator = 0;
        let plane = c"IOService";
        // SAFETY: the main port 0 is the default; the iterator is released.
        if unsafe {
            IORegistryCreateIterator(0, plane.as_ptr(), ITERATE_RECURSIVELY, &raw mut iterator)
        } != 0
        {
            return channels;
        }
        loop {
            // SAFETY: a valid iterator; each entry is released.
            let entry = unsafe { IOIteratorNext(iterator) };
            if entry == 0 {
                break;
            }
            if let Some(legend) = property(entry, "IOReportLegend") {
                let mut provider = 0;
                // SAFETY: a valid entry.
                unsafe { IORegistryEntryGetRegistryEntryID(entry, &raw mut provider) };
                for group in array(legend.0) {
                    let name = string(get(group, "IOReportGroupName")).unwrap_or_default();
                    let subgroup = string(get(group, "IOReportSubGroupName")).unwrap_or_default();
                    let unit = number(get(
                        get(group, "IOReportChannelInfo"),
                        "IOReportChannelUnit",
                    ));
                    for channel in array(get(group, "IOReportChannels")) {
                        let fields = array(channel);
                        let (Some(id), Some(kind)) = (
                            fields.first().and_then(|field| number(*field)),
                            fields.get(1).and_then(|field| number(*field)),
                        ) else {
                            continue;
                        };
                        let label = fields
                            .get(2)
                            .and_then(|field| string(*field))
                            .unwrap_or_default();
                        let Some(block) = block(&name, &subgroup, &label) else {
                            continue;
                        };
                        let nanojoules = match block {
                            Block::GpuEnergy => match unit.and_then(nanojoules_per_unit) {
                                Some(factor) => factor,
                                None => continue,
                            },
                            _ => 0.0,
                        };
                        channels.push(Channel {
                            provider,
                            id,
                            kind,
                            block,
                            cluster: 0,
                            nanojoules,
                        });
                    }
                }
            }
            // SAFETY: the entry came from the iterator.
            unsafe { IOObjectRelease(entry) };
        }
        // SAFETY: the iterator was created above.
        unsafe { IOObjectRelease(iterator) };
        channels
    }

    /// The clock tables in the device tree's power manager node.
    fn tables() -> ClockTables {
        let path = c"IODeviceTree:/arm-io/pmgr";
        // SAFETY: a NUL-terminated path; the entry is released.
        let entry = unsafe { IORegistryEntryFromPath(0, path.as_ptr()) };
        if entry == 0 {
            return ClockTables::default();
        }
        let table = |keys: &[&str]| {
            keys.iter()
                .find_map(|key| {
                    let data = property(entry, key)?;
                    if !is(data.0, CFDataGetTypeID) {
                        return None;
                    }
                    // SAFETY: a CFData; its bytes live while `data` does.
                    let bytes = unsafe {
                        std::slice::from_raw_parts(
                            CFDataGetBytePtr(data.0),
                            CFDataGetLength(data.0) as usize,
                        )
                    };
                    Some(clock_table(bytes)).filter(|table| !table.is_empty())
                })
                .unwrap_or_default()
        };
        let tables = ClockTables {
            gpu: table(&["voltage-states9-sram", "voltage-states9"]),
            efficiency: table(&["voltage-states1-sram", "voltage-states1"]),
            performance: table(&["voltage-states5-sram", "voltage-states5"]),
        };
        // SAFETY: the entry came from IORegistryEntryFromPath.
        unsafe { IOObjectRelease(entry) };
        tables
    }

    /// An open subscription to the channels above.
    pub(super) struct Reader {
        connection: MachPort,
        subscription: u64,
        address: u64,
        size: u64,
        channels: Vec<Channel>,
        clusters: (usize, usize),
        tables: ClockTables,
    }

    impl Reader {
        pub(super) fn open() -> Option<Self> {
            let mut channels = channels();
            if channels.is_empty() {
                return None;
            }
            // Number the clusters of each kind from 0.
            for block in [Block::Efficiency, Block::Performance] {
                for (index, channel) in channels
                    .iter_mut()
                    .filter(|channel| channel.block == block)
                    .enumerate()
                {
                    channel.cluster = index;
                }
            }
            let count = |block| {
                channels
                    .iter()
                    .filter(|channel| channel.block == block)
                    .count()
            };
            let clusters = (count(Block::Efficiency), count(Block::Performance));
            // `IOReportInterestList`: a u32 count padded to 8 bytes, then
            // {provider id, channel id, channel type} for each channel.
            let mut interests = vec![channels.len() as u64];
            for channel in &channels {
                interests.extend([channel.provider, channel.id, channel.kind]);
            }
            let hub = c"IOReportHub";
            // SAFETY: the matching dictionary is consumed by the call.
            let service =
                unsafe { IOServiceGetMatchingService(0, IOServiceMatching(hub.as_ptr())) };
            if service == 0 {
                return None;
            }
            let mut connection = 0;
            // SAFETY: a service from the registry; it is released after.
            let opened = unsafe { IOServiceOpen(service, mach_task_self_, 0, &raw mut connection) };
            unsafe { IOObjectRelease(service) };
            if opened != 0 {
                return None;
            }
            let mut reader = Self {
                connection,
                subscription: 0,
                address: 0,
                size: 0,
                channels,
                clusters,
                tables: tables(),
            };
            // SAFETY: an open connection. Output buffers are sized as passed.
            let started = unsafe {
                IOConnectCallScalarMethod(
                    connection,
                    OPEN,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            let mut outputs = 1_u32;
            let subscribed = started == 0
                && unsafe {
                    IOConnectCallMethod(
                        connection,
                        SUBSCRIBE,
                        std::ptr::null(),
                        0,
                        interests.as_ptr().cast(),
                        interests.len() * 8,
                        &raw mut reader.subscription,
                        &raw mut outputs,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                } == 0;
            let mapped = subscribed
                && unsafe {
                    IOConnectMapMemory64(
                        connection,
                        ELEMENTS,
                        mach_task_self_,
                        &raw mut reader.address,
                        &raw mut reader.size,
                        MAP_ANYWHERE,
                    )
                } == 0;
            (mapped && reader.address != 0 && reader.size as usize >= ELEMENT_BYTES)
                .then_some(reader)
        }

        pub(super) fn snapshot(&self) -> Option<Snapshot> {
            let input = [self.subscription];
            // SAFETY: an open connection and subscription.
            let updated = unsafe {
                IOConnectCallMethod(
                    self.connection,
                    UPDATE,
                    input.as_ptr(),
                    1,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if updated != 0 {
                return None;
            }
            let at = Instant::now();
            // SAFETY: the kernel mapped `size` bytes at `address` for this
            // connection, which stays open while the reader exists; the
            // bytes are copied out at once.
            let bytes = unsafe {
                std::slice::from_raw_parts(self.address as *const u8, self.size as usize)
            }
            .to_vec();
            let mut snapshot = Snapshot {
                at,
                gpu_energy_nj: None,
                gpu: None,
                efficiency: vec![States::default(); self.clusters.0],
                performance: vec![States::default(); self.clusters.1],
                tables: self.tables.clone(),
            };
            // (block, cluster) → (element index, state name, ticks)
            let mut states: Vec<(Block, usize, i16, String, u64)> = Vec::new();
            for element in bytes.as_chunks::<ELEMENT_BYTES>().0 {
                let word = |at: usize| {
                    u64::from_le_bytes(element[at..at + 8].try_into().unwrap_or([0; 8]))
                };
                let (provider, id) = (word(0), word(8));
                let Some(channel) = self
                    .channels
                    .iter()
                    .find(|channel| channel.provider == provider && channel.id == id)
                else {
                    continue;
                };
                let format = element[16];
                let index = i16::from_le_bytes([element[22], element[23]]);
                match (channel.block, format) {
                    (Block::GpuEnergy, FORMAT_SIMPLE) => {
                        snapshot.gpu_energy_nj =
                            Some((word(32) as f64 * channel.nanojoules) as u64);
                    }
                    (block, FORMAT_STATE) if block != Block::GpuEnergy => {
                        states.push((
                            block,
                            channel.cluster,
                            index,
                            state_name(word(32)),
                            word(48),
                        ));
                    }
                    _ => {}
                }
            }
            states.sort_by_key(|(block, cluster, index, ..)| (*block as u8, *cluster, *index));
            for (block, cluster, _, name, ticks) in states {
                let target = match block {
                    Block::Gpu => snapshot.gpu.get_or_insert_with(States::default),
                    Block::Efficiency => match snapshot.efficiency.get_mut(cluster) {
                        Some(states) => states,
                        None => continue,
                    },
                    Block::Performance => match snapshot.performance.get_mut(cluster) {
                        Some(states) => states,
                        None => continue,
                    },
                    Block::GpuEnergy => continue,
                };
                target.states.push((name, ticks));
            }
            Some(snapshot)
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            // SAFETY: the connection was opened by `open`.
            unsafe { IOServiceClose(self.connection) };
        }
    }
}

#[cfg(test)]
#[path = "tests/ioreport.rs"]
mod tests;
