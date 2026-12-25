//! Ejecting a USB stick, a card, a disc or a USB disk, so it can be taken out. Slow and able to wait on the device, so
//! never on the window's thread.

use std::path::Path;

use crate::fscommon::{Drive, DriveKind};

/// Can this drive be taken out? A drive with nothing in it has nothing to eject, except a disc drive, which opens.
pub fn ejectable(d: &Drive) -> bool {
    match d.kind {
        DriveKind::Optical => true,
        DriveKind::Removable => (d.ready || d.locked) && taken_out_by_hand(&d.root),
        DriveKind::Fixed => d.external,
        _ => false,
    }
}

/// A disk someone mounted under /mnt stays where it is.
fn taken_out_by_hand(root: &Path) -> bool {
    cfg!(windows) || ["/media/", "/run/media/", "/Volumes/"].iter().any(|p| root.to_string_lossy().starts_with(p))
}

/// Why a drive wasn't ejected.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// something still has a file or folder on it open
    InUse,
    #[cfg_attr(not(windows), allow(dead_code))]
    Other,
}

#[cfg(not(windows))]
pub fn eject(d: &Drive) -> Result<(), Refused> {
    use std::process::{Command, Stdio};
    let run = |tool: &str, args: &[&std::ffi::OsStr]| Command::new(tool).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let root = d.root.as_os_str();
    let gone = if cfg!(target_os = "macos") {
        run("diskutil", &["eject".as_ref(), root])
    } else {
        // the device can't always be ejected, but taken off it can be pulled out
        run("gio", &["mount".as_ref(), "-e".as_ref(), root]) || crate::shell::unmount(&d.root).is_ok()
    };
    // the tools say why only in words for a person, and nearly always it's this
    if gone { Ok(()) } else { Err(Refused::InUse) }
}

#[cfg(windows)]
pub use windows_eject::{eject, is_external};

#[cfg(windows)]
mod windows_eject {
    use super::Refused;
    use crate::fscommon::{Drive, DriveKind};
    use crate::util::wide;
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Ioctl::*;
    use windows::Win32::System::IO::DeviceIoControl;

    struct Device(HANDLE);
    impl Drop for Device {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    impl Device {
        /// `access` 0 needs no rights and only lets the device be asked about itself.
        fn open(name: &[u16], access: u32) -> Option<Device> {
            unsafe { CreateFileW(PCWSTR(name.as_ptr()), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok().map(Device)
        }
        fn volume(letter: char, access: u32) -> Option<Device> {
            Device::open(&wide(format!(r"\\.\{letter}:")), access)
        }
        fn tell(&self, code: u32) -> bool {
            let mut got = 0;
            unsafe { DeviceIoControl(self.0, code, None, 0, None, 0, Some(&mut got), None) }.is_ok()
        }
        /// The N of PhysicalDriveN this is, or is on.
        fn disk_number(&self) -> Option<u32> {
            let mut n = STORAGE_DEVICE_NUMBER::default();
            let mut got = 0;
            unsafe { DeviceIoControl(self.0, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, 0, Some(&mut n as *mut _ as *mut _), size_of::<STORAGE_DEVICE_NUMBER>() as u32, Some(&mut got), None) }.ok()?;
            // 7: a disk. Disc drives are counted separately
            (n.DeviceType == 7).then_some(n.DeviceNumber)
        }
    }

    /// A disk Windows calls fixed that hangs on a cable: a USB hard disk or SSD. Never the one Windows runs from.
    pub fn is_external(letter: char) -> bool {
        if std::env::var("SystemDrive").is_ok_and(|s| s.chars().next().is_some_and(|c| c.eq_ignore_ascii_case(&letter))) {
            return false;
        }
        let Some(dev) = Device::volume(letter, 0) else { return false };
        let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, ..Default::default() };
        // the description is followed by the maker's texts, which aren't of interest here
        let mut out = [0u64; 128];
        let mut got = 0;
        let asked = unsafe {
            DeviceIoControl(dev.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query as *const _ as *const _), size_of::<STORAGE_PROPERTY_QUERY>() as u32, Some(out.as_mut_ptr() as *mut _), size_of_val(&out) as u32, Some(&mut got), None)
        };
        if asked.is_err() || (got as usize) < std::mem::offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawPropertiesLength) {
            return false;
        }
        let bus = unsafe { &*(out.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR) }.BusType;
        bus == BusTypeUsb || bus == BusType1394 || bus == BusTypeSd || bus == BusTypeMmc
    }

    pub fn eject(d: &Drive) -> Result<(), Refused> {
        if d.kind == DriveKind::Optical {
            let dev = Device::volume(d.letter, GENERIC_READ.0).ok_or(Refused::Other)?;
            return if dev.tell(IOCTL_STORAGE_EJECT_MEDIA) { Ok(()) } else { Err(Refused::InUse) };
        }
        // what looks at the drive in passing, such as a virus scanner, is done in a moment
        let mut refused = Refused::Other;
        for wait in [0, 200, 400, 800] {
            std::thread::sleep(Duration::from_millis(wait));
            match if d.kind == DriveKind::Removable { eject_media(d.letter) } else { eject_disk(d.letter) } {
                Ok(()) => return Ok(()),
                Err(e) => refused = e,
            }
        }
        Err(refused)
    }

