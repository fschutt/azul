//! What init reads from the network, the kernel and the disks, parsed without I/O: DHCP replies,
//! SNTP answers, `/dev/kmsg` records, the XFS and FAT labels of a superblock, `/proc/self/mounts`,
//! the first line of an HTTP answer and s3d's log lines. Every function takes bytes or text and
//! returns a value or `None`, and none of them can panic on any input. The property tests below
//! check that, and so does the fuzz target `iso/fuzz/fuzz_targets/init_parse.rs`, which includes
//! this file as it is. That is why it uses only std and no `crate::` paths.

use std::net::Ipv4Addr;

/// The DHCP magic cookie (RFC 2131 §3).
pub const DHCP_MAGIC: [u8; 4] = [99, 130, 83, 99];

/// A DHCP lease as init applies it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    /// The address leased to the node (`yiaddr`). In an offer or an ack it is a unicast address.
    pub addr: Ipv4Addr,
    /// The subnet mask (option 1). /24 when the server sends none, or one that is not contiguous.
    pub mask: Ipv4Addr,
    /// The default gateway (option 3), if it is a unicast address. `apply_lease` routes via it.
    pub router: Option<Ipv4Addr>,
    /// The DNS resolvers (option 6), unicast ones only. Used when node.toml names none.
    pub dns: Vec<Ipv4Addr>,
    /// The DHCP server (option 54). A renewal asks it directly; without it the node rebinds by
    /// broadcast.
    pub server: Option<Ipv4Addr>,
    /// The lease time (option 51); 3600 s when the server sends none. The renewal thread times T1
    /// and T2 from it.
    pub lease: azlin_proto::units::Secs,
}

fn ip4(b: &[u8]) -> Option<Ipv4Addr> {
    match b {
        [a, b, c, d, ..] => Some(Ipv4Addr::new(*a, *b, *c, *d)),
        _ => None,
    }
}

/// An address a host may have or talk to: not 0/8, loopback, multicast, 240/4 or broadcast.
pub fn unicast_v4(a: Ipv4Addr) -> bool {
    let [first, ..] = a.octets();
    !(first == 0 || a.is_loopback() || a.is_multicast() || first >= 240)
}

/// A netmask of 1..32 leading ones and nothing else.
pub fn contiguous_mask(m: Ipv4Addr) -> bool {
    let m = u32::from(m);
    m != 0 && m.leading_ones() + m.trailing_zeros() == 32
}

/// A DHCP BOOTREPLY for `xid`: the message type (option 53; 2 offer, 5 ack, 6 nak) and the lease.
pub fn dhcp_reply(buf: &[u8], xid: u32) -> Option<(u8, Lease)> {
    if buf.len() < 240
        || buf.first() != Some(&2)
        || buf.get(4..8)? != xid.to_be_bytes()
        || buf.get(236..240)? != DHCP_MAGIC
    {
        return None;
    }
    let addr = ip4(buf.get(16..20)?)?;
    let mut lease = Lease {
        addr,
        mask: Ipv4Addr::new(255, 255, 255, 0),
        router: None,
        dns: vec![],
        server: None,
        lease: azlin_proto::units::Secs::hours(1),
    };
    let mut kind = 0;
    let mut i = 240usize;
    while let (Some(&code), Some(&len)) = (buf.get(i), buf.get(i + 1)) {
        if code == 255 {
            break;
        }
        if code == 0 {
            i += 1;
            continue;
        }
        let len = len as usize;
        let v = buf.get(i + 2..i + 2 + len)?;
        match code {
            53 => kind = v.first().copied().unwrap_or(0),
            1 => {
                if let Some(m) = ip4(v).filter(|m| contiguous_mask(*m)) {
                    lease.mask = m;
                }
            }
            3 => lease.router = ip4(v).filter(|r| unicast_v4(*r)).or(lease.router),
            6 => {
                lease.dns = v
                    .chunks(4)
                    .filter_map(ip4)
                    .filter(|d| unicast_v4(*d))
                    .collect()
            }
            51 => {
                if let Some(s) = v.get(0..4).and_then(|b| <[u8; 4]>::try_from(b).ok()) {
                    lease.lease = azlin_proto::units::Secs::new(u64::from(u32::from_be_bytes(s)));
                }
            }
            54 => lease.server = ip4(v).or(lease.server),
            _ => {}
        }
        i += 2 + len;
    }
    // an offer or ack must name an address a host can have; a NAK names none
    if matches!(kind, 2 | 5) && !unicast_v4(lease.addr) {
        return None;
    }
    Some((kind, lease))
}

/// A DHCP request from `mac`: DISCOVER (`kind` 1) or REQUEST (3), asking for options 1, 3, 6, 51.
pub fn dhcp_request(
    xid: u32,
    mac: [u8; 6],
    kind: u8,
    requested: Option<Ipv4Addr>,
    server: Option<Ipv4Addr>,
) -> Vec<u8> {
    dhcp_packet(
        xid,
        mac,
        kind,
        Ipv4Addr::UNSPECIFIED,
        true,
        requested,
        server,
    )
}

/// A DHCPREQUEST that renews or rebinds a lease (RFC 2131 §4.3.2, §4.4.5): `ciaddr` is the
/// address held, no requested address (option 50) and no server identifier (option 54), the
/// broadcast flag off (the answer comes to `ciaddr`). Renewing sends it to the lease's server,
/// rebinding to everyone.
pub fn dhcp_renew_request(xid: u32, mac: [u8; 6], ciaddr: Ipv4Addr) -> Vec<u8> {
    dhcp_packet(xid, mac, 3, ciaddr, false, None, None)
}

/// A BOOTREQUEST of DHCP message type `kind`.
fn dhcp_packet(
    xid: u32,
    mac: [u8; 6],
    kind: u8,
    ciaddr: Ipv4Addr,
    broadcast: bool,
    requested: Option<Ipv4Addr>,
    server: Option<Ipv4Addr>,
) -> Vec<u8> {
    let mut p = Vec::with_capacity(300);
    p.extend_from_slice(&[1, 1, 6, 0]); // BOOTREQUEST, ethernet, hlen 6, hops
    p.extend_from_slice(&xid.to_be_bytes());
    // secs, flags (the broadcast bit: no address to answer to yet)
    p.extend_from_slice(&[0, 0, if broadcast { 0x80 } else { 0 }, 0]);
    p.extend_from_slice(&ciaddr.octets());
    p.extend_from_slice(&[0; 12]); // yiaddr, siaddr, giaddr
    p.extend_from_slice(&mac);
    p.extend_from_slice(&[0; 10]); // the rest of chaddr
    p.extend_from_slice(&[0; 192]); // sname, file
    p.extend_from_slice(&DHCP_MAGIC);
    p.extend_from_slice(&[53, 1, kind]);
    if let Some(r) = requested {
        p.extend_from_slice(&[50, 4]);
        p.extend_from_slice(&r.octets());
    }
    if let Some(s) = server {
        p.extend_from_slice(&[54, 4]);
        p.extend_from_slice(&s.octets());
    }
    p.extend_from_slice(&[55, 4, 1, 3, 6, 51]);
    p.extend_from_slice(&[12, 5, b'a', b'z', b'l', b'i', b'n']);
    p.push(255);
    p
}

/// Seconds between the NTP epoch (1900) and the Unix epoch.
pub const NTP_UNIX_OFFSET: i64 = 2_208_988_800;

/// 2026-01-01T00:00:00Z: no clock of a node is earlier, so an answer that says so is wrong.
pub const TIME_FLOOR: i64 = 1_767_225_600;

/// An SNTP client request (mode 3, version 4) whose transmit timestamp is `transmit`.
pub fn sntp_request(transmit: u64) -> [u8; 48] {
    let mut pkt = [0u8; 48];
    if let Some(b) = pkt.first_mut() {
        *b = 0x23; // LI 0, version 4, client
    }
    if let Some(t) = pkt.get_mut(40..48) {
        t.copy_from_slice(&transmit.to_be_bytes());
    }
    pkt
}

/// One NTP era: the 32-bit seconds wrap on 2036-02-07.
const NTP_ERA: i64 = 1 << 32;
/// The first sync of a boot refuses an answer this far from a clock that looks sane (a dead RTC
/// battery reads 1970 or the firmware's build date: before [`local_floor`], so then any answer
/// counts): two days. A sane RTC drifts by seconds. The window was a year, and every reboot, every
/// kexec hand-over and every panic re-exec starts a sync as "the first of the boot", so whoever
/// controlled the node's plain-UDP DNS or sat on its path at boot supplied all the agreeing
/// servers and walked the clock forward up to a year per boot - and leader retention purges what the
/// clock calls old at its first hourly tick (X-DELTA-NODE-INIT-16).
///
/// A server that no map has named yet has no such data, and its clock may be moved by more ([`Step::BeforeTheJoin`]).
const SANE_WINDOW_SECS: u64 = 2 * 86_400;
/// How long after [`TIME_FLOOR`] a build date still means something (thirty years): a date further
/// out is a build machine with a wrong clock, and a floor in the future would call every honest
/// clock dead.
const BUILD_DATE_SPAN: azlin_proto::units::Secs = azlin_proto::units::Secs::hours(30 * 365 * 24);

