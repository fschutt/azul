### run 47498680679

| hosted runners of GitHub, the speed they have | wall h / machine h | jobs placed | jobs left out |
|---|---:|---:|---:|
| with macOS (the model of section 1) | 5.1 / 28.3 | 136 of 136 | 0 |
| macOS set aside | 3.6 / 20.0 | 112 of 136 | 24 |

Own machines instead of the hosted Linux runners, macOS set aside, cache off. Rows: own machines (8 cores, speed of a
hosted core). Columns: how many times slower the wasm lane compiles than the native one.

| own machines | ratio 3.4 | ratio 2.5 | ratio 2.0 | ratio 1.5 | ratio 1.0 |
|---|---:|---:|---:|---:|---:|
| 1 | 13.2 / 31.2 | 11.0 / 27.0 | 9.9 / 24.6 | 8.7 / 22.3 | 7.5 / 19.9 |
| 2 | 7.5 / 31.2 | 6.3 / 27.0 | 5.6 / 24.6 | 4.8 / 22.3 | 4.0 / 19.9 |
| 4 | 4.9 / 31.2 | 3.9 / 27.0 | 3.4 / 24.6 | 2.9 / 22.3 | 2.3 / 19.9 |
| 8 | 4.2 / 31.2 | 3.2 / 27.0 | 2.7 / 24.6 | 2.3 / 22.3 | 2.1 / 19.9 |

Own machines instead of the hosted Linux runners, macOS set aside, cache 0.72. Rows: own machines (8 cores, speed of a
hosted core). Columns: how many times slower the wasm lane compiles than the native one.

| own machines | ratio 3.4 | ratio 2.5 | ratio 2.0 | ratio 1.5 | ratio 1.0 |
|---|---:|---:|---:|---:|---:|
| 1 | 6.9 / 18.7 | 6.3 / 17.6 | 6.0 / 16.9 | 5.6 / 16.2 | 5.3 / 15.6 |
| 2 | 3.7 / 18.7 | 3.4 / 17.6 | 3.2 / 16.9 | 3.1 / 16.2 | 2.9 / 15.6 |
| 4 | 2.1 / 18.7 | 2.1 / 17.6 | 2.1 / 16.9 | 2.1 / 16.3 | 2.1 / 15.6 |
| 8 | 2.1 / 18.8 | 2.1 / 17.6 | 2.1 / 16.9 | 2.1 / 16.3 | 2.1 / 15.6 |

The same with the hosted macOS runners left in (ratio 3.4), to show what the filter changes:

| own machines | cache off | cache 0.72 |
|---|---:|---:|
| 1 + hosted macOS | 13.2 / 39.5 | 6.9 / 27.0 |
| 2 + hosted macOS | 7.5 / 39.5 | 3.7 / 27.0 |
| 4 + hosted macOS | 4.9 / 39.5 | 3.5 / 27.0 |
| 8 + hosted macOS | 4.2 / 39.5 | 3.5 / 27.0 |

Left out of the own-machine cells: 24 of 136 jobs; 30 jobs use the native lane, 51 are over the cap of the wasm lane.

### workflow of master

| hosted runners of GitHub, the speed they have | wall h / machine h | jobs placed | jobs left out |
|---|---:|---:|---:|
| with macOS (the model of section 1) | 6.7 / 43.8 | 231 of 231 | 0 |
| macOS set aside | 6.2 / 34.8 | 203 of 231 | 28 |

Own machines instead of the hosted Linux runners, macOS set aside, cache off. Rows: own machines (8 cores, speed of a
hosted core). Columns: how many times slower the wasm lane compiles than the native one.

| own machines | ratio 3.4 | ratio 2.5 | ratio 2.0 | ratio 1.5 | ratio 1.0 |
|---|---:|---:|---:|---:|---:|
| 1 | 17.0 / 46.4 | 14.8 / 42.0 | 13.5 / 39.6 | 12.3 / 37.1 | 11.2 / 34.7 |
| 2 | 10.1 / 46.4 | 8.7 / 42.0 | 8.0 / 39.5 | 7.3 / 37.1 | 6.6 / 34.6 |
| 4 | 6.1 / 46.4 | 5.4 / 42.0 | 5.0 / 39.5 | 4.6 / 37.1 | 4.2 / 34.6 |
| 8 | 4.9 / 46.4 | 3.9 / 42.0 | 3.7 / 39.5 | 3.4 / 37.1 | 3.0 / 34.6 |

Own machines instead of the hosted Linux runners, macOS set aside, cache 0.72. Rows: own machines (8 cores, speed of a
hosted core). Columns: how many times slower the wasm lane compiles than the native one.

| own machines | ratio 3.4 | ratio 2.5 | ratio 2.0 | ratio 1.5 | ratio 1.0 |
|---|---:|---:|---:|---:|---:|
| 1 | 10.6 / 33.3 | 10.1 / 32.1 | 9.8 / 31.4 | 9.5 / 30.7 | 9.3 / 30.0 |
| 2 | 6.3 / 33.3 | 5.8 / 32.1 | 5.8 / 31.4 | 5.6 / 30.7 | 5.4 / 30.0 |
| 4 | 4.0 / 33.3 | 3.9 / 32.1 | 3.8 / 31.4 | 3.9 / 30.7 | 3.8 / 30.0 |
| 8 | 2.9 / 33.3 | 2.8 / 32.1 | 2.7 / 31.4 | 2.7 / 30.7 | 2.7 / 30.0 |

The same with the hosted macOS runners left in (ratio 3.4), to show what the filter changes:

| own machines | cache off | cache 0.72 |
|---|---:|---:|
| 1 + hosted macOS | 16.5 / 55.4 | 10.1 / 42.3 |
| 2 + hosted macOS | 9.7 / 55.4 | 6.2 / 42.3 |
| 4 + hosted macOS | 6.4 / 55.4 | 4.4 / 42.3 |
| 8 + hosted macOS | 4.8 / 55.4 | 3.8 / 42.3 |

Left out of the own-machine cells: 28 of 231 jobs; 32 jobs use the native lane, 53 are over the cap of the wasm lane.

