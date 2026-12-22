//! What of Linux has no safe wrapper elsewhere, and the rights of the process.

use std::{
    io,
    mem::{size_of, zeroed},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr::null_mut,
};

use rustix::{
    net::{AddressFamily, SocketFlags, SocketType, socket_with},
    thread::{
        CapabilitySet, CapabilitySets, clear_ambient_capability_set, set_capabilities,
        set_no_new_privs,
    },
};

/// Keeps these rights and no other, for good. It fails when the process does not have them.
pub fn keep_only(rights: CapabilitySet) -> io::Result<()> {
    // Neither this process nor a program it runs gets any back.
    set_no_new_privs(true)?;
    clear_ambient_capability_set()?;
    let sets = CapabilitySets {
        effective: rights,
        permitted: rights,
        inheritable: CapabilitySet::empty(),
    };
    Ok(set_capabilities(None, sets)?)
}

/// From now on, what asks the process to end is read from this descriptor, and does not end it.
pub fn end_signals() -> io::Result<OwnedFd> {
    // SAFETY: a signal set is plain data that sigemptyset sets up; each call is given a pointer
    // to it that is valid, and signalfd returns a descriptor that is nobody else's.
    unsafe {
        let mut set: libc::sigset_t = zeroed();
        libc::sigemptyset(&mut set);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
            libc::sigaddset(&mut set, signal);
        }
        if libc::sigprocmask(libc::SIG_BLOCK, &set, null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

/// Everything that this interface hears, and a way to send on it. Needs `CAP_NET_RAW`.
pub fn packet_socket(interface: u32) -> io::Result<OwnedFd> {
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    // Without a protocol, it hears nothing before it is bound to the interface.
    let fd = socket_with(AddressFamily::PACKET, SocketType::RAW, flags, None)?;
    // SAFETY: a sockaddr_ll is plain data, for which zeros are valid, and bind is given a
    // pointer to it with its size.
    let bound = unsafe {
        let mut address: libc::sockaddr_ll = zeroed();
        address.sll_family = libc::AF_PACKET as u16;
        address.sll_protocol = (libc::ETH_P_ALL as u16).to_be();
        address.sll_ifindex = interface as i32;
        let size = size_of::<libc::sockaddr_ll>() as libc::socklen_t;
        let address: *const libc::sockaddr_ll = &address;
        libc::bind(fd.as_raw_fd(), address.cast(), size)
    };
    match bound {
        0 => Ok(fd),
        _ => Err(io::Error::last_os_error()),
    }
}
