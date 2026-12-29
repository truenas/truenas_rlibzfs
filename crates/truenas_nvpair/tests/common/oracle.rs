// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

pub struct Oracle(PathBuf);

impl Oracle {
    pub fn find() -> Option<Self> {
        if let Some(path) = std::env::var_os("TRUENAS_RLIBZFS_NVORACLE") {
            return Some(Self(path.into()));
        }
        assert!(
            std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_NVORACLE").is_none(),
            "TRUENAS_RLIBZFS_REQUIRE_NVORACLE is set but TRUENAS_RLIBZFS_NVORACLE is not"
        );
        eprintln!("skipped: TRUENAS_RLIBZFS_NVORACLE does not name an nvoracle binary");
        None
    }

    fn run(&self, args: &[&str], input: Vec<u8>) -> Vec<u8> {
        let mut child = Command::new(&self.0)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("cannot run {}: {e}", self.0.display()));
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let mut out = Vec::new();
        child.stdout.take().unwrap().read_to_end(&mut out).unwrap();
        let status = child.wait().unwrap();
        assert!(status.success(), "nvoracle {args:?} failed: {status}");
        writer.join().unwrap().unwrap();
        out
    }

    pub fn fixtures(&self) -> Vec<String> {
        String::from_utf8(self.run(&["list"], Vec::new()))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    pub fn fixture(&self, name: &str) -> Vec<u8> {
        self.run(&["fixture", name], Vec::new())
    }

    pub fn every_fixture(&self) -> Vec<Vec<u8>> {
        static PACKED: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
        PACKED
            .get_or_init(|| self.fixtures().iter().map(|name| self.fixture(name)).collect())
            .clone()
    }

    pub fn repack(&self, inputs: &[Vec<u8>]) -> Vec<Result<Vec<u8>, i32>> {
        self.batch(&["batch"], inputs)
    }

    pub fn repack_xdr(&self, inputs: &[Vec<u8>]) -> Vec<Result<Vec<u8>, i32>> {
        self.batch(&["batch", "xdr"], inputs)
    }

    fn batch(&self, args: &[&str], inputs: &[Vec<u8>]) -> Vec<Result<Vec<u8>, i32>> {
        let mut framed = Vec::new();
        for input in inputs {
            framed.extend_from_slice(&u32::try_from(input.len()).unwrap().to_le_bytes());
            framed.extend_from_slice(input);
        }
        let out = self.run(args, framed);
        let mut results = Vec::with_capacity(inputs.len());
        let mut rest = &out[..];
        while !rest.is_empty() {
            let code = i32::from_le_bytes(rest[..4].try_into().unwrap());
            let len = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
            assert!(
                code < 1000,
                "libnvpair unpacked a stream it could not pack again: errno {}",
                code - 1000
            );
            results.push(if code == 0 {
                Ok(rest[8..8 + len].to_vec())
            } else {
                Err(code)
            });
            rest = &rest[8 + len..];
        }
        assert_eq!(results.len(), inputs.len());
        results
    }
}
