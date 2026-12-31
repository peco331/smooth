//! Connecting Bluetooth headphones and speakers. Windows has no call for it: its own list asks the driver of the sound
//! device to do it, and so does this. Whatever makes no sound connects by itself when it is switched on.
use crate::util::take;
use std::time::Duration;
use windows::core::*;
use windows::Devices::Bluetooth::BluetoothDevice;
use windows::Devices::Enumeration::DeviceInformation;
use windows::Win32::Devices::Properties::DEVPKEY_Device_ContainerId;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, PROPERTYKEY, SYSTEMTIME};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
use windows::Win32::System::Com::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

/// An output or a microphone. Headphones usually have more than one.
pub struct End {
    /// The device it is a part of. This number is the same everywhere in Windows, and a name is not.
    pub of: u128,
    /// Whether the device is there for sound right now.
    pub open: bool,
    pub(crate) driver: String,
}

fn devices() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}
fn end(d: &IMMDevice) -> Result<End> {
    const OF: PROPERTYKEY = PROPERTYKEY { fmtid: DEVPKEY_Device_ContainerId.fmtid, pid: DEVPKEY_Device_ContainerId.pid };
    unsafe {
        let of = PropVariantToGUID(&d.OpenPropertyStore(STGM_READ)?.GetValue(&OF)?)?;
        let t: IDeviceTopology = d.Activate(CLSCTX_ALL, None)?;
        Ok(End { of: of.to_u128(), open: d.GetState()? == DEVICE_STATE_ACTIVE, driver: take(t.GetConnector(0)?.GetDeviceIdConnectedTo()?) })
    }
}
/// All of them, also those of devices that are not connected.
pub fn ends() -> Vec<End> {
    let all = || unsafe {
        let c = devices()?.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0))?;
        // One that does not answer must not hide the others.
        Ok::<_, Error>((0..c.GetCount()?).filter_map(|i| end(&c.Item(i).ok()?).ok()).collect())
    };
    all().unwrap_or_default()
}

fn parse_bt_addr(text: &str) -> Option<u64> {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 {
        return None;
    }
    u64::from_str_radix(&hex, 16).ok()
}

/// Extract the 48-bit Bluetooth MAC directly from a `BTHENUM` audio driver topology id
/// (e.g. `...bthenum#{0000110b-...}#7&33606963&2&f8a763dd9e76_c00000000#{...}`).
fn extract_bt_addr_from_driver(driver: &str) -> Option<u64> {
    let low = driver.to_ascii_lowercase();
    if !low.contains("bthenum") {
        return None;
    }
    for segment in low.split(['#', '&', '\\']) {
        let head = segment.split('_').next().unwrap_or(segment);
        if head.len() == 12 && head.bytes().all(|b| b.is_ascii_hexdigit()) {
            if let Ok(addr) = u64::from_str_radix(head, 16) {
                if addr != 0 {
                    return Some(addr);
                }
            }
        }
    }
    None
}

fn bt_address_for_container(device: u128, matched_ends: &[&End]) -> Option<u64> {
    for e in matched_ends {
        if let Some(addr) = extract_bt_addr_from_driver(&e.driver) {
            return Some(addr);
        }
    }
    if device == 0 {
        return None;
    }
    const CONTAINER: &HSTRING = h!("System.Devices.Aep.ContainerId");
    const ADDRESS: &HSTRING = h!("System.Devices.Aep.DeviceAddress");
    let sel = BluetoothDevice::GetDeviceSelectorFromPairingState(true).ok()?;
    let props: windows_collections::IIterable<HSTRING> = vec![CONTAINER.clone(), ADDRESS.clone()].into();
    let all = DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&sel, &props).ok()?.join().ok()?;
    for d in all {
        let Ok(p) = d.Properties() else { continue };
        let Ok(raw_cid) = p.Lookup(CONTAINER) else { continue };
        let Ok(cid_ref) = raw_cid.cast::<windows::Foundation::IReference<GUID>>() else { continue };
        let Ok(cid) = cid_ref.Value() else { continue };
        if cid.to_u128() != device {
            continue;
        }
        if let Ok(id) = d.Id() {
            if let Ok(bt_dev) = BluetoothDevice::FromIdAsync(&id).and_then(|op| op.join()) {
                if let Ok(addr) = bt_dev.BluetoothAddress() {
                    if addr != 0 {
                        return Some(addr);
                    }
                }
            }
        }
        if let Ok(raw_addr) = p.Lookup(ADDRESS) {
            if let Ok(addr_ref) = raw_addr.cast::<windows::Foundation::IReference<HSTRING>>() {
                if let Ok(addr_str) = addr_ref.Value() {
                    if let Some(addr) = parse_bt_addr(&addr_str.to_string()) {
                        return Some(addr);
                    }
                }
            }
        }
    }
    None
}

