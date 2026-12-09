use std::{
    env,
    ffi::{c_char, c_int, c_void},
    io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail};
use libloading::Library;

const LAYER_NETWORK: c_int = 0;
const ADDRESS_SIZE: usize = 80;
pub const DEFAULT_FILTER: &str = "udp and (udp.DstPort == 32001 or udp.SrcPort == 32001)";

type Handle = *mut c_void;
type OpenFn = unsafe extern "system" fn(*const c_char, c_int, i16, u64) -> Handle;
type RecvFn = unsafe extern "system" fn(Handle, *mut c_void, u32, *mut u32, *mut Address) -> i32;
type SendFn =
    unsafe extern "system" fn(Handle, *const c_void, u32, *mut u32, *const Address) -> i32;
type CloseFn = unsafe extern "system" fn(Handle) -> i32;
type ShutdownFn = unsafe extern "system" fn(Handle, c_int) -> i32;
type ChecksumsFn = unsafe extern "system" fn(*mut c_void, u32, *mut Address, u64) -> u32;

#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct Address(pub [u8; ADDRESS_SIZE]);

impl Default for Address {
    fn default() -> Self {
        Self([0; ADDRESS_SIZE])
    }
}

pub struct WinDivert {
    _lib: Library,
    handle: Handle,
    recv: RecvFn,
    send: SendFn,
    close: CloseFn,
    shutdown: ShutdownFn,
    checksums: ChecksumsFn,
}

unsafe impl Send for WinDivert {}
unsafe impl Sync for WinDivert {}

impl WinDivert {
    pub fn open() -> Result<Self> {
        let dll = find_dll().context(
            "WinDivert.dll not found; put WinDivert.dll and WinDivert64.sys in resources/",
        )?;
        let lib =
            unsafe { Library::new(&dll) }.with_context(|| format!("loading {}", dll.display()))?;

        let open: OpenFn = unsafe { *lib.get(b"WinDivertOpen\0")? };
        let recv: RecvFn = unsafe { *lib.get(b"WinDivertRecv\0")? };
        let send: SendFn = unsafe { *lib.get(b"WinDivertSend\0")? };
        let close: CloseFn = unsafe { *lib.get(b"WinDivertClose\0")? };
        let shutdown: ShutdownFn = unsafe { *lib.get(b"WinDivertShutdown\0")? };
        let checksums: ChecksumsFn = unsafe { *lib.get(b"WinDivertHelperCalcChecksums\0")? };

        let filter = format!("{DEFAULT_FILTER}\0");
        let handle = unsafe { open(filter.as_ptr() as *const c_char, LAYER_NETWORK, 0, 0) };
        if handle.is_null() || handle == usize::MAX as Handle {
            let error = io::Error::last_os_error();
            bail!(
                "WinDivertOpen failed ({}). Run AP Capture as Administrator; \
                 the driver needs elevation.",
                error
            );
        }

        Ok(Self {
            _lib: lib,
            handle,
            recv,
            send,
            close,
            shutdown,
            checksums,
        })
    }

    pub fn recv(&self, packet: &mut [u8], address: &mut Address) -> Result<Option<usize>> {
        let mut received = 0u32;
        let ok = unsafe {
            (self.recv)(
                self.handle,
                packet.as_mut_ptr().cast(),
                packet.len() as u32,
                &mut received,
                address,
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            if matches!(error.raw_os_error(), Some(0 | 232 | 995)) {
                return Ok(None);
            }
            return Err(anyhow!("WinDivertRecv failed: {error}"));
        }
        if received as usize > packet.len() {
            bail!("WinDivertRecv returned an oversized packet");
        }
        Ok(Some(received as usize))
    }

    pub fn send(&self, packet: &mut [u8], address: &Address) -> Result<()> {
        let mut address = *address;
        unsafe {
            (self.checksums)(
                packet.as_mut_ptr().cast(),
                packet.len() as u32,
                &mut address,
                0,
            );
        }
        let mut sent = 0u32;
        let ok = unsafe {
            (self.send)(
                self.handle,
                packet.as_ptr().cast(),
                packet.len() as u32,
                &mut sent,
                &address,
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            bail!("WinDivertSend failed: {error}");
        }
        if sent as usize != packet.len() {
            bail!("WinDivertSend sent {} of {} bytes", sent, packet.len());
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        unsafe {
            (self.shutdown)(self.handle, 1);
        }
    }
}

impl Drop for WinDivert {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                (self.close)(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

fn find_dll() -> Option<PathBuf> {
    if let Some(path) = env::var_os("AP_CAPTURE_RESOURCES") {
        let candidate = Path::new(&path).join("WinDivert.dll");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Ok(exe) = env::current_exe()
        && let Some(parent) = exe.parent()
    {
        for candidate in [
            parent.join("WinDivert.dll"),
            parent.join("resources").join("WinDivert.dll"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // Development convenience only. This process runs elevated, so a release
    // build must not load a DLL from the build machine's source path or the
    // current directory, where another user could plant one.
    #[cfg(debug_assertions)]
    {
        let candidate = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("WinDivert.dll");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an elevated process and the WinDivert driver"]
    fn opens_and_closes_windivert() {
        let divert = WinDivert::open().expect("WinDivertOpen");
        divert.shutdown();
    }
}
