// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![no_main]

use libfuzzer_sys::fuzz_target;
use truenas_nvpair::{DecodeError, EncodeError, KERNEL_MAX_DEPTH, NvList, NvValue};

fn depth(list: &NvList) -> usize {
    list.iter()
        .flat_map(|pair| match pair.value() {
            NvValue::Nvlist(l) => std::slice::from_ref(l),
            NvValue::NvlistArray(v) => v.as_slice(),
            _ => &[],
        })
        .map(|child| 1 + depth(child))
        .max()
        .unwrap_or(0)
}

fn over_libnvpairs_bound_by_its_rounding(bytes: &[u8], offset: usize) -> bool {
    let Some(claimed) = bytes.get(offset + 4..offset + 8) else {
        return false;
    };
    let claimed = u32::from_be_bytes(claimed.try_into().unwrap()) as usize;
    let data = (bytes.len() - offset - 8).saturating_sub(20);
    let bound = 24 + data * 2 + (data / 4).next_multiple_of(4);
    claimed > bound && claimed - bound <= 4
}

fuzz_target!(|data: &[u8]| {
    let Ok((list, used)) = NvList::unpack_prefix(data) else {
        return;
    };
    assert!(used <= data.len());
    match list.pack_native() {
        Ok(bytes) => {
            assert_eq!(bytes.len(), list.packed_size().unwrap());
            let again = NvList::unpack(&bytes).expect("a packed list decodes");
            assert_eq!(again.pack_native().unwrap(), bytes);
            assert_eq!(format!("{again:?}"), format!("{list:?}"));
        }
        Err(EncodeError::TooDeep) => assert!(depth(&list) > KERNEL_MAX_DEPTH),
        Err(e) => panic!("a decoded list must pack: {e}"),
    }
    match list.pack_xdr() {
        Ok(bytes) => match NvList::unpack(&bytes) {
            Ok(again) => {
                assert_eq!(again.pack_xdr().unwrap(), bytes);
                assert_eq!(format!("{again:?}"), format!("{list:?}"));
            }
            Err(DecodeError::BadSize { offset }) if over_libnvpairs_bound_by_its_rounding(&bytes, offset) => {}
            Err(e) => panic!("an XDR list decodes: {e}"),
        },
        Err(EncodeError::TooDeep) => assert!(depth(&list) > KERNEL_MAX_DEPTH),
        Err(e) => panic!("a decoded list must pack as XDR: {e}"),
    }
});