#[repr(C)]
struct BluetoothDeviceInfo {
    dw_size: u32,
    address: u64,
    ul_class_of_device: u32,
    f_connected: i32,
    f_remembered: i32,
    f_authenticated: i32,
    st_last_seen: SYSTEMTIME,
    st_last_used: SYSTEMTIME,
    sz_name: [u16; 248],
}

/// Check whether the Classic Bluetooth ACL baseband link is currently connected.
fn is_acl_connected(addr: u64) -> bool {
    type GetDeviceInfo = unsafe extern "system" fn(HANDLE, *mut BluetoothDeviceInfo) -> u32;
    unsafe {
        let Ok(dll): Result<HMODULE> = LoadLibraryExW(w!("BluetoothAPIs.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return false;
        };
        let Some(p_info) = GetProcAddress(dll, s!("BluetoothGetDeviceInfo")) else {
            return false;
        };
        let get_info: GetDeviceInfo = std::mem::transmute(p_info);
        let mut info: BluetoothDeviceInfo = std::mem::zeroed();
        info.dw_size = size_of::<BluetoothDeviceInfo>() as u32;
        info.address = addr;
        get_info(HANDLE::default(), &mut info) == 0 && info.f_connected != 0
    }
}

/// Drop the underlying Bluetooth ACL link via `IOCTL_BTH_DISCONNECT_DEVICE`.
/// Many A2DP speakers ignore or hang 10s on `KSPROPERTY_ONESHOT_DISCONNECT`, while dropping
/// the ACL link disconnects cleanly in milliseconds and allows instant reconnect afterwards.
fn disconnect_radio(addr: u64) -> bool {
    #[repr(C)]
    struct FindRadioParams {
        size: u32,
    }
    const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x0041_000C;
    type FindFirst = unsafe extern "system" fn(*const FindRadioParams, *mut HANDLE) -> HANDLE;
    type FindNext = unsafe extern "system" fn(HANDLE, *mut HANDLE) -> i32;
    type FindClose = unsafe extern "system" fn(HANDLE) -> i32;

    unsafe {
        let Ok(dll): Result<HMODULE> = LoadLibraryExW(w!("BluetoothAPIs.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return false;
        };
        let (Some(p_first), Some(p_next), Some(p_close)) = (
            GetProcAddress(dll, s!("BluetoothFindFirstRadio")),
            GetProcAddress(dll, s!("BluetoothFindNextRadio")),
            GetProcAddress(dll, s!("BluetoothFindRadioClose")),
        ) else {
            return false;
        };
        let find_first: FindFirst = std::mem::transmute(p_first);
        let find_next: FindNext = std::mem::transmute(p_next);
        let find_close: FindClose = std::mem::transmute(p_close);

        let params = FindRadioParams { size: size_of::<FindRadioParams>() as u32 };
        let mut radio = HANDLE::default();
        let h_find = find_first(&params, &mut radio);
        if h_find.is_invalid() {
            return false;
        }
        let mut disconnected = false;
        loop {
            if !radio.is_invalid() {
                let mut returned = 0u32;
                let ok = DeviceIoControl(
                    radio,
                    IOCTL_BTH_DISCONNECT_DEVICE,
                    Some(&addr as *const u64 as _),
                    size_of::<u64>() as u32,
                    None,
                    0,
                    Some(&mut returned),
                    None,
                )
                .is_ok();
                disconnected |= ok;
                let _ = CloseHandle(radio);
                radio = HANDLE::default();
            }
            if find_next(h_find, &mut radio) == 0 {
                break;
            }
        }
        find_close(h_find);
        disconnected
    }
}

fn ks_oneshot(all: &IMMDeviceEnumerator, matched: &[&End], on: bool) -> bool {
    let id = if on { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT };
    let p = KSIDENTIFIER { Anonymous: KSIDENTIFIER_0 { Anonymous: KSIDENTIFIER_0_0 { Set: KSPROPSETID_BtAudio, Id: id.0 as u32, Flags: KSPROPERTY_TYPE_GET } } };
    let mut any = false;
    for e in matched {
        let one = || unsafe {
            let k: IKsControl = all.GetDevice(&HSTRING::from(&e.driver))?.Activate(CLSCTX_ALL, None)?;
            k.KsProperty(&p, size_of_val(&p) as u32, std::ptr::null_mut(), 0, &mut 0)
        };
        any |= one().is_ok();
    }
    any
}

/// Ask a paired device to connect or to let go. That takes a moment, and only `ends` tells whether it has worked.
/// `false`: nobody took the request.
pub fn ask(device: u128, on: bool) -> bool {
    let Ok(all) = devices() else { return false };
    let list = ends();
    let matched: Vec<&End> = list.iter().filter(|e| e.of == device).collect();
    let addr = bt_address_for_container(device, &matched);

    if !on {
        // For Classic Bluetooth audio devices, drop the ACL link first so A2DP-only speakers
        // disconnect immediately instead of stalling 10 seconds on KSPROPERTY_ONESHOT_DISCONNECT.
        if let Some(mac) = addr {
            if disconnect_radio(mac) {
                return true;
            }
        }
        return ks_oneshot(&all, &matched, false);
    }

    // If the ACL baseband link is stuck open while every audio endpoint is unplugged (zombie ACL),
    // clear the stale link first so KSPROPERTY_ONESHOT_RECONNECT can perform a clean A2DP handshake.
    let any_open = matched.iter().any(|e| e.open);
    if !any_open {
        if let Some(mac) = addr.filter(|&m| is_acl_connected(m)) {
            if disconnect_radio(mac) {
                std::thread::sleep(Duration::from_millis(800));
            }
        }
    }
    ks_oneshot(&all, &matched, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bluetooth_addresses_in_common_formats() {
        assert_eq!(parse_bt_addr("f8:a7:63:dd:9e:76"), Some(0xF8A7_63DD_9E76));
        assert_eq!(parse_bt_addr("F8-A7-63-DD-9E-76"), Some(0xF8A7_63DD_9E76));
        assert_eq!(parse_bt_addr("F8A763DD9E76"), Some(0xF8A7_63DD_9E76));
        assert_eq!(parse_bt_addr("invalid"), None);
        assert_eq!(parse_bt_addr("1234"), None);
    }

    #[test]
    fn extracts_bt_mac_from_audio_driver_topology_id() {
        let a2dp = r"{2}.\\?\bthenum#{0000110b-0000-1000-8000-00805f9b34fb}_vid&00010046_pid&1200#7&33606963&2&f8a763dd9e76_c00000000#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\src";
        assert_eq!(extract_bt_addr_from_driver(a2dp), Some(0xF8A7_63DD_9E76));
        let usb = r"{2}.\\?\usb#vid_2d99&pid_e032&mi_00#6&2b586d54&0&0000#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\globaltopo";
        assert_eq!(extract_bt_addr_from_driver(usb), None);
    }

    #[test]
    fn bluetooth_device_info_struct_size_matches_win32() {
        assert_eq!(size_of::<BluetoothDeviceInfo>(), 560);
    }
}
