# Azul from Common Lisp

`hello-world.lisp` is the counter example, `azul-example.asd` its ASDF system. It runs with SBCL and Quicklisp on Linux.

```sh
# azul.lisp, azul.asd and libazul.so of the release next to these files
LD_LIBRARY_PATH=. sbcl --dynamic-space-size 8192 --non-interactive \
  --eval '(push (truename ".") asdf:*central-registry*)' \
  --eval '(ql:quickload :azul-example)' --eval '(azul-hello:run-app)'
```

The binding is one large file, which is why SBCL gets 8 GB for the first start. CFFI needs `pkg-config` and the headers of libffi (`libffi-dev`).
On macOS the window does not open yet: SBCL holds the main thread that AppKit asks for.
