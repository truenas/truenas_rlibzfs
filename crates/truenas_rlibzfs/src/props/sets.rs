// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;
use std::ops::{BitOr, BitOrAssign};

use super::{PoolProp, ZfsProp};

macro_rules! prop_set {
    ($(#[$doc:meta])* $set:ident, $prop:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
        pub struct $set(u128);

        const _: () = assert!($prop::ALL.len() <= u128::BITS as usize);

        impl $set {
            /// No property.
            pub const EMPTY: Self = Self(0);

            /// Every property of the class.
            pub const ALL: Self = Self(u128::MAX >> (u128::BITS as usize - $prop::ALL.len()));

            /// The set of `props`.
            pub const fn of(props: &[$prop]) -> Self {
                let mut set = Self::EMPTY;
                let mut i = 0;
                while i < props.len() {
                    set = set.with(props[i]);
                    i += 1;
                }
                set
            }

            /// This set with `prop` in it.
            pub const fn with(self, prop: $prop) -> Self {
                Self(self.0 | 1 << prop as u32)
            }

            /// This set without `prop`.
            pub const fn without(self, prop: $prop) -> Self {
                Self(self.0 & !(1 << prop as u32))
            }

            /// The properties in either set.
            pub const fn union(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }

            /// The properties in both sets.
            pub const fn intersection(self, other: Self) -> Self {
                Self(self.0 & other.0)
            }

            /// The properties of this set that are not in `other`.
            pub const fn difference(self, other: Self) -> Self {
                Self(self.0 & !other.0)
            }

            /// Whether `prop` is in the set.
            pub const fn contains(self, prop: $prop) -> bool {
                self.0 & 1 << prop as u32 != 0
            }

            /// Whether the set is empty.
            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            /// The number of properties in the set.
            pub const fn len(self) -> usize {
                self.0.count_ones() as usize
            }

            /// The properties in the set, in the order of the class.
            pub fn iter(self) -> impl Iterator<Item = $prop> {
                let mut bits = self.0;
                std::iter::from_fn(move || {
                    let index = bits.trailing_zeros() as usize;
                    bits &= bits.checked_sub(1)?;
                    Some($prop::ALL[index])
                })
            }

            pub(crate) const fn from_bits(bits: u128) -> Self {
                Self(bits)
            }
        }

        impl fmt::Debug for $set {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_set().entries(self.iter()).finish()
            }
        }

        impl From<$prop> for $set {
            fn from(prop: $prop) -> Self {
                Self::EMPTY.with(prop)
            }
        }

        impl FromIterator<$prop> for $set {
            fn from_iter<I: IntoIterator<Item = $prop>>(iter: I) -> Self {
                iter.into_iter().fold(Self::EMPTY, Self::with)
            }
        }

        impl BitOr for $set {
            type Output = Self;

            fn bitor(self, other: Self) -> Self {
                self.union(other)
            }
        }

        impl BitOr<$prop> for $set {
            type Output = Self;

            fn bitor(self, prop: $prop) -> Self {
                self.with(prop)
            }
        }

        impl BitOrAssign for $set {
            fn bitor_assign(&mut self, other: Self) {
                *self = self.union(other);
            }
        }
    };
}

prop_set!(
    /// A set of resource properties, which a read takes as the properties it wants.
    ///
    /// A read costs more the more of the kernel's work its set needs, so a caller asks for the narrowest set that
    /// holds what it uses. `type`, `guid`, `createtxg` and `origin` come with the fixed statistics, which every read
    /// returns. Any other property needs the kernel's whole property list, which it builds for each resource; the
    /// properties that a filesystem fixed when it was created (`version`, `utf8only`, `normalization`,
    /// `casesensitivity` and the `default*quota` properties) need one more ioctl; `mounted` needs the mount table,
    /// and so do the properties a mount can override (`atime`, `relatime`, `devices`, `exec`, `readonly`, `setuid`
    /// and `xattr`) on top of the list; and `mountpoint` needs the pool's alternate root. The mount table costs a
    /// mounted resource one `listmount` and one `statmount` once the [`Zfs`](crate::Zfs) handle has read it. A
    /// resource that is not mounted costs a `statmount` for each mounted filesystem of its pool, or for a snapshot each
    /// mounted snapshot of its pool, once for each call or walk.
    /// [`ZfsPropSet::ALL`] pays for all of them on every resource, so it suits a tool that prints everything rather
    /// than a program that reads a few values.
    ///
    /// The named sets are those of `truenas_pylibzfs`'s `property_sets` module.
    ZfsPropSet,
    ZfsProp
);

prop_set!(
    /// A set of pool properties, which a read takes as the properties it wants. Any of them costs the one ioctl that
    /// returns every pool property, so the set only chooses what the answer holds.
    ///
    /// The named sets are those of `truenas_pylibzfs`'s `property_sets` module.
    PoolPropSet,
    PoolProp
);

