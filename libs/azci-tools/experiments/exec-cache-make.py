#!/usr/bin/env python3
"""exec-cache-make.py <wasmer source dir>

NOTE: this makes the FIRST form of the ninth patch, which keyed the remembered hash by the path. The patch in the store is now the diff of the branch
perf/wasix-exec-cache of https://github.com/fschutt/wasmer.git (commit c3f3f8b507, keyed by device and inode, bounded, with tests), without its tests.
The recipe stays as the record of the first form (runs 49002300953, 49003285939).

Makes the ninth Wasmer patch, wasmer-bugs/exec-cache.patch, on a tree of Wasmer v7.6.0 with the eight patches of tools.json applied:
the edits below, anchor by anchor (every anchor must occur exactly once, or the script stops). The patch is `git diff` of the tree after that.
exec-cache-dev.sh runs this script, prints the diff and builds the tree.

What the patch does. A repeated spawn of the same executable read the whole file and hashed it with sha256 again, to ask the module cache for the
module (162 ms for the 116 MB rustc.wasm, 95 percent of a spawn). The binary factory now remembers, for the path of an executable, the identity of the
file and the hash it had. A spawn asks the file for its identity first (device, inode, size, modification time and change time in nanoseconds, from
the open file); when the path and the identity are the same as at the last spawn, the module cache is asked with the remembered hash and the file is not read.
Why the key is safe. The identity is taken before the bytes are read, so a file that is replaced between the two steps leaves an old identity with new
bytes, which the next spawn does not match: it reads again. A file replaced by rename has another inode. A file written in place has another change
time, and the change time cannot be set from a program, so putting the old modification time back does not hide the change. A file that has no host
identity (in memory, not a Unix host), a path that is not the same, a module cache that no longer holds the hash: each of these is a miss, and a miss does
what Wasmer did before: read, hash, compile or load.
One more rule. A file whose modification or change time is less than two seconds old is not remembered. The clock of a file system ticks every few
milliseconds (every two seconds on FAT), so a second change within the tick of the first one leaves the same times; two seconds are longer than any tick."""
import sys
from pathlib import Path


def edit(path, pairs):
    s = path.read_text()
    for old, new in pairs:
        n = s.count(old)
        if n != 1:
            sys.exit("anchor found %d times in %s: %r" % (n, path, old[:100]))
        s = s.replace(old, new)
    path.write_text(s)


src = Path(sys.argv[1])

# virtual-fs: a file can say what it is on the host
edit(src / "lib/virtual-fs/src/lib.rs", [(
    "    /// the size of the file in bytes\n    fn size(&self) -> u64;\n",
    """    /// the size of the file in bytes
    fn size(&self) -> u64;

    /// What names the file on the host, if it is a host file: device, inode, size, time of the last modification and time of
    /// the last change of the inode, both in nanoseconds. A file that is not a host file answers `None`.
    fn host_identity(&self) -> Option<[u64; 5]> {
        None
    }
""")])

edit(src / "lib/virtual-fs/src/host_fs.rs", [(
    "    fn size(&self) -> u64 {\n        self.metadata().len()\n    }\n\n    fn set_len(&mut self, new_size: u64) -> crate::Result<()> {\n        fs::File::set_len(&self.inner_std, new_size).map_err(Into::into)\n    }\n",
    """    fn size(&self) -> u64 {
        self.metadata().len()
    }

    fn host_identity(&self) -> Option<[u64; 5]> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let m = self.inner_std.metadata().ok()?;
            let ns = |secs: i64, nanos: i64| (secs as u64).wrapping_mul(1_000_000_000).wrapping_add(nanos as u64);
            Some([
                m.dev(),
                m.ino(),
                m.len(),
                ns(m.mtime(), m.mtime_nsec()),
                ns(m.ctime(), m.ctime_nsec()),
            ])
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    fn set_len(&mut self, new_size: u64) -> crate::Result<()> {
        fs::File::set_len(&self.inner_std, new_size).map_err(Into::into)
    }
""")])

