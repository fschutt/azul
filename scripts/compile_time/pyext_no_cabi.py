#!/usr/bin/env python3
"""Measurement only: a copy of dll/Cargo.toml in which `python-extension` leaves out `cabi_export` and `rust_api`.

The Python module calls azul_core and azul_layout directly. The 46,000 C functions of dll_api_internal.rs (`Az*_delete`,
`_clone`, `_hash`, ...) are for C callers, yet the pyext build compiles and exports them because `dist` names
`cabi_export`. This script runs on the runner's checkout, never in the repository. Build with
`--no-default-features --features python-extension,std,logging,a11y,all_img_formats`.
"""
import re
p = "dll/Cargo.toml"
t = open(p).read()
m = re.search(r"^dist = \[(.*?)^\]\n", t, re.S | re.M)
body = m.group(1)
body = body.replace('"cabi_export",', '"cabi_internal",').replace('"rust_api",', "")
t = t.replace(m.group(0), m.group(0) + "dist-python = [" + body + "]\n", 1)
# `link-static` and `default` name cabi_export too, so the feature set of the build must not carry them
n = t.count('python-extension = ["dist", "pyo3", "pyo3_logger", "link-static"]')
t = t.replace('python-extension = ["dist", "pyo3", "pyo3_logger", "link-static"]', 'python-extension = ["dist-python", "pyo3", "pyo3_logger"]', 1)
open(p, "w").write(t)
print("python-extension now names dist-python (without cabi_export, rust_api); replaced:", n)
