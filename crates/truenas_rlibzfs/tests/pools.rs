// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use common::json::Json;
use common::{Live, fixture_pools, live, pool_names, pylibzfs, run, source};
use truenas_rlibzfs::{
    FeatureState, Pool, PoolArgs, PoolConfig, PoolMask, PoolProp, PoolPropSet, PoolStatus, RootFilesystemsArgs,
    ScanStats, Value, Vdev, VdevAux, VdevState,
};

fn args(name: &str, props: PoolPropSet, want: PoolMask) -> PoolArgs<'_> {
    PoolArgs { name, props, want }
}

fn everything(live: &Live, name: &str) -> Pool {
    live.zfs.pool(&args(name, PoolPropSet::ALL, PoolMask::all())).unwrap()
}

fn cli_props(args: &[&str]) -> BTreeMap<String, (String, String)> {
    run("zpool", args)
        .lines()
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(fields.len(), 4, "{line}");
            (fields[1].to_owned(), (fields[2].to_owned(), fields[3].to_owned()))
        })
        .collect()
}

fn literal(pool: &Pool, prop: PoolProp, value: &Value) -> String {
    let name = prop.name();
    match value {
        _ if prop == PoolProp::Health => pool.health().unwrap().to_string(),
        Value::Number(0) if prop == PoolProp::DedupTableQuota => "0".into(),
        Value::Number(u64::MAX) if prop == PoolProp::DedupTableQuota => "auto".into(),
        Value::Number(0) if name.ends_with("expandsize") || prop == PoolProp::Checkpoint => "-".into(),
        Value::Number(u64::MAX) if name.ends_with("fragmentation") => "-".into(),
        Value::Number(n) if matches!(prop, PoolProp::Dedupratio | PoolProp::Bcloneratio) => {
            format!("{}.{:02}", n / 100, n % 100)
        }
        Value::Number(n) if prop == PoolProp::Version && *n >= 5000 => "-".into(),
        Value::Number(n) => n.to_string(),
        Value::Index(_, Some(name)) => (*name).to_owned(),
        Value::String(s) => s.clone(),
        other => panic!("{name} has the value {other:?}"),
    }
}

fn ours(pool: &Pool) -> BTreeMap<String, (String, String)> {
    let props = pool.props().unwrap();
    let mut out: BTreeMap<String, (String, String)> = props
        .iter()
        .map(|(prop, p)| {
            (
                prop.name().to_owned(),
                (literal(pool, prop, &p.value), source(&p.source)),
            )
        })
        .collect();
    for (name, p) in props.user() {
        out.insert(name.clone(), (p.value.as_str().unwrap().to_owned(), source(&p.source)));
    }
    out
}

fn assert_props(pool: &str, cli: &BTreeMap<String, (String, String)>, ours: &BTreeMap<String, (String, String)>) {
    for (name, (value, source)) in cli {
        match ours.get(name) {
            Some(got) => assert_eq!(got, &(value.clone(), source.clone()), "{pool} {name}"),
            None => assert_eq!(
                (value.as_str(), source.as_str()),
                ("-", "default"),
                "{pool} {name} is missing"
            ),
        }
    }
    for name in ours.keys() {
        assert!(cli.contains_key(name), "{pool} {name} is not one zpool get shows");
    }
}

#[test]
fn the_pools_zpool_list_lists_are_named_once_each() {
    let Some(live) = live() else { return };
    let mut ours = live.zfs.pool_names().unwrap();
    ours.sort();
    let mut cli = pool_names();
    cli.sort();
    assert_eq!(ours, cli);
}

#[test]
fn every_pool_property_zpool_get_all_shows_matches_it() {
    let Some(live) = live() else { return };
    for name in fixture_pools(&live) {
        let pool = everything(&live, &name);
        let cli: BTreeMap<_, _> = cli_props(&["get", "-Hp", "all", &name])
            .into_iter()
            .filter(|(prop, _)| !prop.starts_with("feature@") && !prop.starts_with("unsupported@"))
            .collect();
        assert_props(&name, &cli, &ours(&pool));
    }
}

