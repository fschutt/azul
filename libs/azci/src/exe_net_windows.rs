//! No connections for the account of the programs, also not to this machine itself.
//!
//! The firewall of Windows never looks at a connection that a machine makes to itself: with its rule alone a program reached the ssh server of its own
//! machine (seen on Windows Server 2025), and so everything that listens there for people of this machine only. The layer below the firewall does look. Four
//! filters stand there for good: to connect and to be connected to, over IPv4 and IPv6, for the account of the program that runs.
//!
//! It is the second wall: the container (`exe_container_windows`) has no network at all, also where Windows itself connects for a program.

use std::ptr;

use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::{LocalFree, FWP_E_FILTER_NOT_FOUND, FWP_E_SUBLAYER_NOT_FOUND, HANDLE},
        NetworkManagement::WindowsFilteringPlatform::{
            FwpmEngineClose0, FwpmEngineOpen0, FwpmFilterAdd0, FwpmFilterDeleteByKey0, FwpmSubLayerAdd0, FwpmSubLayerDeleteByKey0, FwpmTransactionBegin0, FwpmTransactionCommit0, FWPM_CONDITION_ALE_USER_ID,
            FWPM_FILTER0, FWPM_FILTER_CONDITION0, FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT, FWPM_FILTER_FLAG_PERSISTENT, FWPM_LAYER_ALE_AUTH_CONNECT_V4, FWPM_LAYER_ALE_AUTH_CONNECT_V6,
            FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6, FWPM_SUBLAYER0, FWPM_SUBLAYER_FLAG_PERSISTENT, FWP_ACTION_BLOCK, FWP_BYTE_BLOB, FWP_MATCH_EQUAL,
            FWP_SECURITY_DESCRIPTOR_TYPE,
        },
        Security::{
            Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
            PSECURITY_DESCRIPTOR,
        },
        System::Rpc::RPC_C_AUTHN_WINNT,
    },
};

/// `azci __exe-network as-before`: taking azci off a Windows server starts this as administrator.
pub const VERB: &str = "__exe-network";

const OURS: GUID = GUID::from_u128(0x722f573d_c68f_4eff_94ff_b6a20bae6031);
const FILTERS: [(GUID, GUID); 4] = [
    (GUID::from_u128(0x5ac513e0_0a1e_4bb4_aee4_cfdfbbc6290f), FWPM_LAYER_ALE_AUTH_CONNECT_V4),
    (GUID::from_u128(0xbb65c7ea_fa38_4c11_a7ee_cae0cf72f67f), FWPM_LAYER_ALE_AUTH_CONNECT_V6),
    (GUID::from_u128(0x3f442c06_58a6_40bc_b74d_e958693811cb), FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4),
    (GUID::from_u128(0x6c689b50_1e0f_4006_8ce4_9c462ddf486d), FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6),
];

fn told(code: u32, what: &str) -> Result<(), String> {
    if code == 0 { Ok(()) } else { Err(format!("the network of the programs, {what}: {} ({code:#x})", std::io::Error::from_raw_os_error(code.cast_signed()))) }
}

/// Taking away what is not there is fine.
fn gone(code: u32, what: &str) -> Result<(), String> {
    if [FWP_E_FILTER_NOT_FOUND, FWP_E_SUBLAYER_NOT_FOUND].contains(&code.cast_signed()) { Ok(()) } else { told(code, what) }
}

struct Engine(HANDLE);

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: the handle is open. A change that was not finished is taken back with it.
        unsafe { FwpmEngineClose0(self.0) };
    }
}

struct Rights(PSECURITY_DESCRIPTOR);

