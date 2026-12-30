//! What the server is, and what stands against an image on it. Everything here only reads.
//!
//! The kernel says it in `/sys` and `/proc`, and the program `ip` says which addresses the network cards have. What cannot be read is a problem of its
//! own in the answer, so that the person never takes silence for a yes.

use std::{collections::BTreeSet, fs, io, net::IpAddr, path::Path};

use azlin_known::{bytes_of, text_of, Read, Why};
use azlin_proto::{
    image::ImageManifest,
    profile::{cpu_level_from_cpuinfo, Arch, CpuLevel},
};

use super::{
    disks::{attribute, known, names, Item, Machine},
    system::Asked,
};
use crate::{
    Address, Cable, Card, Firmware, GivenBy, Held, ImageNo, Mac, Part, Problem, Room, SecureBoot,
    Seen, Server, Shown, Starts, Unfit, UseEnds,
};

/// The switch of the firmware, with the id that all makers use for it.
const SECURE_BOOT: &str = "SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";
/// The driver of the bridges between the parts of a computer. It is in every kernel.
const BRIDGE: &str = "pcieport";

type Problems = BTreeSet<Problem>;
/// The name of a card, and something that belongs to it.
type OfCard<T> = Vec<(String, T)>;

fn seen<T>(read: Read<T>, part: Part, problems: &mut Problems) -> Seen<T> {
    match read {
        Read::Known(value) => Seen::Known(value),
        Read::NotThere | Read::NotKnown(_) => {
            problems.insert(Problem::NotKnown(part));
            Seen::NotKnown
        }
    }
}

fn unreadable<T>(value: Option<T>) -> Read<T> {
    value.map_or(Read::NotKnown(Why::Unreadable), Read::Known)
}

/// The addresses that `ip` prints, without those that a card makes for itself and those that it changes all the time.
///
/// ```text
/// 2: eth0    inet 203.0.113.7/32 brd 203.0.113.7 scope global dynamic eth0\       valid_lft 86391sec preferred_lft 86391sec
/// 2: eth0    inet6 fe80::1/64 scope link \       valid_lft forever preferred_lft forever
/// ```
fn addresses(text: &str) -> Option<OfCard<Held>> {
    let mut found = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [_, card, "inet" | "inet6", address, rest @ ..] = &words[..] else {
            continue;
        };
        let is_for_the_world = rest.windows(2).any(|two| two == ["scope", "global"]);
        if !is_for_the_world || rest.contains(&"temporary") {
            continue;
        }
        // one that belongs to a line between two computers stands there without the length of its network
        let address = match (address.contains('/'), address.contains(':')) {
            (true, _) => (*address).to_string(),
            (false, false) => format!("{address}/32"),
            (false, true) => format!("{address}/128"),
        };
        let held = Held {
            address: Address::try_from(address).ok()?,
            by: if rest.contains(&"dynamic") {
                GivenBy::Network
            } else {
                GivenBy::File
            },
        };
        found.push(((*card).to_string(), held));
    }
    Some(found)
}

/// The routers that `ip` prints: `default via 172.31.1.1 dev eth0 proto dhcp src 203.0.113.7 metric 100`.
fn routers(text: &str) -> Option<OfCard<IpAddr>> {
    let mut found = Vec::new();
    for line in text.lines() {
        // an IPv4 network can have a router with an IPv6 address, and then this word stands before it
        let words: Vec<&str> = line
            .split_whitespace()
            .filter(|word| *word != "inet6")
            .collect();
        for four in words.windows(4) {
            if let ["via", router, "dev", card] = four {
                let card = card.trim_end_matches('\\').to_string();
                found.push((card, router.parse().ok()?));
            }
        }
    }
    Some(found)
}

