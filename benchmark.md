# Comparing Oxide and the official headless server

[bench.py](tools/bench/bench.py) measures the same local clients, map,
workload and snapshot setting against the two servers, one process at a
time. The 159.7 results in earlier revisions used different waves, UUID
widths and build sites. They are unsuitable as a performance baseline.

## Scaling on Archipelago

These are single 60-second samples of the 0.5.0 development build
[`d095bcc`](https://github.com/DR4G4NS/Oxide/commit/d095bcc905fbb6449f0afbfcc7b173d43b8a5b3c)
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
| 160.9 | 8 | Oxide | 5.2 | 16.6 | 60.3 | 4.65 | 4.5 | 81.0 | 18.2 |
| 160.9 | 8 | Java | 6.4 | 184.3 | 60.4 | 9.97 | 4.5 | 77.5 | 18.7 |
| 160.9 | 32 | Oxide | 11.2 | 19.8 | 60.4 | 4.00 | 18.1 | 1,108.3 | 18.3 |
| 160.9 | 32 | Java | 10.6 | 187.0 | 60.0 | 17.08 | 18.0 | 1,028.7 | 18.5 |
| 160.9 | 100 | Oxide | 38.4 | 19.4 | 58.8 | 24.42 | 56.4 | 10,040.9 | 17.5 |
| 160.9 | 100 | Java | 41.7 | 208.8 | 52.1 | 76.92 | 56.3 | 8,266.1 | 16.7 |
| 160.5 | 8 | Oxide | 6.5 | 16.5 | 59.8 | 3.35 | 4.5 | 82.3 | 18.4 |
| 160.5 | 8 | Java | 7.0 | 189.3 | 60.1 | 17.08 | 4.5 | 73.3 | 18.6 |
| 160.5 | 32 | Oxide | 11.0 | 20.3 | 60.1 | 3.61 | 18.1 | 1,108.8 | 18.4 |
| 160.5 | 32 | Java | 10.7 | 192.9 | 59.8 | 17.37 | 18.0 | 979.1 | 18.4 |
| 160.5 | 100 | Oxide | 36.0 | 20.1 | 58.4 | 28.26 | 56.4 | 9,759.2 | 17.0 |
| 160.5 | 100 | Java | 38.0 | 214.4 | 53.0 | 85.14 | 56.3 | 8,281.9 | 16.7 |

All 33,600 pings received replies. Every client saw 15 complete
build-and-break cycles for every player. Across the 12 runs the two
servers completed 8,400 placements and 8,400 removals. The longest gap
between state packets reached 451 ms on Oxide and 503 ms on Java.
The least active client in each run received at least nine periodic
block corrections.

At 100 players, entity snapshots alone accounted for 9,374 and 9,113
KiB/s on Oxide, against 7,708 and 7,723 KiB/s on Java. The average
compressed entity packet was 288–289 bytes on Oxide and 249 bytes on
Java. Plan previews took about 262 KiB/s on each server. Oxide used
less memory at every load, and slightly more CPU at 32 players. These
are individual loopback samples of a building workload. They do not
predict WAN latency, active-wave costs or a safe player cap.

The [earlier paired sample](tools/bench/prior-clock.csv) at
[`8cf8bbe`](https://github.com/DR4G4NS/Oxide/commit/8cf8bbe05f10cbfc30eaf0189aa54c9c20886af3)
used an independent 50 ms timer. The new timer checks elapsed time once
per simulation update, including paused updates. With 100 players this
reduced Oxide's observed state rate from 19.8–19.9 to 17.0–17.5 Hz.
Download totals fell by 11–14%. The Java control also varies between
runs. The samples do not isolate the timer from scheduling noise.

## Thirty-minute runs with 32 players

The [long-run CSV](tools/bench/long.csv) covers the earlier
[`749b693`](https://github.com/DR4G4NS/Oxide/commit/749b6935059714e1df45f144c7d2d02236a40cd6)
build with the independent timer. It uses the same terrain, two server
CPUs and configured 50 ms interval. After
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

For an Erekir comparison, use `--map domain` in both commands. Domain
has a 494 × 494 grid and a Bastion. Clients build beryllium walls there.
On Maze and Archipelago they build copper walls. The CSV records the
source MSAV, the prepared MSAV and the terrain read by the first client
with separate SHA-256 digests. A fourth digest covers the ordered list
of work sites as space-separated `x,y` pairs.

Use `--workload flight` for moving pilots, `--workload idle` for stationary
input, `--map maze` for 256 × 256,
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

[table.py](tools/bench/table.py) renders a Markdown table from a single
scenario. Each row is the arithmetic mean of the per-trial measurements,
including the individual p95s, except for the maximum gap, which covers
all trials. The tool rejects mismatched pairs or repetitions, different
binaries and changes in the recorded terrain or ordered work sites.
Older CSV files contain only the prepared map digest.

```bash
python3 tools/bench/table.py target/scale-results.csv
```

## Measuring movement

[BenchFlight](tools/bench/BenchFlight.java) reads each player's unit
reference from the official client decoder and the TypeIO field in the
received player record. The clients fly a circle of radius 48 world units
around the starting core, with one revolution per eight seconds and evenly
spaced starting angles. The load generator sends its observed unit ID,
position, velocity and heading. One client reads the complete entity stream.
A pair is invalid if an assignment is missing or shared, a ship changes,
or any ship fails to cross all four quadrants beyond half the requested
radius during the measurement window.

`flight_samples` counts returned ship positions across all pilots.
`flight_rms` is the root mean square distance in world units between
the observed position and the requested continuous path at notification
time. It includes input sampling, physics, interpolation and delivery.
`flight_corrections` counts explicit server position corrections across
all clients. The four-pilot flight trial on Maze produced no block packets.
Use Archipelago to observe movement alongside block snapshots.

```bash
python3 tools/bench/bench.py --workload flight --players 32 --map archipelago --duration 60 --out target/flycurrent
python3 tools/bench/bench.py --previous --workload flight --players 32 --map archipelago --duration 60 --out target/flyprevious
python3 tools/bench/report.py target/flycurrent target/flyprevious > target/flight-results.csv
```

## Workload and measurements

* Each process gets a fresh directory. Servers use the same one or two
  logical CPUs. The [load generator](tools/bench/BenchLoadN.java) runs on
  disjoint CPUs and uses the selected release's desktop ArcNet serializer.
  The client allocates the release's 16,384-byte write buffer and 25,000-byte
  read buffer.
  Each client has a distinct eight-byte UUID. Both servers get the same
  player limit and disable only the per-IP UUID change cap for this run.
* The desktop and headless copies of the map must match. The harness gives
  each server an identical local copy named BenchArena. Setting the map's
  `genfilters` to `[]` prevents random decorations from changing the
  build sites. All regions following the metadata remain byte-for-byte
  intact. The first client also compares a digest of every received floor,
  overlay and block, the spawn and all work sites between the two runs.
* Sandbox keeps automatic waves off. Clients send 10 UDP snapshots per
  second by default. The build and idle workloads keep each pilot at
  the starting position. In the build workload, the four-second
  cycle places a copper wall on each client's distinct cell, fires, breaks
  the wall and idles. Warm-up uses complete cycles only. One TCP ping per
  client per second measures application RTT. Each client counts placements
  and demolitions broadcast by the server. Counts in the summary use one
  observer to avoid counting a single building once per recipient.
  Build runs require a decoded, firing core ship aimed at the commanded
  point. The clients reject duplicate `CreateBullet` calls and count explicit
  fireball calls separately. Historical rows leave these fields empty.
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
  traffic under `other`. The five byte counts must sum to the total.
  `decoded_kib_s` reconstructs the size before LZ4 from the packet lengths,
  including the same four framing bytes. Arc framework messages keep their
  wire size. `entity_decoded_kib_s` isolates entity snapshots and
  `entity_lz4_packets` counts compressed frames in that class. A CSV
  exported from an older report leaves missing columns blank. The receive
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
