//! Which process of this computer is at the other end of a connection to 127.0.0.1. The GDB
//! remote protocol has no password, and whoever holds the connection can read and change
//! everything in the app: compote only takes the debugger it started.

use std::net::SocketAddrV4;

/// Whether the program connected from `client` to `server` is `debugger` or was started by it.
/// `None` when this system isn't asked.
pub fn is(debugger: u32, client: SocketAddrV4, server: SocketAddrV4) -> Option<bool> {
    let owners = system::owners(client, server)?;
    Some(owners.into_iter().any(|owner| descends(owner, debugger)))
}

fn descends(mut process: u32, from: u32) -> bool {
    // Far more than a shim or two; process numbers used again could make a loop.
    for _ in 0..16 {
        if process == from {
            return true;
        }
        match system::parent(process) {
            Some(parent) => process = parent,
            None => return false,
        }
    }
    false
}

#[cfg(windows)]
mod system {
    use std::net::{Ipv4Addr, SocketAddrV4};

    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE, NO_ERROR},
        NetworkManagement::IpHelper::{
            GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS,
        },
        Networking::WinSock::AF_INET,
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32, Process32First, Process32Next,
            TH32CS_SNAPPROCESS,
        },
    };

    pub fn owners(client: SocketAddrV4, server: SocketAddrV4) -> Option<Vec<u32>> {
        let table = table().unwrap_or_default();
        let address = |address: u32, port: u32| {
            // Both are in network order, the port in the low half.
            let port = u16::from_be(port as u16);
            SocketAddrV4::new(Ipv4Addr::from(address.to_ne_bytes()), port)
        };
        let owners = table
            .iter()
            .filter(|row| address(row.dwLocalAddr, row.dwLocalPort) == client)
            .filter(|row| address(row.dwRemoteAddr, row.dwRemotePort) == server)
            .map(|row| row.dwOwningPid);
        Some(owners.collect())
    }

    fn table() -> Option<Vec<MIB_TCPROW_OWNER_PID>> {
        let mut size = 0u32;
        // The table can grow between two calls.
        for _ in 0..8 {
            // u32: the alignment of the rows.
            let mut buffer = vec![0u32; size.div_ceil(4) as usize];
            // SAFETY: the buffer holds `size` bytes, and the call writes no more than that.
            let result = unsafe {
                GetExtendedTcpTable(
                    buffer.as_mut_ptr().cast(),
                    &mut size,
                    0,
                    AF_INET.into(),
                    TCP_TABLE_OWNER_PID_CONNECTIONS,
                    0,
                )
            };
            if result != NO_ERROR || buffer.is_empty() {
                continue;
            }
            // The number of rows, then the rows.
            const ROW: usize = size_of::<MIB_TCPROW_OWNER_PID>() / 4;
            let rows = buffer[1..].chunks_exact(ROW).take(buffer[0] as usize);
            return Some(
                rows.map(|row| MIB_TCPROW_OWNER_PID {
                    dwState: row[0],
                    dwLocalAddr: row[1],
                    dwLocalPort: row[2],
                    dwRemoteAddr: row[3],
                    dwRemotePort: row[4],
                    dwOwningPid: row[5],
                })
                .collect(),
            );
        }
        None
    }

    pub fn parent(process: u32) -> Option<u32> {
        // SAFETY: the snapshot is closed below, and the entry says its own size.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut entry: PROCESSENTRY32 = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32>() as u32;
            let mut parent = None;
            let mut more = Process32First(snapshot, &mut entry);
            while more != 0 && parent.is_none() {
                if entry.th32ProcessID == process {
                    parent = Some(entry.th32ParentProcessID);
                }
                more = Process32Next(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
            parent
        }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::net::SocketAddrV4;

    pub fn owners(client: SocketAddrV4, server: SocketAddrV4) -> Option<Vec<u32>> {
        let table = std::fs::read_to_string("/proc/net/tcp").unwrap_or_default();
        let Some(socket) = inode(&table, client, server).map(|i| format!("socket:[{i}]")) else {
            return Some(Vec::new());
        };
        let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
        let owners = processes.filter_map(|process| {
            let pid = process.file_name().to_str()?.parse().ok()?;
            // Those of other users can't be read, and aren't ours.
            let mut files = std::fs::read_dir(process.path().join("fd")).ok()?.flatten();
            files
                .any(|file| {
                    std::fs::read_link(file.path()).is_ok_and(|to| to.as_os_str() == &*socket)
                })
                .then_some(pid)
        });
        Some(owners.collect())
    }

    /// The inode of the socket `local`, connected to `remote`, in a /proc/net/tcp.
    fn inode(table: &str, local: SocketAddrV4, remote: SocketAddrV4) -> Option<&str> {
        let address = |address: SocketAddrV4| {
            let ip = u32::from_ne_bytes(address.ip().octets());
            format!("{ip:08X}:{:04X}", address.port())
        };
        let (local, remote) = (address(local), address(remote));
        table.lines().find_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            (fields.next()? == local && fields.next()? == remote).then_some(())?;
            fields.nth(6).filter(|inode| *inode != "0")
        })
    }

    pub fn parent(process: u32) -> Option<u32> {
        let stat = std::fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
        // The name, in parentheses, can hold anything; the state then the parent follow it.
        let (_, rest) = stat.rsplit_once(')')?;
        rest.split_whitespace().nth(1)?.parse().ok()
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod system {
    use std::net::SocketAddrV4;

    pub fn owners(_: SocketAddrV4, _: SocketAddrV4) -> Option<Vec<u32>> {
        None
    }

    pub fn parent(_: u32) -> Option<u32> {
        None
    }
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use std::net::{SocketAddr, TcpListener, TcpStream};

    #[test]
    fn tells_who_is_connected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let v4 = |address| match address {
            SocketAddr::V4(address) => address,
            SocketAddr::V6(_) => unreachable!(),
        };
        let (from, to) = (
            v4(client.local_addr().unwrap()),
            v4(listener.local_addr().unwrap()),
        );
        let me = std::process::id();
        assert_eq!(super::is(me, from, to), Some(true));
        // This process was started by its parent, and not by some other one.
        let parent = super::system::parent(me).unwrap();
        assert_eq!(super::is(parent, from, to), Some(true));
        assert_eq!(super::is(u32::MAX, from, to), Some(false));
        drop(client);
        let nobody = "127.0.0.1:1".parse().unwrap();
        assert_eq!(super::is(me, nobody, to), Some(false));
    }
}
