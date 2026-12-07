//! Zero-import no_std non-blocking UDP socket over Windows ws2_32.dll (resolved dynamically via PEB).
//! Keeps the PE import table completely empty so viper-patch accepts the mod cleanly.

use core::arch::asm;
use core::ffi::c_void;

#[repr(C)]
struct WsaData {
    _pad: [u8; 408],
}

#[repr(C)]
struct SockAddrIn {
    sin_family: u16,
    sin_port: u16,
    sin_addr: u32,
    sin_zero: [u8; 8],
}

const AF_INET: i32 = 2;
const SOCK_DGRAM: i32 = 2;
const IPPROTO_UDP: i32 = 17;
const FIONBIO: i32 = -2147195266; // 0x8004667E
const INVALID_SOCKET: usize = !0;

type FnLoadLibraryA = unsafe extern "system" fn(*const u8) -> *mut c_void;
type FnGetProcAddress = unsafe extern "system" fn(*mut c_void, *const u8) -> *mut c_void;
type FnWSAStartup = unsafe extern "system" fn(u16, *mut WsaData) -> i32;
type FnSocket = unsafe extern "system" fn(i32, i32, i32) -> usize;
type FnIoctlSocket = unsafe extern "system" fn(usize, i32, *mut u32) -> i32;
type FnSendTo = unsafe extern "system" fn(usize, *const u8, i32, i32, *const SockAddrIn, i32) -> i32;
type FnRecv = unsafe extern "system" fn(usize, *mut u8, i32, i32) -> i32;
type FnCloseSocket = unsafe extern "system" fn(usize) -> i32;

struct WsApi {
    wsa_startup: FnWSAStartup,
    socket: FnSocket,
    ioctlsocket: FnIoctlSocket,
    sendto: FnSendTo,
    recv: FnRecv,
    closesocket: FnCloseSocket,
}

unsafe fn find_kernel32() -> *mut c_void {
    let peb: *const u8;
    asm!("mov {}, gs:[0x60]", out(reg) peb, options(nostack, readonly, preserves_flags));
    let ldr = *(peb.add(0x18) as *const *const u8);
    let head = ldr.add(0x10); // InLoadOrderModuleList
    let mut cur = *(head as *const *const u8);
    while cur != head {
        let base = *(cur.add(0x30) as *const *mut c_void);
        let name_len = *(cur.add(0x58) as *const u16) as usize / 2;
        let name_ptr = *(cur.add(0x60) as *const *const u16);
        if name_len == 12 && !name_ptr.is_null() {
            let target = b"kernel32.dll";
            let mut ok = true;
            for i in 0..12 {
                let c = (*name_ptr.add(i) as u8).to_ascii_lowercase();
                if c != target[i] {
                    ok = false;
                    break;
                }
            }
            if ok {
                return base;
            }
        }
        cur = *(cur as *const *const u8);
    }
    core::ptr::null_mut()
}

unsafe fn get_export(module: *mut c_void, want: &[u8]) -> *mut c_void {
    let base = module as *const u8;
    let e_lfanew = *(base.add(0x3C) as *const u32) as usize;
    let exp_rva = *(base.add(e_lfanew + 0x88) as *const u32) as usize;
    if exp_rva == 0 {
        return core::ptr::null_mut();
    }
    let exp = base.add(exp_rva);
    let num_names = *(exp.add(0x18) as *const u32) as usize;
    let funcs = base.add(*(exp.add(0x1C) as *const u32) as usize) as *const u32;
    let names = base.add(*(exp.add(0x20) as *const u32) as usize) as *const u32;
    let ords = base.add(*(exp.add(0x24) as *const u32) as usize) as *const u16;
    for i in 0..num_names {
        let nptr = base.add(*names.add(i) as usize);
        let mut j = 0;
        while j < want.len() && *nptr.add(j) == want[j] {
            j += 1;
        }
        if j == want.len() && *nptr.add(j) == 0 {
            let ord = *ords.add(i) as usize;
            return base.add(*funcs.add(ord) as usize) as *mut c_void;
        }
    }
    core::ptr::null_mut()
}

unsafe fn resolve_ws2() -> Option<WsApi> {
    let k32 = find_kernel32();
    if k32.is_null() {
        return None;
    }
    let load_lib: FnLoadLibraryA = core::mem::transmute(get_export(k32, b"LoadLibraryA"));
    let get_proc: FnGetProcAddress = core::mem::transmute(get_export(k32, b"GetProcAddress"));
    let ws2 = load_lib(b"ws2_32.dll\0".as_ptr());
    if ws2.is_null() {
        return None;
    }
    let p_wsa = get_proc(ws2, b"WSAStartup\0".as_ptr());
    let p_sock = get_proc(ws2, b"socket\0".as_ptr());
    let p_ioctl = get_proc(ws2, b"ioctlsocket\0".as_ptr());
    let p_sendto = get_proc(ws2, b"sendto\0".as_ptr());
    let p_recv = get_proc(ws2, b"recv\0".as_ptr());
    let p_close = get_proc(ws2, b"closesocket\0".as_ptr());
    if p_wsa.is_null() || p_sock.is_null() || p_ioctl.is_null() || p_sendto.is_null() || p_recv.is_null() || p_close.is_null() {
        return None;
    }
    Some(WsApi {
        wsa_startup: core::mem::transmute(p_wsa),
        socket: core::mem::transmute(p_sock),
        ioctlsocket: core::mem::transmute(p_ioctl),
        sendto: core::mem::transmute(p_sendto),
        recv: core::mem::transmute(p_recv),
        closesocket: core::mem::transmute(p_close),
    })
}

pub struct Udp {
    s: usize,
    api: WsApi,
}

impl Udp {
    pub fn open() -> Option<Self> {
        unsafe {
            let api = resolve_ws2()?;
            let mut wsa = WsaData { _pad: [0; 408] };
            let _ = (api.wsa_startup)(0x0202, &mut wsa);
            let s = (api.socket)(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
            if s == INVALID_SOCKET {
                return None;
            }
            let mut nb: u32 = 1;
            let _ = (api.ioctlsocket)(s, FIONBIO, &mut nb);
            Some(Self { s, api })
        }
    }

    pub fn send(&self, port: u16, data: &[u8]) {
        let addr = SockAddrIn {
            sin_family: AF_INET as u16,
            sin_port: port.to_be(),
            // Conexión directa al VPS oficial Blacksi MP (172.96.172.129:27960), sin bridge local!
            sin_addr: u32::from_ne_bytes([172, 96, 172, 129]),
            sin_zero: [0; 8],
        };
        unsafe {
            let _ = (self.api.sendto)(
                self.s,
                data.as_ptr(),
                data.len() as i32,
                0,
                &addr,
                core::mem::size_of::<SockAddrIn>() as i32,
            );
        }
    }

    pub fn recv(&self, buf: &mut [u8]) -> Option<usize> {
        let n = unsafe { (self.api.recv)(self.s, buf.as_mut_ptr(), buf.len() as i32, 0) };
        (n > 0).then_some(n as usize)
    }
}

impl Drop for Udp {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.api.closesocket)(self.s);
        }
    }
}
