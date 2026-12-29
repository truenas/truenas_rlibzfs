// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;

const KIB: u64 = 1 << 10;
const SIZE: u64 = (64 << 20) + 100 * KIB;
const STARTS: [u64; 4] = [0, 256 * KIB, (64 << 20) - 512 * KIB, (64 << 20) - 256 * KIB];
const FILL: u8 = 0xa5;

fn device(size: u64) -> File {
    let dir = truenas_ros::tempdir().unwrap();
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(dir.path().join("device"))
        .unwrap();
    file.set_len(size).unwrap();
    file
}

fn label(numbers: &[(&str, u64)]) -> NvList {
    let mut label = NvList::new();
    for (name, value) in numbers {
        label.push(name, *value).unwrap();
    }
    label
}

fn member(guid: u64) -> NvList {
    label(&[("guid", guid), ("state", 0), ("txg", 4)])
}

fn write(file: &File, start: u64, label: &NvList) {
    file.write_all_at(&label.pack_xdr().unwrap(), start + 16 * KIB).unwrap();
}

fn bytes(file: &File, start: u64, len: u64) -> Vec<u8> {
    let mut bytes = vec![0; len as usize];
    file.read_exact_at(&mut bytes, start).unwrap();
    bytes
}

#[test]
fn a_label_is_read_from_each_of_the_four_places_where_zfs_writes_one() {
    for start in STARTS {
        let file = device(SIZE);
        write(&file, start, &member(7));
        let label = read_vdev_label(&file).unwrap().unwrap();
        assert_eq!((label.guid, label.copies), (7, 1), "{start}");
    }
}

#[test]
fn a_label_of_another_device_is_not_counted_as_a_copy_of_the_first() {
    let file = device(SIZE);
    for (start, guid) in STARTS.into_iter().zip([7, 8, 7, 9]) {
        write(&file, start, &member(guid));
    }
    let label = read_vdev_label(&file).unwrap().unwrap();
    assert_eq!((label.guid, label.copies), (7, 2));
}

#[test]
fn a_label_that_zpool_read_label_passes_over_is_no_label() {
    let passed_over = [
        label(&[("guid", 0), ("state", 0), ("txg", 4)]),
        label(&[("state", 0), ("txg", 4)]),
        label(&[("guid", 7), ("txg", 4)]),
        label(&[("guid", 7), ("state", 5), ("txg", 4)]),
        label(&[("guid", 7), ("state", 0), ("txg", 0)]),
        label(&[("guid", 7), ("state", 0)]),
    ];
    for list in &passed_over {
        let file = device(SIZE);
        write(&file, STARTS[0], list);
        assert_eq!(read_vdev_label(&file).unwrap(), None, "{list:?}");
        write(&file, STARTS[2], &member(9));
        assert_eq!(read_vdev_label(&file).unwrap().unwrap().guid, 9, "{list:?}");
    }
    for state in [3, 4] {
        let file = device(SIZE);
        write(&file, STARTS[0], &label(&[("guid", 7), ("state", state)]));
        assert_eq!(read_vdev_label(&file).unwrap().unwrap().guid, 7);
    }
}

#[test]
fn a_device_too_small_for_four_labels_has_none() {
    for size in [0, 256 * KIB, 1024 * KIB - 1] {
        let file = device(size);
        if size > 0 {
            write(&file, 0, &member(7));
        }
        assert_eq!(read_vdev_label(&file).unwrap(), None, "{size}");
        assert_eq!(clear_vdev_label(&file).unwrap(), 0, "{size}");
    }
    let file = device(1024 * KIB);
    write(&file, 768 * KIB, &member(7));
    assert_eq!(read_vdev_label(&file).unwrap().unwrap().guid, 7);
}

#[test]
fn a_label_that_cannot_be_read_is_an_error_only_when_none_is_found() {
    let file = device(SIZE);
    write(&file, STARTS[1], &member(7));
    let longer = SIZE * 2;
    assert_eq!(first_label(&file, longer).unwrap().unwrap().1, 1);
    file.write_all_at(&[0; 64], STARTS[1] + 16 * KIB).unwrap();
    let error = first_label(&file, longer).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
}

