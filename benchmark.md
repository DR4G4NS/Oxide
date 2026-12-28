# Comparing Oxide and the official headless server

[bench.py](tools/bench/bench.py) measures the same local clients, map,
workload and snapshot setting against the two servers, one process at a
time. The 159.7 results in earlier revisions used different waves, UUID
widths and build sites. They are unsuitable as a performance baseline.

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
python3 tools/bench/bench.py --players 8 32 --map archipelago --duration 60
python3 tools/bench/bench.py --previous --players 8 32 --map archipelago --duration 60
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
  TCP lengths and the initial world transfer. These are loopback results.
* Inspect `comparison.json`, the raw `clients.log`, `server.log`,
  `argv.json` and `samples.csv` in the printed directory. The report
  retains reply counts, first and last RSS, longest state gap, worst input
  burst duration, TPS, per-client minima and packet totals. Check the
  process exit status too. A failed pair can leave partial measurements.
  Client loss, mismatched terrain or sites, missing actions, a paused game
  and load generator delays of a second or more invalidate the run.
