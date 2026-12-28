# Comparing Oxide and the official headless server

[bench.py](tools/bench/bench.py) measures the same local clients, map,
workload and snapshot setting against the two servers, one process at a
time. The 159.7 results in earlier revisions used different waves, UUID
widths and build sites. They are unsuitable as a performance baseline.

## Scaling on Archipelago

These are single 60-second samples of the 0.5.0 development build
[`749b693`](https://github.com/DR4G4NS/Oxide/commit/749b6935059714e1df45f144c7d2d02236a40cd6)
on the same 500 × 500 terrain. The [CSV](tools/bench/scaling.csv) includes the
binary and map digests, RSS peaks, joins, reply counts, packet counts, maximum
state gaps and the slowest client update batch. The server ran on CPUs 0–1 and
clients on 3–4 of a Linux x86-64 VM with a four-CPU quota, Xeon Platinum 8573C,
Rust 1.101.0 and Temurin 17.0.17+10. Each sample followed a ten-second warm-up.

CPU and resident memory are server means. RTT is the 95th percentile in
milliseconds. Traffic is the aggregate KiB/s sent and received by clients.
The last column reports actual state updates per second per player at the
same configured interval of 50 ms.

| Build | Players | Server | CPU % | RSS MiB | TPS | RTT p95 | Up | Down | States/s |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 160.9 | 8 | Oxide | 6.2 | 16.2 | 60.4 | 1.93 | 4.5 | 91.9 | 20.0 |
| 160.9 | 8 | Java | 6.0 | 187.2 | 60.4 | 18.89 | 4.5 | 78.3 | 18.9 |
| 160.9 | 32 | Oxide | 10.8 | 19.9 | 60.2 | 2.45 | 18.1 | 1,198.7 | 20.0 |
| 160.9 | 32 | Java | 11.2 | 198.2 | 59.9 | 19.67 | 18.0 | 969.5 | 18.4 |
| 160.9 | 100 | Oxide | 34.7 | 18.6 | 59.7 | 6.97 | 56.4 | 11,187.3 | 19.9 |
| 160.9 | 100 | Java | 44.3 | 186.9 | 50.6 | 110.32 | 56.3 | 8,102.6 | 16.3 |
| 160.5 | 8 | Oxide | 5.0 | 16.5 | 60.4 | 1.54 | 4.5 | 91.4 | 20.0 |
| 160.5 | 8 | Java | 7.0 | 176.1 | 60.4 | 16.38 | 4.5 | 74.5 | 18.8 |
| 160.5 | 32 | Oxide | 11.4 | 19.7 | 60.4 | 3.73 | 18.1 | 1,189.0 | 19.9 |
| 160.5 | 32 | Java | 11.2 | 186.8 | 60.0 | 16.97 | 18.0 | 958.7 | 18.3 |
| 160.5 | 100 | Oxide | 35.2 | 18.9 | 60.0 | 11.91 | 56.4 | 11,175.6 | 20.0 |
| 160.5 | 100 | Java | 46.1 | 188.7 | 49.8 | 106.10 | 56.3 | 8,075.2 | 16.3 |

All 33,600 pings received replies. Every client saw 15 complete
build-and-break cycles for every player. Across the 12 runs the two
servers completed 8,400 placements and 8,400 removals. The longest gap
between state packets reached 294 ms on Oxide and 466 ms on Java.

With 100 players Oxide delivered more frequent state updates and used more
downstream bandwidth. The update rate alone does not account for the entire
difference in bytes. CPU results at 8 and 32 players were close, and the
order varied by profile. These are loopback samples of a build workload.
They do not predict WAN latency, active-wave costs or a safe player cap.

## Thirty-minute runs with 32 players

The [long-run CSV](tools/bench/long.csv) uses the same revision, binary,
terrain, two server CPUs and 50 ms setting as the scaling runs. After
20 seconds of warm-up, each server ran for 1,800 seconds per profile.
The table gives mean CPU and TPS, the first and last RSS samples in MiB,
p95 loopback RTT in milliseconds, aggregate client KiB/s and the largest
gap in state updates seen by a single client in milliseconds.

| Build | Server | CPU % | RSS first → last | TPS | RTT p95 | Up | Down | Max gap |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 160.9 | Oxide | 10.17 | 19.78 → 17.03 | 60.35 | 2.29 | 18.06 | 1,190.85 | 168.21 |
| 160.9 | Java | 6.74 | 201.97 → 214.62 | 60.23 | 16.58 | 18.03 | 956.65 | 149.03 |
| 160.5 | Oxide | 10.78 | 19.91 → 18.16 | 60.43 | 2.55 | 18.06 | 1,194.09 | 160.76 |
| 160.5 | Java | 6.62 | 192.63 → 185.59 | 60.25 | 16.55 | 18.03 | 958.30 | 154.05 |

Each run returned 57,600 of 57,600 pings. All 32 clients observed
14,400 placements and 14,400 removals per run. The least active client
received 299 or more periodic block snapshots in every run. The fifth
percentile of reported TPS was 59 in all four runs. The full sample
contains 230,400 replies and 57,600 build-and-break cycles.

Oxide used more CPU and downstream bandwidth in both long pairs. It
had lower resident memory and a shorter p95 RTT. The measured state
rates were 19.97–19.98/s on Oxide and 18.48–18.51/s on Java. The memory
endpoints cover one run per pair and cannot rule out a slower leak.

## Reproduction

Use Linux with procfs, taskset, JDK 17, Python 3.11+ and the Rust toolchain.
Run from the repository root. The [pins](compat/current.toml) select and
verify the desktop and server JARs for each profile.

```bash
python3 tools/fetch_current_mindustry.py
python3 tools/fetch_current_mindustry.py --server
python3 tools/fetch_current_mindustry.py --previous
python3 tools/fetch_current_mindustry.py --server --previous
python3 -m unittest discover -s tools/bench
python3 tools/bench/bench.py --players 8 32 100 --map archipelago --duration 60 --out target/scalescurrent
python3 tools/bench/bench.py --previous --players 8 32 100 --map archipelago --duration 60 --out target/scalesprevious
python3 tools/bench/bench.py --players 32 --map archipelago --warmup 20 --duration 1800 --out target/longcurrent
python3 tools/bench/bench.py --previous --players 32 --map archipelago --warmup 20 --duration 1800 --out target/longprevious
```

Use `--workload idle` for stationary input, `--map maze` for 256 × 256,
`--interval 200` for the official state interval and `--trials 2` to
reverse the order of a pair on the second trial. The default is 50 ms on
both servers. A trial needs a new output directory. With no `--out`, the
script creates one below `target/`. Use `--no-build` only after building
`cargo build --locked --release --bin oxide` at the measured revision.

The original shell entry points still accept `DURATION_SEC`, `WARMUP_SEC`,
`SNAPSHOT_HZ` and `OUT_DIR`. Use `SCALES="8 32"` on
`tools/bench/bench_workload_suite.sh` or `PLAYERS=8` on
`tools/bench/bench_e2e_compare.sh`. Both start their own isolated servers.
Use an isolated machine. Both servers listen on a temporary game port and
the clients connect to loopback.

To combine paired reports into a CSV, pass each output directory or
`comparison.json` to [report.py](tools/bench/report.py). It checks the
number of trials, the profiles, the terrain, each work site and the
population before printing any rows. It reports missed ping replies
through separate request and reply totals. A TPS sample below the nominal
rate is measured and retained.

```bash
python3 tools/bench/report.py target/scalescurrent target/scalesprevious > target/scale-results.csv
python3 tools/bench/report.py target/longcurrent target/longprevious > target/long-results.csv
```

## Workload and measurements

* Each process gets a fresh directory. Servers use the same one or two
  logical CPUs. The [load generator](tools/bench/BenchLoadN.java) runs on
  disjoint CPUs and uses the selected release's desktop ArcNet serializer.
  Each client has a distinct eight-byte UUID. Both servers get the same
  player limit and disable only the per-IP UUID change cap for this run.
* The desktop and headless copies of the map must match. The harness gives
  each server an identical local copy named BenchArena. Setting the map's
  `genfilters` to `[]` prevents random decorations from changing the
  build sites. All regions following the metadata remain byte-for-byte
  intact. The first client also compares a digest of every received floor,
  overlay and block, the spawn and all work sites between the two runs.
* Sandbox keeps automatic waves off. Clients send 10 UDP snapshots per
  second and keep their authoritative spawn position. The four-second
  cycle places a copper wall on each client's distinct cell, fires, breaks
  the wall and idles. Warm-up uses complete cycles only. One TCP ping per
  client per second measures application RTT. Each client counts placements
  and demolitions broadcast by the server. Counts in the summary use one
  observer to avoid counting a single building once per recipient.
* The measurement window starts after streaming, confirmation and warm-up.
  CPU is process user plus system time over wall time. 100% means one
  logical CPU. RSS samples at roughly 1 Hz include JVM runtime and heap for
  Java. TPS comes from the first client's unsigned `StateSnapshot.tps`
  (headless FPS for Java). Equal configured intervals can give different
  observed rates because the Java check runs on game updates.
* Join time runs from opening the connection through receipt of the last
  world chunk. RTT uses the matching echoed timestamp. Quantiles use the
  nearest rank. Upload and download count compressed ArcNet bytes across
  all clients, including framework messages, excluding transport headers,
  TCP lengths and the initial world transfer. The meter also counts received
  entity, state, block and team plan preview packets and groups remaining
  traffic under `other`. The five byte counts must sum to the total. A CSV
  exported from an older report leaves those columns blank. The receive
  meter timestamps deserialization. The per-client counters timestamp
  notification, so a packet on the window boundary can fall into only
  one of those samples. These are loopback results.
* Inspect `comparison.json`, the raw `clients.log`, `server.log`,
  `argv.json` and `samples.csv` in the printed directory. The report
  retains reply counts, first and last RSS, longest state gap, worst input
  burst duration, TPS, per-client minima and packet totals. Check the
  process exit status too. A failed pair can leave partial measurements.
  Client loss, mismatched terrain or sites, missing actions, a paused game
  and load generator delays of a second or more invalidate the run.
