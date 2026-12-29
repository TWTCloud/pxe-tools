// SPDX-License-Identifier: AGPL-3.0-only

use super::{listener_addresses, Site};
use std::{
    io,
    mem::{size_of, zeroed},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::Arc,
};
use tokio::{io::unix::AsyncFd, task};

pub(super) struct AddressEvents(AsyncFd<OwnedFd>);

impl AddressEvents {
    pub(super) fn subscribe() -> io::Result<Self> {
        // Subscribe before the first address listing so changes during
        // startup are queued even while the HTTP and TLS sockets are opening.
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                libc::NETLINK_ROUTE,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // The socket call gave us an owned descriptor. The zeroed sockaddr
        // assigns the port ID in the kernel and clears its padding.
        let socket = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut address: libc::sockaddr_nl = unsafe { zeroed() };
        address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        address.nl_groups = (libc::RTMGRP_IPV4_IFADDR | libc::RTMGRP_LINK) as u32;
        let result = unsafe {
            libc::bind(
                socket.as_raw_fd(),
                (&address as *const libc::sockaddr_nl).cast(),
                size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        AsyncFd::new(socket).map(Self)
    }

    async fn changed(&self) -> io::Result<()> {
        loop {
            let mut ready = self.0.readable().await?;
            if let Ok(result) = ready.try_io(|source| {
                // Only the notification matters. An authoritative snapshot
                // after receipt also recovers a kernel queue overflow.
                let mut byte = 0u8;
                let count = unsafe {
                    libc::recv(
                        source.get_ref().as_raw_fd(),
                        (&mut byte as *mut u8).cast(),
                        1,
                        0,
                    )
                };
                if count < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            }) {
                match result {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) if error.raw_os_error() == Some(libc::ENOBUFS) => return Ok(()),
                    result => return result,
                }
            }
        }
    }

    pub(super) async fn watch(self, site: Arc<Site>) {
        loop {
            if let Err(error) = self.changed().await {
                eprintln!("TWT Deploy address notifications stopped: {error}");
                return;
            }
            let address_site = site.clone();
            let addresses = match task::spawn_blocking(move || {
                listener_addresses(address_site.boot_networks.as_deref(), address_site.pxe_ip)
            })
            .await
            {
                Ok(Ok(addresses)) => addresses,
                Ok(Err(error)) => {
                    eprintln!("Unable to refresh TWT Deploy addresses: {error}");
                    continue;
                }
                Err(error) => {
                    eprintln!("TWT Deploy address inspection stopped: {error}");
                    return;
                }
            };
            // Let the closed sockets drop before handling a rapid re-add
            // of the same address.
            for stopped in site.console_port.reconcile(&site, addresses) {
                let _ = stopped.await;
            }
        }
    }
}
