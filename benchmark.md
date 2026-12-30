# Comparing Oxide and the official headless server

[bench.py](tools/bench/bench.py) runs the official client protocol against
both servers with the same map, inputs and snapshot setting. The older
159.7 runs used different waves, UUID widths and build sites. The figures
below use the two pinned releases, 160.9 and 160.5.

All live server measurements use the same Oxide 0.5.0 development binary from
[`bbb56c4`](https://github.com/DR4G4NS/Oxide/commit/bbb56c4204224fd8f8afd529012721123bac6d75).
Later commits changed console commands, admission, unit orders and
construction. These results describe the linked binary.
The VM restarted between the flight and Domain measurements. The CPU
model and quota stayed the same. The server ran on CPUs 0–1 and the
clients on 3–4 of a Linux x86-64 VM with a four-CPU quota, Xeon Platinum
8573C, Rust 1.101.0 and Temurin 17.0.17+10.

Each short comparison has two trials with opposite server order. Each
server runs alone for 60 seconds after a ten-second warm-up. The long
comparisons use one 30-minute trial per pair and a 20-second warm-up.
The tables show the arithmetic mean of the trial summaries, including
the two individual p95 latencies. The last column is the largest gap
between consecutive state updates seen by any client in either trial.

* CPU is server time as a percentage of one logical CPU. RSS is mean
  resident server memory in MiB. Clients report TPS using state packets.
* Up and Down are the aggregate client upload and download in KiB/s.
  States/s counts updates per client. Both servers use a 50 ms setting.
  Each samples its update clock once per simulation pass.
* RTT is a loopback measurement with one ping per second per client.
  The p95s describe separate trials. The data cannot predict Internet
  latency, active-wave costs or a safe player cap.

## Construction on Archipelago

[Scaling data](tools/bench/scaling.csv) covers 24 runs on the same
500 × 500 terrain. Each player repeatedly placed a wall, fired the ship's
weapons and broke the wall.

| Build | Players | Server | CPU % | RSS MiB | TPS | RTT p95 ms | Up | Down | States/s | Max gap ms |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 160.9 | 8 | Oxide | 3.20 | 14.18 | 60.36 | 2.90 | 4.51 | 75.42 | 18.74 | 164.67 |
| 160.9 | 8 | Java | 5.63 | 186.39 | 60.49 | 13.18 | 4.51 | 77.20 | 18.74 | 105.73 |
| 160.9 | 32 | Oxide | 7.16 | 19.55 | 60.49 | 3.70 | 18.05 | 994.39 | 18.47 | 90.08 |
| 160.9 | 32 | Java | 9.73 | 194.90 | 60.21 | 16.78 | 18.03 | 1013.46 | 18.59 | 122.50 |
| 160.9 | 100 | Oxide | 32.30 | 20.40 | 58.60 | 14.31 | 56.43 | 8713.56 | 17.37 | 243.99 |
| 160.9 | 100 | Java | 39.95 | 216.64 | 52.19 | 69.02 | 56.34 | 8289.27 | 16.73 | 452.00 |
| 160.5 | 8 | Oxide | 3.08 | 15.75 | 60.34 | 2.52 | 4.51 | 75.60 | 17.98 | 117.53 |
| 160.5 | 8 | Java | 6.13 | 189.05 | 60.42 | 15.66 | 4.51 | 76.29 | 18.88 | 127.39 |
| 160.5 | 32 | Oxide | 7.26 | 18.62 | 60.48 | 3.15 | 18.05 | 1024.57 | 18.71 | 151.44 |
| 160.5 | 32 | Java | 10.36 | 209.96 | 60.20 | 16.73 | 18.03 | 979.84 | 18.56 | 114.66 |
| 160.5 | 100 | Oxide | 31.51 | 20.98 | 58.78 | 13.70 | 56.43 | 8982.86 | 17.67 | 256.55 |
| 160.5 | 100 | Java | 41.15 | 194.10 | 51.27 | 102.29 | 56.34 | 8201.23 | 16.54 | 701.13 |

All 67,200 pings received replies. Every client observed 15 placements
and 15 removals for every player in the session. The servers completed
16,800 placements and 16,800 removals in total. Each client received at
least ten block snapshots. No client received duplicate projectile calls.

At 100 players, Oxide averaged 58.60 and 58.78 TPS, compared with 52.19
and 51.27 on Java. The average client download total was 5.1% higher
on 160.9 and 9.5% higher on 160.5. Both the update rate and compression
contribute. Across these runs, an entity packet averaged 818 bytes
before compression on both servers. On the wire it averaged 253–257
bytes on Oxide and 249 on Java. The traffic breakdown and individual
trial p95s are available in the CSV.

## Construction on Domain

[Domain](tools/bench/domain.csv) has 494 × 494 tiles and an Erekir
Bastion. The pilots built beryllium walls. The same clients used
copper walls around the Nucleus on Archipelago.

| Build | Players | Server | CPU % | RSS MiB | TPS | RTT p95 ms | Up | Down | States/s | Max gap ms |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 160.9 | 32 | Oxide | 7.14 | 19.40 | 60.45 | 1.22 | 18.05 | 1004.69 | 18.42 | 150.87 |
| 160.9 | 32 | Java | 8.48 | 197.57 | 60.14 | 16.13 | 18.03 | 1023.37 | 18.70 | 141.83 |
| 160.9 | 100 | Oxide | 29.31 | 20.00 | 58.77 | 13.98 | 56.43 | 8605.47 | 17.79 | 162.45 |
| 160.9 | 100 | Java | 35.16 | 214.73 | 52.98 | 47.26 | 56.34 | 8109.63 | 16.92 | 313.12 |
| 160.5 | 32 | Oxide | 7.95 | 18.43 | 60.40 | 2.79 | 18.05 | 1048.82 | 18.69 | 131.36 |
| 160.5 | 32 | Java | 8.67 | 195.30 | 60.15 | 16.72 | 18.03 | 1009.18 | 18.60 | 147.90 |
| 160.5 | 100 | Oxide | 28.74 | 18.93 | 58.93 | 13.77 | 56.43 | 8553.01 | 17.53 | 170.84 |
| 160.5 | 100 | Java | 37.50 | 204.05 | 51.69 | 50.12 | 56.34 | 7964.32 | 16.63 | 394.50 |

Across 16 trials, the servers completed 15,840 placements and 15,840
removals in total. All 63,360 pings received replies. With 100 players,
Oxide used 6.1% more download bandwidth on 160.9 and 7.4% more on 160.5.
Neither server sent block snapshots during these Domain trials. They
measure load and acknowledgements. Use Archipelago and the
[client harness](navigation.md#client-in-the-loop-harness) to exercise
periodic block synchronization.

## Flight on Archipelago

[Flight data](tools/bench/flight.csv) covers the same route on both
servers. RMS measures the distance from the requested path in world
units. All 1,056 pilot assignments survived the full run with the same
ship. Each pilot crossed all four quadrants. The observers recorded
1,142,849 positions and zero explicit position corrections. All 63,360
pings received replies. Every pilot received at least ten block snapshots.

| Build | Players | Server | CPU % | RSS MiB | TPS | RTT p95 ms | Up | Down | States/s | RMS | Max gap ms |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 160.9 | 32 | Oxide | 6.75 | 16.83 | 60.10 | 3.39 | 21.29 | 1722.36 | 18.38 | 2.51 | 424.09 |
| 160.9 | 32 | Java | 8.32 | 204.59 | 60.37 | 17.00 | 21.26 | 1709.65 | 18.53 | 2.30 | 110.24 |
| 160.9 | 100 | Oxide | 25.28 | 19.20 | 58.99 | 19.95 | 66.59 | 16232.88 | 17.96 | 2.61 | 193.46 |
| 160.9 | 100 | Java | 30.77 | 207.70 | 56.76 | 21.23 | 66.50 | 15977.60 | 17.95 | 2.68 | 174.10 |
| 160.5 | 32 | Oxide | 6.32 | 17.01 | 60.20 | 2.77 | 21.29 | 1755.58 | 18.73 | 2.16 | 108.78 |
| 160.5 | 32 | Java | 8.62 | 195.18 | 60.15 | 17.43 | 21.26 | 1715.54 | 18.60 | 2.35 | 292.97 |
| 160.5 | 100 | Oxide | 25.01 | 20.30 | 58.83 | 12.08 | 66.59 | 16124.25 | 17.84 | 2.78 | 228.50 |
| 160.5 | 100 | Java | 31.80 | 196.27 | 56.18 | 29.89 | 66.50 | 15785.77 | 17.72 | 2.76 | 577.36 |

Changing position and velocity made the entity stream more expensive
to send. At 100 players, compressed entity packets averaged 476 bytes
on Oxide and 468 bytes on Java. Mean download rates rose above 15 MiB/s
on both. The 32-pilot runs on 160.9 show why the maximum gap matters.
A client on Oxide went 424 ms between state updates, even though the
mean of the two p95 round trips was 3.39 ms.

## Thirty-minute runs with 32 players

The [longer trials](tools/bench/long.csv) repeat the Archipelago
construction workload for 450 cycles per player on each server.

| Build | Players | Server | CPU % | RSS MiB | TPS | RTT p95 ms | Up | Down | States/s | Max gap ms |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 160.9 | 32 | Oxide | 9.10 | 16.77 | 60.36 | 2.18 | 18.06 | 971.85 | 17.93 | 169.34 |
| 160.9 | 32 | Java | 8.05 | 194.58 | 60.10 | 16.78 | 18.03 | 987.30 | 18.54 | 269.50 |
| 160.5 | 32 | Oxide | 7.97 | 15.67 | 60.49 | 1.71 | 18.06 | 985.03 | 18.90 | 173.57 |
| 160.5 | 32 | Java | 6.94 | 235.96 | 60.24 | 16.71 | 18.03 | 984.92 | 18.71 | 170.02 |

The table below shows the first, peak and final resident memory samples in MiB.
TPS p05 and RTT p99 (ms) show the lower and upper tails respectively. The
last two columns give the minimum packet counts received by any one client.

| Build | Players | Server | Trial | RSS first | Peak | Final | TPS p05 | RTT p99 | States | Blocks |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 160.9 | 32 | Oxide | 1 | 17.15 | 17.15 | 16.28 | 59.00 | 10.48 | 32265 | 299 |
| 160.9 | 32 | Java | 1 | 189.56 | 196.12 | 196.12 | 58.00 | 18.58 | 33372 | 300 |
| 160.5 | 32 | Oxide | 1 | 18.03 | 18.16 | 13.91 | 60.00 | 5.95 | 34015 | 299 |
| 160.5 | 32 | Java | 1 | 205.97 | 239.94 | 239.94 | 59.00 | 18.01 | 33681 | 300 |

All 128 client sessions completed. Every pilot saw all 14,400 placements
and all 14,400 removals in its trial. The clients received all 230,400
ping replies across the four trials. No duplicate projectile calls were
detected. Aggregate traffic includes all 32 clients in each trial.

Across the two profiles, Oxide averaged 1.03–1.05 percentage points
more CPU time than Java. Its mean RSS was 15.67–16.77 MiB, compared
with 194.58–235.96 MiB for Java. Average TPS stayed near 60 on all
four runs. The p95 round trip on loopback stayed below 2.2 ms for
Oxide and 16.8 ms for Java. One trial per server and profile cannot
establish how memory use will evolve over longer games.

## Preparing a stationary world for joining players

[bench_world_stream](examples/bench_world_stream.rs) times the shared
world projection in isolation. This includes encoding the live map,
rules and team plans, compression, and a byte comparison with the initial
projection. The clock starts after loading and one warm-up. Per-player
assembly, transport and the client's processing happen outside the timer.

On Archipelago (500 × 500), the median of eight process means fell from
**9.37 ms** at `d8a5a5f` to **4.14 ms** at `298b62c`. Each process made
256 timed projections pinned to one logical CPU. The corresponding ranges
were 9.01–10.53 ms and 3.92–4.75 ms. Other cores ran compatibility checks.
All 16 processes returned 31,746 bytes with SHA-256
`0860adc0ec9ad4f8815a8469904da05b11bdd35f96980d27db14d27fdba4381b`.
The changes combine two compression passes and skip terrain allocations
when locating the stream's variable sections. Use the live benchmarks
for end-to-end join and ping times.

Run from the repository root in Bash, choosing an available CPU. The
driver is copied into each revision and each build uses a separate target.

```bash
set -eu
area=$(mktemp -d)
cpu=4
for rev in d8a5a5fdf2b7d1ec8f1761506e1ad4a58d0c8a1a 298b62c55d6704624ca3e8d59b4e04f4edfebeb5; do
    git worktree add --detach "$area/$rev" "$rev"
    cp examples/bench_world_stream.rs "$area/$rev/examples/"
    (cd "$area/$rev" && CARGO_TARGET_DIR="$area/${rev:0:7}-build" \
        cargo build --locked --release --example bench_world_stream)
    mv "$area/$rev/examples/bench_world_stream.rs" "$area/$rev.rs"
    git worktree remove "$area/$rev"
done
for trial in 1 2; do
    for rev in d8a5a5f 298b62c 298b62c d8a5a5f 298b62c d8a5a5f d8a5a5f 298b62c; do
        echo "$rev"
        taskset -c "$cpu" "$area/$rev-build/release/examples/bench_world_stream" \
            third_party/mindustry-maps/archipelago.msav 256
    done
done
```

## Reading and writing a stationary MSAV

The [driver](tools/bench/compare_msav.py) compares two Rust revisions on the same
world without advancing the simulation. The baseline is `b82f004`.
At `76e395d` the reader reuses a content table only when the header
bytes match. Remapped headers still resolve the saved names. The writer
reads the original template once for the sections it carries forward.
Neither change alters the MSAV format.

The table gives the median time in milliseconds for a complete read and
write, baseline → candidate. Each process averages 64 round trips per
profile. A run repeats the sequence baseline, candidate, candidate,
baseline three times, giving six means per binary. Read and write
medians in [the recorded results](tools/bench/msav.csv) are calculated
separately. The total uses paired measurements within each process.
Timing excludes file I/O, setup, byte comparisons and final verification.
These are single-process Rust timings on the Linux machine above. Other
tests ran concurrently in runs 1 and 2. Run 3 kept the benchmark on CPU 4
with only the separate catalog probe on CPU 2.

| Map | Version | Run 1 | Run 2 | Run 3 |
| --- | --- | ---: | ---: | ---: |
| archipelago | 160.9 | 16.42 → 12.49 | 14.75 → 13.30 | 15.51 → 13.28 |
| archipelago | 160.5 | 14.91 → 13.02 | 14.61 → 13.30 | 14.54 → 13.41 |
| frontier | 160.9 | 21.58 → 22.37 | 23.37 → 19.98 | 21.11 → 18.11 |
| frontier | 160.5 | 24.36 → 18.24 | 20.93 → 20.39 | 20.75 → 17.90 |
| frozenForest | 160.9 | 5.82 → 4.99 | 8.68 → 6.70 | 6.20 → 5.13 |
| frozenForest | 160.5 | 6.31 → 4.93 | 7.62 → 6.06 | 6.17 → 5.11 |
| groundZero | 160.9 | 8.45 → 6.95 | 9.95 → 8.89 | 7.81 → 6.81 |
| groundZero | 160.5 | 7.86 → 6.76 | 10.37 → 8.72 | 7.77 → 6.66 |

The candidate took less time in 23 of 24 pairs. Frontier on 160.9 rose
from 21.58 to 22.37 ms in the first run and decreased in both repeats.
The improvement on that map is sensitive to other activity on the host.

For the full catalog, all four pinned JARs contained the same 114 input
maps. Across both profiles, all 228 pairs had equal dimensions, byte
counts and SHA-256 of the rewritten output. The Rust example reloads that
output and checks its dimensions. The separate `CheckCatalog` gate
uses Mindustry to read Rust saves.

To repeat, populate the [four pinned JARs](navigation.md) locally for
`--catalog`. The timing command needs only the four maps already in the
repository. Use the same driver in both worktrees.

```bash
set -eu
area=$(mktemp -d)
cpu=4
before=b82f004cc37124c13e5b60bd2743baf887a05ffe
after=76e395d8a500b8d6ca048c3fb872c71d08431e38
for rev in "$before" "$after"; do
    git worktree add --detach "$area/$rev" "$rev"
    if [ "$rev" = "$before" ]; then
        cp examples/bench_msav.rs "$area/$rev/examples/"
    fi
    (cd "$area/$rev" && CARGO_TARGET_DIR="$area/$rev-build" \
        cargo build --locked --release --example bench_msav)
    if [ "$rev" = "$before" ]; then
        mv "$area/$rev/examples/bench_msav.rs" "$area/driver.rs"
    fi
    git worktree remove "$area/$rev"
done
drivers=("$area/$before-build/release/examples/bench_msav" "$area/$after-build/release/examples/bench_msav")
taskset -c "$cpu" python3 tools/bench/compare_msav.py "${drivers[@]}" --catalog
for run in 1 2 3; do
    taskset -c "$cpu" python3 tools/bench/compare_msav.py "${drivers[@]}"
done
```

## Reproduction

Use a Linux host with procfs, taskset, JDK 17, Python 3.11 or later and
the Rust toolchain. Keep other CPU-intensive work off the host. The
[version manifest](compat/current.toml) pins the desktop and headless JARs.
The commands below run the measured revision in its own Git worktree
and render the reports with the table formatter from this PR. Start
in the checkout that contains this document. Keep the output directories
for inspecting individual trials.

```bash
set -e
root="$PWD"
python3 -m unittest discover -s tools/bench
git worktree add --detach target/bench-bbb56c4 bbb56c4204224fd8f8afd529012721123bac6d75
cd target/bench-bbb56c4
python3 tools/fetch_current_mindustry.py
python3 tools/fetch_current_mindustry.py --server
python3 tools/fetch_current_mindustry.py --previous
python3 tools/fetch_current_mindustry.py --previous --server
cargo build --locked --release --bin oxide
measure_pair() {
    local name="$1" profile
    shift
    for profile in current previous; do
        options=()
        if [[ "$profile" == previous ]]; then options+=(--previous); fi
        python3 tools/bench/bench.py --no-build "$@" "${options[@]}" --out "target/$name-$profile"
    done
    python3 tools/bench/report.py "target/$name-current" "target/$name-previous" > "target/$name.csv"
    python3 "$root/tools/bench/table.py" "target/$name.csv"
}
measure_pair scaling --players 8 32 100 --map archipelago --trials 2 --duration 60
measure_pair flight --players 32 100 --map archipelago --workload flight --trials 2 --duration 60
measure_pair domain --players 32 100 --map domain --trials 2 --duration 60
measure_pair long --players 32 --map archipelago --warmup 20 --duration 1800
python3 "$root/tools/bench/table.py" --stability target/long.csv
```

For a new binary, run the same commands in a clean checkout at the
desired revision. Skip the worktree and `cd` steps. Each trial needs
a fresh output directory. Without `--out`, the harness creates one
under `target/`. The `--no-build` option reuses the release binary.
For other scenarios, try `--workload idle`, `--map maze` (256 × 256)
or `--interval 200` for the official server's default snapshot interval.

The shell entry points still accept `DURATION_SEC`, `WARMUP_SEC`,
`SNAPSHOT_HZ` and `OUT_DIR`. Use `SCALES="8 32"` on
`tools/bench/bench_workload_suite.sh` or `PLAYERS=8` on
`tools/bench/bench_e2e_compare.sh`. Each server listens on a temporary
game port. All clients connect over loopback.

[report.py](tools/bench/report.py) accepts output directories or
`comparison.json` files. It checks the number of trials, profile, loaded
terrain, ordered work sites and population before exporting the rows.
Ping requests and replies have separate columns. The report retains
TPS samples below the nominal rate.
[table.py](tools/bench/table.py) rejects incomplete pairs, missing
repetitions, different binaries or changes to the terrain or work sites
between repetitions. Pass `--stability` to list each trial's first, peak
and final RSS, low TPS percentile, high latency percentile and minimum
packet counts. The historical [independent timer sample](tools/bench/prior-clock.csv)
predates the current simulation clock, traffic breakdown and shooting checks.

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
all clients.

## Measuring enemy waves

Use `--workload waves` with at least 18 seconds of measured time. For
example, run `python3 tools/bench/bench.py --map domain --players 32 --workload waves --trials 2`
and repeat with `--previous`. The harness sends eight `runwave` commands,
one at each ninth of the measurement window. The clients stay near their
core and continue sending input and pings. Automatic wave timers stay off.

[The observer](tools/bench/BenchWaves.java) reads the map's spawn tiles,
group definitions and environment through the desktop JAR. One client
must see all wave numbers from 1 to 9, the expected number of distinct
enemy IDs for each supported unit type and movement. The first eight
waves have one spawn point on each of these maps.

| Map | Units compatible with the environment | Removed by the environment |
|---|---|---|
| Archipelago | 13 Risso | 0 |
| Maze | 11 Crawler, 20 Dagger, 1 Mace | 0 |
| Domain | 9 Avert, 16 Merui, 20 Stell | 12 Dagger |

A unit moves once it is at least one world unit from its first observed
position. The CSV counts those units, the position samples and any
incompatible bodies visible before their first update. Each environmental
death has to match a removal of the same ID, even if that unit never
appeared in a snapshot. `peak_enemies` comes from state packets and can
include a unit about to be removed. The spawn composition and timing
are controlled. Random offsets, collisions and paths can differ.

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
  The CSV gives separate SHA-256 digests for the original MSAV, its
  prepared copy and the terrain that the first client decoded. A fourth
  digest covers the ordered list of work sites as space-separated `x,y` pairs.
* Sandbox keeps automatic waves off. Clients send 10 UDP snapshots per
  second by default. The build and idle workloads keep each pilot at
  the starting position. In the build workload, the four-second
  cycle places a wall on each client's distinct cell, fires, breaks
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