impl ZfsPropSet {
    /// The properties of a filesystem (`ZFS_FILESYSTEM_PROPERTIES`).
    pub const FILESYSTEM: Self = Self::from_bits(ZfsProp::select(FS, false, false));
    /// The read-only properties of a filesystem (`ZFS_FILESYSTEM_READONLY_PROPERTIES`).
    pub const FILESYSTEM_READONLY: Self = Self::from_bits(ZfsProp::select(FS, false, true));
    /// The properties of a filesystem that its snapshots have too (`ZFS_FILESYSTEM_SNAPSHOT_PROPERTIES`).
    pub const FILESYSTEM_SNAPSHOT: Self = Self::from_bits(ZfsProp::select(FS, true, false));
    /// The read-only properties of a filesystem that its snapshots have too
    /// (`ZFS_FILESYSTEM_SNAPSHOT_READONLY_PROPERTIES`).
    pub const FILESYSTEM_SNAPSHOT_READONLY: Self = Self::from_bits(ZfsProp::select(FS, true, true));
    /// The properties of a volume (`ZFS_VOLUME_PROPERTIES`).
    pub const VOLUME: Self = Self::from_bits(ZfsProp::select(VOL, false, false));
    /// The read-only properties of a volume (`ZFS_VOLUME_READONLY_PROPERTIES`).
    pub const VOLUME_READONLY: Self = Self::from_bits(ZfsProp::select(VOL, false, true));
    /// The properties of a volume that its snapshots have too (`ZFS_VOLUME_SNAPSHOT_PROPERTIES`).
    pub const VOLUME_SNAPSHOT: Self = Self::from_bits(ZfsProp::select(VOL, true, false));
    /// The read-only properties of a volume that its snapshots have too (`ZFS_VOLUME_SNAPSHOT_READONLY_PROPERTIES`).
    pub const VOLUME_SNAPSHOT_READONLY: Self = Self::from_bits(ZfsProp::select(VOL, true, true));
    /// The space a resource uses and has (`ZFS_SPACE_PROPERTIES`).
    pub const SPACE: Self = Self::of(&[
        ZfsProp::Available,
        ZfsProp::Usedsnap,
        ZfsProp::Written,
        ZfsProp::Usedds,
        ZfsProp::Usedrefreserv,
        ZfsProp::Usedchild,
        ZfsProp::Used,
    ]);
    pub(crate) const STATS: Self = Self::of(&[ZfsProp::Type, ZfsProp::Guid, ZfsProp::Createtxg, ZfsProp::Origin]);
    pub(crate) const ZPL: Self = Self::of(&[
        ZfsProp::Version,
        ZfsProp::Utf8only,
        ZfsProp::Normalize,
        ZfsProp::Case,
        ZfsProp::Defaultuserquota,
        ZfsProp::Defaultgroupquota,
        ZfsProp::Defaultprojectquota,
        ZfsProp::Defaultuserobjquota,
        ZfsProp::Defaultgroupobjquota,
        ZfsProp::Defaultprojectobjquota,
    ]);
}

const FS: super::ZfsTypes = super::ZfsTypes::FILESYSTEM;
const VOL: super::ZfsTypes = super::ZfsTypes::VOLUME;

impl PoolPropSet {
    /// The properties that are neither read-only nor set only at creation (`ZPOOL_PROPERTIES`). Some of them, such
    /// as `altroot`, can be set only at import.
    pub const PROPERTIES: Self = Self::from_bits(PoolProp::select(false));
    /// The read-only properties (`ZPOOL_READONLY_PROPERTIES`).
    pub const READONLY: Self = Self::from_bits(PoolProp::select(true));
    /// The space of each allocation class (`ZPOOL_CLASS_SPACE`).
    pub const CLASS_SPACE: Self = Self::from_bits(PoolProp::class_space());
    /// The space and capacity figures, those of each allocation class included (`ZPOOL_SPACE`).
    pub const SPACE: Self = Self::CLASS_SPACE.union(Self::of(&[
        PoolProp::Size,
        PoolProp::Free,
        PoolProp::Allocated,
        PoolProp::Freeing,
        PoolProp::Leaked,
        PoolProp::Fragmentation,
        PoolProp::Capacity,
        PoolProp::Expandsz,
        PoolProp::Checkpoint,
        PoolProp::Available,
        PoolProp::Usable,
        PoolProp::Used,
        PoolProp::Bcloneused,
        PoolProp::Bclonesaved,
        PoolProp::Bcloneratio,
        PoolProp::Dedupratio,
        PoolProp::Dedupused,
        PoolProp::Dedupsaved,
        PoolProp::DedupTableSize,
    ]));
}

#[cfg(test)]
mod tests;
