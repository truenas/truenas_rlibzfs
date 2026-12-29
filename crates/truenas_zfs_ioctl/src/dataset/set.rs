// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::call::{NEW_DST_SIZE, pack, set_value};
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

/// What [`ZfsDevice::set_props`] sets.
#[derive(Clone, Copy, Debug)]
pub struct SetPropsArgs<'a> {
    /// The dataset or snapshot.
    pub name: &'a str,
    /// Each property by name with its new value: a `u64` for a number property and for the number of an index
    /// property's value, and a string for a string property and for a user property.
    pub props: &'a NvList,
    /// Whether the values are set as received, as a receive sets them (`zc_cookie`), rather than locally.
    pub received: bool,
}

/// What [`ZfsDevice::inherit_prop`] clears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InheritPropArgs<'a> {
    /// The dataset.
    pub name: &'a str,
    /// The property.
    pub prop: &'a str,
    /// Whether to go back to the received value, if there is one, as `zfs inherit -S` does, rather than to the
    /// parent's value or the default.
    pub received: bool,
}

impl ZfsDevice {
    /// Sets properties of a dataset or snapshot (`ZFS_IOC_SET_PROP`). The kernel sets each property on its own and
    /// goes on past those it cannot set (`zfs_set_prop_nvlist`, `module/zfs/zfs_ioctl.c`). It checks the type of
    /// each value, the number of an index value, permissions, the features and pool versions that values need, and
    /// the properties it handles itself, such as `quota`, `reservation` and `volsize`. It does not check that a
    /// property can be set at all, so it stores a read-only property such as `used` as given, nor that the property
    /// applies to the kind of dataset. Snapshots take only user properties.
    ///
    /// A user, group or project quota is named `<prefix><hex ID>-<SMB domain>`, such as `userquota@3e8-`, with a
    /// `uint64` array of its `zfs_userquota_prop_t`, ID and limit, 0 removing it (`zfs_prop_set_userquota`).
    /// Setting one on an encrypted filesystem whose key is not loaded can stop the kernel, so read `keystatus` first.
    ///
    /// # Errors
    ///
    /// [`Error::ItemsFailed`] with each property the kernel did not set, such as `EPERM` without the permission to
    /// set it, and the others set, or each with `ENOENT` when no dataset of the pool has the name. [`Error::Failed`]
    /// when the kernel failed before it tried any, such as `ENOENT` when no pool has the name.
    pub fn set_props(&self, args: &SetPropsArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::SetProp;
        let src = pack(ioc, args.props)?;
        let mut input = ZfsCmd::named(args.name)?;
        input.zc_cookie = u64::from(args.received);
        let mut dst = vec![0; NEW_DST_SIZE.max(src.len().saturating_mul(2))];
        match self.kernel.new_style_raw(ioc, &input, &src, &mut dst)? {
            (Ok(()), _) => Ok(()),
            (Err(errno), Some(list)) => Err(Error::items(ioc, errno, &list)),
            (Err(errno), None) => Err(Error::from_errno(ioc, errno)),
        }
    }

    /// Clears a property set on a dataset, so that it inherits its parent's value or takes its default, or with
    /// [`InheritPropArgs::received`] goes back to the value it received (`ZFS_IOC_INHERIT_PROP`). The kernel refuses
    /// a property that is not inherited unless `received` is set (`zfs_ioc_inherit_prop`, `module/zfs/zfs_ioctl.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EINVAL` for a property that is not inherited, or not one at all, and `EPERM` without
    /// the permission to set it.
    pub fn inherit_prop(&self, args: &InheritPropArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::InheritProp;
        let mut input = ZfsCmd::named(args.name)?;
        set_value(&mut input, args.prop)?;
        input.zc_cookie = u64::from(args.received);
        self.legacy(ioc, &input, &[]).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::error::Errno;
    use crate::testing::{fake, name, put_nvlist, value};

    fn props() -> NvList {
        let mut list = NvList::new();
        list.push("quota", 1u64 << 20).unwrap();
        list.push_string("org.example:owner", "alice").unwrap();
        list
    }

    #[test]
    fn set_props_reports_each_property_the_kernel_did_not_set_with_its_own_error() {
        let sent = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&sent);
        let dev = fake(move |ioc, cmd, src, dst| {
            *seen.lock().unwrap() = Some((ioc, name(cmd), NvList::unpack(src).unwrap()));
            let mut errors = NvList::new();
            errors.push("quota", Errno::ENOSPC.0).unwrap();
            errors.push("org.example:owner", Errno::EPERM.0).unwrap();
            put_nvlist(cmd, dst, &errors)?;
            Err(Errno::EPERM)
        });
        let err = dev
            .set_props(&SetPropsArgs {
                name: "tank/ds",
                props: &props(),
                received: false,
            })
            .unwrap_err();
        let Error::ItemsFailed {
            ioc: Ioc::SetProp,
            errno,
            failed,
            more: 0,
        } = &err
        else {
            panic!("{err:?}");
        };
        assert_eq!(*errno, Errno::EPERM);
        assert_eq!(
            failed,
            &[
                ("quota".to_owned(), Errno::ENOSPC),
                ("org.example:owner".to_owned(), Errno::EPERM)
            ]
        );
        assert_eq!(err.errno(), Some(Errno::EPERM));
        assert_eq!(
            *sent.lock().unwrap(),
            Some((Ioc::SetProp, "tank/ds".to_owned(), props()))
        );
    }

    #[test]
    fn properties_set_as_received_say_so_in_the_cookie_and_local_ones_do_not() {
        let cookies = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&cookies);
        let dev = fake(move |_, cmd, _, _| {
            seen.lock().unwrap().push(cmd.zc_cookie);
            Ok(())
        });
        for received in [true, false] {
            dev.set_props(&SetPropsArgs {
                name: "tank/ds@snap",
                props: &props(),
                received,
            })
            .unwrap();
        }
        assert_eq!(*cookies.lock().unwrap(), [1, 0]);
    }

    #[test]
    fn a_set_props_failure_without_an_error_list_is_the_ioctls_own() {
        for filled in [false, true] {
            let dev = fake(move |_, cmd, _, dst| {
                if filled {
                    put_nvlist(cmd, dst, &NvList::new())?;
                }
                Err(Errno::ENOENT)
            });
            let err = dev
                .set_props(&SetPropsArgs {
                    name: "tank/ds",
                    props: &props(),
                    received: false,
                })
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    Error::Failed {
                        ioc: Ioc::SetProp,
                        errno: Errno::ENOENT
                    }
                ),
                "{filled}: {err:?}"
            );
        }
    }

    #[test]
    fn inherit_prop_names_the_property_in_zc_value_and_flags_received_in_zc_cookie() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&sent);
        let dev = fake(move |ioc, cmd, src, _| {
            seen.lock()
                .unwrap()
                .push((ioc, name(cmd), value(cmd), cmd.zc_cookie, src.len()));
            Ok(())
        });
        for received in [false, true] {
            dev.inherit_prop(&InheritPropArgs {
                name: "tank/ds",
                prop: "compression",
                received,
            })
            .unwrap();
        }
        let call = |cookie| {
            (
                Ioc::InheritProp,
                "tank/ds".to_owned(),
                "compression".to_owned(),
                cookie,
                0,
            )
        };
        assert_eq!(*sent.lock().unwrap(), [call(0), call(1)]);
    }
}
