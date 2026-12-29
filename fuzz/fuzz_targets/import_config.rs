// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Puts together the pools of labels that agree and clash in the fields a search reads, or of any lists, and checks
//! that each top-level vdev is at the place of its id as the newest label with that id describes it.

#![no_main]

use std::collections::BTreeMap;

use libfuzzer_sys::fuzz_target;
use truenas_nvpair::{EncodeError, NvList, NvValue};
use truenas_rlibzfs::fuzz::search::pools_of;

const MOST: u64 = 4096;
const NEEDED: [&str; 8] = [
    "version",
    "name",
    "pool_guid",
    "state",
    "txg",
    "guid",
    "top_guid",
    "vdev_tree",
];

fn near_the_most(byte: u8, few: u64) -> u64 {
    match byte.checked_sub(250) {
        Some(past) => MOST - 2 + u64::from(past),
        None => u64::from(byte) % few,
    }
}

fn label(bytes: &[u8; 8]) -> NvList {
    let [pool, txg, id, top, children, hole, broken, state] = *bytes;
    let mut tree = NvList::new();
    tree.push_string("type", "file").unwrap();
    tree.push("id", near_the_most(id, 8)).unwrap();
    tree.push("guid", u64::from(top) + 1).unwrap();
    let mut label = NvList::new();
    label.push_string("name", "tank").unwrap();
    for (name, value) in [
        ("version", 5000),
        ("pool_guid", u64::from(pool & 3)),
        ("state", u64::from(state & 7)),
        ("txg", u64::from(txg & 15)),
        ("guid", u64::from(top) + 1),
        ("top_guid", u64::from(top) + 1),
    ] {
        label.push(name, value).unwrap();
    }
    if children != 0 {
        label.push("vdev_children", near_the_most(children, 10)).unwrap();
    }
    if hole & 8 != 0 {
        label.push("hole_array", vec![u64::from(hole & 7)]).unwrap();
    }
    label.push("vdev_tree", tree).unwrap();
    if broken >= 200 {
        let name = NEEDED[usize::from(broken) % NEEDED.len()];
        label.remove(name);
        if broken & 8 != 0 {
            label.push(name, NvValue::Boolean).unwrap();
        }
    }
    label
}

fn labels_of(data: &[u8]) -> Option<Vec<NvList>> {
    let (&form, mut rest) = data.split_first()?;
    if form & 1 == 0 {
        return Some(rest.as_chunks::<8>().0.iter().map(label).collect());
    }
    let mut labels = Vec::new();
    while let Ok((label, used)) = NvList::unpack_prefix(rest) {
        labels.push(label);
        rest = &rest[used..];
    }
    Some(labels)
}

fn number(list: &NvList, name: &str) -> Option<u64> {
    list.lookup(name).ok()
}

#[derive(Default)]
struct Expected {
    newest: u64,
    children: Option<u64>,
    tops: BTreeMap<u64, (u64, Option<u64>)>,
}

fn expected(labels: &[NvList]) -> BTreeMap<u64, Expected> {
    let mut pools: BTreeMap<u64, Expected> = BTreeMap::new();
    for label in labels {
        let spare =
            matches!(number(label, "state"), Some(3 | 4)) && number(label, "guid").is_some_and(|guid| guid != 0);
        let Some(NvValue::Nvlist(top)) = label.get("vdev_tree") else {
            continue;
        };
        let whole = label.lookup::<&str>("name").is_ok()
            && ["version", "state", "guid", "top_guid"]
                .iter()
                .all(|name| number(label, name).is_some());
        let children = number(label, "vdev_children");
        let (Some(pool), Some(txg), Some(id)) = (number(label, "pool_guid"), number(label, "txg"), number(top, "id"))
        else {
            continue;
        };
        if spare || !whole || txg == 0 || id >= MOST || children.is_some_and(|children| children > MOST) {
            continue;
        }
        let pool = pools.entry(pool).or_default();
        if txg > pool.newest {
            pool.newest = txg;
            pool.children = children;
        }
        let newest = pool.tops.get(&id).map_or(0, |(txg, _)| *txg);
        if txg > newest {
            pool.tops.insert(id, (txg, number(top, "guid")));
        }
    }
    pools
}

fuzz_target!(|data: &[u8]| {
    let Some(labels) = labels_of(data) else {
        return;
    };
    let expected = expected(&labels);
    let pools = pools_of(labels);
    assert_eq!(pools.len(), expected.len());
    for (config, (guid, expected)) in pools.iter().zip(&expected) {
        assert_eq!(number(config, "pool_guid"), Some(*guid));
        let Some(NvValue::Nvlist(root)) = config.get("vdev_tree") else {
            panic!("a pool without a vdev tree");
        };
        assert_eq!(number(root, "guid"), Some(*guid));
        let Some(NvValue::NvlistArray(tops)) = root.get("children") else {
            panic!("a root vdev without children");
        };
        let last = expected.tops.last_key_value().map_or(0, |(id, _)| id + 1);
        assert_eq!(tops.len() as u64, expected.children.unwrap_or(last));
        assert!(tops.len() as u64 <= MOST);
        for (id, top) in (0..).zip(tops) {
            assert_eq!(number(top, "id"), Some(id));
            let guid = expected.tops.get(&id).map_or(Some(0), |(_, guid)| *guid);
            assert_eq!(number(top, "guid"), guid, "vdev {id}");
        }
        assert!(matches!(config.pack_native(), Ok(_) | Err(EncodeError::TooDeep)));
    }
});