impl Drop for Rights {
    fn drop(&mut self) {
        // SAFETY: Windows gave it out, and this value alone gives it back.
        unsafe { LocalFree(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Whether the text is a number of an account such as `S-1-5-21-1-2-3-1001`. It is written into a list of rights, where a `)` would end the entry.
fn is_sid(text: &str) -> bool {
    text.len() < 200 && text.strip_prefix("S-1-").is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
}

pub fn command(args: &[String]) -> Result<(), String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        // also the entry on NUL: this is all that azci changed for its programs beside files and accounts
        ["as-before"] => change(None).and(crate::exe_container_windows::open_nul(false)),
        _ => Err("azci starts this by itself, when it sets up a Windows server".to_string()),
    }
}

/// Closes the network to an account, and opens it to the one before.
pub fn off(account: &str) -> Result<(), String> {
    if is_sid(account) { change(Some(account)) } else { Err("no number of an account".to_string()) }
}

/// In one step: the old filters go, and with an account the new ones stand. After an error the old ones are still there.
fn change(account: Option<&str>) -> Result<(), String> {
    let mut engine: HANDLE = ptr::null_mut();
    // SAFETY: null stands for this machine, for the person who is signed in and for a usual session.
    told(unsafe { FwpmEngineOpen0(ptr::null(), RPC_C_AUTHN_WINNT, ptr::null(), ptr::null(), &raw mut engine) }, "the filters of Windows")?;
    let engine = Engine(engine);
    // SAFETY: the handle is open here and below.
    told(unsafe { FwpmTransactionBegin0(engine.0, 0) }, "the change")?;
    for (key, _) in &FILTERS {
        // SAFETY: the key lives until the call returns.
        gone(unsafe { FwpmFilterDeleteByKey0(engine.0, key) }, "an old filter")?;
    }
    // SAFETY: as above.
    gone(unsafe { FwpmSubLayerDeleteByKey0(engine.0, &OURS) }, "the old place of the filters")?;
    if let Some(account) = account {
        add(&engine, account)?;
    }
    // SAFETY: as above.
    told(unsafe { FwpmTransactionCommit0(engine.0) }, "the end of the change")
}

fn add(engine: &Engine, account: &str) -> Result<(), String> {
    let (mut name, mut about) = (wide("azci: programs of other machines"), wide("No network for the account of the program"));
    let mut place = FWPM_SUBLAYER0 { subLayerKey: OURS, flags: FWPM_SUBLAYER_FLAG_PERSISTENT, weight: u16::MAX, ..Default::default() };
    place.displayData.name = name.as_mut_ptr();
    place.displayData.description = about.as_mut_ptr();
    // SAFETY: the struct and its texts live until the call returns.
    told(unsafe { FwpmSubLayerAdd0(engine.0, &raw const place, ptr::null_mut()) }, "the place of the filters")?;
    let (text, mut list, mut size) = (wide(&format!("O:LSD:(A;;CC;;;{account})")), ptr::null_mut(), 0);
    // SAFETY: the text ends with a zero, and the pointers are to local values.
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &raw mut list, &raw mut size) } == 0 {
        return Err(format!("the network of the programs, the account {account}: {}", std::io::Error::last_os_error()));
    }
    let list = Rights(list);
    let mut who = FWP_BYTE_BLOB { size, data: list.0.cast() };
    let mut only = FWPM_FILTER_CONDITION0 { fieldKey: FWPM_CONDITION_ALE_USER_ID, matchType: FWP_MATCH_EQUAL, ..Default::default() };
    only.conditionValue.r#type = FWP_SECURITY_DESCRIPTOR_TYPE;
    only.conditionValue.Anonymous.sd = &raw mut who;
    for (key, layer) in FILTERS {
        let mut filter = FWPM_FILTER0 {
            filterKey: key,
            flags: FWPM_FILTER_FLAG_PERSISTENT | FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT,
            layerKey: layer,
            subLayerKey: OURS,
            numFilterConditions: 1,
            filterCondition: &raw mut only,
            ..Default::default()
        };
        filter.displayData.name = name.as_mut_ptr();
        filter.displayData.description = about.as_mut_ptr();
        filter.action.r#type = FWP_ACTION_BLOCK;
        // SAFETY: the struct and all that it points to live until the call returns.
        told(unsafe { FwpmFilterAdd0(engine.0, &raw const filter, ptr::null_mut(), ptr::null_mut()) }, "a filter")?;
    }
    Ok(())
}
