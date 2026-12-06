# GPU Shader Profile — RTX 5060 Ti 16 GB (Series X, `LARP_CARD_TIMES=1`)

Captured over 73 in-world frames (`graphics queue: 40.07 ms/frame` across 1,506 pipeline kinds) on **Blacksi Port - Larp v3.1.0** (`dist` LTO fat + `znver4`).

## Top 9 Heaviest GPU Pipelines (`18.39 ms` = 46% of total GPU time)

| # | Pipeline | ms / frame | % GPU |
|---|---|---:|---:|
| 1 | `mesh 89a622617919c92a` + `pixel 6539386abadf88c7` | 3.765 | 9.4% |
| 2 | `mesh 0a2ea81ca59d6510` + `pixel 19acd330dacc8f32` | 3.561 | 8.9% |
| 3 | `mesh adc5c689b0552cc2` + `pixel 64ea0f3428db6a24` | 3.471 | 8.7% |
| 4 | `mesh df4b2c7798c14c90` + `pixel d9fcb8a4425fc59b` | 1.504 | 3.7% |
| 5 | `mesh a6a6702e5c2a8ba9` + `pixel 43fc2af1f70920f1` | 1.452 | 3.6% |
| 6 | `mesh 29f7805ffefc2e63` + `pixel 19acd330dacc8f32` | 1.373 | 3.4% |
| 7 | `mesh fe660f2d6d57de76` + `pixel b0e293b1b8fa5a77` | 1.171 | 2.9% |
| 8 | `vertex e732a8b4bea4c0dd` + `pixel 456f02b52910aabc` | 1.122 | 2.8% |
| 9 | `mesh 0a2ea81ca59d6510` + `pixel 4b3d2c8f7a15e7a1` | 0.977 | 2.4% |

## Key Targets
- `pixel 19acd330dacc8f32` (#2 + #6): **4.934 ms/frame** (12.3% of GPU)
- `mesh 0a2ea81ca59d6510` (#2 + #9): **4.538 ms/frame** (11.3% of GPU)
- `mesh 89a622617919c92a` + `pixel 6539386abadf88c7` (#1): **3.765 ms/frame** (9.4% of GPU)
- `mesh adc5c689b0552cc2` + `pixel 64ea0f3428db6a24` (#3): **3.471 ms/frame** (8.7% of GPU)
