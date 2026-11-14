//! Finding printers on Windows: printer queues (offered as RAW, with driver
//! mode noted), USB printing devices and COM ports.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::Graphics::Printing::GUID_DEVINTERFACE_USBPRINT;
use windows_sys::Win32::System::Ioctl::GUID_DEVINTERFACE_COMPORT;
use windows_sys::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RegCloseKey, RegEnumValueW, RegOpenKeyExW};

use super::util::{from_wide, wide};
use super::{port, setup, spooler};
use crate::connection::{Connection, DEFAULT_BAUD};
use crate::discover::{Found, describe_1284, guess_preset};

/// Everything attached to this computer.
pub(crate) fn local() -> Vec<Found> {
    let mut found = queues();
    found.extend(usb_printers());
    found.extend(com_ports());
    found
}

fn queues() -> Vec<Found> {
    let default = spooler::default_printer();
    spooler::list()
        .into_iter()
        .map(|q| {
            let preset = guess_preset(&q.driver).or_else(|| guess_preset(&q.name)).or_else(|| guess_preset(&q.port));
            Found {
                label: q.name.clone(),
                connection: Connection::WindowsRaw { printer: q.name.clone() },
                preset,
                detail: format!("Port {} · Driver {}", q.port, q.driver),
                driver: Some(Connection::WindowsDriver { printer: q.name.clone() }),
                is_default: default.as_deref() == Some(q.name.as_str()),
            }
        })
        .collect()
}

fn usb_printers() -> Vec<Found> {
    setup::interfaces(&GUID_DEVINTERFACE_USBPRINT)
        .into_iter()
        .map(|device| {
            // The printer's own id names maker and model; it needs the device
            // to be free, so fall back to the names Windows keeps.
            let id = port::Port::open(&device.path).ok().and_then(|p| p.device_id());
            let (id_label, id_preset) = id.as_deref().map(describe_1284).unwrap_or((None, None));
            let label = id_label
                .or_else(|| device.bus_name.clone())
                .or_else(|| device.friendly.clone())
                .or_else(|| device.description.clone())
                .unwrap_or_else(|| "USB printer".to_string());
            Found {
                preset: id_preset.or_else(|| guess_preset(&label)),
                connection: Connection::Usb { path: device.path.clone(), label: label.clone() },
                detail: id.unwrap_or_else(|| device.path.clone()),
                label,
                driver: None,
                is_default: false,
            }
        })
        .collect()
}

fn com_ports() -> Vec<Found> {
    // Friendly names such as "Standard Serial over Bluetooth link (COM5)".
    let names: Vec<String> = setup::interfaces(&GUID_DEVINTERFACE_COMPORT).into_iter().filter_map(|d| d.friendly.or(d.description)).collect();
    let mut ports = registry_com_ports();
    ports.sort_by_key(|p| p.trim_start_matches("COM").parse::<u32>().unwrap_or(u32::MAX));
    ports.dedup();
    ports
        .into_iter()
        .map(|port| {
            let tag = format!("({port})");
            let friendly = names.iter().find(|n| n.contains(&tag)).cloned();
            Found {
                label: friendly.clone().unwrap_or_else(|| format!("Serial port {port}")),
                connection: Connection::Serial { port: port.clone(), baud: DEFAULT_BAUD },
                preset: None,
                detail: friendly.map(|_| port).unwrap_or_default(),
                driver: None,
                is_default: false,
            }
        })
        .collect()
}

/// COM port names from HKLM\HARDWARE\DEVICEMAP\SERIALCOMM.
fn registry_com_ports() -> Vec<String> {
    let path = wide(r"HARDWARE\DEVICEMAP\SERIALCOMM");
    let mut key: HKEY = null_mut();
    // SAFETY: path is NUL-terminated; key is a valid out pointer.
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) } != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut ports = Vec::new();
    for index in 0..256u32 {
        let mut name = vec![0u16; 256];
        let mut name_len = name.len() as u32;
        let mut data = vec![0u16; 64];
        let mut data_len = (data.len() * 2) as u32;
        let mut kind = 0u32;
        // SAFETY: the buffers are writable for the lengths given.
        let status = unsafe { RegEnumValueW(key, index, name.as_mut_ptr(), &mut name_len, null_mut(), &mut kind, data.as_mut_ptr().cast(), &mut data_len) };
        if status != ERROR_SUCCESS {
            break;
        }
        if kind == REG_SZ {
            let port = from_wide(&data[..(data_len as usize / 2).min(data.len())]);
            if !port.is_empty() {
                ports.push(port);
            }
        }
    }
    // SAFETY: the key was opened above and is closed once.
    unsafe { RegCloseKey(key) };
    ports
}