/// The earliest time a node's clock can honestly read: [`TIME_FLOOR`], raised to the day this
/// release was built when the build says it (`SOURCE_DATE_EPOCH`, which the image build sets to the
/// commit's time; a build without it, and every test, uses the constant). A clock before it is a
/// dead RTC - a battery that lost its time resets it to the firmware's date, which is before the
/// image was made - and takes any plausible answer. The constant alone stopped telling these apart
/// as time went on: from 2027 an RTC reset to a 2026 firmware date read above it and was out of
/// every window, and never corrected (X-DELTA-NODE-INIT-16).
pub(super) fn local_floor() -> i64 {
    #[cfg(test)]
    {
        TIME_FLOOR
    }
    #[cfg(not(test))]
    {
        floor_from(option_env!("SOURCE_DATE_EPOCH"))
    }
}

/// [`local_floor`] for a build that says `build` (its `SOURCE_DATE_EPOCH`, if any): a date before
/// [`TIME_FLOOR`] or more than [`BUILD_DATE_SPAN`] after it, or one that is no number, says nothing.
fn floor_from(build: Option<&str>) -> i64 {
    build
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|b| (TIME_FLOOR..TIME_FLOOR + BUILD_DATE_SPAN.to_i64()).contains(b))
        .unwrap_or(TIME_FLOOR)
}
/// How far from the clock an answer may be once SNTP has set it in this boot: an hour. A clock
/// drifts by seconds in the 30 minutes between two syncs; a bigger step is a falseticker or an
/// attacker, and each sync stepped from the clock the one before had moved, so the one window of
/// a year let an on-path attacker walk the clock a year a time (REVIEW28 B7-7).
pub const MAX_RUNNING_STEP: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);

/// Which rule judges an SNTP answer against the local clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// No map of a cluster has named this server yet, so it holds no data that a wrong clock could call old. The clock may be wrong by any time: a new
    /// computer whose clock was never set, or one that lay in a store room for a year with an empty battery.
    BeforeTheJoin,
    /// SNTP has not set the clock yet in this boot: a clock below [`local_floor`] (a dead RTC)
    /// takes any plausible time, a clock that looks sane one within two days.
    Boot,
    /// SNTP set the clock in this boot: an answer more than [`MAX_RUNNING_STEP`] away is refused.
    Running,
}

impl Step {
    /// How far from a sane clock an answer may be under this rule. None: any time counts.
    pub const fn window(self) -> Option<azlin_proto::units::Secs> {
        match self {
            Step::BeforeTheJoin => None,
            Step::Boot => Some(azlin_proto::units::Secs::new(SANE_WINDOW_SECS)),
            Step::Running => Some(MAX_RUNNING_STEP),
        }
    }
}
/// Why an SNTP answer is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SntpReject {
    /// Not the answer to our request, or not a good one (the words say which).
    Bad(&'static str),
    /// A good answer whose time (Unix seconds) is further from the clock than the [`Step`] allows.
    TooFar { theirs: i64 },
}

impl std::fmt::Display for SntpReject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SntpReject::Bad(why) => f.write_str(why),
            SntpReject::TooFar { theirs } => write!(f, "{theirs} is too far from the clock"),
        }
    }
}

/// The two times in an answer as they stand there: seconds since 1900 in the upper 32 bits, parts of a second in the lower ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamps {
    /// When the server got the request. 0: it does not say.
    pub received: u64,
    /// When it sent the answer.
    pub transmit: u64,
}

/// The times in the SNTP answer to the request that carried `sent`. Whether the clock may follow them is a second question ([`Stamps::judged`]): the program that
/// reads the packet has no clock that counts.
///
/// # Errors
/// It is not the answer to this request, or the server says itself that it has no good time.
pub fn sntp_stamps(buf: &[u8], sent: u64) -> Result<Stamps, SntpReject> {
    let bad = SntpReject::Bad;
    let head = buf.get(0..48).ok_or(bad("short reply"))?;
    let (Some(&flags), Some(&stratum)) = (head.first(), head.get(1)) else {
        return Err(bad("short reply"));
    };
    let (leap, version, mode) = (flags >> 6, (flags >> 3) & 7, flags & 7);
    if leap == 3 {
        return Err(bad("the server is not synchronised (leap indicator 3)"));
    }
    if !(1..=4).contains(&version) {
        return Err(bad("not an NTP version 1-4 answer"));
    }
    if mode != 4 {
        return Err(bad("not a server answer (mode)"));
    }
    if stratum == 0 {
        return Err(bad("kiss-o'-death"));
    }
    if stratum > 15 {
        return Err(bad("the server is not synchronised (stratum)"));
    }
    let word = |at: usize| {
        head.get(at..at + 8)
            .and_then(|b| <[u8; 8]>::try_from(b).ok())
            .map(u64::from_be_bytes)
    };
    if word(24) != Some(sent) {
        return Err(bad("not the answer to our request (originate timestamp)"));
    }
    let (Some(received), Some(transmit)) = (word(32), word(40)) else {
        return Err(bad("short reply"));
    };
    Ok(Stamps { received, transmit })
}

impl Stamps {
    /// When the server took our request and when it sent its answer, in Unix nanoseconds, when the clock, which says `local` (Unix seconds), may follow that by
    /// the rule `step`. The fraction of the second counts too: without it (ARCH27 K8-7) every node ran up to a second behind. A server that leaves its receive
    /// time out gives its transmit time for both.
    ///
    /// # Errors
    /// There is no transmit time, or it is too far away.
    pub fn judged(self, local: i64, step: Step) -> Result<(i128, i128), SntpReject> {
        if self.transmit == 0 {
            return Err(SntpReject::Bad("no transmit time"));
        }
        let transmit = ntp_unix_nanos(self.transmit);
        let theirs = whole_secs(transmit);
        let off = theirs.abs_diff(local);
        let too_far = match step {
            Step::BeforeTheJoin => false,
            Step::Boot => local >= local_floor() && off >= SANE_WINDOW_SECS,
            Step::Running => off > MAX_RUNNING_STEP.get(),
        };
        if too_far {
            return Err(SntpReject::TooFar { theirs });
        }
        let received = match self.received {
            0 => transmit,
            said => ntp_unix_nanos(said),
        };
        Ok((received.min(transmit), transmit))
    }
}

/// The server's transmit time (Unix seconds) of an SNTP answer to the request that carried
/// `sent`, judged against the local clock `local` by the rule `step` names.
pub fn sntp_reply(buf: &[u8], sent: u64, local: i64, step: Step) -> Result<i64, SntpReject> {
    sntp_reply_times(buf, sent, local, step).map(|(_, transmit)| whole_secs(transmit))
}

/// The seconds of a time in Unix nanoseconds.
fn whole_secs(nanos: i128) -> i64 {
    i64::try_from(nanos.div_euclid(NANOS)).unwrap_or(i64::MAX)
}

/// Nanoseconds in a second.
pub const NANOS: i128 = 1_000_000_000;

/// An NTP timestamp (seconds since 1900 in the high 32 bits, the fraction of a second in the low
/// 32) in Unix nanoseconds.
pub fn ntp_unix_nanos(ts: u64) -> i128 {
    let mut secs = i128::from(ts >> 32) - i128::from(NTP_UNIX_OFFSET);
    if secs < i128::from(TIME_FLOOR) {
        // before 2026 cannot be: the seconds wrapped (era 1, from 2036-02-07)
        secs += i128::from(NTP_ERA);
    }
    secs * NANOS + ((i128::from(ts & 0xffff_ffff) * NANOS) >> 32)
}

/// [`sntp_stamps`] and [`Stamps::judged`] in one: for a test, and for whoever trusts the packet as much as itself.
pub fn sntp_reply_times(
    buf: &[u8],
    sent: u64,
    local: i64,
    step: Step,
) -> Result<(i128, i128), SntpReject> {
    sntp_stamps(buf, sent)?.judged(local, step)
}

/// The time the answer arrived, in Unix nanoseconds: the server's transmit time plus half of the
/// round trip's network part (the round trip `rtt`, on a monotonic clock, less the server's time
/// between taking the request and answering). RFC 4330's delay correction, measured locally: our
/// request's transmit field carries a random cookie, not a time (ARCH27 K8-7: without it the
/// clock was set a half round trip behind as well).
pub fn answer_time(received: i128, transmit: i128, rtt: std::time::Duration) -> i128 {
    let rtt = i128::try_from(rtt.as_nanos()).unwrap_or(i128::MAX);
    let server = transmit.saturating_sub(received).max(0);
    let network = rtt.saturating_sub(server).max(0);
    transmit.saturating_add(network / 2)
}

