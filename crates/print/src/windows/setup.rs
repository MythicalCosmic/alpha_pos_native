//! SetupAPI: listing present devices that expose a device interface (USB
//! printing devices, COM ports) with their paths and names.

use std::ptr::{addr_of, addr_of_mut, null, null_mut};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, SETUP_DI_REGISTRY_PROPERTY, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
    SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    SetupDiGetDevicePropertyW, SetupDiGetDeviceRegistryPropertyW,
};
use windows_sys::Win32::Devices::Properties::{DEVPKEY_Device_BusReportedDeviceDesc, DEVPROP_TYPE_STRING, DEVPROPTYPE};
use windows_sys::Win32::Foundation::DEVPROPKEY;
use windows_sys::core::GUID;

use super::util::{from_wide, from_wide_ptr};

/// One device interface.
pub(crate) struct Interface {
    /// The path to open with CreateFileW.
    pub path: String,
    /// The friendly name, else the name the device reports over USB, else
    /// the driver's description.
    pub friendly: Option<String>,
    pub bus_name: Option<String>,
    pub description: Option<String>,
}

/// A device information set, destroyed on drop.
struct DeviceSet(HDEVINFO);

impl Drop for DeviceSet {
    fn drop(&mut self) {
        // SAFETY: the set came from SetupDiGetClassDevsW and is destroyed once.
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

/// Present devices exposing the interface class `guid`.
pub(crate) fn interfaces(guid: &GUID) -> Vec<Interface> {
    // SAFETY: guid is valid; no enumerator or window.
    let set = unsafe { SetupDiGetClassDevsW(guid, null(), null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) };
    if set == -1 || set == 0 {
        return Vec::new();
    }
    let set = DeviceSet(set);
    let mut out = Vec::new();
    for index in 0..256u32 {
        let mut data = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
        // SAFETY: the set is valid and data is initialised with its size.
        if unsafe { SetupDiEnumDeviceInterfaces(set.0, null(), guid, index, &mut data) } == 0 {
            break;
        }
        let mut needed = 0u32;
        // SAFETY: a null buffer asks for the needed size.
        unsafe { SetupDiGetDeviceInterfaceDetailW(set.0, &data, null_mut(), 0, &mut needed, null_mut()) };
        if needed == 0 {
            continue;
        }
        // An 8-byte aligned buffer holding the variable-length detail struct.
        let mut buf = vec![0u64; (needed as usize).div_ceil(8) + 1];
        let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        // SAFETY: buf is large enough; cbSize is the fixed part's size, which
        // windows-sys gives correctly for 32- and 64-bit Windows.
        unsafe { addr_of_mut!((*detail).cbSize).write_unaligned(std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32) };
        let mut devinfo = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        // SAFETY: detail points to `needed` writable bytes; devinfo is initialised.
        let ok = unsafe { SetupDiGetDeviceInterfaceDetailW(set.0, &data, detail, (buf.len() * 8) as u32, null_mut(), &mut devinfo) };
        if ok == 0 {
            continue;
        }
        // SAFETY: DevicePath is a NUL-terminated string inside buf.
        let path = unsafe { from_wide_ptr(addr_of!((*detail).DevicePath).cast::<u16>()) };
        if path.is_empty() {
            continue;
        }
        out.push(Interface {
            path,
            friendly: registry_string(&set, &devinfo, SPDRP_FRIENDLYNAME),
            bus_name: property_string(&set, &devinfo, &DEVPKEY_Device_BusReportedDeviceDesc),
            description: registry_string(&set, &devinfo, SPDRP_DEVICEDESC),
        });
    }
    out
}

fn registry_string(set: &DeviceSet, devinfo: &SP_DEVINFO_DATA, property: SETUP_DI_REGISTRY_PROPERTY) -> Option<String> {
    let mut buf = vec![0u16; 512];
    let mut kind = 0u32;
    // SAFETY: buf is writable for its size in bytes.
    let ok = unsafe { SetupDiGetDeviceRegistryPropertyW(set.0, devinfo, property, &mut kind, buf.as_mut_ptr().cast(), (buf.len() * 2) as u32, null_mut()) };
    (ok != 0).then(|| from_wide(&buf)).filter(|s| !s.trim().is_empty())
}

fn property_string(set: &DeviceSet, devinfo: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<String> {
    let mut buf = vec![0u16; 512];
    let mut kind: DEVPROPTYPE = 0;
    // SAFETY: buf is writable for its size in bytes.
    let ok = unsafe { SetupDiGetDevicePropertyW(set.0, devinfo, key, &mut kind, buf.as_mut_ptr().cast(), (buf.len() * 2) as u32, null_mut(), 0) };
    (ok != 0 && kind == DEVPROP_TYPE_STRING).then(|| from_wide(&buf)).filter(|s| !s.trim().is_empty())
}