#[test]
fn a_label_gives_its_fields_and_leaves_out_one_of_the_wrong_type() {
    let mut child = label(&[("id", 0), ("guid", 7), ("whole_disk", 0)]);
    child.push_string("type", "file").unwrap();
    child.push_string("path", "/dev/one").unwrap();
    let mut top = label(&[("id", 1), ("guid", 6)]);
    top.push_string("type", "mirror").unwrap();
    top.push("children", NvValue::NvlistArray(vec![child])).unwrap();
    let mut list = label(&[
        ("guid", 7),
        ("state", 1),
        ("version", 5000),
        ("pool_guid", 5),
        ("txg", 4),
        ("hostid", 3),
        ("top_guid", 6),
        ("vdev_children", 2),
    ]);
    for (name, value) in [
        ("name", "tank"),
        ("hostname", "nas"),
        ("comment", "a pool"),
        ("compatibility", "legacy"),
    ] {
        list.push_string(name, value).unwrap();
    }
    list.push("vdev_tree", NvValue::Nvlist(top)).unwrap();
    let read = VdevLabel::new(&list, 4).unwrap();
    assert_eq!(read.state, PoolState::Exported);
    assert_eq!(
        (
            read.version,
            read.pool_guid,
            read.txg,
            read.hostid,
            read.top_guid,
            read.vdev_children
        ),
        (Some(5000), Some(5), Some(4), Some(3), Some(6), Some(2))
    );
    assert_eq!(read.pool.as_deref(), Some("tank"));
    assert_eq!(read.hostname.as_deref(), Some("nas"));
    assert_eq!(read.comment.as_deref(), Some("a pool"));
    assert_eq!(read.compatibility.as_deref(), Some("legacy"));
    let tree = read.vdev_tree.unwrap();
    assert_eq!((tree.guid, tree.children.len()), (6, 1));
    assert_eq!(tree.children[0].path.as_deref(), Some("/dev/one".as_ref()));

    let mut list = label(&[("guid", 7), ("state", 4), ("ashift", 12), ("name", 1)]);
    for name in ["path", "devid", "phys_path"] {
        list.push_string(name, name).unwrap();
    }
    list.push("vdev_tree", NvValue::Nvlist(NvList::new())).unwrap();
    let read = VdevLabel::new(&list, 4).unwrap();
    assert_eq!((read.state, read.ashift), (PoolState::L2cache, Some(12)));
    assert_eq!((read.pool, read.vdev_tree), (None, None));
    assert_eq!(read.path.as_deref(), Some("path".as_ref()));
    assert_eq!(read.devid.as_deref(), Some("devid".as_ref()));
    assert_eq!(read.phys_path.as_deref(), Some("phys_path".as_ref()));
}

#[test]
fn a_clear_writes_only_over_the_labels_that_zfs_wrote() {
    let file = device(SIZE);
    for start in STARTS {
        file.write_all_at(&[FILL; 256 << 10], start).unwrap();
    }
    write(&file, STARTS[0], &member(7));
    write(&file, STARTS[3], &label(&[("guid", 7), ("state", 0), ("txg", 0)]));
    file.write_all_at(&[FILL; 8192], 4 << 20).unwrap();
    assert_eq!(clear_vdev_label(&file).unwrap(), 2);
    for (start, cleared) in STARTS.into_iter().zip([true, false, false, true]) {
        let left = bytes(&file, start, 256 * KIB);
        let (pad, rest) = left.split_at(16 << 10);
        assert!(pad.iter().all(|&b| b == FILL), "{start}");
        let want = if cleared { 0 } else { FILL };
        assert!(rest.iter().all(|&b| b == want), "{start}");
    }
    assert_eq!(bytes(&file, 4 << 20, 8192), [FILL; 8192]);
    assert_eq!(clear_vdev_label(&file).unwrap(), 0);
}

#[test]
fn a_cleared_cache_device_loses_its_header_but_not_what_was_written_over_it() {
    let written: [(&[u8], bool); 3] = [(b"ZFSCACHE", true), (b"EHCACSFZ", true), (b"ZFSCACHF", false)];
    for (magic, cleared) in written {
        for state in [0, 4] {
            let file = device(SIZE);
            write(&file, STARTS[0], &label(&[("guid", 7), ("state", state), ("txg", 4)]));
            file.write_all_at(&[FILL; 8192], 4 << 20).unwrap();
            file.write_all_at(magic, 4 << 20).unwrap();
            assert_eq!(clear_vdev_label(&file).unwrap(), 1);
            let header = bytes(&file, 4 << 20, 8192);
            if cleared && state == 4 {
                assert!(header[..4096].iter().all(|&b| b == 0), "{magic:?}");
            } else {
                assert_eq!(&header[..8], magic, "{magic:?} {state}");
            }
            assert!(header[4096..].iter().all(|&b| b == FILL));
        }
    }
}

#[test]
fn a_label_that_cannot_be_cleared_is_an_error_once_the_others_and_the_cache_header_were_cleared() {
    let file = device(SIZE);
    for start in &STARTS[..2] {
        write(&file, *start, &label(&[("guid", 7), ("state", 4)]));
    }
    file.write_all_at(&CACHE_HEADER_MAGIC.to_ne_bytes(), 4 << 20).unwrap();
    let error = clear_labels(&file, SIZE * 2).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    assert_eq!(read_vdev_label(&file).unwrap(), None);
    assert_eq!(bytes(&file, 4 << 20, 8), [0; 8]);
}

#[test]
fn memory_for_labels_is_aligned_for_o_direct() {
    for len in [4096, 112 << 10, 240 << 10] {
        let mut room = Room::new(len);
        assert_eq!(room.as_bytes().as_ptr().addr() % 4096, 0);
        assert_eq!((room.as_bytes().len(), room.bytes().len()), (len, len));
    }
}
