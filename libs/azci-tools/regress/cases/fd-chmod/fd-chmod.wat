;; Reproduction: a file that a program made on a mounted folder gets the execute bit through fd_chmod.
;;   mkdir app && wasmer run fd-chmod.wat --volume ./app:/app && ls -l app/out     (-rwxr-xr-x)
;; An engine without the call stops at the start: unknown import wasix_32v1.fd_chmod.
;; NOTE: the program takes the descriptor 3 as the root folder, with the path app/out below it, as hard-link.wat does. Measured on the box with a test engine (v7.6.0 plus the
;; eight patches that are not napi plus fd_chmod with the first mask, 17 Dec 2026): fd 3 was the root folder and app/out got -rwxr-xr-x. A run on an engine built from the
;; patch files of tools.json (a run id) is not recorded yet.
(module
  (import "wasi_snapshot_preview1" "path_open"
    (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
  (import "wasix_32v1" "fd_chmod" (func $fd_chmod (param i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 0) "app/out")
  (func (export "_start")
    (local $err i32)
    ;; fd 3 is the root folder; the exit code is the error number of the call that failed
    ;; oflags 1 = create, rights 66 = fd_read and fd_write; the new descriptor is written to address 64
    (local.set $err
      (call $path_open
        (i32.const 3) (i32.const 0) (i32.const 0) (i32.const 7)
        (i32.const 1) (i64.const 66) (i64.const 0) (i32.const 0) (i32.const 64)))
    (if (local.get $err) (then (call $exit (local.get $err))))
    ;; mode 493 = 0o755
    (local.set $err (call $fd_chmod (i32.load (i32.const 64)) (i32.const 493)))
    (if (local.get $err) (then (call $exit (local.get $err))))
    (call $exit (call $fd_close (i32.load (i32.const 64))))))
