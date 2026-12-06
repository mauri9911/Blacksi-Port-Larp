//! Minimal no_std non-blocking UDP socket over Windows ws2_32.dll for localhost bridge.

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

#[link(name = "ws2_32")]
extern "system" {
    fn WSAStartup(version: u16, data: *mut WsaData) -> i32;
    fn socket(af: i32, kind: i32, proto: i32) -> usize;
    fn ioctlsocket(s: usize, cmd: i32, argp: *mut u32) -> i32;
    fn sendto(s: usize, buf: *const u8, len: i32, flags: i32, to: *const SockAddrIn, tolen: i32) -> i32;
    fn recv(s: usize, buf: *mut u8, len: i32, flags: i32) -> i32;
    fn closesocket(s: usize) -> i32;
}

pub struct Udp(usize);

impl Udp {
    pub fn open() -> Option<Self> {
        unsafe {
            let mut wsa = WsaData { _pad: [0; 408] };
            let _ = WSAStartup(0x0202, &mut wsa);
            let s = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
            if s == INVALID_SOCKET {
                return None;
            }
            let mut nb: u32 = 1;
            let _ = ioctlsocket(s, FIONBIO, &mut nb);
            Some(Self(s))
        }
    }

    pub fn send(&self, port: u16, data: &[u8]) {
        let addr = SockAddrIn {
            sin_family: AF_INET as u16,
            sin_port: port.to_be(),
            sin_addr: u32::from_ne_bytes([127, 0, 0, 1]),
            sin_zero: [0; 8],
        };
        unsafe {
            let _ = sendto(
                self.0,
                data.as_ptr(),
                data.len() as i32,
                0,
                &addr,
                core::mem::size_of::<SockAddrIn>() as i32,
            );
        }
    }

    pub fn recv(&self, buf: &mut [u8]) -> Option<usize> {
        let n = unsafe { recv(self.0, buf.as_mut_ptr(), buf.len() as i32, 0) };
        (n > 0).then_some(n as usize)
    }
}

impl Drop for Udp {
    fn drop(&mut self) {
        unsafe {
            let _ = closesocket(self.0);
        }
    }
}
