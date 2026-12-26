//! Live readings of processor, memory and graphics. Uses only what Windows offers to
//! every program: no kernel driver, and therefore no processor temperature.

use crate::{Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use ts_rs::TS;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, LUID};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::EventLog::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use winreg::enums::HKEY_LOCAL_MACHINE;
use winreg::RegKey;

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Readings {
    pub processor: Processor,
    pub memory: Usage,
    pub graphics: Vec<Graphics>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Processor {
    pub name: String,
    /// Percent.
    pub load: Option<f64>,
    /// Megahertz, averaged over all cores.
    pub speed: Option<f64>,
    /// Highest speed that Windows or the firmware allows now, in percent. 100 is no limit.
    pub limit: Option<f64>,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[ts(export)]
pub struct Usage {
    pub used: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Graphics {
    pub name: String,
    /// Degrees Celsius, if the driver reports it.
    pub temperature: Option<f64>,
    /// Only the graphics card's own memory.
    pub memory: Option<Usage>,
}

/// Times at which the firmware slowed the processor down, usually because of heat or
/// the power supply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Throttling {
    pub at: String,
    pub seconds: u32,
}

/// Keeps values above 100 percent, such as a boosted processor. Missing in the `windows` crate.
const PDH_FMT_NOCAP100: u32 = 0x8000;

struct Adapter {
    name: String,
    luid: LUID,
    memory: u64,
}

/// Performance counters of Windows. Closed again when the page is left.
pub struct Monitor {
    query: PDH_HQUERY,
    load: Option<PDH_HCOUNTER>,
    base_speed: Option<PDH_HCOUNTER>,
    performance: Option<PDH_HCOUNTER>,
    limit: Option<PDH_HCOUNTER>,
    graphics_memory: Option<PDH_HCOUNTER>,
    processor: String,
    adapters: Vec<Adapter>,
}

// The handles are plain identifiers that any thread may use, one at a time.
unsafe impl Send for Monitor {}

impl Drop for Monitor {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

impl Monitor {
    pub fn new() -> Result<Self> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(None, 0, &mut query) } != ERROR_SUCCESS.0 {
            let message = "Windows performance counters are not available.";
            return Err(Error::Unavailable(message.into()));
        }
        // Single counters can be missing or damaged; the others still work.
        let add = |path: &str| unsafe {
            let mut counter = PDH_HCOUNTER::default();
            let path = HSTRING::from(path);
            (PdhAddEnglishCounterW(query, &path, 0, &mut counter) == ERROR_SUCCESS.0)
                .then_some(counter)
        };
        let processor = |name: &str| add(&format!("\\Processor Information(_Total)\\{name}"));
        let monitor = Self {
            query,
            load: processor("% Processor Utility"),
            base_speed: processor("Processor Frequency"),
            performance: processor("% Processor Performance"),
            limit: processor("% Performance Limit"),
            graphics_memory: add("\\GPU Adapter Memory(*)\\Dedicated Usage"),
            processor: processor_name(),
            adapters: adapters().unwrap_or_default(),
        };
        unsafe { PdhCollectQueryData(query) };
        Ok(monitor)
    }

    pub fn read(&mut self) -> Result<Readings> {
        unsafe { PdhCollectQueryData(self.query) };
        let performance = self.performance.and_then(value);
        let base_speed = self.base_speed.and_then(value);
        let memory = self.graphics_memory.map(values).unwrap_or_default();
        Ok(Readings {
            processor: Processor {
                name: self.processor.clone(),
                load: self.load.and_then(value).map(|v| v.clamp(0.0, 100.0)),
                speed: performance.zip(base_speed).map(|(p, b)| b * p / 100.0),
                limit: self.limit.and_then(value),
            },
            memory: memory_usage()?,
            graphics: self
                .adapters
                .iter()
                .map(|a| Graphics {
                    name: a.name.clone(),
                    temperature: temperature(a.luid),
                    memory: memory
                        .get(&instance(a.luid))
                        .filter(|_| a.memory > 0)
                        .map(|used| Usage {
                            used: *used as u64,
                            total: a.memory,
                        }),
                })
                .collect(),
        })
    }
}

/// Name under which the performance counters list a graphics adapter.
fn instance(luid: LUID) -> String {
    format!("luid_0x{:08x}_0x{:08x}_phys_0", luid.HighPart, luid.LowPart)
}

fn value(counter: PDH_HCOUNTER) -> Option<f64> {
    let mut value = PDH_FMT_COUNTERVALUE::default();
    let format = PDH_FMT(PDH_FMT_DOUBLE.0 | PDH_FMT_NOCAP100);
    let result = unsafe { PdhGetFormattedCounterValue(counter, format, None, &mut value) };
    (result == ERROR_SUCCESS.0).then_some(unsafe { value.Anonymous.doubleValue })
}

/// Values of a counter with several instances, by lowercase instance name.
fn values(counter: PDH_HCOUNTER) -> BTreeMap<String, f64> {
    let (mut size, mut count) = (0, 0);
    let mut list = BTreeMap::new();
    unsafe {
        // The first call only asks for the buffer size, so its error is expected.
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
        // u64 elements keep the buffer aligned for the structs.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let items = buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        let result = PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut size,
            &mut count,
            Some(items),
        );
        if result != ERROR_SUCCESS.0 || size == 0 {
            return list;
        }
        for item in std::slice::from_raw_parts(items, count as usize) {
            let name = item.szName.to_string().unwrap_or_default();
            let value = item.FmtValue.Anonymous.doubleValue;
            list.insert(name.to_lowercase(), value);
        }
    }
    list
}

