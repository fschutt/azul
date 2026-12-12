Machine: INTEL(R) XEON(R) PLATINUM 8573C, 4 cores, 15987 MB, Linux 6.8.0-1073-azure, release: 1.100.1.

| variant | flags | env | azul_layout peak MB | s | azul peak MB | s | rlib MB | libazul.so MB | under 4 GiB | exit |
|---|---|---|---:|---:|---:|---:|---:|---:|---|---:|
| cold | - | - | 5343 | 385.8 | 4959 | 269.1 | 194.1 | 81.5 | no | 0 |
| base | - | - | - | - | 4961 | 268.3 | 194.1 | 81.5 | no | 0 |
| time-passes | azul=-Ztime-passes | - | - | - | 4957 | 271.6 | 194.1 | 81.5 | no | 0 |
| cgu4 | azul=-Ccodegen-units=4 | - | - | - | 6150 | 136.7 | 194.1 | 82.4 | no | 0 |
| cgu16 | azul=-Ccodegen-units=16 | - | - | - | 5220 | 137.5 | 194.1 | 83.0 | no | 0 |
| opt2 | azul=-Copt-level=2 | - | - | - | 4964 | 269.1 | 194.1 | 81.1 | no | 0 |
| opt1 | azul=-Copt-level=1 | - | - | - | 4444 | 198.9 | 194.1 | 82.6 | no | 0 |
| opts | azul=-Copt-level=s | - | - | - | 4443 | 180.0 | 194.1 | 78.8 | no | 0 |
| debuginfo1 | azul=-Cdebuginfo=1 | - | - | - | 6031 | 301.3 | 194.1 | 81.5 | no | 0 |
| share-generics | azul=-Zshare-generics | - | - | - | 4537 | 179.4 | 194.1 | 80.6 | no | 0 |
| lto-off | azul=-Clto=off | - | - | - | 4958 | 271.7 | 194.1 | 81.5 | no | 0 |
| embed-bitcode-off | azul=-Cembed-bitcode=no | - | - | - | 4958 | 266.2 | 194.1 | 81.5 | no | 0 |
| threads1 | azul=-Zthreads=1 | - | - | - | 4961 | 271.7 | 194.1 | 81.5 | no | 0 |
| jobs1 | azul= | CARGO_BUILD_JOBS=1 | - | - | 6851 | 272.1 | 194.1 | 81.5 | no | 0 |
| cgu16-jobs1 | azul=-Ccodegen-units=16 | CARGO_BUILD_JOBS=1 | - | - | 4933 | 275.5 | 194.1 | 83.0 | no | 0 |

Phases of azul (time-passes): 97 passes, the memory ends at 5175 MB in `codegen_to_LLVM_IR`.

| pass | s | rss start MB | rss end MB | added MB |
|---|---:|---:|---:|---:|
| expand_crate | 2.397 | 43 | 1376 | 1332 |
| resolve_crate | 1.613 | 1376 | 1606 | 230 |
| type_check_crate | 7.991 | 1826 | 2479 | 653 |
| MIR_borrow_checking | 10.577 | 2479 | 3359 | 880 |
| monomorphization_collector_graph_walk | 6.331 | 3714 | 4384 | 670 |
| generate_crate_metadata | 16.09 | 3395 | 4353 | 958 |
| codegen_to_LLVM_IR | 5.255 | 4355 | 5175 | 820 |
| LLVM_passes | 220.438 | 5175 | 2181 | -2994 |
| link_crate | 1.028 | 2181 | 1158 | -1023 |
| total | 271.598 | 27 | 208 | 181 |

The passes that add the most:

| pass | s | rss start MB | rss end MB | added MB |
|---|---:|---:|---:|---:|
| expand_crate | 2.397 | 43 | 1376 | 1332 |
| macro_expand_crate | 2.397 | 43 | 1376 | 1332 |
| generate_crate_metadata | 16.09 | 3395 | 4353 | 958 |
| MIR_borrow_checking | 10.577 | 2479 | 3359 | 880 |
| codegen_crate | 5.256 | 4353 | 5175 | 822 |
| codegen_to_LLVM_IR | 5.255 | 4355 | 5175 | 820 |
| monomorphization_collector_graph_walk | 6.331 | 3714 | 4384 | 670 |
| type_check_crate | 7.991 | 1826 | 2479 | 653 |

Phases of azul_layout (time-passes): 69 passes, the memory ends at 4657 MB in `codegen_to_LLVM_IR`.

| pass | s | rss start MB | rss end MB | added MB |
|---|---:|---:|---:|---:|
| expand_crate | 1.255 | 44 | 884 | 840 |
| resolve_crate | 0.911 | 884 | 1015 | 131 |
| type_check_crate | 7.802 | 1231 | 1745 | 514 |
| MIR_borrow_checking | 9.532 | 1745 | 2551 | 806 |
| monomorphization_collector_graph_walk | 5.914 | 3109 | 3576 | 466 |
| generate_crate_metadata | 17.631 | 2588 | 3593 | 1005 |
| codegen_to_LLVM_IR | 4.899 | 3593 | 4657 | 1064 |
| LLVM_passes | 192.25 | 4657 | 2287 | -2370 |
| link_crate | 0.192 | 2287 | 1339 | -948 |
| total | 237.884 | 27 | 184 | 157 |

The passes that add the most:

| pass | s | rss start MB | rss end MB | added MB |
|---|---:|---:|---:|---:|
| codegen_to_LLVM_IR | 4.899 | 3593 | 4657 | 1064 |
| codegen_crate | 4.899 | 3593 | 4657 | 1064 |
| generate_crate_metadata | 17.631 | 2588 | 3593 | 1005 |
| expand_crate | 1.255 | 44 | 884 | 840 |
| macro_expand_crate | 1.255 | 44 | 884 | 840 |
| MIR_borrow_checking | 9.532 | 1745 | 2551 | 806 |
| type_check_crate | 7.802 | 1231 | 1745 | 514 |
| monomorphization_collector_graph_walk | 5.914 | 3109 | 3576 | 466 |