#[test]
fn a_pool_set_brings_only_its_members_and_user_properties_only_when_asked() {
    let Some(live) = live() else { return };
    let set = PoolPropSet::of(&[PoolProp::Size, PoolProp::Guid]);
    let pool = live.zfs.pool(&args(&live.pool, set, PoolMask::empty())).unwrap();
    let props = pool.props().unwrap();
    assert_eq!(
        props.iter().map(|(prop, _)| prop).collect::<Vec<_>>(),
        [PoolProp::Size, PoolProp::Guid]
    );
    assert!(props.user().is_empty() && pool.mask().is_empty());
    let user = live
        .zfs
        .pool(&args(&live.pool, PoolPropSet::EMPTY, PoolMask::USER_PROPS))
        .unwrap();
    assert_eq!(user.mask(), PoolMask::USER_PROPS);
    let props = user.props().unwrap();
    assert_eq!(props.iter().count(), 0);
    assert_eq!(props.user()["user:note"].value, Value::String("hello".to_owned()));
}

#[test]
fn the_status_mask_brings_the_configuration_but_no_properties_it_was_not_asked_for() {
    let Some(live) = live() else { return };
    let pool = live
        .zfs
        .pool(&args(&live.pool, PoolPropSet::EMPTY, PoolMask::STATUS))
        .unwrap();
    assert_eq!(pool.mask(), PoolMask::STATUS | PoolMask::CONFIG);
    assert!(pool.props().is_none() && pool.status().is_some());
    let config = live
        .zfs
        .pool(&args(&live.pool, PoolPropSet::EMPTY, PoolMask::CONFIG))
        .unwrap();
    assert_eq!(config.mask(), PoolMask::CONFIG);
    assert!(config.props().is_none() && config.status().is_none() && config.health().is_some());
}

#[test]
fn a_pool_that_does_not_exist_is_enoent() {
    let Some(live) = live() else { return };
    let missing = format!("{}-no-such-pool", live.pool);
    for (props, want) in [
        (PoolPropSet::EMPTY, PoolMask::CONFIG),
        (PoolPropSet::SPACE, PoolMask::empty()),
        (PoolPropSet::EMPTY, PoolMask::USER_PROPS),
        (PoolPropSet::EMPTY, PoolMask::empty()),
    ] {
        match live.zfs.pool(&args(&missing, props, want)) {
            Err(e) => assert_eq!(e.errno(), Some(truenas_rlibzfs::Errno::ENOENT), "{e:?}"),
            other => panic!("{other:?}"),
        }
    }
    assert!(!live.zfs.pool_exists(&missing).unwrap());
    assert!(live.zfs.pool_exists(&live.pool).unwrap());
    assert!(!live.zfs.pool_exists(&format!("{}/fs", live.pool)).unwrap());
    assert_eq!(
        live.zfs
            .pool(&args(&live.pool, PoolPropSet::EMPTY, PoolMask::empty()))
            .unwrap()
            .mask(),
        PoolMask::empty()
    );
}

#[test]
fn every_feature_state_matches_zpool_get() {
    let Some(live) = live() else { return };
    for name in fixture_pools(&live) {
        let pool = everything(&live, &name);
        let cli: BTreeMap<String, (String, String)> = cli_props(&["get", "-Hp", "all", &name])
            .into_iter()
            .filter(|(prop, _)| prop.starts_with("feature@") || prop.starts_with("unsupported@"))
            .collect();
        let ours: BTreeMap<String, (String, String)> = pool
            .features()
            .unwrap()
            .into_iter()
            .map(|(feature, state)| {
                let state = match state {
                    FeatureState::Disabled => "disabled",
                    FeatureState::Enabled => "enabled",
                    FeatureState::Active => "active",
                };
                (format!("feature@{feature}"), (state.to_owned(), "local".to_owned()))
            })
            .collect();
        assert_eq!(cli, ours, "{name}");
    }
}

fn libzfs_status(env: &[(&str, &str)]) -> Option<BTreeMap<String, Option<u32>>> {
    const SCRIPT: &str = r#"
import subprocess, truenas_pylibzfs as z
lz = z.open_handle()
for name in subprocess.run(["zpool", "list", "-H", "-o", "name"], capture_output=True, text=True).stdout.split("\n"):
    if not name:
        continue
    try:
        print(f"{name}\t{lz.open_pool(name=name).status().status}")
    except z.ZFSException as e:
        if e.code != z.ZFSError.EZFS_PERM:
            raise
        print(f"{name}\tperm")
"#;
    let out = pylibzfs(SCRIPT, &[], env)?;
    Some(
        out.lines()
            .map(|line| {
                let (name, code) = line.split_once('\t').unwrap();
                (name.to_owned(), code.parse().ok())
            })
            .collect(),
    )
}