/// One `/dev/kmsg` record: `<prio>,<seq>,<usec>,<flags>[,...];<message>` and continuation lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KmsgRecord<'a> {
    /// The syslog level, 0 (emerg) .. 7 (debug).
    pub level: u8,
    /// The syslog facility: 0 for the kernel, at least 1 for lines written from userspace
    /// ([`KmsgRecord::from_kernel`]).
    pub facility: u32,
    /// Microseconds since boot.
    pub usec: u64,
    /// The text, without the continuation lines.
    pub message: &'a str,
}

impl KmsgRecord<'_> {
    /// Whether the kernel wrote the line. The kernel gives every line written from userspace
    /// (init's own among them) a facility of at least 1, so the facility tells them apart
    /// whatever the text says.
    pub fn from_kernel(&self) -> bool {
        self.facility == 0
    }
}

pub fn kmsg_record(record: &str) -> Option<KmsgRecord<'_>> {
    // continuation lines (" SUBSYSTEM=...") follow the first newline
    let first = record.split('\n').next()?;
    let (head, message) = first.split_once(';')?;
    let mut f = head.split(',');
    let prio: u32 = f.next()?.parse().ok()?;
    // the sequence number: nothing needs it, but a record without one is no record
    f.next()?.parse::<u64>().ok()?;
    let usec: u64 = f.next()?.parse().ok()?;
    Some(KmsgRecord {
        level: (prio & 7) as u8,
        facility: prio >> 3,
        usec,
        message,
    })
}

/// The XFS label (`sb_fname`, 12 bytes at offset 108) of a superblock that starts with `XFSB`.
pub fn xfs_label(sb: &[u8]) -> Option<String> {
    if sb.get(0..4)? != b"XFSB" {
        return None;
    }
    let name: Vec<u8> = sb
        .get(108..120)?
        .iter()
        .copied()
        .take_while(|b| *b != 0)
        .collect();
    Some(String::from_utf8_lossy(&name).to_string())
}

/// The volume label of a FAT boot sector (FAT12/16 at 43, FAT32 at 71), trimmed.
pub fn fat_label(bs: &[u8]) -> Option<String> {
    if bs.get(510..512)? != [0x55, 0xAA] {
        return None;
    }
    let reserved = bs.get(0x0e..0x10)?;
    let fat16_size = bs.get(0x16..0x18)?;
    let fat32 = reserved != [0, 0] && fat16_size == [0, 0];
    let off = if fat32 { 71 } else { 43 };
    let label = String::from_utf8_lossy(bs.get(off..off + 11)?)
        .trim()
        .to_string();
    (!label.is_empty() && bs.get(off - 5) == Some(&0x29)).then_some(label)
}

/// Whether `label` may name a data disk: it becomes `/data/<label>` and comes from a superblock or
/// from s3d's `umount-<label>` request. The rule is `azlin_proto::node_toml::labels::DataLabel`'s.
pub fn valid_data_label(label: &str) -> bool {
    azlin_proto::node_toml::labels::DataLabel::parse(label).is_some()
}

/// Bytes at each end of a whole disk that [`is_blank`] looks at: one definition, held by
/// `azlin_proto::node_toml::labels::BLANK_HEAD` for init and the rescue script alike.
pub const BLANK_HEAD: usize = azlin_proto::node_toml::labels::BLANK_HEAD.to_usize();

/// Whether `end` (a disk's first or last [`BLANK_HEAD`] bytes) reads blank: all zero. A shorter
/// read is not enough to tell.
pub fn is_blank(end: &[u8]) -> bool {
    azlin_proto::node_toml::labels::end_is_blank(end)
}

/// Whether a whole disk is blank: its first AND its last [`BLANK_HEAD`] bytes are zero (the rule
/// of `azlin_proto::node_toml::labels::disk_is_blank`, init's and the rescue script's alike).
/// REVIEW28 X-AR4-5: init looked at the first 64 KiB alone, the script at both ends, so a disk
/// with a backup GPT, ZFS or md metadata at its end was blank to one and not to the other.
pub fn disk_is_blank(head: &[u8], tail: &[u8]) -> bool {
    azlin_proto::node_toml::labels::disk_is_blank(head, tail)
}

/// A whole disk's kernel name: `sd<letters>`, `vd<letters>` or `nvme<n>n<n>`; never a partition
/// (`sda1`, `nvme0n1p1`) or a path.
pub fn whole_disk_name(name: &str) -> bool {
    azlin_proto::node_toml::labels::is_whole_disk_name(name)
}

/// Whether `/proc/self/mounts` (`mounts`) lists a mount at `target` (of type `fstype`, if given).
pub fn mounts_lists(mounts: &str, target: &str, fstype: Option<&str>) -> bool {
    mounts.lines().any(|l| {
        let mut f = l.split_whitespace();
        let (_, at, ty) = (f.next(), f.next(), f.next());
        at == Some(target) && fstype.is_none_or(|t| ty == Some(t))
    })
}

/// The device mounted at `target`, from `/proc/self/mounts` (the last mount there wins).
pub fn mount_source<'a>(mounts: &'a str, target: &str) -> Option<&'a str> {
    mounts.lines().rev().find_map(|l| {
        let mut f = l.split_whitespace();
        let (src, at) = (f.next()?, f.next()?);
        (at == target).then_some(src)
    })
}

