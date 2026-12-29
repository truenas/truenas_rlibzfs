// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use common::json::Json;
use common::{Live, as_root, live, pylibzfs, run};
use truenas_rlibzfs::{Errno, Event, EventSeek};

const SCRIPT: &str = r#"
import json, truenas_pylibzfs as z
lz = z.open_handle()
print(json.dumps([e["event"] for e in lz.zpool_events(blocking=False)]))
"#;

fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn root_live() -> Option<Live> {
    let live = live()?;
    as_root().then_some(live)
}

fn post(live: &Live, tag: &str) -> String {
    let setting = format!("user:event={tag}");
    run("zpool", &["set", &setting, &format!("{}-events", live.pool)]);
    setting
}

fn newest_event(live: &Live) -> u64 {
    live.zfs.events().unwrap().last().unwrap().unwrap().eid
}

struct Param {
    path: String,
    old: String,
}

impl Param {
    fn set(name: &str, value: &str) -> Self {
        let path = format!("/sys/module/zfs/parameters/{name}");
        let old = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, value).unwrap();
        Self { path, old }
    }
}

impl Drop for Param {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.path, self.old.trim());
    }
}

fn history_str(event: &Event) -> Option<&str> {
    match event.list.get("history_internal_str") {
        Some(truenas_rlibzfs::truenas_nvpair::NvValue::String(s)) => s.to_str().ok(),
        _ => None,
    }
}

#[test]
fn every_event_matches_what_libzfs_reads() {
    let _turn = serial();
    let Some(live) = root_live() else { return };
    let longer_than_the_first_buffer = post(&live, &"long".repeat(512));
    for i in 1..10 {
        post(&live, &format!("compare-{i}"));
    }
    let ours: Vec<Event> = live.zfs.events().unwrap().map(Result::unwrap).collect();
    let Some(out) = pylibzfs(SCRIPT, &[], &[]) else { return };
    let Json::Array(theirs) = Json::parse(&out) else {
        panic!("{out}")
    };
    let theirs: BTreeMap<String, Json> = theirs.into_iter().map(|e| (e.get("eid").unwrap().text(), e)).collect();
    let mut both = 0;
    for (i, event) in ours.iter().enumerate() {
        let list = Json::from_nvlist(&event.list);
        assert_eq!(list.get("eid").unwrap().text(), event.eid.to_string());
        assert_eq!(list.get("class").unwrap().text(), event.class);
        let time = [event.time.0, event.time.1].map(|n| Json::Number(n.to_string()));
        assert_eq!(list.get("time"), Some(&Json::Array(time.to_vec())));
        assert!(
            i == 0 || ours[i - 1].eid < event.eid,
            "eid {} follows {}",
            event.eid,
            ours[i - 1].eid
        );
        if let Some(theirs) = theirs.get(&event.eid.to_string()) {
            assert_eq!(&list, theirs, "eid {}", event.eid);
            both += 1;
        }
    }
    assert!(both >= 10, "only {both} events were read by both");
    assert!(
        ours.iter()
            .any(|e| history_str(e) == Some(&longer_than_the_first_buffer)),
        "the longest event was not read whole"
    );
}

#[test]
fn a_stream_moved_to_its_end_returns_only_the_events_posted_later() {
    let _turn = serial();
    let Some(live) = root_live() else { return };
    let newest = newest_event(&live);
    let mut stream = live.zfs.events().unwrap();
    stream.seek(EventSeek::End).unwrap();
    let setting = post(&live, &format!("end-{}", std::process::id()));
    let later: Vec<Event> = stream.by_ref().map(Result::unwrap).collect();
    assert!(later.iter().all(|e| e.eid > newest), "{newest}: {later:?}");
    assert!(
        later
            .iter()
            .any(|e| e.class == "sysevent.fs.zfs.history_event" && history_str(e) == Some(&setting)),
        "no history event for {setting}"
    );
}

#[test]
fn a_stream_moved_after_an_event_returns_the_next_and_one_moved_to_its_start_the_oldest() {
    let _turn = serial();
    let Some(live) = root_live() else { return };
    post(&live, "seek");
    let mut stream = live.zfs.events().unwrap();
    let all: Vec<u64> = stream.by_ref().map(|e| e.unwrap().eid).collect();
    assert!(all.len() >= 3, "{all:?}");
    stream.seek(EventSeek::After(all[all.len() - 2])).unwrap();
    assert_eq!(stream.next().unwrap().unwrap().eid, all[all.len() - 1]);
    stream.seek(EventSeek::Start).unwrap();
    assert_eq!(stream.next().unwrap().unwrap().eid, all[0]);
    let missing = stream.seek(EventSeek::After(u64::MAX - 1)).unwrap_err();
    assert_eq!(missing.errno(), Some(Errno::ENOENT));
}

#[test]
fn a_blocking_stream_waits_for_the_next_event() {
    let _turn = serial();
    let Some(live) = root_live() else { return };
    let newest = newest_event(&live);
    let mut stream = live.zfs.events().unwrap();
    stream.seek(EventSeek::End).unwrap();
    stream.set_blocking(true);
    let done = Arc::new(AtomicBool::new(false));
    let poster = {
        let done = Arc::clone(&done);
        let pool = format!("{}-events", live.pool);
        thread::spawn(move || {
            for i in 0..40 {
                thread::sleep(Duration::from_millis(250));
                if done.load(Ordering::Relaxed) {
                    break;
                }
                run("zpool", &["set", &format!("user:event=block-{i}"), &pool]);
            }
        })
    };
    let event = stream.next();
    done.store(true, Ordering::Relaxed);
    poster.join().unwrap();
    let event = event.unwrap().unwrap();
    assert!(event.eid > newest, "{newest}: {event:?}");
}

#[test]
fn the_next_event_of_a_stream_whose_event_the_kernel_drained_counts_the_drop() {
    let _turn = serial();
    let Some(live) = root_live() else { return };
    let mut stream = live.zfs.events().unwrap();
    let oldest = stream.next().unwrap().unwrap();
    {
        let _max = Param::set("zfs_zevent_len_max", "1");
        post(&live, &format!("drop-{}", std::process::id()));
    }
    let next = stream.next().unwrap().unwrap();
    assert!(
        next.eid > oldest.eid && next.dropped >= 1,
        "{} after {}: {} dropped",
        next.eid,
        oldest.eid,
        next.dropped
    );
}