fn zpool_status() -> Json {
    Json::parse(&run("zpool", &["status", "-j", "--json-int", "-p"]))
}

#[test]
fn the_status_of_every_pool_is_the_one_libzfs_decides() {
    let Some(live) = live() else { return };
    let json = zpool_status();
    let oracle = libzfs_status(&[]);
    let mut seen = std::collections::BTreeSet::new();
    for name in fixture_pools(&live) {
        let status = everything(&live, &name).status().copied().unwrap();
        seen.insert(status.code());
        let msgid = json
            .get("pools")
            .unwrap()
            .get(&name)
            .unwrap()
            .get("msgid")
            .map(Json::text);
        assert_eq!(status.msgid().map(str::to_owned), msgid, "{name}");
        if let Some(Some(code)) = oracle.as_ref().map(|o| o[&name]) {
            assert_eq!(status.code(), code, "{name}: {status:?}");
        }
    }
    assert!(seen.len() >= 8, "the fixture pools have only the statuses {seen:?}");
}

#[test]
fn every_explanation_is_the_text_zpool_status_prints_with_its_typos_fixed() {
    let Some(live) = live() else { return };
    let json = zpool_status();
    let fixed = |text: &str| {
        let mut text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        for (typo, fix) in [
            ("using zpool online'", "using 'zpool online'"),
            ("To correct theissue", "To correct the issue"),
            ("If preservingthe", "If preserving the"),
        ] {
            text = text.replace(typo, fix);
        }
        text
    };
    let mut explained = 0;
    for name in fixture_pools(&live) {
        let pool = everything(&live, &name);
        let cli = json.get("pools").unwrap().get(&name).unwrap();
        let theirs = |key| cli.get(key).map(|text| fixed(&text.text()));
        let Some(ours) = pool.status_explanation() else {
            assert_eq!((theirs("status"), theirs("action")), (None, None), "{name}");
            continue;
        };
        assert_eq!(Some(ours.reason), theirs("status"), "{name}");
        assert_eq!(ours.action, theirs("action"), "{name}");
        assert_eq!(ours.url, theirs("moreinfo"), "{name}");
        explained += 1;
    }
    assert!(
        explained >= 4,
        "only {explained} fixture pools have a status to explain"
    );
}

#[test]
fn a_pool_stamped_with_another_hostid_is_a_hostid_mismatch() {
    let Some(live) = live() else { return };
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "hostid_mismatch_under_zfs_hostid",
            "--include-ignored",
            "--nocapture",
        ])
        .env("ZFS_HOSTID", "0x1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("1 passed"), "{stdout}");
    drop(live);
}

#[test]
#[ignore = "a_pool_stamped_with_another_hostid_is_a_hostid_mismatch runs it with ZFS_HOSTID set"]
fn hostid_mismatch_under_zfs_hostid() {
    assert_eq!(std::env::var("ZFS_HOSTID").as_deref(), Ok("0x1"));
    let Some(live) = live() else { return };
    let oracle = libzfs_status(&[]);
    for name in fixture_pools(&live) {
        let status = everything(&live, &name).status().copied().unwrap();
        assert_eq!(status, PoolStatus::HostidMismatch, "{name}");
        if let Some(Some(code)) = oracle.as_ref().map(|o| o[&name]) {
            assert_eq!(status.code(), code, "{name}");
        }
    }
}

const STATES: [&str; 8] = [
    "UNKNOWN",
    "CLOSED",
    "OFFLINE",
    "REMOVED",
    "CANT_OPEN",
    "FAULTED",
    "DEGRADED",
    "ONLINE",
];
const AUX: [&str; 21] = [
    "NONE",
    "OPEN_FAILED",
    "CORRUPT_DATA",
    "NO_REPLICAS",
    "BAD_GUID_SUM",
    "TOO_SMALL",
    "BAD_LABEL",
    "VERSION_NEWER",
    "VERSION_OLDER",
    "UNSUP_FEAT",
    "SPARED",
    "ERR_EXCEEDED",
    "IO_FAILURE",
    "BAD_LOG",
    "EXTERNAL",
    "SPLIT_POOL",
    "BAD_ASHIFT",
    "EXTERNAL_PERSIST",
    "ACTIVE",
    "CHILDREN_OFFLINE",
    "ASHIFT_TOO_BIG",
];

