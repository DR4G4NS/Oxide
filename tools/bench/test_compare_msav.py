"""Fail the native timing comparison if either profile or a single output changes."""
import csv
from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from compare_msav import compare


class NativeTimings(unittest.TestCase):
    builds = ["160.9", "160.5"]
    path = Path("a path with spaces.msav")
    exes = [Path("before"), Path("after")]

    def results(self, read=1, digests=("a", "b")):
        return SimpleNamespace(stdout="".join(
            f"map={self.path} build={v} size=100x100 count=2 read_ms={read} "
            f"write_ms=2.5 bytes=1024 sha256={digest * 64}\n"
            for v, digest in zip(self.builds, digests)))

    @patch("compare_msav.subprocess.run")
    def test_alternating_order_keeps_trial_pairs(self, run):
        run.side_effect = [self.results(i) for i in range(1, 5)]
        sizes, samples = compare(self.exes, self.path, self.builds, 2, [0, 1, 1, 0])
        self.assertEqual([call.args[0][0] for call in run.call_args_list], self.exes + self.exes[::-1])
        self.assertEqual(sizes["160.5"], ("100x100", "1024", "b" * 64))
        self.assertEqual(samples["160.9", 0], [(1, 2.5, 3.5), (4, 2.5, 6.5)])
        self.assertEqual(samples["160.5", 1], [(2, 2.5, 4.5), (3, 2.5, 5.5)])

    @patch("compare_msav.subprocess.run")
    def test_changed_or_missing_previous_profile(self, run):
        for bad in [self.results(digests=("a", "c")), self.results(digests=("a",))]:
            with self.subTest(output=bad.stdout), self.assertRaises(ValueError):
                run.side_effect = [self.results(), bad]
                compare(self.exes, self.path, self.builds, 2, [0, 1])

    def test_published_pairs(self):
        root = Path(__file__).resolve().parents[2]
        doc = (root / "benchmark.md").read_text(encoding="utf-8")
        with Path(__file__).with_name("msav.csv").open(encoding="utf-8", newline="") as file:
            rows = list(csv.DictReader(file))
        maps = {p.stem for p in (root / "third_party/mindustry-maps").glob("*.msav")}
        self.assertEqual(len(maps), 4)
        self.assertEqual(len(rows), 48)
        for name in maps:
            for build in self.builds:
                records = [r for r in rows if (r["map"], r["profile"]) == (name, build)]
                self.assertEqual(len(records), 6)
                self.assertEqual({r["trials"] for r in records}, {"6"})
                output = {(r["size"], r["bytes"], r["sha256"]) for r in records}
                self.assertEqual(len(output), 1)
                self.assertRegex(records[0]["sha256"], r"^[a-f0-9]{64}$")
                total = {(r["run"], r["binary"]): float(r["total_ms"]) for r in records}
                cells = [f"{total[i, 'before']:.2f} → {total[i, 'after']:.2f}" for i in "123"]
                self.assertIn(f"| {name} | {build} | " + " | ".join(cells) + " |", doc)
