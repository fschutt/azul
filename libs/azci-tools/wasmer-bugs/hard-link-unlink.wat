;; Reproduction: after link("first.txt", "second.txt"), unlink("first.txt") must delete
;; first.txt from the disk and leave second.txt.
;;   mkdir app && echo content > app/first.txt
;;   wasmer run hard-link-unlink.wat --volume ./app:/app && ls app     (only second.txt)
(module
  (import "wasi_snapshot_preview1" "path_link"
    (func $path_link (param i32 i32 i32 i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "path_unlink_file"
    (func $unlink (param i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 0) "app/first.txt")
  (data (i32.const 32) "app/second.txt")
  (func (export "_start")
    (local $err i32)
    ;; fd 3 is the root folder; exit code = the error number of the call that failed
    (local.set $err
      (call $path_link
        (i32.const 3) (i32.const 0) (i32.const 0) (i32.const 13)
        (i32.const 3) (i32.const 32) (i32.const 14)))
    (if (local.get $err) (then (call $exit (local.get $err))))
    (call $exit (call $unlink (i32.const 3) (i32.const 0) (i32.const 13)))))
