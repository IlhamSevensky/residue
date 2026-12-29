## speed: 1 passed, 2 failed

| | Check | Detail |
|---|---|---|
| note | 12 more apps on the machine; 77 in Installed apps, 77 for the build before |  |
| note | A scan, this build: median 2474.9 ms (fastest 2329, slowest 2632), processor 5125 ms, memory at most 40.4 MB (23.2 MB of its own) |  |
| note | A scan, the build before: median 545.6 ms (fastest 501, slowest 798), processor 609.4 ms, memory at most 28.1 MB (9 MB of its own) |  |
| **FAIL** | A scan takes at most a tenth longer than before | 353.6 % |
| **FAIL** | and at most a tenth more memory | 40.4 and 28.1 MB |
| note | A scan, this build, with the service on: median 2286.2 ms (fastest 2195, slowest 3104), processor 4906.2 ms, memory at most 40.4 MB (23.2 MB of its own) |  |
| note | The service: 1.8 MB of its own, 6.9 MB in memory; in 90 quiet seconds it used 0 ms of the processor |  |
| pass | The service is small and quiet |  |
| note | The window, this build: 8 MB of its own when open, 14 MB with the results; open after 1750 ms, results after 2888 ms; doing nothing it uses 0 % of one core |  |
| note | The window, the build before: 8 MB of its own when open, 13 MB with the results; open after 1750 ms, results after 1266 ms; doing nothing it uses 0 % of one core |  |
| note | The window, this build again: 8 MB of its own when open, 13 MB with the results; open after 1750 ms, results after 2805 ms; doing nothing it uses 0 % of one core |  |
| note | The window, the build before again: 8 MB of its own when open, 14 MB with the results; open after 1750 ms, results after 1269 ms; doing nothing it uses 0.2 % of one core |  |
