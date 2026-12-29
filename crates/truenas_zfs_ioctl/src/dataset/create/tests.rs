// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_nvpair::{NvList, NvValue};

use super::*;
use crate::error::Errno;
use crate::kernel::cmd::ZfsCmd;
use crate::testing::{fake, in_secret_memory, name, put_nvlist, secret_memory};

type Sent = Arc<Mutex<Vec<(Ioc, String, NvList, bool)>>>;

fn kernel(answer: fn(&mut ZfsCmd, &mut [u8]) -> Result<(), Errno>) -> (ZfsDevice, Sent) {
    let sent = Sent::default();
    let seen = Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, src, dst| {
        let secret = in_secret_memory(src.as_ptr() as usize);
        seen.lock()
            .unwrap()
            .push((ioc, name(cmd), NvList::unpack(src).unwrap(), secret));
        answer(cmd, dst)
    });
    (dev, sent)
}

fn props() -> NvList {
    let mut props = NvList::new();
    props.push("volsize", 1u64 << 20).unwrap();
    props
}

#[test]
fn a_create_sends_its_kind_as_an_objset_type_with_its_props_and_no_key() {
    let (dev, sent) = kernel(|cmd, dst| put_nvlist(cmd, dst, &NvList::new()));
    for (kind, objset_type) in [(CreateKind::Filesystem, 2), (CreateKind::Volume, 3)] {
        dev.create(&CreateArgs {
            name: "tank/new",
            kind,
            props: Some(&props()),
            key: None,
        })
        .unwrap();
        let (ioc, name, list, _) = sent.lock().unwrap().pop().unwrap();
        assert_eq!((ioc, name.as_str()), (Ioc::Create, "tank/new"));
        let names: Vec<&str> = list.iter().filter_map(|pair| pair.name_str()).collect();
        assert_eq!(names, ["type", "props"]);
        assert_eq!(list.lookup::<i32>("type").unwrap(), objset_type);
        assert_eq!(list.get("props"), Some(&NvValue::Nvlist(props())));
    }
}

#[test]
fn a_create_that_could_not_set_its_props_names_each_one() {
    let (dev, _) = kernel(|cmd, dst| {
        let mut errors = NvList::new();
        errors.push("volsize", Errno::EINVAL.0).unwrap();
        put_nvlist(cmd, dst, &errors)?;
        Err(Errno::EINVAL)
    });
    let args = CreateArgs {
        name: "tank/new",
        kind: CreateKind::Volume,
        props: Some(&props()),
        key: None,
    };
    let err = dev.create(&args).unwrap_err();
    let Error::ItemsFailed {
        ioc: Ioc::Create,
        errno: Errno::EINVAL,
        failed,
        more: 0,
    } = &err
    else {
        panic!("{err:?}");
    };
    assert_eq!(failed, &[("volsize".to_owned(), Errno::EINVAL)]);
}

#[test]
fn a_new_encryption_roots_key_goes_last_under_hidden_args_and_only_from_secret_memory() {
    if !secret_memory() {
        return;
    }
    let (dev, sent) = kernel(|cmd, dst| put_nvlist(cmd, dst, &NvList::new()));
    let mut key = WrappingKey::zeroed().unwrap();
    key.as_mut_bytes().fill(0xa5);
    dev.create(&CreateArgs {
        name: "tank/enc",
        key: Some(&key),
        ..CreateArgs::default()
    })
    .unwrap();
    let (_, _, list, secret) = sent.lock().unwrap().pop().unwrap();
    let names: Vec<&str> = list.iter().filter_map(|pair| pair.name_str()).collect();
    assert_eq!(names, ["type", "hidden_args"]);
    let hidden: &NvList = list.lookup("hidden_args").unwrap();
    assert_eq!(hidden.get("wkeydata"), Some(&NvValue::Uint8Array(vec![0xa5; 32])));
    assert!(secret);
}

#[test]
fn a_clone_sends_its_origin_and_props_under_the_clones_name() {
    let (dev, sent) = kernel(|cmd, dst| put_nvlist(cmd, dst, &NvList::new()));
    dev.clone_snapshot(&CloneArgs {
        name: "tank/clone",
        origin: "tank/fs@snap",
        props: Some(&props()),
    })
    .unwrap();
    let (ioc, name, list, _) = sent.lock().unwrap().pop().unwrap();
    assert_eq!((ioc, name.as_str()), (Ioc::Clone, "tank/clone"));
    assert_eq!(list.lookup::<&str>("origin").unwrap(), "tank/fs@snap");
    assert_eq!(list.get("props"), Some(&NvValue::Nvlist(props())));
}
