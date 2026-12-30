//! The caps of the runner itself, in one place. A value over its cap is refused or capped with a sentence that says so;
//! no cap here crashes the program. The caps of one site's app (memory, time of a request, size of a body) are the site's own, from the
//! `[run]` table of its sdt.toml, and are checked by the packager; these are the caps of the program that runs them.

/// The caps of one runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The apps that run at the same moment, all sites together (live, candidate and preview versions).
    pub instances: usize,
    /// The versions of one site that run at the same moment: the live one and one more.
    pub instances_per_site: usize,
    /// The first and the last loopback port that apps may take.
    pub port_first: u16,
    pub port_last: u16,
    /// The minutes after which a version that is not live and has had no request is stopped.
    pub idle_minutes: u64,
    /// The requests of visitors that the proxy has open here at the same moment. It is above the queue of one site, so that a site with a
    /// full queue leaves room for the others; the calls of the proxy have places of their own on top.
    pub connections: usize,
    /// The bytes of a request head from the proxy.
    pub head_bytes: usize,
    /// The seconds the proxy has to send its request head. They are also the longest pause in a body when the proxy does not say one.
    pub read_seconds: u64,
    /// The bytes of a request body that are kept in memory; a larger body goes to a file in the spool folder.
    pub memory_body_bytes: usize,
    /// The bytes that the bodies of all visitors may have in the spool folder at the same moment, and the ones to one site. A site whose `body_mb` is
    /// more than that may have one body of that size there.
    pub spool_bytes: u64,
    pub spool_bytes_of_a_site: u64,
    /// The bytes that stay free on the disk when a body goes there.
    pub stay_free_bytes: u64,
    /// The bytes of a call to `/v1/` (an announcement with its secrets).
    pub call_bytes: usize,
    /// The seconds between two restarts of an app that keeps failing, one for each failure, the last one repeated.
    pub restart_waits: [u64; 6],
    /// The failed starts within `failed_window_seconds` after which an app is set to failed.
    pub failed_starts: usize,
    pub failed_window_seconds: u64,
    /// The seconds an app may be over its memory limit before it is restarted.
    pub memory_grace_seconds: u64,
    /// An app that ran this long came up well: a new start of it counts as no failed one, and one for its memory waits until nobody asks.
    pub ran_well_seconds: u64,
    /// The seconds between the TERM and the KILL that end an app.
    pub kill_after_seconds: u64,
    /// The processes of one app at the same moment, more than the machine has processors only while these are idle ([`crate::workers`]); 1 is the first process alone.
    pub workers: usize,
    /// The seconds without a request after which a worker ends.
    pub worker_rest_seconds: u64,
    /// The MiB of memory that stay free when a worker starts.
    pub room_mb: u64,
    /// The bytes of the log of a site in one file, and the files kept.
    pub log_file_bytes: u64,
    pub log_files: usize,
    /// The lines of the log of a site that stay in memory.
    pub log_ring_lines: usize,
    /// The bytes of one log line.
    pub log_line_bytes: usize,
    /// The files a quota check counts in one folder; past this the check stops and says so.
    pub quota_walk_entries: usize,
    /// The sandboxes of the server functions of all sites together, and the ones of one site that serve a call at the same moment.
    pub sandboxes: usize,
    pub sandboxes_per_site: usize,
    /// The sandboxes that stand by for one site at most. One is always there for a site with server functions.
    pub sandboxes_ahead: usize,
    /// The calls of server functions that are open at the same moment, of all sites. They are counted apart from `connections`, so that calls
    /// that wait take no place from the pages.
    pub function_connections: usize,
    /// The calls of one site that wait for a sandbox, and how long they do.
    pub function_queue: usize,
    pub function_queue_seconds: u64,
    /// The seconds a request that no other server can take waits for an app that starts, and how many wait at the same moment, all sites
    /// together: one more is told at once to try again, so that the sites whose app runs keep their connections.
    pub start_wait_seconds: u64,
    pub start_waiting: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            instances: 4,
            instances_per_site: 2,
            port_first: 20_000,
            port_last: 29_999,
            idle_minutes: 15,
            connections: 864,
            head_bytes: 16 * 1024,
            read_seconds: 30,
            memory_body_bytes: 1024 * 1024,
            spool_bytes: 8 << 30,
            spool_bytes_of_a_site: 2 << 30,
            stay_free_bytes: crate::files::KEEP_FREE,
            call_bytes: 256 * 1024,
            restart_waits: [1, 2, 4, 8, 16, 60],
            failed_starts: 5,
            failed_window_seconds: 600,
            memory_grace_seconds: 10,
            ran_well_seconds: 60,
            kill_after_seconds: 10,
            workers: 8,
            worker_rest_seconds: 300,
            room_mb: 256,
            log_file_bytes: 10 * 1024 * 1024,
            log_files: 3,
            log_ring_lines: 1000,
            log_line_bytes: 8 * 1024,
            quota_walk_entries: 2_000_000,
            sandboxes: 24,
            sandboxes_per_site: 4,
            sandboxes_ahead: 3,
            function_connections: 256,
            function_queue: 64,
            function_queue_seconds: 5,
            start_wait_seconds: 10,
            start_waiting: 64,
        }
    }
}