/// What belongs to a card under one of its names.
fn of_card<T: Copy>(all: &Seen<OfCard<T>>, names: &[String]) -> Seen<Vec<T>> {
    match all {
        Seen::Known(all) => {
            let mine = all.iter().filter(|(name, _)| names.contains(name));
            Seen::Known(mine.map(|(_, one)| *one).collect())
        }
        Seen::NotKnown => Seen::NotKnown,
    }
}

/// The last part of what a link of the kernel leads to: `driver` leads to `../../bus/pci/drivers/nvme`. `None` when there is no such link.
fn link(path: &Path) -> io::Result<Option<String>> {
    match fs::read_link(path) {
        Ok(to) => match to.file_name().and_then(|name| name.to_str()) {
            Some(name) => Ok(Some(name.to_string())),
            None => Err(io::ErrorKind::InvalidData.into()),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The names under which the card `name` has its addresses: its own, that of the cards that work together with it, and that of the bridge that these are in.
fn names_of(cards: &Path, name: &str) -> io::Result<Vec<String>> {
    /// The kernel itself allows no more steps.
    const MOST: usize = 8;
    let mut names = vec![name.to_string()];
    let mut last = name.to_string();
    while let Some(over) = link(&cards.join(&last).join("master"))? {
        if names.len() > MOST {
            return Err(io::ErrorKind::InvalidData.into());
        }
        names.push(over.clone());
        last = over;
    }
    Ok(names)
}

/// Whether this folder of the kernel is a controller for disks (class 01) or a network card (class 02) on the PCI bus. The image names its drivers for
/// exactly those.
fn is_controller(folder: &Path) -> io::Result<bool> {
    if link(&folder.join("subsystem"))?.as_deref() != Some("pci") {
        return Ok(false);
    }
    match attribute(&folder.join("class")) {
        Read::Known(class) => {
            let class = class.trim_start_matches("0x");
            Ok(class.starts_with("01") || class.starts_with("02"))
        }
        Read::NotThere | Read::NotKnown(_) => Err(io::ErrorKind::InvalidData.into()),
    }
}

/// The driver of a device that is not in the image.
fn missing(drivers: &BTreeSet<String>, image: &ImageManifest) -> Option<Shown> {
    drivers
        .iter()
        .find(|driver| !image.drivers.contains(driver))
        .map(|driver| driver.as_str().into())
}

/// The number of a network card. [`Read::NotThere`] when the entry is no card: a bridge or a tunnel has no hardware behind it, and other kinds of networks
/// than Ethernet have another number as their type.
fn mac(card: &Path) -> Read<Mac> {
    if !card.join("device").exists() {
        return Read::NotThere;
    }
    match attribute(&card.join("type")) {
        Read::Known(kind) if kind == "1" => {}
        Read::Known(_) | Read::NotThere => return Read::NotThere,
        Read::NotKnown(why) => return Read::NotKnown(why),
    }
    // cards that work together all show the number of the first one, and each keeps its own here
    let text = match attribute(&card.join("bonding_slave/perm_hwaddr")) {
        Read::NotThere => attribute(&card.join("address")),
        own => own,
    };
    unreadable(known(text).and_then(|text| Mac::try_from(text).ok()))
}

impl Machine<'_> {
    /// The drivers that the rescue system uses on the way to a device, as far as the image has to have them too.
    fn drivers(&self, device: &Path) -> Read<BTreeSet<String>> {
        let read = || -> io::Result<BTreeSet<String>> {
            let top = fs::canonicalize(self.at("sys/devices"))?;
            let device = fs::canonicalize(device)?;
            // an NVMe disk that can have two ways to it lies beside its controllers, with a link to each
            let mut ways = Vec::new();
            for entry in fs::read_dir(&device)? {
                let entry = entry?;
                let is_a_way = entry.file_name().to_string_lossy().starts_with("nvme")
                    && entry.file_type()?.is_symlink();
                if is_a_way {
                    ways.push(fs::canonicalize(entry.path())?);
                }
            }
            if ways.is_empty() {
                ways.push(device);
            }
            let mut all = BTreeSet::new();
            for way in ways {
                let (mut controllers, mut outermost) = (BTreeSet::new(), None);
                for folder in way.ancestors().take_while(|folder| *folder != top) {
                    match link(&folder.join("driver"))? {
                        Some(driver) if is_controller(folder)? => {
                            controllers.insert(driver);
                        }
                        Some(driver) if driver != BRIDGE => outermost = Some(driver),
                        Some(_) | None => {}
                    }
                }
                // on another bus the driver closest to the processor is the one that all the others need
                if controllers.is_empty() {
                    controllers.insert(outermost.ok_or(io::ErrorKind::NotFound)?);
                }
                all.extend(controllers);
            }
            Ok(all)
        };
        read().map_or_else(
            |error| Read::NotKnown(Why::Failed(error.kind())),
            Read::Known,
        )
    }

    /// What keeps this image away from a disk of the list: a driver that it does not have, or that nobody can name.
    pub fn no_driver(&self, disk: &str, image: &ImageManifest) -> Option<Unfit> {
        match self.drivers(&self.folder(disk).join("device")) {
            Read::Known(drivers) => {
                missing(&drivers, image).map(|driver| Unfit::NoDriver { driver })
            }
            Read::NotThere | Read::NotKnown(_) => Some(Unfit::NotKnown),
        }
    }

    fn firmware(&self) -> Read<Firmware> {
        let switches = self.at("sys/firmware/efi/efivars");
        match (names(&self.at("sys/firmware/efi")), Arch::of_this_build()) {
            (Read::Known(_), _) => {
                let secure = match (bytes_of(&switches.join(SECURE_BOOT), 64), names(&switches)) {
                    // four bytes about the switch itself, then its value
                    (Read::Known(bytes), _) => match bytes.get(4..) {
                        Some([1]) => SecureBoot::On,
                        Some([0]) => SecureBoot::Off,
                        Some(_) | None => SecureBoot::NotKnown,
                    },
                    // the other switches are there, so this firmware does not have this one
                    (Read::NotThere, Read::Known(others)) if !others.is_empty() => SecureBoot::Off,
                    (Read::NotThere | Read::NotKnown(_), _) => SecureBoot::NotKnown,
                };
                Read::Known(Firmware::Uefi(secure))
            }
            // only a PC can start without it
            (Read::NotThere, Some(Arch::X86)) => Read::Known(Firmware::Bios),
            (Read::NotThere, Some(Arch::Arm64) | None) => Read::NotThere,
            (Read::NotKnown(why), _) => Read::NotKnown(why),
        }
    }

    /// `MemTotal:        3915748 kB`
    fn memory(&self) -> Read<u64> {
        text_of(&self.at("proc/meminfo"), 1 << 20).and_then(|text| {
            let line = text.lines().find_map(|line| line.strip_prefix("MemTotal:"));
            let number = line.and_then(|line| line.trim().strip_suffix("kB")?.trim().parse().ok());
            unreadable(number.and_then(|number: u64| number.checked_mul(1024)))
        })
    }

    fn processor(&self) -> Read<CpuLevel> {
        text_of(&self.at("proc/cpuinfo"), 16 << 20).and_then(|text| {
            unreadable(Arch::of_this_build().and_then(|arch| cpu_level_from_cpuinfo(arch, &text)))
        })
    }

    /// What `ip` answers, and its form is one that this program knows.
    fn asked<T>(&self, what: Asked, read: fn(&str) -> Option<OfCard<T>>) -> Read<OfCard<T>> {
        self.system
            .network(what)
            .and_then(|text| unreadable(read(&text)))
    }

    /// Whether this server has a network card with this number. [`Read::NotKnown`] when it was not found and a card could not be read.
    pub fn card(&self, wanted: Mac) -> Read<Mac> {
        let folder = self.at("sys/class/net");
        let Read::Known(names) = names(&folder) else {
            return Read::NotKnown(Why::Unreadable);
        };
        let mut found = Read::NotThere;
        for name in names {
            match mac(&folder.join(name)) {
                Read::Known(mac) if mac == wanted => return Read::Known(mac),
                Read::Known(_) | Read::NotThere => {}
                Read::NotKnown(why) => found = Read::NotKnown(why),
            }
        }
        found
    }

    /// All network cards that are more than a program, each with its drivers.
    fn cards(&self, problems: &mut Problems) -> Seen<Vec<(Card, BTreeSet<String>)>> {
        let folder = self.at("sys/class/net");
        let Seen::Known(names) = seen(names(&folder), Part::Cards, problems) else {
            return Seen::NotKnown;
        };
        let held = seen(
            self.asked(Asked::Addresses, addresses),
            Part::Addresses,
            problems,
        );
        let routes = self.asked(Asked::Routes, routers).and_then(|mut routes| {
            self.asked(Asked::Routes6, routers).map(|more| {
                routes.extend(more);
                routes
            })
        });
        let routes = seen(routes, Part::Addresses, problems);
        let mut cards = Vec::new();
        for name in names {
            let its_names = names_of(&folder, &name);
            let folder = folder.join(&name);
            let mac = match mac(&folder) {
                Read::NotThere => continue,
                read => read,
            };
            let (Read::Known(mac), Read::Known(drivers), Ok(its_names)) =
                (mac, self.drivers(&folder.join("device")), its_names)
            else {
                problems.insert(Problem::NotKnown(Part::Cards));
                continue;
            };
            // a card that is switched off does not say it
            let cable = match known(attribute(&folder.join("carrier"))).as_deref() {
                Some("1") => Seen::Known(Cable::Connected),
                Some("0") => Seen::Known(Cable::NotConnected),
                Some(_) | None => Seen::NotKnown,
            };
            let card = Card {
                mac,
                name: name.into(),
                cable,
                addresses: of_card(&held, &its_names),
                routers: of_card(&routes, &its_names),
            };
            cards.push((card, drivers));
        }
        Seen::Known(cards)
    }

    /// The servers for names. systemd puts itself between, and keeps the real ones in a file of its own.
    fn dns(&self) -> Seen<Vec<IpAddr>> {
        let read = |file: &str| text_of(&self.at(file), 64 << 10);
        let text = match read("run/systemd/resolve/resolv.conf") {
            Read::NotThere => read("etc/resolv.conf"),
            own => own,
        };
        let text = match text {
            Read::Known(text) => text,
            Read::NotThere => String::new(),
            Read::NotKnown(_) => return Seen::NotKnown,
        };
        let mut servers = Vec::new();
        for line in text.lines() {
            let server = line
                .strip_prefix("nameserver ")
                .and_then(|server| server.trim().parse::<IpAddr>().ok());
            if let Some(server) = server.filter(|server| !server.is_loopback()) {
                if !servers.contains(&server) {
                    servers.push(server);
                }
            }
        }
        Seen::Known(servers)
    }

    fn look_at_the_disks(&self, image: Option<&ImageManifest>, problems: &mut Problems) {
        let Seen::Known(items) = seen(self.list(), Part::Disks, problems) else {
            return;
        };
        let (mut takes_it, mut stays_used, is_one) = (0, 0, items.len() == 1);
        for item in items {
            let found = match item {
                Item::Found(found) => found,
                Item::NotRead(name) => {
                    problems.insert(Problem::DiskNotRead { name });
                    continue;
                }
            };
            let disk = found.disk.id.identity;
            let mut unfit = found.disk.unfit;
            unfit.extend(image.and_then(|image| self.no_driver(&found.name, image)));
            let has_a_use_that_stays = match &found.disk.used {
                Seen::Known(used) => used.iter().any(|by| by.ends() == UseEnds::Never),
                Seen::NotKnown => false,
            };
            match (unfit.is_empty(), has_a_use_that_stays) {
                (true, false) => takes_it += 1,
                (true, true) => stays_used += 1,
                (false, _) => {}
            }
            problems.extend(unfit.into_iter().map(|why| Problem::Disk {
                disk: disk.clone(),
                why,
            }));
            match found.disk.room {
                Room::ImageAndData => {}
                Room::ImageOnly => {
                    problems.insert(Problem::NoRoomForData { disk: disk.clone() });
                }
            }
            match (found.disk.starts, is_one) {
                (Seen::Known(Starts::Perhaps), false) => {
                    problems.insert(Problem::OtherSystem { disk });
                }
                (Seen::Known(Starts::Perhaps | Starts::Nothing) | Seen::NotKnown, _) => {}
            }
        }
        match (takes_it, stays_used) {
            (0, 0) => _ = problems.insert(Problem::NoDisk),
            (0, _) => _ = problems.insert(Problem::OnlyRunningSystem),
            (_, _) => {}
        }
    }

    /// The whole server, and all that stands against the image on it. `image` is the signed list of its files, or why it was refused.
    pub fn look(&self, image: Result<&ImageManifest, ImageNo>) -> Server {
        let mut problems = Problems::new();
        problems.extend(image.err().map(Problem::Image));
        let image = image.ok();

        let start = seen(self.start(), Part::Start, &mut problems);
        let firmware = seen(self.firmware(), Part::Firmware, &mut problems);
        problems.extend(match firmware {
            Seen::Known(Firmware::Uefi(SecureBoot::On)) => Some(Problem::SecureBoot),
            Seen::Known(Firmware::Uefi(SecureBoot::NotKnown)) => {
                Some(Problem::NotKnown(Part::SecureBoot))
            }
            Seen::Known(Firmware::Uefi(SecureBoot::Off) | Firmware::Bios) | Seen::NotKnown => None,
        });
        let memory = seen(self.memory(), Part::Memory, &mut problems);
        problems.extend(match memory {
            Seen::Known(bytes) if bytes < self.least.memory => Some(Problem::Memory { bytes }),
            Seen::Known(_) | Seen::NotKnown => None,
        });
        let processor = seen(self.processor(), Part::Processor, &mut problems);
        if let (Seen::Known(processor), Some(image)) = (processor, image) {
            problems.extend(match CpuLevel::parse(&image.cpu_baseline) {
                Some(needed) if processor.runs(needed) => None,
                Some(_) => Some(Problem::Image(ImageNo::OlderProcessor)),
                None => Some(Problem::Image(ImageNo::ListUnreadable)),
            });
        }

        let cards = match self.cards(&mut problems) {
            Seen::NotKnown => Seen::NotKnown,
            Seen::Known(cards) => {
                let without: Vec<Problem> = cards
                    .iter()
                    .filter_map(|(card, drivers)| {
                        let driver = missing(drivers, image?)?;
                        Some(Problem::Card {
                            mac: card.mac,
                            driver,
                        })
                    })
                    .collect();
                let all_were_read = !problems.contains(&Problem::NotKnown(Part::Cards));
                if without.len() == cards.len() && all_were_read {
                    problems.insert(Problem::NoCard);
                }
                problems.extend(without);
                let cards: Vec<Card> = cards.into_iter().map(|(card, _)| card).collect();
                let has_none = |card: &Card| card.addresses == Seen::Known(Vec::new());
                if cards.iter().all(has_none) {
                    problems.insert(Problem::NoAddress);
                }
                Seen::Known(cards)
            }
        };
        self.look_at_the_disks(image, &mut problems);

        let mut problems: Vec<Problem> = problems.into_iter().collect();
        problems.sort_by_key(Problem::weight);
        Server {
            start,
            firmware,
            memory,
            cards,
            dns: self.dns(),
            problems,
        }
    }
}

#[cfg(test)]
#[path = "look_test.rs"]
mod look_test;
