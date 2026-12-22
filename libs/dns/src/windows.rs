//! `DnsQuery_W` of dnsapi.dll: the servers of the computer, its cache and its rules for names.
//!
//! <https://learn.microsoft.com/en-us/windows/win32/api/windns/nf-windns-dnsquery_w>. The list it gives is freed with
//! `DnsFree(.., DnsFreeRecordList)`, which is what `DnsRecordListFree` of the header stands for.

use std::ptr::null_mut;

use windows_sys::Win32::{
    Foundation::{DNS_ERROR_RCODE_NAME_ERROR, DNS_INFO_NO_RECORDS},
    NetworkManagement::Dns::{
        DnsFree, DnsFreeRecordList, DnsQuery_W, DNS_QUERY_NO_MULTICAST, DNS_QUERY_NO_NETBT, DNS_QUERY_TREAT_AS_FQDN, DNS_RECORDA, DNS_RECORDW,
        DNS_TXT_DATAW,
    },
};

use crate::{Answer, Kind, Mx, NoAnswer, Record, Srv};

/// The most records of an answer, and the most characters of one string or name, that are read. DNS has at most 255 in one.
const MOST_RECORDS: usize = 64;
const MOST_CHARS: usize = 255;

/// The list of an answer, freed when it is dropped.
struct List(*mut DNS_RECORDA);

impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: the pointer is the one DnsQuery_W gave, or null, which DnsFree takes. It is freed once.
        unsafe { DnsFree(self.0.cast(), DnsFreeRecordList) }
    }
}

/// The text at `at`; empty for null.
///
/// # Safety
///
/// `at` is null or points to characters that end with a zero, and lives for the call.
unsafe fn text_at(at: *const u16) -> String {
    if at.is_null() {
        return String::new();
    }
    // SAFETY: reading stops at the zero, and at the longest string DNS has.
    let length = (0..MOST_CHARS).take_while(|n| unsafe { *at.add(*n) } != 0).count();
    // SAFETY: `length` characters were just read.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(at, length) })
}

/// The strings of a TXT record, joined.
///
/// # Safety
///
/// `data` is one that `DnsQuery_W` wrote: an array of `dwStringCount` pointers, each to a string that ends with a zero.
unsafe fn joined(data: &DNS_TXT_DATAW) -> String {
    let strings = data.pStringArray.as_ptr();
    let count = usize::try_from(data.dwStringCount).unwrap_or(0).min(MOST_RECORDS);
    // SAFETY: as the caller says.
    (0..count).map(|n| unsafe { text_at(*strings.add(n)) }).collect()
}

/// A name as the rest of the crate writes it.
fn plain(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

pub(crate) fn look_up(name: &str, kind: Kind) -> Result<Answer, NoAnswer> {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut list = List(null_mut());
    // The whole name as it stands, and no question to the other computers of the network.
    let options = DNS_QUERY_TREAT_AS_FQDN | DNS_QUERY_NO_MULTICAST | DNS_QUERY_NO_NETBT;
    // SAFETY: the name ends with a zero and lives for the call, the list is written to a place of ours, and both reserved
    // arguments are null as the documentation asks.
    let code = unsafe { DnsQuery_W(wide.as_ptr(), kind.code(), options, null_mut(), &mut list.0, null_mut()) };
    if code == DNS_ERROR_RCODE_NAME_ERROR {
        return Ok(Answer { exists: false, records: Vec::new() });
    }
    if i32::try_from(code) == Ok(DNS_INFO_NO_RECORDS) {
        return Ok(Answer { exists: true, records: Vec::new() });
    }
    if code != 0 {
        return Err(NoAnswer);
    }
    let mut records = Vec::new();
    // DnsQuery_W gives records with wide strings.
    let mut at = list.0.cast::<DNS_RECORDW>();
    while !at.is_null() && records.len() < MOST_RECORDS {
        // SAFETY: a record of the list, which lives until `list` is dropped.
        let record = unsafe { &*at };
        at = record.pNext;
        // On the way to the record there can be others (a CNAME), and behind it the addresses of the hosts it names.
        if record.wType != kind.code() {
            continue;
        }
        // SAFETY: the type says which member of the union was written; its strings end with a zero and live with the list.
        records.push(unsafe {
            match kind {
                Kind::Txt => Record::Txt(joined(&record.Data.TXT)),
                Kind::Mx => {
                    let data = &record.Data.MX;
                    Record::Mx(Mx { priority: data.wPreference, host: plain(&text_at(data.pNameExchange)) })
                }
                Kind::Srv => {
                    let data = &record.Data.SRV;
                    Record::Srv(Srv { priority: data.wPriority, weight: data.wWeight, port: data.wPort, target: plain(&text_at(data.pNameTarget)) })
                }
            }
        });
    }
    Ok(Answer { exists: true, records })
}