type Histograms = BTreeMap<String, BTreeMap<u32, Vec<u64>>>;

fn iostat_histograms(flag: &str, pools: &[String]) -> Histograms {
    let mut args = vec!["iostat", "-Hpgv", flag];
    args.extend(pools.iter().map(String::as_str));
    let labelled_by_end = u64::from(flag == "-w");
    let mut vdevs = Histograms::new();
    let mut name = String::new();
    for line in run("zpool", &args).lines().filter(|line| !line.is_empty()) {
        let Some((label, counts)) = line.split_once('\t') else {
            line.clone_into(&mut name);
            continue;
        };
        let start = (label.parse::<u64>().unwrap() + labelled_by_end) >> labelled_by_end;
        let counts = counts.split('\t').map(|count| count.parse().unwrap()).collect();
        vdevs.entry(name.clone()).or_default().insert(start.ilog2(), counts);
    }
    vdevs
}

#[test]
fn the_histograms_of_every_vdev_s_io_are_those_that_zpool_iostat_prints() {
    let Some(live) = live() else { return };
    let names = fixture_pools(&live);
    let cli = || ["-w", "-r"].map(|flag| iostat_histograms(flag, &names));
    let before = cli();
    let mut ours: BTreeMap<String, [Vec<Vec<u64>>; 2]> = BTreeMap::new();
    for name in &names {
        let pool = live.zfs.pool(&args(name, PoolPropSet::default(), PoolMask::IO_STATS));
        let pool = pool.unwrap();
        let config = pool.config().unwrap();
        for vdev in config.vdev_tree.iter().chain(&config.l2cache) {
            let io = vdev.io_stats.as_deref().unwrap().clone();
            let mut waits = vec![
                io.read_total_wait,
                io.write_total_wait,
                io.read_disk_wait,
                io.write_disk_wait,
            ];
            let mut sizes = Vec::new();
            for class in [
                io.sync_read,
                io.sync_write,
                io.async_read,
                io.async_write,
                io.scrub,
                io.trim,
                io.rebuild,
            ] {
                waits.push(class.queue_wait);
                sizes.extend([class.individual_sizes, class.aggregated_sizes]);
            }
            let name = match vdev.vdev_type.as_str() {
                "root" => name.clone(),
                _ => vdev.guid.to_string(),
            };
            ours.insert(name, [waits, sizes]);
        }
    }
    let after = cli();
    let mut counted = 0;
    for (kind, (before, after)) in before.iter().zip(&after).enumerate() {
        assert!(before.len() > names.len());
        for (name, entries) in before {
            let ours = &ours[name][kind];
            for (&entry, least) in entries {
                let most = &after[name][&entry];
                assert_eq!(ours.len(), least.len());
                for ((ours, least), most) in ours.iter().zip(least).zip(most) {
                    let count = ours[entry as usize];
                    assert!(
                        (*least..=*most).contains(&count),
                        "{name} {entry}: {least} {count} {most}"
                    );
                    counted += count;
                }
            }
        }
    }
    assert_ne!(counted, 0);
}

fn state_name(state: VdevState) -> &'static str {
    let index = match state {
        VdevState::Unknown => 0,
        VdevState::Closed => 1,
        VdevState::Offline => 2,
        VdevState::Removed => 3,
        VdevState::CantOpen => 4,
        VdevState::Faulted => 5,
        VdevState::Degraded => 6,
        VdevState::Healthy => 7,
        other => panic!("{other:?}"),
    };
    STATES[index]
}

fn aux_name(aux: VdevAux) -> &'static str {
    let all = [
        VdevAux::None,
        VdevAux::OpenFailed,
        VdevAux::CorruptData,
        VdevAux::NoReplicas,
        VdevAux::BadGuidSum,
        VdevAux::TooSmall,
        VdevAux::BadLabel,
        VdevAux::VersionNewer,
        VdevAux::VersionOlder,
        VdevAux::UnsupFeat,
        VdevAux::Spared,
        VdevAux::ErrExceeded,
        VdevAux::IoFailure,
        VdevAux::BadLog,
        VdevAux::External,
        VdevAux::SplitPool,
        VdevAux::BadAshift,
        VdevAux::ExternalPersist,
        VdevAux::Active,
        VdevAux::ChildrenOffline,
        VdevAux::AshiftTooBig,
    ];
    AUX[all.iter().position(|a| *a == aux).unwrap()]
}

type Fields = BTreeMap<String, String>;