fn processor_name() -> String {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0")
        .and_then(|key| key.get_value::<String, _>("ProcessorNameString"))
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
}

fn memory_usage() -> Result<Usage> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status)? };
    Ok(Usage {
        used: status.ullTotalPhys - status.ullAvailPhys,
        total: status.ullTotalPhys,
    })
}

/// Real graphics adapters, without the software one that Windows always adds.
fn adapters() -> Result<Vec<Adapter>> {
    let mut list = Vec::new();
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        for index in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(index) else {
                break;
            };
            let about = adapter.GetDesc1()?;
            if about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let name = &about.Description;
            let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            list.push(Adapter {
                name: String::from_utf16_lossy(&name[..len]),
                luid: about.AdapterLuid,
                memory: about.DedicatedVideoMemory as u64,
            });
        }
    }
    Ok(list)
}

/// Asks the graphics driver through Windows, as Task Manager does.
fn temperature(luid: LUID) -> Option<f64> {
    unsafe {
        let mut open = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: luid,
            ..Default::default()
        };
        D3DKMTOpenAdapterFromLuid(&mut open).ok().ok()?;
        let mut data = D3DKMT_ADAPTER_PERFDATA::default();
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: open.hAdapter,
            Type: KMTQAITYPE_ADAPTERPERFDATA,
            pPrivateDriverData: &mut data as *mut _ as *mut _,
            PrivateDriverDataSize: size_of_val(&data) as u32,
        };
        let result = D3DKMTQueryAdapterInfo(&mut query);
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: open.hAdapter,
        });
        // Tenths of a degree. Drivers without a sensor report zero.
        (result.is_ok() && data.Temperature > 0).then(|| f64::from(data.Temperature) / 10.0)
    }
}

const THROTTLED: PCWSTR = w!("*[System[Provider[@Name='Microsoft-Windows-Kernel-Processor-Power'] and EventID=37 and TimeCreated[timediff(@SystemTime) <= 2592000000]]]");
const MAX_EVENTS: usize = 5000;

struct EventHandle(EVT_HANDLE);

impl Drop for EventHandle {
    fn drop(&mut self) {
        let _ = unsafe { EvtClose(self.0) };
    }
}

