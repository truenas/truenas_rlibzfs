// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

/// The NFS options libshare takes on Linux besides `ro`, `rw` and `sec`, sorted (`get_linux_shareopts_cb`,
/// `lib/libshare/os/linux/nfs.c`).
const NFS_OPTIONS: [&str; 28] = [
    "all_squash",
    "anongid",
    "anonuid",
    "async",
    "auth_nlm",
    "crossmnt",
    "fsid",
    "fsuid",
    "hide",
    "insecure",
    "insecure_locks",
    "mountpoint",
    "mp",
    "no_acl",
    "no_all_squash",
    "no_auth_nlm",
    "no_root_squash",
    "no_subtree_check",
    "no_wdelay",
    "nohide",
    "refer",
    "replicas",
    "root_squash",
    "secure",
    "secure_locks",
    "subtree_check",
    "sync",
    "wdelay",
];

/// Whether libzfs takes `value` for `sharenfs`, or for `sharesmb` when `smb` is set (`zfs_valid_proplist`,
/// `lib/libzfs/libzfs_dataset.c`, and `sa_validate_shareopts`, `lib/libshare/libshare.c`).
pub(super) fn share_value_valid(value: &str, smb: bool) -> bool {
    if value == "on" || value == "off" {
        return true;
    }
    if smb || value.is_empty() || value.contains(['\x07', '\x08', '\x0c', '\n', '\r']) {
        return false;
    }
    value.split(',').filter(|option| !option.is_empty()).all(|option| {
        let (key, hosts) = match option.split_once('=') {
            Some((key, hosts)) => (key, Some(hosts)),
            None => (option, None),
        };
        match key {
            "sec" | "anon" | "root_mapping" | "nosub" => true,
            "ro" | "rw" => hosts.is_none_or(hosts_valid),
            key => NFS_OPTIONS.binary_search(&key).is_ok(),
        }
    })
}

/// Whether libshare can split a `ro=` or `rw=` list of hosts at its colons, where an IPv6 address is given in
/// brackets, with a `/` and a prefix length after them or not.
fn hosts_valid(hosts: &str) -> bool {
    let mut rest = Some(hosts);
    while let Some(host) = rest {
        rest = match host.strip_prefix('[') {
            Some(literal) => {
                let Some(close) = literal.find(']') else {
                    return false;
                };
                let after = &literal[close + 1..];
                match after.as_bytes().first() {
                    None => None,
                    Some(b'/') => after[1..].find(':').map(|at| &after[at + 2..]),
                    Some(b':') => Some(&after[1..]),
                    Some(_) => return false,
                }
            }
            None => host.find(':').map(|at| &host[at + 1..]),
        };
    }
    true
}

#[cfg(test)]
mod tests;
