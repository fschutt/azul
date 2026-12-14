#!/usr/bin/env python3
"""perf-classify.py <perf report text> [top]

Input: `perf report --stdio --no-children --sort dso,sym -F overhead,dso,sym` (lines "  12.34%  dso  [.] symbol"), of a Wasmer process.
Output: the share of each group of all samples, and the top symbols of each group. The groups answer "where does the time go":
  generated code   the compiled WASM code (JIT symbols of the perfmap, or anonymous executable memory)
  page faults      kernel: page faults and page clearing
  kernel scheduling  kernel: context switches, sched_yield, futex, waiting
  kernel syscalls  kernel: everything else (file system, pipes, mmap, clocks)
  unwinder         libgcc and the dynamic linker's frame lookup, backtraces
  allocator        malloc, free and friends of the host and of the guest's own allocator symbols
  locks            mutexes, spin loops, atomics of the runtime
  fs layer         the virtual file system and the host file system of WASIX
  wasix syscalls   the WASIX system call implementations
  vm libcalls      memory.grow, memory.size, memory.copy, table operations, trap helpers of the engine
  wasmer other     the rest of the runtime
  libc             libc and libm
  other"""
import collections
import re
import sys

RULES = [
    ("unwinder", re.compile(r"_Unwind|__gcc_personality|_dl_find_object|dl_iterate_phdr|search_object|btree_|unwind::|backtrace|Backtrace|_Unwind_Find_FDE|__register_frame|__deregister_frame|gimli|addr2line", re.I)),
    ("allocator", re.compile(r"\b(malloc|free|realloc|calloc|cfree|posix_memalign|aligned_alloc)\b|_int_malloc|_int_free|malloc_consolidate|dlmalloc|dlfree|jemalloc|\bmi_|__rust_alloc|__rdl_|alloc::alloc|alloc::raw_vec|RawVec|tcache|arena|sysmalloc|unlink_chunk")),
    ("locks", re.compile(r"mutex|rwlock|spin|parking_lot|lock_api|RawMutex|RawRwLock|__lll_|sem_wait|sem_post|pthread_cond|condvar|Condvar|futex_wait|futex_wake|Notify|notify_", re.I)),
    ("fs layer", re.compile(r"virtual_fs|host_fs|mem_fs|FileSystem|std::fs|std::sys::fs|fs::File|FdTable|fd_table|Inode|inode|path_open|fd_readdir|path_filestat|readdir", re.I)),
    ("wasix syscalls", re.compile(r"wasmer_wasix|wasix::|syscalls::|WasiEnv|wasi_env|__asyncify|block_on|tokio|futures::|poll_", re.I)),
    ("vm libcalls", re.compile(r"wasmer_vm|libcall|memory32|memory_|table_(get|set|copy|fill|init|grow|size)|data_drop|elem_drop|raise_trap|probestack|func_ref|VMSharedMemory|VMMemory|imported_memory|local_memory", re.I)),
]
KERNEL_PF = re.compile(r"page_fault|handle_mm_fault|clear_page|do_anonymous_page|filemap_fault|do_user_addr_fault|exc_page_fault|do_fault|wp_page|handle_pte_fault|lru_cache_add|shmem_fault|try_charge|alloc_pages|get_page_from_freelist|zap_pte|unmap_page_range|free_pages|release_pages|__rmqueue|clear_huge|do_huge|do_wp_page|folio")
KERNEL_FUTEX = re.compile(r"futex|sched_yield|schedule|__switch_to|finish_task_switch|try_to_wake_up|wake_up|pick_next|ttwu|hrtimer|do_nanosleep|poll|epoll|select|ep_|signal")


def group(dso, sym):
    d = dso.strip("[]")
    if "kernel" in d:
        if KERNEL_PF.search(sym):
            return "page faults"
        if KERNEL_FUTEX.search(sym):
            return "kernel scheduling"
        return "kernel syscalls"
    if "anon" in d or d.endswith(".map") or d.startswith(("JIT", "jit", "memfd", "/memfd", "perf-")) or d.endswith("(deleted)"):
        return "generated code"
    for name, rx in RULES:
        if rx.search(sym):
            return name
    if d.startswith(("libgcc", "ld-linux")):
        return "unwinder" if d.startswith("libgcc") else "libc"
    if d.startswith(("libc", "libm", "libpthread")):
        return "libc"
    if "wasmer" in d:
        return "wasmer other"
    return "other (%s)" % d[:24]


def main():
    rows = []
    for line in open(sys.argv[1], errors="replace"):
        m = re.match(r"\s*([0-9.]+)%\s+(\S+)\s+\[(.)\]\s+(.*?)\s*$", line)
        if m:
            rows.append((float(m.group(1)), m.group(2), m.group(4)))
    top = int(sys.argv[2]) if len(sys.argv) > 2 else 8
    g = collections.Counter()
    for p, d, s in rows:
        g[group(d, s)] += p
    print("share of all samples by group (%d symbols):" % len(rows))
    for k, v in g.most_common():
        print("  %-26s %6.2f%%" % (k, v))
    for name in [k for k, v in g.most_common() if v > 0.0][:7]:
        print("--- top symbols of %s" % name)
        n = 0
        for p, d, s in sorted(rows, key=lambda r: -r[0]):
            if group(d, s) == name:
                print("  %6.2f%%  %-18s %s" % (p, d[:18], s[:110]))
                n += 1
                if n >= top:
                    break


if __name__ == "__main__":
    main()
