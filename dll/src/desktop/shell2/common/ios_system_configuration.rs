//! Metadata table of macOS `SystemConfiguration` symbols marked unavailable in the iOS SDK
//! (`API_UNAVAILABLE(ios)`) that networking dependencies (`n0-dns-resolver`, `netdev <= 0.46`) still
//! reference; `shell2/ios/system_configuration.rs` defines the corresponding shims.
//!
//! Shimmed functions return `NULL`, empty `CFArray`/`CFString` (when Rust bindings `expect` non-null),
//! or `kCFNull` for `const CFStringRef` keys (immortal CoreFoundation singleton safe against retain/release
//! by `system-configuration`), causing callers to fall back to public resolvers.

/// What a shimmed symbol answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShimKind {
    /// A function that answers NULL: no store, no value, no name.
    Null,
    /// A function whose Rust binding `expect`s a non-null result: an empty `CFArray` (made with `CFArrayCreate`).
    EmptyArray,
    /// A function whose Rust binding `expect`s a non-null result: an empty `CFString`.
    EmptyString,
    /// A `const CFStringRef` the dependency reads: it holds `kCFNull` (set before `main`).
    Constant,
}

/// One symbol of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShimmedSymbol {
    /// The C name, without the leading underscore of the Mach-O symbol.
    pub name: &'static str,
    /// What it answers.
    pub kind: ShimKind,
    /// The crate that references it on iOS.
    pub user: &'static str,
}

const DNS: &str = "n0-dns-resolver (system-configuration)";
const NETDEV: &str = "netdev <= 0.46";

const fn symbol(name: &'static str, kind: ShimKind, user: &'static str) -> ShimmedSymbol {
    ShimmedSymbol { name, kind, user }
}

/// Sorted table of the 23 shimmed `SystemConfiguration` symbols referenced on iOS.
pub static SHIMMED: [ShimmedSymbol; 23] = [
    symbol("SCDynamicStoreCopyValue", ShimKind::Null, DNS),
    symbol("SCDynamicStoreCreate", ShimKind::Null, NETDEV),
    symbol("SCDynamicStoreCreateWithOptions", ShimKind::Null, DNS),
    symbol("SCDynamicStoreKeyCreateNetworkGlobalEntity", ShimKind::EmptyString, NETDEV),
    symbol("SCDynamicStoreKeyCreateNetworkServiceEntity", ShimKind::EmptyString, NETDEV),
    symbol("SCNetworkInterfaceCopyAll", ShimKind::EmptyArray, NETDEV),
    symbol("SCNetworkInterfaceGetBSDName", ShimKind::Null, NETDEV),
    symbol("SCNetworkInterfaceGetInterfaceType", ShimKind::Null, NETDEV),
    symbol("SCNetworkInterfaceGetLocalizedDisplayName", ShimKind::Null, NETDEV),
    symbol("SCNetworkProtocolGetConfiguration", ShimKind::Null, NETDEV),
    symbol("SCNetworkServiceCopyAll", ShimKind::Null, NETDEV),
    symbol("SCNetworkServiceCopyProtocol", ShimKind::Null, NETDEV),
    symbol("SCNetworkServiceGetInterface", ShimKind::Null, NETDEV),
    symbol("SCNetworkServiceGetName", ShimKind::Null, NETDEV),
    symbol("SCPreferencesCreate", ShimKind::Null, NETDEV),
    symbol("kSCDynamicStoreDomainState", ShimKind::Constant, NETDEV),
    symbol("kSCDynamicStorePropNetPrimaryService", ShimKind::Constant, NETDEV),
    symbol("kSCDynamicStoreUseSessionKeys", ShimKind::Constant, DNS),
    symbol("kSCEntNetDNS", ShimKind::Constant, NETDEV),
    symbol("kSCEntNetIPv4", ShimKind::Constant, NETDEV),
    symbol("kSCNetworkProtocolTypeIPv4", ShimKind::Constant, NETDEV),
    symbol("kSCNetworkProtocolTypeIPv6", ShimKind::Constant, NETDEV),
    symbol("kSCPropNetDNSServerAddresses", ShimKind::Constant, NETDEV),
];

/// The entry of a symbol, by the name the gate prints (a leading underscore, the Mach-O spelling, is allowed).
#[must_use]
pub fn shim_of(name: &str) -> Option<&'static ShimmedSymbol> {
    let name = name.strip_prefix('_').unwrap_or(name);
    SHIMMED.iter().find(|s| s.name == name)
}

/// Whether the shim defines this symbol (so that the symbol gate does not see it as an import).
#[must_use]
pub fn is_shimmed(name: &str) -> bool {
    shim_of(name).is_some()
}

/// The names of the symbols of one kind, in table order.
#[must_use]
pub fn names_of(kind: ShimKind) -> Vec<&'static str> {
    SHIMMED.iter().filter(|s| s.kind == kind).map(|s| s.name).collect()
}

#[cfg(test)]
#[path = "ios_system_configuration_test.rs"]
mod ios_system_configuration_test;
