//! `DnsQuery_W` of dnsapi.dll: the servers of the computer, its cache and its rules for names.
//!
//! <https://learn.microsoft.com/en-us/windows/win32/api/windns/nf-windns-dnsquery_w>. The list it gives is freed with
//! `DnsFree(.., DnsFreeRecordList)`, which is what `DnsRecordListFree` of the header stands for.

use std::ptr::null_mut;

use windows_sys::Win32::{
    Foundation::{DNS_ERROR_RCODE_NAME_ERROR, DNS_INFO_NO_RECORDS},
    NetworkManagement::Dns::{
        DnsFree, DnsFreeRecordList, DnsQuery_W, DNS_QUERY_NO_MULTICAST, DNS_QUERY_NO_NETBT, DNS_QUERY_TREAT_AS_FQDN, DNS_RECORDA, DNS_RECORDW,
        DNS_TYPE_TEXT,
    },
};

use crate::NoAnswer;

/// The most records of an answer, and the most characters of one string, that are read. DNS has at most 255 in one.
const MOST_RECORDS: usize = 64;
const MOST_CHARS: usize = 255;

/// The list of an answer, freed when it is dropped.
struct Answer(*mut DNS_RECORDA);

impl Drop for Answer {
    fn drop(&mut self) {
        // SAFETY: the pointer is the one DnsQuery_W gave, or null, which DnsFree takes. It is freed once.
        unsafe { DnsFree(self.0.cast(), DnsFreeRecordList) }
    }
}

pub(crate) fn txt(name: &str) -> Result<Vec<String>, NoAnswer> {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut answer = Answer(null_mut());
    // The whole name as it stands, and no question to the other computers of the network.
    let options = DNS_QUERY_TREAT_AS_FQDN | DNS_QUERY_NO_MULTICAST | DNS_QUERY_NO_NETBT;
    // SAFETY: the name ends with a zero and lives for the call, the list is written to a place of ours, and both reserved
    // arguments are null as the documentation asks.
    let code = unsafe { DnsQuery_W(wide.as_ptr(), DNS_TYPE_TEXT, options, null_mut(), &mut answer.0, null_mut()) };
    if code == DNS_ERROR_RCODE_NAME_ERROR || i32::try_from(code) == Ok(DNS_INFO_NO_RECORDS) {
        return Ok(Vec::new());
    }
    if code != 0 {
        return Err(NoAnswer);
    }
    let mut out = Vec::new();
    // DnsQuery_W gives records with wide strings.
    let mut at = answer.0.cast::<DNS_RECORDW>();
    while !at.is_null() && out.len() < MOST_RECORDS {
        // SAFETY: a record of the list, which lives until `answer` is dropped.
        let record = unsafe { &*at };
        at = record.pNext;
        // On the way to the record there can be others (a CNAME).
        if record.wType != DNS_TYPE_TEXT {
            continue;
        }
        // SAFETY: the type says that this member of the union is the one that was written.
        let data = unsafe { &record.Data.TXT };
        let strings = data.pStringArray.as_ptr();
        let mut text = String::new();
        for n in 0..usize::try_from(data.dwStringCount).unwrap_or(0).min(MOST_RECORDS) {
            // SAFETY: the array has `dwStringCount` pointers, each to a string that ends with a zero.
            let string = unsafe { *strings.add(n) };
            if string.is_null() {
                continue;
            }
            // SAFETY: as above; reading stops at the zero, and at the longest string DNS has.
            let length = (0..MOST_CHARS).take_while(|at| unsafe { *string.add(*at) } != 0).count();
            // SAFETY: `length` characters were just read.
            text.push_str(&String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(string, length) }));
        }
        out.push(text);
    }
    Ok(out)
}