fn json_vdevs(pool: &Json, sections: &[&str]) -> BTreeMap<u64, Fields> {
    fn collect(map: &BTreeMap<String, Json>, out: &mut BTreeMap<u64, Fields>) {
        for vdev in map.values() {
            let guid = vdev.get("guid").unwrap().text().parse().unwrap();
            let fields = vdev
                .object()
                .iter()
                .filter(|(key, _)| !matches!(key.as_str(), "vdevs" | "name" | "guid"))
                .map(|(key, value)| (key.clone(), value.text()))
                .collect();
            assert!(out.insert(guid, fields).is_none(), "the GUID {guid} is there twice");
            if let Some(children) = vdev.get("vdevs") {
                collect(children.object(), out);
            }
        }
    }
    let mut out = BTreeMap::new();
    for section in sections {
        if let Some(vdevs) = pool.get(section) {
            collect(vdevs.object(), &mut out);
        }
    }
    out
}

fn render(vdev: &Vdev, parent_bias: Option<&str>, l2cache: bool, spare: bool, out: &mut BTreeMap<u64, Fields>) {
    if vdev.vdev_type == "indirect" {
        return;
    }
    let mut f = Fields::new();
    let mut put = |key: &str, value: String| {
        f.insert(key.to_owned(), value);
    };
    put("vdev_type", vdev.vdev_type.clone());
    for (key, value) in [
        ("path", vdev.path.as_deref().map(Path::as_os_str)),
        ("phys_path", vdev.phys_path.as_deref()),
        ("devid", vdev.devid.as_deref()),
    ] {
        if let Some(value) = value {
            put(key, value.to_string_lossy().into_owned());
        }
    }
    let class = if vdev.is_hole {
        "hole"
    } else if l2cache {
        "l2cache"
    } else if vdev.is_spare {
        "spare"
    } else if vdev.is_log {
        "log"
    } else {
        vdev.alloc_bias.as_deref().or(parent_bias).unwrap_or("normal")
    };
    put("class", class.to_owned());
    let vs = vdev.stats.as_ref().unwrap();
    put("state", state_name(vs.state).to_owned());
    if spare {
        if vs.aux == VdevAux::Spared {
            put("state", "INUSE".to_owned());
        } else if vs.state == VdevState::Healthy {
            put("state", "AVAIL".to_owned());
        }
    } else {
        for (key, value) in [
            ("alloc_space", vs.alloc),
            ("total_space", vs.space),
            ("def_space", vs.dspace),
            ("rep_dev_size", vs.rsize),
            ("ex_dev_size", vs.esize),
            ("self_healed", vs.self_healed),
            ("phys_space", vs.pspace),
        ] {
            if value != 0 {
                put(key, value.to_string());
            }
        }
        put("read_errors", vs.read_errors.to_string());
        put("write_errors", vs.write_errors.to_string());
        put("checksum_errors", vs.checksum_errors.to_string());
        for (key, value) in [
            ("scan_processed", vs.scan_processed),
            ("checkpoint_space", vs.checkpoint_space),
            ("resilver_deferred", u64::from(vs.resilver_deferred)),
        ] {
            if value != 0 {
                put(key, value.to_string());
            }
        }
        if vdev.is_leaf() {
            put("slow_ios", vs.slow_ios.to_string());
        }
    }
    if vdev.not_present {
        put("not_present", "1".to_owned());
        put("was", vdev.path.as_deref().unwrap().to_string_lossy().into_owned());
    } else if vs.aux != VdevAux::None {
        put("aux", aux_name(vs.aux).to_owned());
    } else if vdev.is_leaf() && !spare && vs.configured_ashift < vs.physical_ashift {
        put("configured_ashift", vs.configured_ashift.to_string());
        put("physical_ashift", vs.physical_ashift.to_string());
    }
    if vs.scan_removing {
        put("removing", "1".to_owned());
    } else if vs.noalloc {
        put("noalloc", "1".to_owned());
    }
    assert!(
        out.insert(vdev.guid, f).is_none(),
        "the GUID {} is there twice",
        vdev.guid
    );
    for child in &vdev.children {
        render(child, vdev.alloc_bias.as_deref(), l2cache, spare, out);
    }
}