impl Limits {
    /// Sets a cap by its name, as the command line writes it. The value is capped to its range with a sentence that names it.
    ///
    /// # Errors
    ///
    /// A sentence for an unknown name, a value that is no number, or a value outside the range of its cap.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        let number: u64 = value.parse().map_err(|_| format!("{name}: {value:?} is a whole number"))?;
        let check = |least: u64, most: u64| -> Result<u64, String> {
            if (least..=most).contains(&number) {
                Ok(number)
            } else {
                Err(format!("{name}: {number} is outside {least} to {most}"))
            }
        };
        match name {
            "instances" => self.instances = check(1, 256)? as usize,
            "instances-per-site" => self.instances_per_site = check(1, 8)? as usize,
            "port-first" => self.port_first = check(1024, 65_535)? as u16,
            "port-last" => self.port_last = check(1024, 65_535)? as u16,
            "idle-minutes" => self.idle_minutes = check(1, 10_080)?,
            "connections" => self.connections = check(1, 4096)? as usize,
            "head-bytes" => self.head_bytes = check(1024, 1024 * 1024)? as usize,
            "read-seconds" => self.read_seconds = check(1, 600)?,
            "memory-body-bytes" => self.memory_body_bytes = check(1024, 64 * 1024 * 1024)? as usize,
            "spool-mb" => self.spool_bytes = check(1, 1024 * 1024)? << 20,
            "spool-mb-of-a-site" => self.spool_bytes_of_a_site = check(1, 1024 * 1024)? << 20,
            "failed-starts" => self.failed_starts = check(1, 100)? as usize,
            "memory-grace-seconds" => self.memory_grace_seconds = check(1, 600)?,
            "kill-after-seconds" => self.kill_after_seconds = check(1, 600)?,
            "workers" => self.workers = check(1, 256)? as usize,
            "worker-rest-seconds" => self.worker_rest_seconds = check(1, 86_400)?,
            "room-mb" => self.room_mb = check(0, 1024 * 1024)?,
            "sandboxes" => self.sandboxes = check(1, 1024)? as usize,
            "sandboxes-per-site" => self.sandboxes_per_site = check(1, 256)? as usize,
            "sandboxes-ahead" => self.sandboxes_ahead = check(1, 64)? as usize,
            "function-connections" => self.function_connections = check(1, 4096)? as usize,
            "function-queue" => self.function_queue = check(0, 4096)? as usize,
            "function-queue-seconds" => self.function_queue_seconds = check(1, 120)?,
            "start-wait-seconds" => self.start_wait_seconds = check(0, 60)?,
            "start-waiting" => self.start_waiting = check(0, 4096)? as usize,
            _ => return Err(format!("{name} is no setting of azrun (the settings are instances, instances-per-site, port-first, port-last, idle-minutes, connections, head-bytes, read-seconds, memory-body-bytes, spool-mb, spool-mb-of-a-site, failed-starts, memory-grace-seconds, kill-after-seconds, workers, worker-rest-seconds, room-mb, sandboxes, sandboxes-per-site, sandboxes-ahead, function-connections, function-queue, function-queue-seconds, start-wait-seconds, start-waiting)")),
        }
        Ok(())
    }

    /// Whether the settings fit together, asked when the last one is set: a range of ports that moves is above its old end until both are written.
    ///
    /// # Errors
    ///
    /// A sentence for a range of ports that ends before it begins.
    pub fn check(&self) -> Result<(), String> {
        if self.port_first > self.port_last {
            return Err(format!("port-first {} is above port-last {}", self.port_first, self.port_last));
        }
        Ok(())
    }

    /// The connections that the visitors of one site may have at the same moment, so that a busy site takes none of the others. Those who wait for an
    /// app that starts are counted apart.
    #[must_use]
    pub fn share_of_a_site(&self) -> usize {
        (self.connections.saturating_sub(self.start_waiting) / self.instances.max(1)).max(1)
    }

    /// The bodies of visitors that may come at the same moment: half of the connections of a site, so that whoever only reads has a place, and an
    /// eighth of them from one address.
    #[must_use]
    pub fn bodies(&self) -> crate::bodies::Most {
        let share = self.share_of_a_site();
        crate::bodies::Most { of_a_site: (share / 2).max(1), of_an_address: (share / 8).max(1) }
    }

    /// The bytes that bodies may have on the disk, for a site that takes bodies of `body` bytes. Each site can take at least one.
    #[must_use]
    pub fn bodies_on_disk(&self, body: u64) -> crate::bodies::MostBytes {
        crate::bodies::MostBytes { of_all_sites: self.spool_bytes.max(body), of_a_site: self.spool_bytes_of_a_site.max(body), stay_free: self.stay_free_bytes }
    }

    /// The bytes that the answers of apps may have on the disk while slow visitors read them ([`crate::ahead`]): half of what the bodies may have, and
    /// they count together. So a page that writes without an end leaves the uploads of its site the other half.
    #[must_use]
    pub fn answers_on_disk(&self) -> crate::bodies::MostBytes {
        crate::bodies::MostBytes { of_all_sites: self.spool_bytes / 2, of_a_site: self.spool_bytes_of_a_site / 2, stay_free: self.stay_free_bytes }
    }

    /// The seconds to wait before the restart that follows the `failures`-th failure in a row (1 for the first).
    #[must_use]
    pub fn restart_wait(&self, failures: usize) -> u64 {
        let at = failures.saturating_sub(1).min(self.restart_waits.len() - 1);
        self.restart_waits[at]
    }
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod tests;