/// Slowdowns of the last 30 days, newest first. Windows logs them by itself, so nothing
/// of this app has to run in the background.
pub fn throttling() -> Result<Vec<Throttling>> {
    let flags = EvtQueryChannelPath.0 | EvtQueryReverseDirection.0;
    let mut events = Vec::new();
    unsafe {
        let query = EventHandle(EvtQuery(None, w!("System"), THROTTLED, flags)?);
        while events.len() < MAX_EVENTS {
            let mut batch = [0isize; 32];
            let mut count = 0;
            if let Err(e) = EvtNext(query.0, &mut batch, u32::MAX, 0, &mut count) {
                if e.code() == ERROR_NO_MORE_ITEMS.to_hresult() {
                    break;
                }
                return Err(e.into());
            }
            for event in &batch[..count as usize] {
                let event = EventHandle(EVT_HANDLE(*event));
                events.extend(render(&event).as_deref().and_then(parse));
            }
        }
    }
    Ok(merge(events))
}

unsafe fn render(event: &EventHandle) -> Option<String> {
    let (mut size, mut count) = (0, 0);
    // The first call only asks for the buffer size, so its error is expected.
    let xml = EvtRenderEventXml.0;
    let _ = EvtRender(None, event.0, xml, 0, None, &mut size, &mut count);
    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    let start = buffer.as_mut_ptr() as *mut _;
    EvtRender(None, event.0, xml, size, Some(start), &mut size, &mut count).ok()?;
    let text = String::from_utf16_lossy(&buffer);
    Some(text.trim_end_matches('\0').to_owned())
}

fn parse(xml: &str) -> Option<(OffsetDateTime, u32)> {
    let after = |mark: &str, end: char| {
        let rest = &xml[xml.find(mark)? + mark.len()..];
        rest.split(end).next()
    };
    let at = after("SystemTime='", '\'')?;
    let seconds = after("Name='CapDurationInSeconds'>", '<')?;
    Some((
        OffsetDateTime::parse(at, &Rfc3339).ok()?,
        seconds.parse().ok()?,
    ))
}

/// Windows writes one event per processor thread. Those of one moment become one entry.
fn merge(events: Vec<(OffsetDateTime, u32)>) -> Vec<Throttling> {
    let mut list: Vec<(OffsetDateTime, u32)> = Vec::new();
    for (at, seconds) in events {
        match list.last_mut() {
            Some(last) if (last.0 - at).abs() < time::Duration::seconds(10) => {
                last.1 = last.1.max(seconds);
            }
            _ => list.push((at, seconds)),
        }
    }
    list.into_iter()
        .filter_map(|(at, seconds)| {
            let at = at.format(&Rfc3339).ok()?;
            Some(Throttling { at, seconds })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_machine() {
        let mut monitor = Monitor::new().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let now = monitor.read().unwrap();
        assert!(!now.processor.name.is_empty());
        assert!(now.memory.used > 0 && now.memory.used < now.memory.total);
        for graphics in &now.graphics {
            assert!(graphics
                .temperature
                .is_none_or(|t| (1.0..150.0).contains(&t)));
        }
        println!("{now:#?}");
        println!("{:?}", throttling().unwrap());
    }

    #[test]
    fn merges_the_events_of_one_moment() {
        let event = |time: &str, seconds: u32| {
            format!("<Event><System><EventID>37</EventID><TimeCreated SystemTime='{time}'/></System><EventData><Data Name='Group'>0</Data><Data Name='CapDurationInSeconds'>{seconds}</Data></EventData></Event>")
        };
        let events = [
            event("2026-12-26T06:00:01.1234567Z", 71),
            event("2026-12-26T06:00:01.1000000Z", 5),
            event("2026-12-25T06:00:00Z", 3),
        ];
        let merged = merge(events.iter().filter_map(|e| parse(e)).collect());
        let seconds: Vec<u32> = merged.iter().map(|t| t.seconds).collect();
        assert_eq!(seconds, [71, 3]);
        assert_eq!(parse("<Event/>"), None);
    }
}