    /// A stick or a card: nobody else may have it open, what's written is on it, and Windows lets go of it.
    fn eject_media(letter: char) -> Result<(), Refused> {
        let dev = Device::volume(letter, (GENERIC_READ | GENERIC_WRITE).0).or_else(|| Device::volume(letter, GENERIC_READ.0)).ok_or(Refused::Other)?;
        let _ = unsafe { FlushFileBuffers(dev.0) };
        if !dev.tell(FSCTL_LOCK_VOLUME) {
            return Err(Refused::InUse);
        }
        let node = disk_node(letter);
        if !dev.tell(FSCTL_DISMOUNT_VOLUME) || !dev.tell(IOCTL_STORAGE_EJECT_MEDIA) {
            return Err(Refused::Other);
        }
        drop(dev);
        // a stick goes as a whole, so its light goes out; a reader with more slots stays for its other cards
        if let Some(parent) = node.filter(|n| alone(*n)).and_then(parent) {
            let _ = request(parent);
        }
        Ok(())
    }

    /// A disk on a cable: Windows takes off all of it, with every drive letter on it.
    fn eject_disk(letter: char) -> Result<(), Refused> {
        request(disk_node(letter).and_then(parent).ok_or(Refused::Other)?)
    }

    fn request(node: u32) -> Result<(), Refused> {
        let mut why = PNP_VETO_TYPE::default();
        let mut who = [0u16; 260];
        // with room for the reason, Windows shows no message of its own
        let rc = unsafe { CM_Request_Device_EjectW(node, Some(&mut why), Some(&mut who), 0) };
        if rc == CR_SUCCESS && why.0 == 0 {
            return Ok(());
        }
        log::info!("Windows kept a drive: {rc:?}, {why:?}, {}", crate::logging::private(crate::util::from_wide(&who)));
        Err(if why == PNP_VetoOutstandingOpen || why == PNP_VetoWindowsApp || why == PNP_VetoPendingClose { Refused::InUse } else { Refused::Other })
    }

    fn parent(node: u32) -> Option<u32> {
        let mut up = 0;
        (unsafe { CM_Get_Parent(&mut up, node, 0) } == CR_SUCCESS).then_some(up)
    }

    /// Is this the only disk of its device?
    fn alone(node: u32) -> bool {
        let (mut child, mut next) = (0, 0);
        parent(node).is_some_and(|p| unsafe { CM_Get_Child(&mut child, p, 0) == CR_SUCCESS && CM_Get_Sibling(&mut next, child, 0) != CR_SUCCESS })
    }

    /// The disk a drive letter is on, as the device manager knows it.
    fn disk_node(letter: char) -> Option<u32> {
        let wanted = Device::volume(letter, 0)?.disk_number()?;
        let set = unsafe { SetupDiGetClassDevsW(Some(&GUID_DEVINTERFACE_DISK), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) }.ok()?;
        let mut found = None;
        for i in 0.. {
            let mut face = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if unsafe { SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVINTERFACE_DISK, i, &mut face) }.is_err() {
                break;
            }
            // the size and then the path, aligned as the structure in front of it needs
            let mut detail = [0u64; 160];
            let head = detail.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            let mut info = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            unsafe { (*head).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 };
            if unsafe { SetupDiGetDeviceInterfaceDetailW(set, &face, Some(head), size_of_val(&detail) as u32, None, Some(&mut info)) }.is_err() {
                continue;
            }
            let at = std::mem::offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath);
            let path = unsafe { std::slice::from_raw_parts((detail.as_ptr() as *const u8).add(at) as *const u16, (size_of_val(&detail) - at) / 2) };
            if Device::open(path, 0).and_then(|d| d.disk_number()) == Some(wanted) {
                found = Some(info.DevInst);
                break;
            }
        }
        let _ = unsafe { SetupDiDestroyDeviceInfoList(set) };
        found
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn the_system_drive_is_never_offered_and_its_disk_is_found() {
            assert!(!super::is_external('C'));
            assert!(super::disk_node('C').is_some(), "C: is on a disk the device manager knows");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn only_what_can_be_taken_out_is_offered() {
        let d = |kind, ready, external, root: &str| {
            ejectable(&Drive { letter: 'E', root: PathBuf::from(root), kind, label: String::new(), remote: None, fs: String::new(), total: 0, free: 0, ready, checked: true, disconnected: false, locked: false, external })
        };
        let stick = if cfg!(windows) { r"E:\" } else { "/run/media/me/STICK" };
        assert!(d(DriveKind::Removable, true, false, stick));
        assert!(!d(DriveKind::Removable, false, false, stick), "an empty card slot");
        assert!(d(DriveKind::Optical, false, false, stick), "an empty disc drive opens");
        assert!(d(DriveKind::Fixed, true, true, stick) && !d(DriveKind::Fixed, true, false, stick));
        assert!(!d(DriveKind::Network, true, false, stick));
        if !cfg!(windows) {
            assert!(!d(DriveKind::Removable, true, false, "/mnt/data"), "a disk that's always there");
        }
    }
}
