//! Passwords in the system's own store: Credential Manager on Windows, the keychain on macOS, and on Linux whatever keeps
//! the desktop's secrets (GNOME Keyring, KWallet, KeePassXC), by way of libsecret where that's installed.
//!
//! One entry for each sign-in, whichever places use it: the server and user, or the key file for the password of that.
//! `super::sign_in` says what it's called. Where there's no store, a password is known until Daleris closes and written
//! down nowhere.

/// What the entries are called, so they can be found and removed by hand too.
#[cfg_attr(any(test, target_os = "macos"), allow(dead_code))]
fn title(id: &str) -> String {
    format!("{}: {id}", daleris_integration::app::NAME) // i18n-ignore: the app's name, and what it finds the entry by
}

/// Whether this process may only read. In the tests each thread is one of its own.
#[cfg(not(test))]
static READS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(test)]
thread_local!(static READS: std::sync::atomic::AtomicBool = const { std::sync::atomic::AtomicBool::new(false) });

#[cfg(not(test))]
fn flag<T>(f: impl FnOnce(&std::sync::atomic::AtomicBool) -> T) -> T {
    f(&READS)
}
#[cfg(test)]
fn flag<T>(f: impl FnOnce(&std::sync::atomic::AtomicBool) -> T) -> T {
    READS.with(f)
}

/// From now on this process changes nothing in the store. What's kept is the person's choice, which only the window
/// that asked knows.
pub fn only_read() {
    flag(|r| r.store(true, std::sync::atomic::Ordering::Relaxed));
}

pub fn writes() -> bool {
    !flag(|r| r.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn read(id: &str) -> Option<String> {
    system::read(id)
}

/// False when there's no store, it doesn't want it, or this process may not.
pub fn write(id: &str, word: &str) -> bool {
    writes() && system::write(id, word)
}

pub fn remove(id: &str) {
    if writes() {
        system::remove(id);
    }
}

/// The tests keep away from the store of whoever runs them.
#[cfg(test)]
mod system {
    use std::collections::HashMap;
    use std::sync::Mutex;

    static ALL: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    pub fn read(id: &str) -> Option<String> {
        ALL.lock().unwrap().as_ref()?.get(id).cloned()
    }

    pub fn write(id: &str, word: &str) -> bool {
        ALL.lock().unwrap().get_or_insert_with(HashMap::new).insert(id.to_string(), word.into());
        true
    }

    pub fn remove(id: &str) {
        ALL.lock().unwrap().get_or_insert_with(HashMap::new).remove(id);
    }
}

#[cfg(all(windows, not(test)))]
mod system {
    use super::title;
    use crate::util::wide;
    use windows::Win32::Security::Credentials::*;
    use windows::core::{PCWSTR, PWSTR};

    pub fn read(id: &str) -> Option<String> {
        let target = wide(title(id));
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut found).ok()?;
            let c = &*found;
            let bytes = if c.CredentialBlobSize == 0 { &[][..] } else { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize) };
            let word = String::from_utf8(bytes.to_vec()).ok();
            CredFree(found as *const _);
            word
        }
    }

    pub fn write(id: &str, word: &str) -> bool {
        let (mut target, mut user) = (wide(title(id)), wide(id));
        let mut blob = word.as_bytes().to_vec();
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        unsafe { CredWriteW(&c, 0) }.is_ok()
    }

    pub fn remove(id: &str) {
        let target = wide(title(id));
        let _ = unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) };
    }
}

#[cfg(all(target_os = "macos", not(test)))]
mod system {
    use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

    const SERVICE: &str = daleris_integration::app::NAME;

    pub fn read(id: &str) -> Option<String> {
        String::from_utf8(get_generic_password(SERVICE, id).ok()?).ok()
    }

    pub fn write(id: &str, word: &str) -> bool {
        set_generic_password(SERVICE, id, word.as_bytes()).is_ok()
    }

    pub fn remove(id: &str) {
        let _ = delete_generic_password(SERVICE, id);
    }
}

#[cfg(all(target_os = "linux", not(test)))]
mod system {
    use super::title;
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::ptr::null_mut;
    use std::sync::OnceLock;

