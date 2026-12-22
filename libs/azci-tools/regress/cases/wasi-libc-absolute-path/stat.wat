;; What wasi-libc makes of stat("/w/sub/a.txt"): the path without its slash, below the folder "/" (descriptor 3). Exits with the errno.
;; The program calls WASIX too (proc_id), as a program of wasi-libc does that starts others.
(module
  (import "wasi_snapshot_preview1" "path_filestat_get" (func $stat (param i32 i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
  (import "wasix_32v1" "proc_id" (func $proc_id (param i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 16) "w/sub/a.txt")
  (func (export "_start")
    (drop (call $proc_id (i32.const 0)))
    (call $exit (call $stat (i32.const 3) (i32.const 0) (i32.const 16) (i32.const 11) (i32.const 64)))))
