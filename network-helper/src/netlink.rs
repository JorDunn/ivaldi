//! Deleting an interface.
//!
//! networkd leaves a WireGuard interface up when its file goes away, and has no method to
//! delete it, so the helper asks the kernel. This is the only use of `CAP_NET_ADMIN`.

use std::future::Future;
use std::io;
use std::time::Duration;

use rustix::net::netlink::SocketAddrNetlink;
use rustix::net::sockopt::{Timeout, set_socket_timeout};
use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, recv, sendto, socket_with,
};

/// The kernel, or a stand-in for it in tests.
pub trait DeleteLink: Send + Sync {
    /// Deletes the interface with this index.
    fn delete(&self, index: i32) -> impl Future<Output = io::Result<()>> + Send;
}

pub struct Kernel;

const HEADER_LENGTH: usize = 16;
const MESSAGE_LENGTH: usize = 32;
const RTM_DELLINK: u16 = 17;
const NLMSG_ERROR: u16 = 2;
const REQUEST_AND_ACKNOWLEDGE: u16 = 1 | 4;

impl DeleteLink for Kernel {
    async fn delete(&self, index: i32) -> io::Result<()> {
        let socket = socket_with(
            AddressFamily::NETLINK,
            SocketType::RAW,
            SocketFlags::CLOEXEC,
            // The protocol for interfaces and routes is 0, the default.
            None,
        )?;
        set_socket_timeout(&socket, Timeout::Recv, Some(Duration::from_secs(5)))?;
        let kernel = SocketAddrNetlink::new(0, 0);
        sendto(&socket, &request(index)?, SendFlags::empty(), &kernel)?;
        let mut answer = [0; 1024];
        let (_, length) = recv(&socket, &mut answer, RecvFlags::empty())?;
        read_answer(answer.get(..length).unwrap_or_default())
    }
}

/// A `nlmsghdr` and an `ifinfomsg` that names the interface by its index.
fn request(index: i32) -> io::Result<[u8; MESSAGE_LENGTH]> {
    // The kernel would read 0 as "look at the other fields".
    if index <= 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut message = [0; MESSAGE_LENGTH];
    message[0..4].copy_from_slice(&(MESSAGE_LENGTH as u32).to_ne_bytes());
    message[4..6].copy_from_slice(&RTM_DELLINK.to_ne_bytes());
    message[6..8].copy_from_slice(&REQUEST_AND_ACKNOWLEDGE.to_ne_bytes());
    // After the header: family and padding, device type, then the index.
    message[HEADER_LENGTH + 4..HEADER_LENGTH + 8].copy_from_slice(&index.to_ne_bytes());
    Ok(message)
}

/// The answer is an `nlmsgerr`, whose code is 0 for success.
fn read_answer(answer: &[u8]) -> io::Result<()> {
    let kind = answer.get(4..6).and_then(|bytes| bytes.try_into().ok());
    let code = answer
        .get(HEADER_LENGTH..HEADER_LENGTH + 4)
        .and_then(|bytes| bytes.try_into().ok());
    match (kind.map(u16::from_ne_bytes), code.map(i32::from_ne_bytes)) {
        (Some(NLMSG_ERROR), Some(0)) => Ok(()),
        (Some(NLMSG_ERROR), Some(code)) => Err(io::Error::from_raw_os_error(code.wrapping_neg())),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_names_one_interface() {
        let message = request(0x0102).unwrap();
        assert_eq!(message[0..4], 32u32.to_ne_bytes());
        assert_eq!(message[4..6], 17u16.to_ne_bytes());
        assert_eq!(message[6..8], 5u16.to_ne_bytes());
        assert_eq!(message[20..24], 0x0102i32.to_ne_bytes());
        for zero in [&message[8..20], &message[24..32]] {
            assert!(zero.iter().all(|byte| *byte == 0));
        }
        assert!(request(0).is_err());
        assert!(request(-1).is_err());
    }

    #[test]
    fn the_kernels_answer_is_read() {
        let answer = |kind: u16, code: i32| {
            let mut answer = [0; 36];
            answer[4..6].copy_from_slice(&kind.to_ne_bytes());
            answer[16..20].copy_from_slice(&code.to_ne_bytes());
            read_answer(&answer)
        };
        assert!(answer(NLMSG_ERROR, 0).is_ok());
        assert_eq!(answer(NLMSG_ERROR, -1).unwrap_err().raw_os_error(), Some(1));
        assert!(answer(3, 0).is_err());
        assert!(read_answer(&[]).is_err());
    }
}