# wasix: the binary factory
edit(src / "lib/wasix/src/bin_factory/mod.rs", [
    ("    runtime::module_cache::HashedModuleData,\n};\n", "    runtime::module_cache::{HashedModuleData, ModuleCache},\n};\n"),
    ("    pub(crate) local: Arc<RwLock<HashMap<String, Option<CommandBinaryPackage>>>>,\n}\n",
     "    pub(crate) local: Arc<RwLock<HashMap<String, Option<CommandBinaryPackage>>>>,\n"
     "    /// What a spawn remembers about an executable, by its path: the identity of the file at that spawn (device, inode, size, time of the\n"
     "    /// last modification and time of the last change, the times in nanoseconds) and the hash of its bytes.\n"
     "    /// A hit means that the path and the identity are the same as at the last spawn, so the file holds the same bytes: the module cache is\n"
     "    /// asked with the remembered hash and the file is neither read nor hashed again. A miss does what was done before: read, hash, load.\n"
     "    /// Why a hit is safe when a program overwrites an executable (a build that replaces a tool): the identity is taken before the bytes are\n"
     "    /// read, so a change in between leaves an old identity with new bytes, which the next spawn does not match. A file that is replaced by a\n"
     "    /// rename or by a new file has another inode. A file that is written in place gets a new change time, which a program cannot set, so\n"
     "    /// putting the old modification time back does not hide it. A file changed less than two seconds ago is not remembered at all: the clock\n"
     "    /// of a file system ticks in steps, and a second change within the same step would leave the same times.\n"
     "    exec_hashes: Arc<RwLock<HashMap<String, ([u64; 5], wasmer_types::ModuleHash)>>>,\n}\n"),
    ("            local: Arc::new(RwLock::new(HashMap::new())),\n",
     "            local: Arc::new(RwLock::new(HashMap::new())),\n            exec_hashes: Arc::new(RwLock::new(HashMap::new())),\n"),
    ("                Executable::Wasm(_) | Executable::Script(_) => None,\n",
     "                Executable::Wasm(_) | Executable::KnownWasm(_) | Executable::Script(_) => None,\n"),
    ("                let (resolved_name, executable) = self\n", "                let (resolved_name, executable, identity) = self\n"),
    ("""                    Executable::Wasm(bytes) => {
                        let data = HashedModuleData::new(bytes.clone());
                        commit_script_args(&env, rewritten_args);
                        return spawn_exec_wasm(data, name.as_str(), env, &self.runtime).await;
                    }
""", """                    Executable::Wasm(bytes) => {
                        let data = HashedModuleData::new(bytes.clone());
                        if let Some(identity) = identity {
                            // A file that was changed only a moment ago can be changed again within the same tick of the
                            // clock of the file system, with the same times. Such a file is not remembered; the spawns that
                            // come later than that find it unchanged or read it again.
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |d| d.as_nanos() as u64);
                            if now.saturating_sub(identity[3].max(identity[4])) > 2_000_000_000 {
                                self.exec_hashes
                                    .write()
                                    .unwrap()
                                    .insert(name.clone(), (identity, *data.hash()));
                            }
                        }
                        commit_script_args(&env, rewritten_args);
                        return spawn_exec_wasm(data, name.as_str(), env, &self.runtime).await;
                    }
                    Executable::KnownWasm(hash) => {
                        // The file is the one that was hashed before: the module cache is asked with that hash. If it
                        // does not hold the module, forget the file and take the way of a file not seen before.
                        let engine = self.runtime.engine();
                        match self.runtime.module_cache().load(hash, &engine).await {
                            Ok(module) => {
                                commit_script_args(&env, rewritten_args);
                                return spawn_exec_module(module, env, &self.runtime);
                            }
                            Err(_) => {
                                self.exec_hashes.write().unwrap().remove(name.as_str());
                                continue;
                            }
                        }
                    }
"""),
    ("    ) -> Result<Option<(String, Executable)>, SpawnError> {\n        if name.contains('/') {\n",
     "    ) -> Result<Option<(String, Executable, Option<[u64; 5]>)>, SpawnError> {\n        if name.contains('/') {\n"),
    ("            return Ok(executable.map(|executable| (name, executable)));\n",
     "            return Ok(executable.map(|(executable, identity)| (name, executable, identity)));\n"),
    ("            if let Some(executable) = self.get_executable_from_wasi_fs(&path, env).await? {\n                return Ok(Some((path, executable)));\n",
     "            if let Some((executable, identity)) = self.get_executable_from_wasi_fs(&path, env).await? {\n                return Ok(Some((path, executable, identity)));\n"),
    ("    ) -> Result<Option<Executable>, SpawnError> {\n        if let Some(binary) = self.local.read().unwrap().get(path).cloned().flatten() {\n            return Ok(Some(Executable::BinaryPackage(binary)));\n        }\n",
     """    ) -> Result<Option<(Executable, Option<[u64; 5]>)>, SpawnError> {
        if let Some(binary) = self.local.read().unwrap().get(path).cloned().flatten() {
            return Ok(Some((Executable::BinaryPackage(binary), None)));
        }
        // The identity of the file is taken before its bytes are read, never after.
        let identity = executable_identity(env, path);
        if let Some(identity) = identity {
            let known = self.exec_hashes.read().unwrap().get(path).copied();
            if let Some((remembered, hash)) = known {
                if remembered == identity {
                    return Ok(Some((Executable::KnownWasm(hash), Some(identity))));
                }
            }
        }
"""),
    ("                Ok(Some(executable))\n            }\n            // A script whose shebang cannot be used",
     "                Ok(Some((executable, identity)))\n            }\n            // A script whose shebang cannot be used"),
    ("pub enum Executable {\n    Wasm(OwnedBuffer),\n", "pub enum Executable {\n    Wasm(OwnedBuffer),\n    /// A file whose bytes were hashed at an earlier spawn and have not changed since: only the hash.\n    KnownWasm(wasmer_types::ModuleHash),\n"),
    ("async fn load_executable_from_wasi_fs(\n",
     """/// What names the file behind `path` on the host: device, inode, size, modification time and change time (see `VirtualFile::host_identity`).
/// The file is opened the way `load_executable_from_wasi_fs` finds it. `None` when it is not a host file or cannot be opened.
fn executable_identity(env: &WasiEnv, path: &str) -> Option<[u64; 5]> {
    let backing = match env
        .state
        .fs
        .get_inode_at_path(&env.state.inodes, VIRTUAL_ROOT_FD, path, true)
    {
        Ok(inode) => {
            let kind = inode.read();
            match &*kind {
                Kind::File { path, .. } => path.clone(),
                _ => return None,
            }
        }
        Err(_) => std::path::PathBuf::from(path),
    };
    let file = env
        .fs_root()
        .new_open_options()
        .read(true)
        .open(&backing)
        .ok()?;
    file.host_identity()
}

async fn load_executable_from_wasi_fs(
"""),
])
print("exec-cache: edits made in virtual-fs and in the binary factory")
