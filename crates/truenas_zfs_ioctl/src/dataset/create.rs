// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};

use crate::dataset::key::WrappingKey;
use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::call::push_name;
use crate::kernel::ioc::Ioc;

use super::{DMU_OST_ZFS, DMU_OST_ZVOL};

/// The kind of dataset [`ZfsDevice::create`] creates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CreateKind {
    /// A filesystem.
    #[default]
    Filesystem,
    /// A volume, whose `volsize` the properties must hold.
    Volume,
}

/// What [`ZfsDevice::create`] creates.
#[derive(Clone, Copy, Debug, Default)]
pub struct CreateArgs<'a> {
    /// The new dataset's full name.
    pub name: &'a str,
    /// Whether it is a filesystem or a volume.
    pub kind: CreateKind,
    /// Its properties by name, with values as for [`SetPropsArgs::props`](crate::SetPropsArgs::props).
    pub props: Option<&'a NvList>,
    /// The wrapping key of a new encryption root, whose `encryption`, `keyformat` and `keylocation` go in `props`. The
    /// list that carries it is packed straight into `memfd_secret` memory, as for [`ZfsDevice::load_key`].
    pub key: Option<&'a WrappingKey>,
}

/// What [`ZfsDevice::clone_snapshot`] creates.
#[derive(Clone, Copy, Debug, Default)]
pub struct CloneArgs<'a> {
    /// The new clone's full name.
    pub name: &'a str,
    /// The snapshot it is cloned from.
    pub origin: &'a str,
    /// Its properties by name, as for [`CreateArgs::props`].
    pub props: Option<&'a NvList>,
}

impl ZfsDevice {
    /// Creates a filesystem or volume (`ZFS_IOC_CREATE`). The kernel creates it and then sets `props` on it, and
    /// destroys it again when it cannot set them all (`zfs_ioc_create`, `module/zfs/zfs_ioctl.c`). It checks a
    /// volume's `volsize` and `volblocksize`, works out the properties a filesystem fixes at creation from `props`
    /// and the parent, and checks the encryption properties against the key. It creates no missing parent and
    /// mounts nothing.
    ///
    /// # Errors
    ///
    /// [`Error::ItemsFailed`] with each property the kernel could not set, with no dataset left. [`Error::Failed`]
    /// with `ENOENT` when the parent is missing, `EEXIST` when the name is taken, `EINVAL` for a volume without
    /// `volsize` or a name with `@` or `%`, and `EPERM` without the permission. [`Error::SecretMemory`] when a key is
    /// given and no `memfd_secret` memory can be had.
    pub fn create(&self, args: &CreateArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::Create;
        let mut list = NvList::new();
        let kind = match args.kind {
            CreateKind::Filesystem => DMU_OST_ZFS as i32,
            CreateKind::Volume => DMU_OST_ZVOL as i32,
        };
        list.push("type", kind).expect("a short name");
        if let Some(props) = args.props {
            list.push("props", NvValue::Nvlist(props.clone()))
                .expect("a short name");
        }
        self.new_style_keyed(ioc, args.name, list, args.key).map(drop)
    }

    /// Clones a snapshot into a new filesystem or volume (`ZFS_IOC_CLONE`) and sets `props` on it, destroying it
    /// again when it cannot set them all (`zfs_ioc_clone`, `module/zfs/zfs_ioctl.c`). The clone shares the
    /// origin's encryption root and key. It creates no missing parent and mounts nothing.
    ///
    /// # Errors
    ///
    /// [`Error::ItemsFailed`] as for [`ZfsDevice::create`]. [`Error::Failed`] with `ENOENT` when the origin or the
    /// parent is missing, `EEXIST` when the name is taken, `EXDEV` for an origin in another pool, `EINVAL` for an
    /// origin that is not a snapshot or a name with `@` or `%`, and `EPERM` without the permission.
    pub fn clone_snapshot(&self, args: &CloneArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::Clone;
        let mut list = NvList::new();
        push_name(&mut list, "origin", args.origin)?;
        if let Some(props) = args.props {
            list.push("props", NvValue::Nvlist(props.clone()))
                .expect("a short name");
        }
        self.kernel.new_style(ioc, args.name, &list).map(drop)
    }
}

#[cfg(test)]
mod tests;
