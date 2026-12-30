"""Check that the published comparisons can be regenerated from their CSVs."""
import csv
import unittest
from pathlib import Path

from report import ARENAS
from table import stability, table


HERE = Path(__file__).resolve().parent


class PublishedComparisons(unittest.TestCase):
    def test_tables_and_completed_workloads(self):
        document = (HERE.parent.parent / "benchmark.md").read_text(encoding="utf-8")
        binaries = set()
        layouts = {}
        for name, arena, workload, populations, repeats in (
                ("scaling", "archipelago", "build", {8, 32, 100}, 2),
                ("domain", "domain", "build", {32, 100}, 2),
                ("flight", "archipelago", "flight", {32, 100}, 2),
                ("long", "archipelago", "build", {32}, 1)):
            with self.subTest(name=name):
                with (HERE / f"{name}.csv").open(encoding="utf-8", newline="") as source:
                    rows = list(csv.DictReader(source))
                self.assertIn(table(rows), document)
                if name == "long":
                    self.assertIn(stability(rows), document)
                profiles = {"160.9", "160.5"}
                self.assertEqual({(r["profile"], int(r["clients"])) for r in rows},
                                 {(p, count) for p in profiles for count in populations})
                self.assertEqual(len(rows), len(profiles) * len(populations) * repeats * 2)
                for row in rows:
                    binaries.add((row["revision"], row["binary_sha256"]))
                    self.assertEqual((row["map"], row["workload"]), (arena, workload))
                    self.assertEqual(row["core"], ARENAS[arena][2])
                    duration = 1800 if name == "long" else 60
                    clients = int(row["clients"])
                    layout = (row["original_sha256"], row["loaded_sha256"], row["sites_sha256"])
                    self.assertEqual(layouts.setdefault((arena, workload, clients), layout), layout)
                    self.assertEqual(int(row["duration_s"]), duration)
                    self.assertEqual(int(row["warmup_s"]), 20 if name == "long" else 10)
                    self.assertEqual((row["input_hz"], row["interval_ms"]), ("10", "50"))
                    if arena == "domain":
                        self.assertEqual(int(row["block_packets"]), 0)
                    else:
                        self.assertGreaterEqual(int(row["min_blocks"]), duration // 6 - 1)
                    self.assertEqual(row["firing"], str(workload == "build"))
                    self.assertEqual(int(row["pings"]), clients * duration)
                    self.assertEqual(row["replies"], row["pings"])
                    self.assertEqual(int(row["duplicate_calls"]), 0)
                    self.assertLessEqual(int(row["entity_lz4_packets"]), int(row["entity_packets"]))
                    self.assertGreater(int(row["min_states"]), 0)
                    self.assertLessEqual(float(row["rtt_p50_ms"]), float(row["rtt_p95_ms"]))
                    self.assertLessEqual(float(row["rtt_p95_ms"]), float(row["rtt_p99_ms"]))
                    # Each of five subtotals and the total was rounded to three decimals.
                    streams = ["state", "entity", "block", "preview", "other"]
                    total = sum(float(row[f"{stream}_kib_s"]) for stream in streams)
                    self.assertAlmostEqual(total, float(row["down_kib_s"]), delta=0.00301)
                    for key in ("map_sha256", "original_sha256", "loaded_sha256", "binary_sha256"):
                        self.assertRegex(row[key], "^[a-f0-9]{64}$")
                    if workload == "build":
                        self.assertRegex(row["sites_sha256"], "^[a-f0-9]{64}$")
                        self.assertEqual(row["wall"], ARENAS[arena][3])
                        for column in ("min_places", "min_breaks", "places", "breaks"):
                            self.assertEqual(int(row[column]), clients * (duration // 4))
                    else:
                        self.assertEqual(int(row["flight_completed"]), clients)
                        self.assertEqual(int(row["flight_ships"]), clients)
                        self.assertEqual(int(row["flight_corrections"]), 0)
                        self.assertGreater(int(row["flight_samples"]), 0)
        self.assertEqual(len(binaries), 1)
        self.assertIn(next(iter(binaries))[0], document)
