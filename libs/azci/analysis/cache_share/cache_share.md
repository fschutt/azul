# Share of the compile work that a cache hits

Records: records-a.jsonl, records-b.jsonl (3797 calls that exited with 0).

## Repeats within one run

The first compile of a unit pays, the others hit. `cacheable` is a `lib` or `rlib` crate.

| cargo command | calls | rustc s | repeat calls | repeat s | cacheable repeat calls | cacheable repeat s |
|---|---:|---:|---:|---:|---:|---:|
| azul-doc-release | 433 | 948 | 7 | 1 | 3 | 0 |
| dll-e2e | 872 | 2178 | 6 | 1 | 3 | 0 |
| dll-dev | 857 | 712 | 4 | 1 | 1 | 0 |
| engine-tests | 445 | 559 | 164 | 68 | 121 | 62 |
| dll-wasm32-check | 318 | 170 | 80 | 29 | 24 | 14 |
| dll-prod-shared | 872 | 1597 | 6 | 0 | 3 | 0 |
| all | 3797 | 6163 | 267 | 99 | 155 | 77 |

Of all calls 7.0 percent are repeats (1.6 percent of the rustc seconds). The cache takes 4.1 percent of the calls and 1.2 percent of the rustc seconds.

## Two consecutive commits

The last 150 pairs of consecutive commits before 69a5bb23fc (first parent). The units are the graph of the records (3530 units, 6163 rustc s, of which 5067 s in cacheable crates).

Share of the rustc seconds that hit (a unit hits if neither its package nor anything it reads changed, and its crate is cacheable):

| | pairs | median | mean | p25 | p75 |
|---|---:|---:|---:|---:|---:|
| all pairs | 150 | 82.2 % | 71.6 % | 82.2 % | 82.2 % |
| at most 3 packages changed, no global file | 124 | 82.2 % | 80.7 % | | |

17 pairs change the lock file, the root Cargo.toml or the toolchain (everything misses); 13 pairs change no package (docs, workflows, scripts: everything hits).

| pair | packages changed | units that miss | calls that hit | rustc s that hit | of those, cacheable |
|---|---|---:|---:|---:|---:|
| f2f2b85657..3c6282d457 | azul-core, azul-layout | 90 | 97.6 % | 66.8 % | 60.0 % |
| 3c6282d457..f79721ea57 | azul-dll, azul-layout | 44 | 98.8 % | 73.1 % | 65.3 % |
| f79721ea57..e7b3ce6ffa | none | 0 | 100.0 % | 100.0 % | 82.2 % |
| e7b3ce6ffa..ec0322cfa6 | AzMail, AzMeet, azul-forge, azul-localai | 0 | 100.0 % | 100.0 % | 82.2 % |
| ec0322cfa6..d0742589a2 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| d0742589a2..4e00b2454a | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 4e00b2454a..9a40be398d | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 9a40be398d..f4d6470f31 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| f4d6470f31..29e875e0b6 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 29e875e0b6..fac7f2a684 | AzWorkspace, azul-workspace-core | 0 | 100.0 % | 100.0 % | 82.2 % |
| fac7f2a684..df8c1f5001 | azul-storage-azul, azul-workspace-core | 3530 | 0.0 % | 0.0 % | 0.0 % |
| df8c1f5001..def4ea6882 | AzWorkspace | 0 | 100.0 % | 100.0 % | 82.2 % |
| def4ea6882..255c89725a | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 255c89725a..7c9cdaca16 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 7c9cdaca16..438d557518 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 438d557518..b20b73ed82 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| b20b73ed82..ee1ce86a42 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| ee1ce86a42..e80d778655 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| e80d778655..bcb313b0cc | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| bcb313b0cc..d6f2af33bf | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| d6f2af33bf..39e66b88a5 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 39e66b88a5..a567b23300 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| a567b23300..f5f47e6a8c | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| f5f47e6a8c..5d07c9f8f3 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 5d07c9f8f3..c95745ba87 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| c95745ba87..0eb1173631 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 0eb1173631..4d601b6a27 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 4d601b6a27..2c5e2d4db7 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 2c5e2d4db7..82ef59fa75 | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
| 82ef59fa75..69a5bb23fc | azul-doc | 2 | 99.9 % | 98.5 % | 82.2 % |