fn our_vdevs(config: &PoolConfig) -> (BTreeMap<u64, Fields>, BTreeMap<u64, Fields>) {
    let mut tree = BTreeMap::new();
    render(&config.vdev_tree, None, false, false, &mut tree);
    for vdev in &config.l2cache {
        render(vdev, None, true, false, &mut tree);
    }
    let mut spares = BTreeMap::new();
    for vdev in &config.spares {
        render(vdev, None, false, true, &mut spares);
    }
    (tree, spares)
}

#[test]
fn every_vdev_matches_what_zpool_status_reports() {
    let Some(live) = live() else { return };
    let json = zpool_status();
    let mut types = std::collections::BTreeSet::new();
    for name in fixture_pools(&live) {
        let pool = everything(&live, &name);
        let config = pool.config().unwrap();
        let cli = json.get("pools").unwrap().get(&name).unwrap();
        let (tree, spares) = our_vdevs(config);
        assert_eq!(
            tree,
            json_vdevs(cli, &["vdevs", "logs", "special", "dedup", "l2cache"]),
            "{name}"
        );
        assert_eq!(spares, json_vdevs(cli, &["spares"]), "{name}");
        types.extend(config.vdev_tree.iter().map(|vdev| vdev.vdev_type.clone()));
        assert_eq!(
            cli.get("error_count").unwrap().text(),
            config.error_count.unwrap().to_string(),
            "{name}"
        );
        assert_eq!(cli.get("pool_guid").unwrap().text(), config.guid.to_string(), "{name}");
        assert_eq!(cli.get("txg").unwrap().text(), config.txg.to_string(), "{name}");
        assert_eq!(
            pool.props().unwrap().number(PoolProp::Version),
            Some(config.version),
            "{name}"
        );
    }
    for expected in ["root", "mirror", "raidz", "draid", "file", "spare", "indirect"] {
        assert!(
            types.contains(expected),
            "no fixture pool has a {expected} vdev: {types:?}"
        );
    }
}

fn scan_fields(scan: &ScanStats, json: &Json) -> (Fields, Fields) {
    const FUNCS: [&str; 4] = ["NONE", "SCRUB", "RESILVER", "ERRORSCRUB"];
    const STATES: [&str; 5] = ["NONE", "SCANNING", "FINISHED", "CANCELED", "ERRORSCRUBBING"];
    let func = |f: truenas_rlibzfs::ScanFunc| {
        use truenas_rlibzfs::ScanFunc as F;
        FUNCS[[F::None, F::Scrub, F::Resilver, F::ErrorScrub]
            .iter()
            .position(|x| *x == f)
            .unwrap()]
    };
    let state = |s: truenas_rlibzfs::ScanState| {
        use truenas_rlibzfs::ScanState as S;
        let all = [S::None, S::Scanning, S::Finished, S::Canceled, S::ErrorScrubbing];
        STATES[all.iter().position(|x| *x == s).unwrap()]
    };
    let mut ours = Fields::new();
    ours.insert("function".into(), func(scan.func).into());
    ours.insert("state".into(), state(scan.state).into());
    for (key, value) in [
        ("start_time", scan.start_time),
        ("end_time", scan.end_time),
        ("to_examine", scan.to_examine),
        ("examined", scan.examined),
        ("skipped", scan.skipped),
        ("processed", scan.processed),
        ("errors", scan.errors),
        ("bytes_per_scan", scan.pass_exam),
        ("pass_start", scan.pass_start),
        ("scrub_pause", scan.pass_scrub_pause),
        ("scrub_spent_paused", scan.pass_scrub_spent_paused),
        ("issued_bytes_per_scan", scan.pass_issued),
        ("issued", scan.issued),
    ] {
        ours.insert(key.into(), value.to_string());
    }
    if scan.error_scrub_func == truenas_rlibzfs::ScanFunc::ErrorScrub && scan.error_scrub_start > scan.start_time {
        ours.insert("err_scrub_func".into(), func(scan.error_scrub_func).into());
        ours.insert("err_scrub_state".into(), state(scan.error_scrub_state).into());
        for (key, value) in [
            ("err_scrub_start_time", scan.error_scrub_start),
            ("err_scrub_end_time", scan.error_scrub_end),
            ("err_scrub_examined", scan.error_scrub_examined),
            ("err_scrub_to_examine", scan.error_scrub_to_be_examined),
            ("err_scrub_pause", scan.pass_error_scrub_pause),
        ] {
            ours.insert(key.into(), value.to_string());
        }
    }
    let theirs = json
        .object()
        .iter()
        .filter(|(key, _)| key.as_str() != "rebuild_stats")
        .map(|(key, value)| (key.clone(), value.text()))
        .collect();
    (ours, theirs)
}

