Unit graphs: 196 cargo commands gave a graph, 36 are not a build of the workspace, 9 failed. 158 (job, step) executions of the run have a graph; 3 places of commands did not run in this run.
Compile share of a step: build/check/clippy/doc 1.0, test/run/bench 0.5 (assumed). Total unit seconds spread over the executions: 45283 s (12.6 h).

| class | strict (producer finished first): seconds | share | any earlier job: seconds | share |
|---|---:|---:|---:|---:|
| identical | 6211 | 13.7 % | 8155 | 18.0 % |
| profile-only | 16924 | 37.4 % | 15743 | 34.8 % |
| check-build | 78 | 0.2 % | 79 | 0.2 % |
| check-build-profile | 464 | 1.0 % | 560 | 1.2 % |
| all | 23677 | 52.3 % | 24537 | 54.2 % |

Of the duplicate seconds, units of crates.io and git (not of the workspace): strict 20993 s, any 21459 s.

| cargo command without a graph | commands | reason |
|---|---:|---|
| cargo install | 16 | cargo install is not a build of the workspace |
| cargo tree | 6 | a word is made up when the job runs |
| cargo build | 3 | For more information, try '--help'. |
| cargo run | 3 | For more information, try '--help'. |
| cargo miri | 2 | cargo miri without test or run |
| cargo build | 2 | a word is made up when the job runs |
| cargo ndk | 2 | a word is made up when the job runs |
| cargo build | 1 | See https://github.com/rust-lang/cargo/issues/8002 for more information about the `--unit-graph` flag. |
| cargo fuzz | 1 | cargo fuzz is not a build of the workspace |
| cargo build | 1 | the folder azul is not in the checkout |
| cargo check | 1 | For more information, try '--help'. |
| cargo deny | 1 | a word is made up when the job runs |
| cargo deny | 1 | cargo deny is not a build of the workspace |
| cargo fetch | 1 | a word is made up when the job runs |
| cargo geiger | 1 | a word is made up when the job runs |
| cargo package | 1 | cargo package is not a build of the workspace |
| cargo publish | 1 | cargo publish is not a build of the workspace |
| cargo test | 1 | For more information, try '--help'. |

`cargo install` commands that several jobs run with the same words: 2; the repeats take 349 s in this run (everything but the longest run of each).
  - `cargo install cross --git https://github.com/cross-rs/cross --rev 8c1a8aa4b661711f4b7b6ac0`: 8 jobs, 366 s
  - `cargo install cargo-ndk --version 4.1.2 --locked`: 2 jobs, 64 s
