// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::unix::fs::symlink;

use super::*;

const SHORT: VdevNameArgs = VdevNameArgs {
    follow_links: false,
    full_path: false,
};
const FULL: VdevNameArgs = VdevNameArgs {
    follow_links: false,
    full_path: true,
};

fn vdev(vdev_type: &str) -> Vdev {
    Vdev {
        vdev_type: vdev_type.to_owned(),
        ..Vdev::default()
    }
}

fn leaf(vdev_type: &str, path: impl Into<PathBuf>) -> Vdev {
    Vdev {
        path: Some(path.into()),
        ..vdev(vdev_type)
    }
}

#[test]
fn a_vdev_is_named_as_zpool_status_names_it_on_truenas_keeping_a_whole_disk_s_partition() {
    let raidz = Vdev {
        nparity: Some(2),
        id: 1,
        ..vdev("raidz")
    };
    assert_eq!(raidz.name(&SHORT), "raidz2-1");
    let draid = Vdev {
        nparity: Some(1),
        draid_ndata: Some(4),
        draid_nspares: Some(1),
        children: vec![vdev("disk"); 6],
        ..vdev("draid")
    };
    assert_eq!(draid.name(&SHORT), "draid1:4d:6c:1s-0");
    assert_eq!(
        Vdev {
            id: 3,
            ..vdev("mirror")
        }
        .name(&SHORT),
        "mirror-3"
    );
    assert_eq!(vdev("root").name(&SHORT), "root-0");
    let disk = Vdev {
        whole_disk: true,
        ..leaf("disk", "/dev/disk/by-id/ata-X-part1")
    };
    assert_eq!(disk.name(&SHORT), "ata-X-part1");
    assert_eq!(disk.name(&FULL), "/dev/disk/by-id/ata-X-part1");
    assert_eq!(leaf("disk", "/dev/disk/by-idx/a").name(&SHORT), "disk/by-idx/a");
    assert_eq!(leaf("disk", "/srv/sda1").name(&SHORT), "/srv/sda1");
    assert_eq!(leaf("file", "/dev/sda1").name(&SHORT), "/dev/sda1");
    let missing = Vdev {
        not_present: true,
        guid: 42,
        ..leaf("disk", "/dev/sda1")
    };
    assert_eq!(missing.name(&FULL), "42");
}

#[test]
fn a_path_s_links_are_resolved_as_realpath_resolves_them() {
    let tmp = truenas_ros::tempdir().unwrap();
    let base = tmp.path();
    std::fs::create_dir_all(base.join("real/dev")).unwrap();
    std::fs::create_dir(base.join("links")).unwrap();
    std::fs::write(base.join("real/dev/sda1"), b"").unwrap();
    symlink(base.join("real/dev/sda1"), base.join("links/abs")).unwrap();
    symlink("../real/dev/sda1", base.join("links/rel")).unwrap();
    symlink("rel", base.join("links/chain")).unwrap();
    symlink("../real", base.join("links/dir")).unwrap();
    symlink("nowhere", base.join("links/dangling")).unwrap();
    symlink("loop", base.join("links/loop")).unwrap();
    for n in 0..41 {
        symlink(format!("hop{}", n + 1), base.join(format!("links/hop{n}"))).unwrap();
    }
    std::fs::write(base.join("links/hop41"), b"").unwrap();
    for path in [
        "links/abs",
        "links/chain",
        "links/dir/dev/../dev/./sda1",
        "links/dir/",
        "links/dangling",
        "links/loop",
        "links/hop1",
        "links/hop0",
        "real/dev/sda1/",
        "real/dev/sda1/..",
        "real/dev/sda1/x",
    ] {
        let path = base.join(path);
        assert_eq!(
            real_path(&path),
            std::fs::canonicalize(&path).ok(),
            "{}",
            path.display()
        );
    }
    assert!(real_path(&base.join("links/hop1")).is_some());
    assert_eq!(real_path(Path::new(".")), None);
    let named = |path: &str| {
        leaf("file", base.join(path)).name(&VdevNameArgs {
            follow_links: true,
            full_path: false,
        })
    };
    let real = base.join("real/dev/sda1");
    assert_eq!(named("links/chain"), real.to_str().unwrap());
    assert_eq!(named("links/dangling"), base.join("links/dangling").to_str().unwrap());
}
