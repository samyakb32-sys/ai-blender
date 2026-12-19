Machine: Intel(R) Xeon(R) Processor x4, 16473128 kB, Linux-6.18.44-fc-v3140-x86_64-with-glibc2.39
Candidate commit: 7ea853a; Sculta: bdf8553

| case | mode | engine | n | pass | median ms | p95 ms | peak RSS MB |
|---|---|---|---:|---:|---:|---:|---:|
| box_glb | cold_process | candidate | 30 | 30/30 | 1.22 | 1.29 | 3.5 |
| box_glb | cold_process | sculta | 30 | 30/30 | 1.32 | 1.44 | 5.6 |
| box_glb | warm_session | candidate | 30 | 30/30 | 0.10 | 0.15 | 3.5 |
| box_glb | warm_session | sculta | 30 | 30/30 | 0.10 | 0.14 | 5.4 |
| edit100 | cold_process | candidate | 30 | 30/30 | 9.35 | 10.20 | 5.4 |
| edit100 | cold_process | sculta | 30 | 30/30 | 46.19 | 46.78 | 8.4 |
| edit100 | warm_session | candidate | 30 | 30/30 | 11.68 | 12.13 | 5.5 |
| edit100 | warm_session | sculta | 30 | 30/30 | 48.26 | 51.53 | 8.5 |

Speed ratio = baseline median / candidate median, only where every trial of both cells passed:

- box_glb / cold_process: sculta 1.32 ms vs candidate 1.22 ms -> **1.1x**
- box_glb / warm_session: sculta 0.10 ms vs candidate 0.10 ms -> **1.1x**
- edit100 / cold_process: sculta 46.19 ms vs candidate 9.35 ms -> **4.9x**
- edit100 / warm_session: sculta 48.26 ms vs candidate 11.68 ms -> **4.1x**

Not available (N/A, no numbers):

- blender_background: Blender not installed; set BLENDER_BIN to run this baseline