/// The data disks mounted already (`/proc/self/mounts`): `/data/<label>` with a data label, in
/// label order. After init re-executed itself, these are the disks s3d keeps.
pub fn data_mounts(mounts: &str) -> Vec<String> {
    let mut out: Vec<String> = mounts
        .lines()
        .filter_map(|l| {
            let at = l.split_whitespace().nth(1)?;
            let label = at.strip_prefix("/data/")?;
            valid_data_label(label).then(|| at.to_string())
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The kernel names (`sdb`, not `/dev/sdb`) of the devices the data disks are mounted from
/// (`/proc/self/mounts`): those behind `/data/<label>` with a data label, in name order. Which of
/// two devices that carry one label is the mounted one (X-DELTA-NODE-INIT-13).
pub fn data_mount_devices(mounts: &str) -> Vec<String> {
    let mut out: Vec<String> = mounts
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (src, at) = (f.next()?, f.next()?);
            let label = at.strip_prefix("/data/")?;
            if !valid_data_label(label) {
                return None;
            }
            src.strip_prefix("/dev/").map(String::from)
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether `ev` (a `struct input_event`: a 16-byte timeval on 64-bit, type, code, value) is a press
/// of the power key (EV_KEY, KEY_POWER, value 1).
pub fn power_key_pressed(ev: &[u8]) -> bool {
    let word = |at: usize| ev.get(at..at + 2).and_then(|b| <[u8; 2]>::try_from(b).ok());
    let (Some(typ), Some(code), Some(value)) = (
        word(16).map(u16::from_ne_bytes),
        word(18).map(u16::from_ne_bytes),
        ev.get(20..24)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .map(i32::from_ne_bytes),
    ) else {
        return false;
    };
    typ == 1 && code == 116 && value == 1
}

/// A node.toml `[[net]] addr` entry: `203.0.113.10/32`, `2a01:4f8::2/64`, or an address alone.
pub fn static_addr(entry: &str) -> Result<(std::net::IpAddr, u8), String> {
    let (ip, prefix) = match entry.trim().split_once('/') {
        Some((ip, p)) => (ip, Some(p)),
        None => (entry.trim(), None),
    };
    let ip: std::net::IpAddr = ip
        .parse()
        .map_err(|_| format!("{entry:?} is not an address"))?;
    let max = if ip.is_ipv6() { 128 } else { 32 };
    let prefix = match prefix {
        // an address alone: the host route for IPv4, the usual /64 for IPv6
        None => max.min(64),
        Some(p) => p
            .parse::<u8>()
            .ok()
            .filter(|p| *p <= max)
            .ok_or_else(|| format!("{entry:?}: the prefix is not 0..{max}"))?,
    };
    Ok((ip, prefix))
}

/// The body of an HTTP/1.x answer whose status is 200.
pub fn http_ok_body(resp: &[u8]) -> Option<&[u8]> {
    let end = resp.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(resp.get(..end)?).ok()?;
    let status = head.lines().next()?;
    if !status.starts_with("HTTP/1.") || !status.contains(" 200 ") {
        return None;
    }
    resp.get(end + 4..)
}

/// A partition as a boot entry's device path names it (its hard-drive node, UEFI 2.10 section
/// 10.3.5.1): the partition's number and its place on the disk, in the firmware's logical blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootedPartition {
    /// The partition number (1 for the first).
    pub number: u32,
    /// The first logical block of the partition.
    pub first_block: u64,
    /// The partition's length in logical blocks.
    pub blocks: u64,
}

/// The GUID of the UEFI global variables, the suffix of the file name of `BootCurrent` and
/// `Boot<n>` in efivarfs.
pub const EFI_GLOBAL_GUID: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";

/// The efivarfs file of `BootCurrent`.
pub fn efi_boot_current_file() -> String {
    format!("BootCurrent-{EFI_GLOBAL_GUID}")
}

/// The efivarfs file of boot entry `number` (`Boot0001-<guid>`: four upper-case hex digits).
pub fn efi_boot_entry_file(number: u16) -> String {
    format!("Boot{number:04X}-{EFI_GLOBAL_GUID}")
}

fn le_u16(b: &[u8], from: usize) -> Option<u16> {
    let w = b.get(from..from.checked_add(2)?)?;
    Some(u16::from_le_bytes([*w.first()?, *w.get(1)?]))
}

fn le_u32(b: &[u8], from: usize) -> Option<u32> {
    let w = b.get(from..from.checked_add(4)?)?;
    Some(u32::from_le_bytes([
        *w.first()?,
        *w.get(1)?,
        *w.get(2)?,
        *w.get(3)?,
    ]))
}

fn le_u64(b: &[u8], from: usize) -> Option<u64> {
    let lo = le_u32(b, from)?;
    let hi = le_u32(b, from.checked_add(4)?)?;
    Some(u64::from(lo) | (u64::from(hi) << 32))
}

/// The data of a variable read from efivarfs: the file starts with the variable's four bytes of
/// attributes.
fn efivar_data(file: &[u8]) -> Option<&[u8]> {
    file.get(4..)
}

/// `BootCurrent`: the number of the boot entry the firmware started (a `u16` after the attributes).
pub fn efi_boot_current(file: &[u8]) -> Option<u16> {
    le_u16(efivar_data(file)?, 0)
}

/// The device path node type of the media nodes, and the subtype of a hard-drive node.
const NODE_MEDIA: u8 = 0x04;
const NODE_HARD_DRIVE: u8 = 0x01;
/// The type of the end nodes that close a device path.
const NODE_END: u8 = 0x7f;
/// A hard-drive node: header (4), partition number (4), first block (8), blocks (8), signature (16),
/// partition format (1), signature type (1).
const HARD_DRIVE_NODE_LEN: usize = 42;

/// The partition a boot entry (`Boot<n>` read from efivarfs) starts from: its first hard-drive node.
/// An entry is an `EFI_LOAD_OPTION`: attributes (u32), the length of the file path list (u16), the
/// description (UTF-16, NUL-terminated), the file path list (device path nodes: type, subtype,
/// length u16 including these four bytes) and optional data. None when the entry names no
/// hard-drive partition (a network or optical boot, a path of another shape) or does not parse:
/// the caller takes that as "not known" and keeps its own choice.
pub fn efi_boot_partition(file: &[u8]) -> Option<BootedPartition> {
    let entry = efivar_data(file)?;
    let list_len = usize::from(le_u16(entry, 4)?);
    // the description: UTF-16 units to a NUL
    let mut pos = 6usize;
    loop {
        let unit = le_u16(entry, pos)?;
        pos = pos.checked_add(2)?;
        if unit == 0 {
            break;
        }
    }
    let list = entry.get(pos..pos.checked_add(list_len)?)?;
    let mut off = 0usize;
    loop {
        let kind = *list.get(off)?;
        let sub = *list.get(off.checked_add(1)?)?;
        let len = usize::from(le_u16(list, off.checked_add(2)?)?);
        if kind == NODE_END {
            return None;
        }
        // a node shorter than its own header would never advance
        if len < 4 {
            return None;
        }
        if kind == NODE_MEDIA && sub == NODE_HARD_DRIVE {
            if len < HARD_DRIVE_NODE_LEN {
                return None;
            }
            let node = list.get(off..off.checked_add(len)?)?;
            return Some(BootedPartition {
                number: le_u32(node, 4)?,
                first_block: le_u64(node, 8)?,
                blocks: le_u64(node, 16)?,
            });
        }
        off = off.checked_add(len)?;
    }
}

/// The level of one of s3d's stdout / stderr lines (`<rfc3339> <LEVEL> ...`, util/logging.rs), a
/// panic message being an error.
pub fn s3d_level(line: &str) -> &'static str {
    // the mark of a panic: `azinit::util::logging::PANIC_MARK`, which the chaos harness scans the
    // nodes' logs for; this file is included by the fuzz crate and names no crate path outside its
    // tests, so the literal is held here and `the_panic_mark_...` below pairs it with the constant
    if line.contains(" panicked at ") || line.starts_with("error: ") {
        return "error";
    }
    match line.split_whitespace().nth(1) {
        Some("ERROR") => "error",
        Some("WARN") => "warn",
        Some("DEBUG") | Some("TRACE") => "debug",
        _ => "info",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The label a new data disk gets (s3d picks it, init checks it): the lowest free one.
    fn next_data_label(used: &[String]) -> Option<String> {
        azlin_proto::node_toml::labels::lowest_free_of(used).map(|l| l.to_string())
    }

    /// REVIEW28 T2-N1: the fuzz target `init_parse` includes this file by `#[path]` as a module
    /// of the fuzz crate, where `crate::s3d` does not exist; a re-export of s3d's
    /// `next_data_label` here (added 10-17) made the target fail with E0432 for weeks. Outside its
    /// tests the file names no `crate::` or `super::` path (its tests import what they need).
    #[test]
    fn t2_n1_the_file_the_fuzz_target_includes_uses_no_crate_path() {
        use azlin_proto::pins::source::Tok;
        // read through the lexer (comments and test items blanked, a string is no path), not as text
        let code = azlin_proto::pins::gate::code(include_str!("parse.rs"));
        let toks = azlin_proto::pins::source::lex(&code);
        let crate_paths: Vec<&str> = toks
            .windows(3)
            .filter_map(|w| match (&w[0], &w[1], &w[2]) {
                (Tok::Ident(first), Tok::Punct(':'), Tok::Punct(':'))
                    if first == "crate" || first == "super" =>
                {
                    Some(first.as_str())
                }
                _ => None,
            })
            .collect();
        assert!(
            crate_paths.is_empty(),
            "parse.rs is included by the fuzz crate: std and azlin_proto only ({crate_paths:?})"
        );
        // the reader finds what it is there to find
        let planted = azlin_proto::pins::gate::code("fn a() { let _ = crate::s3d::x(); }");
        assert!(azlin_proto::pins::source::lex(&planted)
            .windows(3)
            .any(|w| w[0].is_ident("crate") && w[1].is_punct(':') && w[2].is_punct(':')));
    }

    /// xorshift64*: the property tests' inputs, the same on every run.
    struct Rng(u64);
    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn bytes(&mut self, max: usize) -> Vec<u8> {
            let n = (self.next_u64() % (max as u64 + 1)) as usize;
            (0..n).map(|_| self.next_u64() as u8).collect()
        }
    }

    fn reply(xid: u32, yiaddr: [u8; 4], options: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; 240];
        p[0] = 2;
        p[4..8].copy_from_slice(&xid.to_be_bytes());
        p[16..20].copy_from_slice(&yiaddr);
        p[236..240].copy_from_slice(&DHCP_MAGIC);
        p.extend_from_slice(options);
        p
    }

    #[test]
    fn a_dhcp_ack_gives_its_lease() {
        // option 51 carries a day (0x00015180), not the default hour, so a lease read without it
        // shows (TESTREVIEW27 parse.rs:493)
        let opts = [
            53, 1, 5, 1, 4, 255, 255, 255, 0, 3, 4, 10, 0, 2, 2, 6, 8, 10, 0, 2, 3, 9, 9, 9, 9, 51,
            4, 0, 1, 0x51, 0x80, 54, 4, 10, 0, 2, 2, 255,
        ];
        let (kind, lease) = dhcp_reply(&reply(7, [10, 0, 2, 15], &opts), 7).expect("an ack");
        assert_eq!(kind, 5);
        assert_eq!(lease.addr, Ipv4Addr::new(10, 0, 2, 15));
        assert_eq!(lease.mask, Ipv4Addr::new(255, 255, 255, 0));
        assert_eq!(lease.router, Some(Ipv4Addr::new(10, 0, 2, 2)));
        assert_eq!(
            lease.dns,
            vec![Ipv4Addr::new(10, 0, 2, 3), Ipv4Addr::new(9, 9, 9, 9)]
        );
        assert_eq!(lease.lease.get(), 86_400);
        assert_eq!(lease.server, Some(Ipv4Addr::new(10, 0, 2, 2)));
        // without option 51: the hour by default; a lease of 0 is read as given (the renewal
        // asks for a new one at once, its tries at least 10 s apart)
        let (_, none) = dhcp_reply(&reply(7, [10, 0, 2, 15], &[53, 1, 5, 255]), 7).expect("an ack");
        assert_eq!(none.lease.get(), 3600);
        let (_, zero) = dhcp_reply(
            &reply(7, [10, 0, 2, 15], &[53, 1, 5, 51, 4, 0, 0, 0, 0, 255]),
            7,
        )
        .expect("an ack");
        assert_eq!(zero.lease.get(), 0);
        // a cut option 51 keeps the default
        let (_, cut) = dhcp_reply(&reply(7, [10, 0, 2, 15], &[53, 1, 5, 51, 2, 0, 1, 255]), 7)
            .expect("an ack");
        assert_eq!(cut.lease.get(), 3600);
        assert_eq!(
            dhcp_reply(&reply(7, [10, 0, 2, 15], &opts), 8),
            None,
            "another xid"
        );
    }

    #[test]
    fn an_offer_of_an_address_that_is_not_one_hosts_use_is_refused() {
        for bad in [
            [0, 0, 0, 0],
            [255, 255, 255, 255],
            [224, 0, 0, 1],
            [127, 0, 0, 1],
            [0, 1, 2, 3],
        ] {
            for kind in [2u8, 5] {
                let r = reply(1, bad, &[53, 1, kind, 255]);
                assert_eq!(dhcp_reply(&r, 1), None, "{bad:?} in a type {kind} reply");
            }
        }
        // a NAK carries no address and is still a NAK
        let nak = reply(1, [0, 0, 0, 0], &[53, 1, 6, 255]);
        assert_eq!(dhcp_reply(&nak, 1).map(|(k, _)| k), Some(6));
    }

    #[test]
    fn a_router_or_resolver_that_is_not_a_unicast_address_is_dropped_and_a_bad_mask_ignored() {
        let opts = [
            53, 1, 5, 1, 4, 255, 0, 255, 0, 3, 4, 255, 255, 255, 255, 6, 8, 0, 0, 0, 0, 1, 1, 1, 1,
            255,
        ];
        let (_, lease) = dhcp_reply(&reply(3, [192, 0, 2, 9], &opts), 3).expect("an ack");
        assert_eq!(
            lease.mask,
            Ipv4Addr::new(255, 255, 255, 0),
            "not contiguous"
        );
        assert_eq!(lease.router, None);
        assert_eq!(lease.dns, vec![Ipv4Addr::new(1, 1, 1, 1)]);
    }

    #[test]
    fn the_dhcp_parser_never_panics_and_reads_back_what_a_server_sends() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..20_000 {
            let mut buf = rng.bytes(700);
            if buf.len() >= 240 && rng.next_u64().is_multiple_of(2) {
                buf[0] = 2;
                buf[4..8].copy_from_slice(&5u32.to_be_bytes());
                buf[236..240].copy_from_slice(&DHCP_MAGIC);
            }
            let _ = dhcp_reply(&buf, 5);
        }
        for _ in 0..2_000 {
            let addr = Ipv4Addr::new(10, (rng.next_u64() % 250) as u8 + 1, 7, 9);
            let secs = rng.next_u64() as u32;
            let mut opts = vec![53, 1, 2, 51, 4];
            opts.extend_from_slice(&secs.to_be_bytes());
            // padding and an unknown option in between
            opts.extend_from_slice(&[0, 0, 99, 3, 1, 2, 3, 255]);
            let (kind, lease) = dhcp_reply(&reply(9, addr.octets(), &opts), 9).expect("offer");
            assert_eq!(
                (kind, lease.addr, lease.lease.get()),
                (2, addr, u64::from(secs))
            );
        }
    }

    #[test]
    fn our_dhcp_request_is_a_well_formed_bootrequest() {
        let p = dhcp_request(
            0x0102_0304,
            [2, 0, 0, 0, 0, 1],
            3,
            Some(Ipv4Addr::new(10, 0, 0, 5)),
            Some(Ipv4Addr::new(10, 0, 0, 1)),
        );
        assert_eq!(&p[0..4], &[1, 1, 6, 0]);
        assert_eq!(&p[4..8], &[1, 2, 3, 4]);
        assert_eq!(p[10], 0x80, "broadcast flag");
        assert_eq!(&p[28..34], &[2, 0, 0, 0, 0, 1]);
        assert_eq!(&p[236..240], &DHCP_MAGIC);
        assert_eq!(&p[240..243], &[53, 1, 3]);
        assert_eq!(p.last(), Some(&255));
    }

    const T2026: i64 = 1_790_000_000; // 2026-09-21

    fn answer(li_vn_mode: u8, stratum: u8, originate: u64, unix: i64) -> [u8; 48] {
        let mut b = [0u8; 48];
        b[0] = li_vn_mode;
        b[1] = stratum;
        b[24..32].copy_from_slice(&originate.to_be_bytes());
        let ntp = ((unix + NTP_UNIX_OFFSET) as u64 & 0xffff_ffff) << 32;
        b[40..48].copy_from_slice(&ntp.to_be_bytes());
        b
    }

    /// ARCH27 K8-7: SNTP kept whole seconds and did no delay correction, so every node ran up to
    /// a second (and a half round trip) behind and stepped its clock back at every 30-minute sync.
    #[test]
    fn k8_7_the_time_keeps_its_fraction_of_a_second_and_half_the_network_delay() {
        let sent = 7;
        let mut b = answer(0x24, 2, sent, T2026);
        let at = |frac: u64| ((((T2026 + NTP_UNIX_OFFSET) as u64) << 32) | frac).to_be_bytes();
        // received at .5 s, sent at .75 s
        b[32..40].copy_from_slice(&at(1 << 31));
        b[40..48].copy_from_slice(&at(3 << 30));
        let (received, transmit) = sntp_reply_times(&b, sent, 0, Step::Boot).unwrap();
        let whole = i128::from(T2026) * NANOS;
        assert_eq!(received, whole + 500_000_000);
        assert_eq!(transmit, whole + 750_000_000);
        // a 300 ms round trip, 250 ms of it at the server: 25 ms each way
        let set = answer_time(received, transmit, std::time::Duration::from_millis(300));
        assert_eq!(set, whole + 775_000_000);
        assert_eq!(
            sntp_reply(&b, sent, 0, Step::Boot),
            Ok(T2026),
            "the whole seconds alone"
        );
        // no receive time: the transmit time for both, and the whole round trip is network
        b[32..40].copy_from_slice(&[0; 8]);
        let (received, transmit) = sntp_reply_times(&b, sent, 0, Step::Boot).unwrap();
        assert_eq!(received, transmit);
        assert_eq!(
            answer_time(received, transmit, std::time::Duration::from_millis(40)),
            transmit + 20_000_000
        );
    }

    #[test]
    fn an_sntp_answer_counts_only_as_the_answer_to_our_request() {
        let sent = 0x1122_3344_5566_7788;
        let ok = answer(0x24, 2, sent, T2026);
        assert_eq!(sntp_reply(&ok, sent, 0, Step::Boot), Ok(T2026));
        assert!(
            sntp_reply(&ok, sent ^ 1, 0, Step::Boot).is_err(),
            "originate is not ours"
        );
        assert!(
            sntp_reply(&answer(0x24, 0, sent, T2026), sent, 0, Step::Boot).is_err(),
            "kiss-o'-death"
        );
        assert!(
            sntp_reply(&answer(0x24, 16, sent, T2026), sent, 0, Step::Boot).is_err(),
            "unsynchronised"
        );
        assert!(
            sntp_reply(&answer(0xE4, 2, sent, T2026), sent, 0, Step::Boot).is_err(),
            "LI 3"
        );
        assert!(
            sntp_reply(&answer(0x23, 2, sent, T2026), sent, 0, Step::Boot).is_err(),
            "mode 3, not 4"
        );
        assert!(
            sntp_reply(&answer(0x25, 2, sent, T2026), sent, 0, Step::Boot).is_err(),
            "broadcast mode"
        );
        assert!(
            sntp_reply(&answer(0x04, 2, sent, T2026), sent, 0, Step::Boot).is_err(),
            "version 0"
        );
        let mut zero = ok;
        zero[40..48].copy_from_slice(&[0; 8]);
        assert!(
            sntp_reply(&zero, sent, 0, Step::Boot).is_err(),
            "no transmit time"
        );
    }

    #[test]
    fn sntp_times_after_the_2036_era_wrap_and_before_the_floor() {
        let sent = 7;
        // 2040: the 32-bit NTP seconds wrapped in February 2036
        let t2040 = 2_208_988_800;
        assert_eq!(
            sntp_reply(&answer(0x24, 1, sent, t2040), sent, 0, Step::Boot),
            Ok(t2040)
        );
        // a sane local clock refuses an answer a year or more away from it; an insane one takes it
        assert!(sntp_reply(&answer(0x24, 1, sent, t2040), sent, T2026, Step::Boot).is_err());
        assert_eq!(
            sntp_reply(
                &answer(0x24, 1, sent, T2026 + 3600),
                sent,
                T2026,
                Step::Boot
            ),
            Ok(T2026 + 3600)
        );
        assert_eq!(
            sntp_reply(&answer(0x24, 1, sent, T2026), sent, 12, Step::Boot),
            Ok(T2026),
            "the RTC lost its battery"
        );
    }

    /// REVIEW28 B7-7: a clock SNTP set in this boot follows an answer no further than an hour; the
    /// first sync of a boot moves a clock that looks sane two days at most (a dead RTC takes any
    /// time) - its window was a year (X-DELTA-NODE-INIT-16). A day's step was accepted by every sync.
    #[test]
    fn b7_7_a_running_clock_refuses_a_step_of_a_day() {
        let sent = 7;
        let at = |unix: i64| answer(0x24, 1, sent, unix);
        let day = 86_400;
        for (off, ok) in [
            (0, true),
            (3600, true),
            (-3600, true),
            (3601, false),
            (-3601, false),
            (day, false),
            (-day, false),
        ] {
            let got = sntp_reply(&at(T2026 + off), sent, T2026, Step::Running);
            assert_eq!(got.is_ok(), ok, "off by {off} s: {got:?}");
            if !ok {
                assert_eq!(
                    got,
                    Err(SntpReject::TooFar {
                        theirs: T2026 + off
                    })
                );
            }
        }
        // the first sync of a boot: a day is fine, two days and more are not (X-DELTA-NODE-INIT-16:
        // a year was, and whoever supplied the servers at boot walked the clock a year per reboot),
        // a dead RTC takes any
        assert_eq!(
            sntp_reply(&at(T2026 + day), sent, T2026, Step::Boot),
            Ok(T2026 + day)
        );
        for off in [2 * day, 3 * day, 30 * day, 300 * day, 400 * day, -3 * day] {
            assert!(
                matches!(
                    sntp_reply(&at(T2026 + off), sent, T2026, Step::Boot),
                    Err(SntpReject::TooFar { .. })
                ),
                "a sane clock took a step of {off} s at the first sync"
            );
        }
        assert_eq!(
            sntp_reply(&at(T2026 + 400 * day), sent, 12, Step::Boot),
            Ok(T2026 + 400 * day)
        );
        // the windows the refusal text states are the rules' own
        let two_days = azlin_proto::units::Secs::new(2 * day as u64);
        assert_eq!(Step::Boot.window(), Some(two_days));
        assert_eq!(Step::Running.window(), Some(MAX_RUNNING_STEP));
    }

    /// S0674: a computer whose clock is three days wrong, or three years, gets the right time before it joins. After that the same answer is refused.
    #[test]
    fn before_the_join_any_time_counts_and_a_bad_answer_still_does_not() {
        let sent = 7;
        let at = |unix: i64| answer(0x24, 1, sent, unix);
        let day = 86_400;
        for off in [3 * day, -3 * day, 1_000 * day, -100 * day] {
            // the clock is wrong by `off`, and the server is right
            let local = T2026 + off;
            assert_eq!(
                sntp_reply(&at(T2026), sent, local, Step::BeforeTheJoin),
                Ok(T2026),
                "{off}"
            );
            for step in [Step::Boot, Step::Running] {
                let refused = Err(SntpReject::TooFar { theirs: T2026 });
                assert_eq!(sntp_reply(&at(T2026), sent, local, step), refused, "{off}");
            }
        }
        assert_eq!(Step::BeforeTheJoin.window(), None);
        // what is no good answer is none before the join either
        assert!(sntp_reply(&at(T2026), sent ^ 1, T2026, Step::BeforeTheJoin).is_err());
        let unsynchronised = answer(0x24, 16, sent, T2026);
        assert!(sntp_reply(&unsynchronised, sent, T2026, Step::BeforeTheJoin).is_err());
        let none = Stamps {
            received: 0,
            transmit: 0,
        };
        assert_eq!(
            none.judged(T2026, Step::BeforeTheJoin),
            Err(SntpReject::Bad("no transmit time"))
        );
    }

    /// The program that reads the packet may have been taken over, so init judges any two numbers without a panic, and never as a time before 2026.
    #[test]
    fn any_two_numbers_are_judged() {
        let mut rng = Rng(7);
        let odd = [0, 1, u64::MAX, 1 << 63, u64::from(u32::MAX) << 32];
        let drawn: Vec<u64> = (0..2_000).map(|_| rng.next_u64()).collect();
        for pair in odd.into_iter().chain(drawn).collect::<Vec<_>>().windows(2) {
            let stamps = Stamps {
                received: pair[0],
                transmit: pair[1],
            };
            for local in [i64::MIN, 0, T2026, i64::MAX] {
                for step in [Step::BeforeTheJoin, Step::Boot, Step::Running] {
                    if let Ok((received, transmit)) = stamps.judged(local, step) {
                        assert!(received <= transmit);
                        assert!(whole_secs(transmit) >= TIME_FLOOR);
                    }
                }
            }
        }
    }

    /// X-DELTA-NODE-INIT-16: the floor below which a clock is a dead RTC was the constant 2026-01-01,
    /// so from 2027 an RTC that reset to a 2026 firmware date read as sane and was out of every
    /// window. A build that knows its date raises the floor to it; a date that says nothing (no
    /// number, before the constant, a build machine's clock thirty years ahead) does not.
    #[test]
    fn x_delta_node_init_16_the_floor_follows_the_build_date_and_only_a_believable_one() {
        assert_eq!(floor_from(None), TIME_FLOOR);
        assert_eq!(floor_from(Some("1795000000")), 1_795_000_000);
        assert_eq!(
            floor_from(Some(" 1795000000\n")),
            1_795_000_000,
            "a variable's newline"
        );
        assert_eq!(
            floor_from(Some("1795000000.5")),
            TIME_FLOOR,
            "no number of seconds"
        );
        assert_eq!(floor_from(Some("")), TIME_FLOOR);
        assert_eq!(floor_from(Some("0")), TIME_FLOOR, "a build dated 1970");
        assert_eq!(floor_from(Some("-5")), TIME_FLOOR);
        assert_eq!(floor_from(Some(&TIME_FLOOR.to_string())), TIME_FLOOR);
        assert_eq!(
            floor_from(Some(&(TIME_FLOOR - 1).to_string())),
            TIME_FLOOR,
            "never below the constant"
        );
        let far = TIME_FLOOR + BUILD_DATE_SPAN.to_i64() + 1;
        assert_eq!(
            floor_from(Some(&far.to_string())),
            TIME_FLOOR,
            "a clock that is years ahead"
        );
        // tests judge by the constant, whatever the environment of the test run says
        assert_eq!(local_floor(), TIME_FLOOR);
    }

    /// 30 syncs of +300 days, each stepping from the clock the one before moved: before, every one
    /// was inside the year's window and the clock walked 25 years. A clock that looks sane takes
    /// none of them at the first sync of a boot now, and a dead RTC (the only clock that may jump)
    /// takes the first and refuses the rest.
    #[test]
    fn b7_7_the_clock_cannot_be_walked_a_year_at_a_time() {
        let sent = 7;
        for (start, moves) in [(T2026, 0), (12, 1)] {
            let (mut clock, mut taken) = (start, 0);
            for i in 0..30 {
                let step = if taken == 0 {
                    Step::Boot
                } else {
                    Step::Running
                };
                let theirs = answer(0x24, 1, sent, T2026 + 300 * 86_400 + clock - start);
                if let Ok(t) = sntp_reply(&theirs, sent, clock, step) {
                    clock = t;
                    taken += 1;
                }
                assert!(taken <= moves, "start {start}, sync {i}");
            }
            assert_eq!(taken, moves, "start {start}");
        }
    }

    #[test]
    fn the_sntp_parser_never_panics() {
        let mut rng = Rng(42);
        for _ in 0..20_000 {
            let buf = rng.bytes(96);
            let sent = rng.next_u64();
            let local = rng.next_u64() as i64;
            for step in [Step::BeforeTheJoin, Step::Boot, Step::Running] {
                let _ = sntp_reply(&buf, sent, local, step);
            }
        }
        for _ in 0..5_000 {
            let mut b = [0u8; 48];
            for x in b.iter_mut() {
                *x = rng.next_u64() as u8;
            }
            b[0] = 0x24;
            b[1] = 1 + (rng.next_u64() % 15) as u8;
            let sent = rng.next_u64();
            b[24..32].copy_from_slice(&sent.to_be_bytes());
            if let Ok(t) = sntp_reply(&b, sent, 0, Step::Boot) {
                assert!(t >= TIME_FLOOR, "{t} before the floor");
            }
        }
    }

    #[test]
    fn our_sntp_request_is_a_version_4_client_request_carrying_its_cookie() {
        let p = sntp_request(0xAABB_CCDD_0011_2233);
        assert_eq!(p[0], 0x23);
        assert_eq!(&p[40..48], &0xAABB_CCDD_0011_2233u64.to_be_bytes());
    }

    #[test]
    fn a_kmsg_record_gives_its_level_facility_time_and_message() {
        let r = kmsg_record("6,339,5140900,-;NET: Registered PF_PACKET protocol family\n")
            .expect("a record");
        assert_eq!(
            r,
            KmsgRecord {
                level: 6,
                facility: 0,
                usec: 5_140_900,
                message: "NET: Registered PF_PACKET protocol family",
            }
        );
        // a userspace line (facility 1), continuation lines dropped, a missing flags field
        let r = kmsg_record("12,7,99;azlin-init: x\n SUBSYSTEM=net\n DEVICE=n2\n").expect("rec");
        assert_eq!((r.level, r.facility, r.usec), (4, 1, 99));
        assert_eq!(r.message, "azlin-init: x");
        // a message may hold semicolons and commas
        let r = kmsg_record("3,1,2,-,caller=T1;a;b,c").expect("rec");
        assert_eq!(r.message, "a;b,c");
        assert_eq!(kmsg_record("garbage"), None);
        assert_eq!(kmsg_record("x,1,2;m"), None);
    }

    #[test]
    fn a_kmsg_line_is_the_kernel_s_by_its_facility_not_by_its_text() {
        let kernel = kmsg_record("6,339,5140900,-;NET: Registered PF_PACKET protocol family");
        assert!(kernel.expect("a record").from_kernel());
        let init = kmsg_record("12,7,99;azlin-init: x").expect("init's");
        assert!(!init.from_kernel(), "init's own line, in the ring already");
        let other = kmsg_record("14,8,100;a line another program wrote").expect("other");
        assert!(!other.from_kernel(), "userspace, whatever it says");
        let posing = kmsg_record("4,9,101;azlin-init: a driver line that starts so").expect("k");
        assert!(posing.from_kernel(), "the kernel's, whatever it says");
    }

    #[test]
    fn the_kmsg_parser_never_panics() {
        let mut rng = Rng(7);
        let alphabet = b"0123456789,;-\n x";
        for _ in 0..20_000 {
            let s: String = rng
                .bytes(64)
                .iter()
                .map(|b| alphabet[(*b as usize) % alphabet.len()] as char)
                .collect();
            let _ = kmsg_record(&s);
        }
    }

    #[test]
    fn a_data_label_is_azlin_data_and_at_most_two_plain_characters() {
        for ok in ["azlin-data0", "azlin-data12", "azlin-data", "azlin-dataA_"] {
            assert!(valid_data_label(ok), "{ok}");
        }
        for bad in [
            "azlin-data/..",
            "azlin-data/",
            "../proc",
            "azlin-data0/../../run",
            "azlin-data123",
            "azlin-data 0",
            "azlin-data.",
            "",
            "data0",
            "azlin-data\0",
        ] {
            assert!(!valid_data_label(bad), "{bad:?}");
        }
    }

    #[test]
    fn superblock_labels_never_panic_and_read_what_mkfs_wrote() {
        let mut sb = vec![0u8; 512];
        sb[0..4].copy_from_slice(b"XFSB");
        sb[108..119].copy_from_slice(b"azlin-data0");
        assert_eq!(xfs_label(&sb).as_deref(), Some("azlin-data0"));
        let mut bs = vec![0u8; 512];
        bs[0x0e] = 32; // reserved sectors: FAT32
        bs[66] = 0x29;
        bs[71..82].copy_from_slice(b"AZLINESP   ");
        bs[510] = 0x55;
        bs[511] = 0xAA;
        assert_eq!(fat_label(&bs).as_deref(), Some("AZLINESP"));
        let mut rng = Rng(3);
        for _ in 0..5_000 {
            let mut b = rng.bytes(600);
            if b.len() >= 512 && rng.next_u64().is_multiple_of(2) {
                b[510] = 0x55;
                b[511] = 0xAA;
                b[0..4].copy_from_slice(b"XFSB");
            }
            let _ = (xfs_label(&b), fat_label(&b));
        }
    }

    #[test]
    fn mounts_are_found_by_target_and_type() {
        let m =
            "proc /proc proc rw 0 0\ntmpfs /run tmpfs rw 0 0\n/dev/vda2 /boot/esp vfat ro 0 0\n";
        assert!(mounts_lists(m, "/run", Some("tmpfs")));
        assert!(!mounts_lists(m, "/run", Some("proc")));
        assert!(mounts_lists(m, "/boot/esp", None));
        assert!(!mounts_lists(m, "/boot", None));
        assert_eq!(mount_source(m, "/boot/esp"), Some("/dev/vda2"));
        assert_eq!(mount_source(m, "/data"), None);
    }

    #[test]
    fn the_data_disks_mounted_already_are_found_in_label_order() {
        let m = "/dev/vdc /data/azlin-data1 xfs rw 0 0\n/dev/vdb /data/azlin-data0 xfs rw 0 0\n\
                 /dev/vdd /data/scratch xfs rw 0 0\n/dev/vde /data/azlin-data/.. xfs rw 0 0\n\
                 tmpfs /run tmpfs rw 0 0\n";
        assert_eq!(
            data_mounts(m),
            vec![
                "/data/azlin-data0".to_string(),
                "/data/azlin-data1".to_string()
            ]
        );
        assert!(data_mounts("").is_empty());
    }

    /// X-DELTA-NODE-INIT-13: the device behind a data mount is told by its kernel name.
    #[test]
    fn x_delta_node_init_13_the_devices_behind_the_data_mounts_are_found_by_name() {
        let m = "/dev/vdc /data/azlin-data1 xfs rw 0 0\n/dev/vdb /data/azlin-data0 xfs rw 0 0\n\
                 /dev/vdd /data/scratch xfs rw 0 0\n/dev/vde /boot/esp vfat rw 0 0\n\
                 tmpfs /data/azlin-data2 tmpfs rw 0 0\ntmpfs /run tmpfs rw 0 0\n";
        assert_eq!(data_mount_devices(m), ["vdb", "vdc"]);
        assert!(data_mount_devices("").is_empty());
    }

    #[test]
    fn a_static_address_keeps_its_prefix_and_a_bad_one_is_an_error() {
        use std::net::IpAddr;
        let v4: IpAddr = "203.0.113.10".parse().unwrap();
        let v6: IpAddr = "2a01:4f8::2".parse().unwrap();
        assert_eq!(static_addr("203.0.113.10/32"), Ok((v4, 32)));
        assert_eq!(static_addr("203.0.113.10/26"), Ok((v4, 26)));
        assert_eq!(static_addr("203.0.113.10"), Ok((v4, 32)));
        assert_eq!(static_addr("2a01:4f8::2/64"), Ok((v6, 64)));
        assert_eq!(
            static_addr("2a01:4f8::2"),
            Ok((v6, 64)),
            "no prefix written: /64"
        );
        assert_eq!(
            static_addr("2a01:4f8::2/32"),
            Ok((v6, 32)),
            "a /32 written is a /32"
        );
        assert!(static_addr("203.0.113.10/abc").is_err());
        assert!(static_addr("203.0.113.10/33").is_err());
        assert!(static_addr("2a01:4f8::2/129").is_err());
        assert!(static_addr("nonsense").is_err());
        assert!(static_addr("").is_err());
    }

    #[test]
    fn an_http_body_counts_only_with_status_200() {
        assert_eq!(
            http_ok_body(b"HTTP/1.1 200 OK\r\nA: b\r\n\r\nbody"),
            Some(&b"body"[..])
        );
        assert_eq!(http_ok_body(b"HTTP/1.1 404 Not Found\r\n\r\nx"), None);
        assert_eq!(http_ok_body(b"HTTP/1.1 500 x\r\nX: 200 \r\n\r\nx"), None);
        assert_eq!(http_ok_body(b"no head"), None);
        let mut rng = Rng(11);
        for _ in 0..5_000 {
            let _ = http_ok_body(&rng.bytes(64));
        }
    }

    #[test]
    fn s3d_lines_carry_their_level_and_a_panic_is_an_error() {
        assert_eq!(s3d_level("2026-10-10T10:00:00Z INFO  [n1] started"), "info");
        assert_eq!(s3d_level("2026-10-10T10:00:00Z WARN  [n1] slow"), "warn");
        assert_eq!(s3d_level("2026-10-10T10:00:00Z ERROR [n1] boom"), "error");
        assert_eq!(s3d_level("2026-10-10T10:00:00Z DEBUG [n1] x"), "debug");
        assert_eq!(
            s3d_level("thread 'tokio-runtime-worker' panicked at src/s3d/mod.rs:10:5:"),
            "error"
        );
        assert_eq!(s3d_level("something else"), "info");
    }

    /// REVIEW28 C3-TS11: the line the chaos harness scans the nodes' logs for
    /// (`util::logging::PANIC_MARK`) is the line init calls an error: the two hold the same text,
    /// and a change of either one is red here.
    #[test]
    fn the_panic_mark_the_harness_scans_for_is_the_line_init_calls_an_error() {
        let line = format!(
            "thread 'tokio-runtime-worker'{}src/s3d/mod.rs:10:5:",
            crate::util::logging::PANIC_MARK
        );
        assert_eq!(s3d_level(&line), "error");
        assert_eq!(s3d_level("a line that merely mentions panicked"), "info");
    }

    /// Only a disk whose first bytes are all zero counts as blank, so init formats nothing
    /// that holds a partition table, a file system or anybody's leftover data. A head too short
    /// to judge is not blank.
    #[test]
    fn only_an_all_zero_head_is_a_blank_disk() {
        assert!(is_blank(&vec![0u8; BLANK_HEAD]));
        let mut mbr = vec![0u8; BLANK_HEAD];
        mbr[510] = 0x55;
        mbr[511] = 0xAA;
        assert!(!is_blank(&mbr));
        let mut xfs = vec![0u8; BLANK_HEAD];
        xfs[..4].copy_from_slice(b"XFSB");
        assert!(!is_blank(&xfs));
        assert!(!is_blank(&[0u8; 512]), "too short to judge");
    }

    /// REVIEW28 X-AR4-5: "blank" had two definitions. Init read the first 64 KiB of a whole disk;
    /// the rescue script the first and the last MiB, so a disk with a backup GPT, ZFS or md
    /// metadata at its END passed init's check and was formatted. One definition now, owned by
    /// `labels::BLANK_HEAD`: both ends, a megabyte each.
    #[test]
    fn x_ar4_5_a_disk_is_blank_only_when_both_its_ends_are() {
        assert_eq!(
            BLANK_HEAD,
            1 << 20,
            "the script reads a megabyte at each end"
        );
        let zero = vec![0u8; BLANK_HEAD];
        assert!(disk_is_blank(&zero, &zero));
        // metadata at the end (md v1.0, ZFS's last labels, a backup GPT header)
        let mut tail = zero.clone();
        let last = tail.len() - 1;
        tail[last - 8] = 0xA9;
        assert!(!disk_is_blank(&zero, &tail), "init formatted this disk");
        let mut head = zero.clone();
        head[4] = 1;
        assert!(!disk_is_blank(&head, &zero));
        // 64 KiB of zeros, which init used to take for a whole head, is too short to judge
        assert!(!disk_is_blank(&zero[..64 * 1024], &zero));
        assert!(!disk_is_blank(&zero, &[]));
    }

    /// A new data disk gets the lowest label no other disk uses, `azlin-data0` to
    /// `azlin-data99`; none when all are taken.
    #[test]
    fn a_new_data_disk_gets_the_lowest_free_label() {
        let used: Vec<String> = (0..12).map(|i| format!("azlin-data{i}")).collect();
        assert_eq!(next_data_label(&used).as_deref(), Some("azlin-data12"));
        let gap = vec!["azlin-data0".to_string(), "azlin-data2".to_string()];
        assert_eq!(next_data_label(&gap).as_deref(), Some("azlin-data1"));
        let full: Vec<String> = (0..100).map(|i| format!("azlin-data{i}")).collect();
        assert_eq!(next_data_label(&full), None);
    }
    // --- WO-11 (REVIEW-INIT I16): which partition the firmware booted from ---

    /// An efivarfs file: the attributes, then the data.
    fn efivar(data: &[u8]) -> Vec<u8> {
        let mut f = 7u32.to_le_bytes().to_vec(); // NV | BS | RT
        f.extend_from_slice(data);
        f
    }

    /// A device path node.
    fn node(kind: u8, sub: u8, body: &[u8]) -> Vec<u8> {
        let mut n = vec![kind, sub];
        n.extend_from_slice(&((body.len() + 4) as u16).to_le_bytes());
        n.extend_from_slice(body);
        n
    }

    /// `HD(number, GPT, <guid>, first, blocks)`.
    fn hard_drive(number: u32, first: u64, blocks: u64) -> Vec<u8> {
        let mut b = number.to_le_bytes().to_vec();
        b.extend_from_slice(&first.to_le_bytes());
        b.extend_from_slice(&blocks.to_le_bytes());
        b.extend_from_slice(&[0xA5; 16]); // the partition's GUID
        b.extend_from_slice(&[2, 2]); // GPT, signature is a GUID
        node(NODE_MEDIA, NODE_HARD_DRIVE, &b)
    }

    /// An `EFI_LOAD_OPTION` as OVMF writes one for a disk: `PciRoot(0x0)/Pci(0x1,0x1)/Sata(..)/
    /// HD(..)/\EFI\BOOT\BOOTX64.EFI`, the description "UEFI OS" and no optional data.
    fn load_option(description: &str, nodes: &[Vec<u8>]) -> Vec<u8> {
        let mut list: Vec<u8> = nodes.concat();
        list.extend_from_slice(&node(NODE_END, 0xff, &[]));
        let mut o = 1u32.to_le_bytes().to_vec(); // LOAD_OPTION_ACTIVE
        o.extend_from_slice(&(list.len() as u16).to_le_bytes());
        for u in description.encode_utf16().chain([0]) {
            o.extend_from_slice(&u.to_le_bytes());
        }
        o.extend_from_slice(&list);
        o
    }

    fn pci_root() -> Vec<u8> {
        node(0x02, 0x01, &[0x41, 0xd0, 0x0a, 0x03, 0, 0, 0, 0]) // ACPI PciRoot(0)
    }

    fn pci(function: u8, device: u8) -> Vec<u8> {
        node(0x01, 0x01, &[function, device])
    }

    fn boot_file() -> Vec<u8> {
        let name: Vec<u8> = "\\EFI\\BOOT\\BOOTX64.EFI"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        node(NODE_MEDIA, 0x04, &name)
    }

    /// WO-11 `i16_the_booted_partition_is_read_from_a_boot_option`: a disk's boot entry names the
    /// partition (number, first block, blocks) of its hard-drive node, whatever nodes come before it
    /// and after it; `BootCurrent` names the entry. The blob follows UEFI 2.10 section 3.1.3
    /// (EFI_LOAD_OPTION) and 10.3.5.1 (the hard-drive node) byte for byte; it is built here, not
    /// captured from OVMF: a capture belongs in the VM drill with two AZLINESP disks.
    #[test]
    fn i16_the_booted_partition_is_read_from_a_boot_option() {
        let entry = efivar(&load_option(
            "UEFI OS",
            &[
                pci_root(),
                pci(1, 1),
                hard_drive(2, 4096, 524_288),
                boot_file(),
            ],
        ));
        assert_eq!(
            efi_boot_partition(&entry),
            Some(BootedPartition {
                number: 2,
                first_block: 4096,
                blocks: 524_288
            })
        );
        // a description of any length, even an empty one
        let bare = efivar(&load_option("", &[hard_drive(1, 2048, 1_048_576)]));
        assert_eq!(
            efi_boot_partition(&bare),
            Some(BootedPartition {
                number: 1,
                first_block: 2048,
                blocks: 1_048_576
            })
        );
        // BootCurrent: the entry number, after the attributes
        assert_eq!(efi_boot_current(&efivar(&[0x01, 0x00])), Some(1));
        assert_eq!(
            efi_boot_current(&efivar(&0x2a1fu16.to_le_bytes())),
            Some(0x2a1f)
        );
        // the file names efivarfs gives them
        assert_eq!(
            efi_boot_current_file(),
            "BootCurrent-8be4df61-93ca-11d2-aa0d-00e098032b8c"
        );
        assert_eq!(
            efi_boot_entry_file(0x2a),
            "Boot002A-8be4df61-93ca-11d2-aa0d-00e098032b8c"
        );
    }

    /// An entry that names no hard-drive partition, or does not parse, is "not known": a boot from
    /// the network or from a CD (the first server boots from iDRAC's virtual CD), a path cut short, a
    /// node that claims to be shorter than its own header, a hard-drive node that is too short.
    #[test]
    fn i16_an_entry_without_a_partition_or_cut_short_is_not_known() {
        let cd = efivar(&load_option(
            "UEFI: iDRAC Virtual CD",
            &[
                pci_root(),
                pci(0, 0x1f),
                node(0x04, 0x02, &[0; 20]),
                boot_file(),
            ],
        ));
        assert_eq!(
            efi_boot_partition(&cd),
            None,
            "a CD-ROM node is no partition"
        );
        let good = efivar(&load_option("x", &[hard_drive(2, 4096, 524_288)]));
        assert!(
            efi_boot_partition(&good).is_some(),
            "setup: the whole entry parses"
        );
        // every cut of a good entry is None, never a panic and never another partition
        for cut in 0..good.len() {
            assert_eq!(efi_boot_partition(&good[..cut]), None, "cut at {cut} bytes");
        }
        // a node whose length is shorter than its header would never advance
        let list = [0x01u8, 0x01, 0x02, 0x00]; // length 2 < 4
        let mut o = 1u32.to_le_bytes().to_vec();
        o.extend_from_slice(&(list.len() as u16).to_le_bytes());
        o.extend_from_slice(&[0, 0]);
        o.extend_from_slice(&list);
        assert_eq!(efi_boot_partition(&efivar(&o)), None);
        // a hard-drive node of 20 bytes is not the 42 the specification gives it
        let short = node(NODE_MEDIA, NODE_HARD_DRIVE, &[0; 16]);
        assert_eq!(
            efi_boot_partition(&efivar(&load_option("", &[short]))),
            None
        );
        // no attributes, no data
        assert_eq!(efi_boot_partition(&[]), None);
        assert_eq!(efi_boot_current(&[1, 2, 3]), None);
        assert_eq!(
            efi_boot_current(&efivar(&[1])),
            None,
            "a u16 needs two bytes"
        );
        // a list length beyond the data
        let mut long = load_option("", &[hard_drive(1, 2048, 8)]);
        long[4] = 0xff;
        assert_eq!(efi_boot_partition(&efivar(&long)), None);
    }
}
