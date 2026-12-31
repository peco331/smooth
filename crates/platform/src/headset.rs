//! Connecting Bluetooth headphones and speakers. Windows has no call for it: its own list asks the driver of the sound
//! device to do it, and so does this. Whatever makes no sound connects by itself when it is switched on.
use crate::util::take;
use windows::core::*;
use windows::Devices::Bluetooth::BluetoothDevice;
use windows::Devices::Enumeration::DeviceInformation;
use windows::Win32::Devices::Properties::DEVPKEY_Device_ContainerId;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, PROPERTYKEY};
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

fn bt_address_for_container(device: u128) -> Option<u64> {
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

/// Drop the underlying Bluetooth ACL link via `IOCTL_BTH_DISCONNECT_DEVICE`.
/// Many A2DP-only speakers ignore `KSPROPERTY_ONESHOT_DISCONNECT`, leaving the audio endpoint active.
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

/// Ask a paired device to connect or to let go. That takes a moment, and only `ends` tells whether it has worked.
/// `false`: nobody took the request.
pub fn ask(device: u128, on: bool) -> bool {
    let id = if on { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT };
    let p = KSIDENTIFIER { Anonymous: KSIDENTIFIER_0 { Anonymous: KSIDENTIFIER_0_0 { Set: KSPROPSETID_BtAudio, Id: id.0 as u32, Flags: KSPROPERTY_TYPE_GET } } };
    let Ok(all) = devices() else { return false };
    let mut any = false;
    for e in ends().iter().filter(|e| e.of == device) {
        let one = || unsafe {
            let k: IKsControl = all.GetDevice(&HSTRING::from(&e.driver))?.Activate(CLSCTX_ALL, None)?;
            k.KsProperty(&p, size_of_val(&p) as u32, std::ptr::null_mut(), 0, &mut 0)
        };
        any |= one().is_ok();
    }
    if !on {
        if let Some(addr) = bt_address_for_container(device) {
            any |= disconnect_radio(addr);
        }
    }
    any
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
}