fn pick(json: &Json, keys: &[&str]) -> Fields {
    keys.iter()
        .filter_map(|key| json.get(key).map(|value| ((*key).to_owned(), value.text())))
        .collect()
}

#[test]
fn scan_rebuild_removal_checkpoint_and_expansion_stats_match_zpool_status() {
    let Some(live) = live() else { return };
    let json = zpool_status();
    let mut seen = std::collections::BTreeSet::new();
    for name in fixture_pools(&live) {
        let pool = everything(&live, &name);
        let config = pool.config().unwrap();
        let cli = json.get("pools").unwrap().get(&name).unwrap();
        let cli_scan = cli.get("scan_stats");
        match (&config.scan, cli_scan) {
            (Some(scan), Some(json)) => {
                let (ours, theirs) = scan_fields(scan, json);
                assert_eq!(ours, theirs, "{name}");
                seen.insert("scan");
            }
            (None, Some(json)) => assert!(json.get("function").is_none(), "{name}"),
            (scan, None) => assert!(scan.is_none(), "{name}"),
        }
        let rebuilds: BTreeMap<u64, Fields> = config
            .vdev_tree
            .children
            .iter()
            .filter_map(|top| top.rebuild.as_ref().map(|r| (top.guid, r)))
            .filter(|(_, r)| r.state != truenas_rlibzfs::RebuildState::None)
            .map(|(guid, r)| {
                const STATES: [&str; 4] = ["NONE", "ACTIVE", "CANCELED", "COMPLETE"];
                use truenas_rlibzfs::RebuildState as R;
                let state = [R::None, R::Active, R::Canceled, R::Complete]
                    .iter()
                    .position(|s| *s == r.state);
                let mut f = Fields::new();
                f.insert("state".into(), STATES[state.unwrap()].into());
                for (key, value) in [
                    ("start_time", r.start_time),
                    ("end_time", r.end_time),
                    ("scan_time", r.scan_time_ms * 1_000_000),
                    ("scanned", r.bytes_scanned),
                    ("issued", r.bytes_issued),
                    ("rebuilt", r.bytes_rebuilt),
                    ("to_scan", r.bytes_est),
                    ("errors", r.errors),
                    ("pass_time", r.pass_time_ms * 1_000_000),
                    ("pass_scanned", r.pass_bytes_scanned),
                    ("pass_issued", r.pass_bytes_issued),
                    ("pass_skipped", r.pass_bytes_skipped),
                ] {
                    f.insert(key.into(), value.to_string());
                }
                (guid, f)
            })
            .collect();
        let keys = [
            "state",
            "start_time",
            "end_time",
            "scan_time",
            "scanned",
            "issued",
            "rebuilt",
            "to_scan",
            "errors",
            "pass_time",
            "pass_scanned",
            "pass_issued",
            "pass_skipped",
        ];
        let cli_rebuilds: BTreeMap<u64, Fields> = cli_scan
            .and_then(|scan| scan.get("rebuild_stats"))
            .map(|r| {
                r.object()
                    .values()
                    .map(|v| (v.get("guid").unwrap().text().parse().unwrap(), pick(v, &keys)))
                    .collect()
            })
            .unwrap_or_default();
        let pass_time = |rebuilds: &BTreeMap<u64, Fields>| -> BTreeMap<u64, u64> {
            rebuilds
                .iter()
                .map(|(guid, f)| (*guid, f["pass_time"].parse().unwrap()))
                .collect()
        };
        for (guid, ours) in pass_time(&rebuilds) {
            assert!(
                ours >= pass_time(&cli_rebuilds)[&guid],
                "{name}: the pass time went back"
            );
        }
        let without_pass_time = |rebuilds: &BTreeMap<u64, Fields>| -> BTreeMap<u64, Fields> {
            let mut rebuilds = rebuilds.clone();
            rebuilds.values_mut().for_each(|f| drop(f.remove("pass_time")));
            rebuilds
        };
        assert_eq!(without_pass_time(&rebuilds), without_pass_time(&cli_rebuilds), "{name}");
        if !rebuilds.is_empty() {
            seen.insert("rebuild");
        }
        let removal = config
            .removal
            .as_ref()
            .filter(|r| r.state != truenas_rlibzfs::ScanState::None)
            .map(|r| {
                let state = ["NONE", "SCANNING", "FINISHED", "CANCELED", "ERRORSCRUBBING"];
                use truenas_rlibzfs::ScanState as S;
                let index = [S::None, S::Scanning, S::Finished, S::Canceled, S::ErrorScrubbing]
                    .iter()
                    .position(|s| *s == r.state)
                    .unwrap();
                let mut f = Fields::new();
                f.insert("state".into(), state[index].into());
                for (key, value) in [
                    ("removing_vdev", r.removing_vdev),
                    ("start_time", r.start_time),
                    ("end_time", r.end_time),
                    ("to_copy", r.to_copy),
                    ("copied", r.copied),
                    ("mapping_memory", r.mapping_memory),
                ] {
                    f.insert(key.into(), value.to_string());
                }
                f
            });
        let keys = [
            "state",
            "removing_vdev",
            "start_time",
            "end_time",
            "to_copy",
            "copied",
            "mapping_memory",
        ];
        assert_eq!(removal, cli.get("removal_stats").map(|r| pick(r, &keys)), "{name}");
        if removal.is_some() {
            seen.insert("removal");
        }
        let checkpoint = config.checkpoint.as_ref().map(|c| {
            use truenas_rlibzfs::CheckpointState as C;
            let state = ["NONE", "EXISTS", "DISCARDING"][[C::None, C::Exists, C::Discarding]
                .iter()
                .position(|s| *s == c.state)
                .unwrap()];
            let mut f = Fields::new();
            f.insert("state".into(), state.into());
            f.insert("start_time".into(), c.start_time.to_string());
            f.insert("space".into(), c.space.to_string());
            f
        });
        let cli_checkpoint = cli
            .get("checkpoint_stats")
            .map(|c| pick(c, &["state", "start_time", "space"]));
        assert_eq!(checkpoint, cli_checkpoint, "{name}");
        if checkpoint.is_some() {
            seen.insert("checkpoint");
        }
        let expand = config.raidz_expand.as_ref().map(|e| {
            use truenas_rlibzfs::ScanState as S;
            let state = ["NONE", "SCANNING", "FINISHED", "CANCELED", "ERRORSCRUBBING"][[
                S::None,
                S::Scanning,
                S::Finished,
                S::Canceled,
                S::ErrorScrubbing,
            ]
            .iter()
            .position(|s| *s == e.state)
            .unwrap()];
            let mut f = Fields::new();
            f.insert("state".into(), state.into());
            for (key, value) in [
                ("expanding_vdev", e.expanding_vdev),
                ("start_time", e.start_time),
                ("end_time", e.end_time),
                ("to_reflow", e.to_reflow),
                ("reflowed", e.reflowed),
                ("waiting_for_resilver", u64::from(e.waiting_for_resilver)),
            ] {
                f.insert(key.into(), value.to_string());
            }
            f
        });
        let keys = [
            "state",
            "expanding_vdev",
            "start_time",
            "end_time",
            "to_reflow",
            "reflowed",
            "waiting_for_resilver",
        ];
        assert_eq!(expand, cli.get("raidz_expand_stats").map(|e| pick(e, &keys)), "{name}");
        if expand.is_some() {
            seen.insert("expand");
        }
    }
    assert_eq!(seen.len(), 5, "the fixture pools only have the stats {seen:?}");
}

const ROOT_FILESYSTEMS: &str = r#"
import truenas_pylibzfs as z
def show(root, state):
    print(root.name)
    return True
z.open_handle().iter_root_filesystems(callback=show, state=None)
"#;

#[test]
fn each_pool_s_root_filesystem_is_the_one_truenas_pylibzfs_iter_root_filesystems_gives() {
    let Some(live) = live() else { return };
    let mut ours = Vec::new();
    let mut unread = Vec::new();
    for root in live.zfs.root_filesystems(&RootFilesystemsArgs::default()).unwrap() {
        match root {
            Ok(root) => {
                assert_eq!(root.pool_name(), root.name());
                ours.push(root.name().to_owned());
            }
            Err(e) => unread.push(e),
        }
    }
    assert!(ours.contains(&live.pool), "{ours:?}");
    let Some(out) = pylibzfs(ROOT_FILESYSTEMS, &[], &[]) else {
        return;
    };
    let theirs: Vec<&str> = out.lines().collect();
    assert_eq!(ours, theirs, "{unread:?}");
}