    /// `SecretSchema` of libsecret/secret-schema.h: what an entry is found by.
    #[repr(C)]
    struct Schema {
        name: *const c_char,
        flags: c_int,
        attributes: [Attribute; 32],
        reserved: c_int,
        reserved_more: [*mut c_void; 7],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Attribute {
        name: *const c_char,
        /// 0 is a text
        kind: c_int,
    }

    type Hash = unsafe extern "C" fn(*const c_void) -> u32;
    type Equal = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;

    /// The functions this uses, of libsecret and of GLib, which comes with it.
    struct Library {
        store: unsafe extern "C" fn(*const Schema, *mut c_void, *const c_char, *const c_char, *const c_char, *mut c_void, *mut c_void) -> c_int,
        lookup: unsafe extern "C" fn(*const Schema, *mut c_void, *mut c_void, *mut c_void) -> *mut c_char,
        clear: unsafe extern "C" fn(*const Schema, *mut c_void, *mut c_void, *mut c_void) -> c_int,
        free: unsafe extern "C" fn(*mut c_char),
        table: unsafe extern "C" fn(Hash, Equal) -> *mut c_void,
        insert: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_int,
        unref: unsafe extern "C" fn(*mut c_void),
        hash: Hash,
        equal: Equal,
    }

    fn library() -> Option<&'static Library> {
        static IT: OnceLock<Option<Library>> = OnceLock::new();
        IT.get_or_init(|| {
            let lib = unsafe { libc::dlopen(c"libsecret-1.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if lib.is_null() {
                log::info!("libsecret isn't installed: passwords for servers are known until Daleris closes");
                return None;
            }
            macro_rules! get {
                ($name:literal) => {{
                    let f = unsafe { libc::dlsym(lib, $name.as_ptr()) };
                    if f.is_null() {
                        return None;
                    }
                    // SAFETY: the function of that name, as the library's header declares it
                    unsafe { std::mem::transmute(f) }
                }};
            }
            Some(Library {
                store: get!(c"secret_password_storev_sync"),
                lookup: get!(c"secret_password_lookupv_sync"),
                clear: get!(c"secret_password_clearv_sync"),
                free: get!(c"secret_password_free"),
                table: get!(c"g_hash_table_new"),
                insert: get!(c"g_hash_table_insert"),
                unref: get!(c"g_hash_table_unref"),
                hash: get!(c"g_str_hash"),
                equal: get!(c"g_str_equal"),
            })
        })
        .as_ref()
    }

    /// Calls `f` with what the entry of `id` is found by.
    fn with<T>(id: &str, f: impl FnOnce(&Library, *const Schema, *mut c_void) -> T) -> Option<T> {
        let lib = library()?;
        let address = CString::new(id).ok()?;
        let mut attributes = [Attribute { name: null_mut(), kind: 0 }; 32];
        attributes[0].name = c"address".as_ptr();
        let schema = Schema { name: c"dev.mydrift.daleris.Server".as_ptr(), flags: 0, attributes, reserved: 0, reserved_more: [null_mut(); 7] };
        // SAFETY: the table holds pointers to texts that outlive it, and is given back once `f` is done with it
        unsafe {
            let table = (lib.table)(lib.hash, lib.equal);
            (lib.insert)(table, c"address".as_ptr() as *mut c_void, address.as_ptr() as *mut c_void);
            let r = f(lib, &schema, table);
            (lib.unref)(table);
            Some(r)
        }
    }

    pub fn read(id: &str) -> Option<String> {
        with(id, |lib, schema, table| unsafe {
            let p = (lib.lookup)(schema, table, null_mut(), null_mut());
            if p.is_null() {
                return None;
            }
            let word = CStr::from_ptr(p).to_str().ok().map(str::to_string);
            (lib.free)(p);
            word
        })?
    }

    pub fn write(id: &str, word: &str) -> bool {
        let (Ok(label), Ok(word)) = (CString::new(title(id)), CString::new(word)) else { return false };
        with(id, |lib, schema, table| unsafe { (lib.store)(schema, table, null_mut(), label.as_ptr(), word.as_ptr(), null_mut(), null_mut()) != 0 }).unwrap_or(false)
    }

    pub fn remove(id: &str) {
        with(id, |lib, schema, table| unsafe { (lib.clear)(schema, table, null_mut(), null_mut()) });
    }
}
