;; Reproduction: a hard link made on a mounted folder never reaches the disk.
;;   mkdir app && echo content > app/first.txt
;;   wasmer run hard-link.wat --volume ./app:/app && ls app     (second.txt must be there)
(module
  (import "wasi_snapshot_preview1" "path_link"
    (func $path_link (param i32 i32 i32 i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 0) "app/first.txt")
  (data (i32.const 32) "app/second.txt")
  (func (export "_start")
    ;; fd 3 is the root folder; exit code = the error number of path_link
    (call $exit
      (call $path_link
        (i32.const 3) (i32.const 0) (i32.const 0) (i32.const 13)
        (i32.const 3) (i32.const 32) (i32.const 14)))))
