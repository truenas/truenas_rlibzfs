// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::Write;
use std::os::fd::AsFd;

use super::header::read_compound_header;
use super::recv::ReceiveArgs;
use super::stream::{
    Begin, COMPOUNDSTREAM, Fletcher4, SUBSTREAM, StreamFeatures, end_checksum, end_record, read_begin, read_header_end,
    skip_stream,
};
use crate::snapshot::model::{Input, Model, kernel, state};

/// The most of a stream that [`receive`] takes, which fits in a new pipe.
pub const MAX_RECEIVED: usize = 1 << 16;

/// A compound stream of `src@s`, which a fuzzer would seldom put together from bytes. Every twelve bytes of `picks`
/// give it a stream, as the end of its name, its GUID, the GUID that it starts from, its type and its flags.
pub fn compound(picks: &[u8]) -> Vec<u8> {
    let header = Begin::compound("src@s".to_owned(), StreamFeatures::empty(), 0);
    let mut begins = vec![header.clone()];
    for &[name @ .., to, from, kind, flags] in picks.as_chunks::<12>().0 {
        begins.push(Begin {
            header_type: SUBSTREAM,
            to_name: format!("src{}", String::from_utf8_lossy(&name).replace('\0', "")),
            to_guid: to.into(),
            from_guid: from.into(),
            objset_type: kind.into(),
            flags: flags.into(),
            ..header.clone()
        });
    }
    let mut stream = Vec::new();
    for begin in begins {
        let record = begin.encode().expect("a short name");
        stream.extend(record);
        stream.extend(end_record(Some(Fletcher4::of(&record))));
    }
    stream.extend(end_record(None));
    stream
}

/// Receives `stream`, up to [`MAX_RECEIVED`] bytes of it, into `target` of a fake kernel whose pool holds
/// `pool/dst`, a snapshot of it and a filesystem beneath it, and whose receive reads each stream to its end record
/// and checks the checksum there, as the kernel does. Checks that nothing outside `pool/dst` comes or goes, and that
/// the pool's history gets a line only when something was received.
pub fn receive(stream: &[u8], target: &str, force: bool, resumable: bool) {
    let (reader, mut writer) = std::io::pipe().expect("a pipe");
    writer
        .write_all(&stream[..stream.len().min(MAX_RECEIVED)])
        .expect("room in the pipe");
    drop(writer);
    let mut model = Model::new(
        &[("pool", 1), ("pool/dst", 2), ("pool/dst@a", 3), ("pool/dst/child", 4)],
        &[],
    );
    model.guids.insert("pool/dst@a".to_owned(), 1);
    model.input = Some(Input(Box::new(reader.try_clone().expect("a second descriptor"))));
    let (zfs, model) = kernel(model);
    let mut args = ReceiveArgs::new(target, reader.as_fd());
    args.force = force;
    args.resumable = resumable;
    args.mount = false;
    let received = zfs.receive(&args).is_ok_and(|summary| !summary.received.is_empty());
    let model = state(&model);
    assert_eq!(model.history().len(), usize::from(received));
    let outside = |name: &&String| match name.strip_prefix("pool/dst") {
        Some(rest) => !rest.is_empty() && !rest.starts_with(['/', '@']),
        None => true,
    };
    assert_eq!(model.resources.keys().filter(outside).collect::<Vec<_>>(), ["pool"]);
}

/// Reads `stream` as a receive reads a sequence of streams, each begin record, compound header and end record,
/// and each substream's records, up to the end record that closes a compound stream or the first failure. Checks that
/// a begin record reads the same once it is written again, and that a compound header is taken only with the checksum
/// of its bytes.
pub fn walk(mut stream: &[u8]) {
    while let Ok(Some(first)) = read_begin(&mut stream) {
        let written = first.begin.encode().expect("a name that fits");
        let again = read_begin(&mut written.as_slice()).unwrap().unwrap();
        assert_eq!(again.begin, first.begin);
        let after = stream;
        let compound = first.begin.header_type == COMPOUNDSTREAM;
        let read = match compound {
            true => read_compound_header(&mut stream, &first)
                .and_then(|(_, checksum)| read_header_end(&mut stream, first.swapped, checksum)),
            false => skip_stream(&mut stream, first.swapped),
        };
        if read.is_err() {
            return;
        }
        if compound {
            let (payload, end) = after.split_at(first.begin.payload_len as usize);
            let mut checksum = Fletcher4::default();
            checksum.update(&first.raw, first.swapped);
            checksum.update(payload, first.swapped);
            assert_eq!(end_checksum(end.first_chunk().unwrap(), first.swapped), Some(checksum));
        }
    }
}
