// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use common::Rng;
use truenas_nvpair::{DataType, LookupErrorKind, NvFlags, NvList, NvValue};

struct Model {
    flags: NvFlags,
    pairs: Vec<(String, NvValue)>,
}

impl Model {
    fn add(&mut self, name: &str, value: NvValue) {
        if self.flags.unique_name() {
            self.pairs.retain(|(n, _)| n != name);
        } else if self.flags.unique_name_type() {
            self.pairs
                .retain(|(n, v)| n != name || v.data_type() != value.data_type());
        }
        self.pairs.push((name.to_owned(), value));
    }

    fn remove(&mut self, name: &str) -> usize {
        let before = self.pairs.len();
        self.pairs.retain(|(n, _)| n != name);
        before - self.pairs.len()
    }

    fn lookup_u64(&self, name: &str) -> Result<Option<u64>, DataType> {
        let newest_only = self.flags.unique_name() && !self.flags.unique_name_type();
        let mut found = None;
        for (_, v) in self.pairs.iter().rev().filter(|(n, _)| n == name) {
            if let NvValue::Uint64(x) = v {
                return Ok(Some(*x));
            }
            found.get_or_insert(v.data_type());
            if newest_only {
                break;
            }
        }
        found.map_or(Ok(None), Err)
    }
}

fn check(l: &NvList, m: &Model, names: &[String], step: usize) {
    assert_eq!(l.len(), m.pairs.len(), "step {step}");
    for (pair, (name, value)) in l.iter().zip(&m.pairs) {
        assert_eq!(
            (pair.name_str().unwrap(), pair.value()),
            (name.as_str(), value),
            "step {step}"
        );
    }
    for name in names {
        let ours = match l.lookup_opt::<u64>(name) {
            Ok(v) => Ok(v),
            Err(e) => match e.kind() {
                LookupErrorKind::WrongType { found, .. } => Err(*found),
                other => panic!("step {step}: {other:?}"),
            },
        };
        assert_eq!(ours, m.lookup_u64(name), "step {step}: {name}");
        let newest = m.pairs.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v);
        assert_eq!(l.get(name), newest, "step {step}: {name}");
        let flagged = m.pairs.iter().any(|(n, v)| n == name && *v == NvValue::Boolean);
        assert_eq!(l.has_boolean(name), flagged, "step {step}: {name}");
    }
}

#[test]
fn edits_and_lookups_follow_the_libnvpair_rules() {
    let both = NvFlags::from_bits_retain(NvFlags::UNIQUE_NAME.bits() | NvFlags::UNIQUE_NAME_TYPE.bits());
    for flags in [NvFlags::NONE, NvFlags::UNIQUE_NAME, NvFlags::UNIQUE_NAME_TYPE, both] {
        for (seed, pool) in [(1, 6), (2, 40), (3, 400)] {
            let names: Vec<String> = (0..pool).map(|i| format!("n{i}")).collect();
            let mut rng = Rng::new(seed);
            let mut l = NvList::with_flags(flags);
            let mut m = Model {
                flags,
                pairs: Vec::new(),
            };
            for step in 0..3000 {
                let name = &names[rng.below(pool) as usize];
                match rng.below(10) {
                    0 => assert_eq!(l.remove(name), m.remove(name), "step {step}"),
                    1 | 2 => {
                        l.add(name, NvValue::Boolean).unwrap();
                        m.add(name, NvValue::Boolean);
                    }
                    3 => {
                        l.add_string(name, "s").unwrap();
                        m.add(name, NvValue::String(c"s".into()));
                    }
                    _ => {
                        let v = rng.next();
                        l.add(name, v).unwrap();
                        m.add(name, NvValue::Uint64(v));
                    }
                }
                if step % 50 == 0 || pool < 50 {
                    check(&l, &m, &names, step);
                }
            }
            check(&l, &m, &names, 3000);
            assert_eq!(
                NvList::unpack(&l.pack_native().unwrap()).unwrap(),
                l,
                "{flags:?} seed {seed}"
            );
        }
    }
}
