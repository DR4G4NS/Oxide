"""The benchmark must reject incomplete or unrepresentative measurements."""
import errno
import hashlib
import unittest
import zlib
from types import SimpleNamespace
from unittest.mock import MagicMock, patch

from bench import distribution, fixed_map, local_port, parse_clients, resources
from report import BASE_FIELDS, rows
from table import stability, table


TERRAIN = "ab" * 32
DATA = f"""MAP 500 500 126 93 {TERRAIN} core-nucleus copper-wall true
BASE 90 90 0 80 13
SITES 123,93 129,93
JOIN_US [10000, 50000]
RTT_US [1000, 1500, 2000, 5000]
TPS [59, 60]
RX entity 7 16384 32768 7
RX state 5 8192 9216 4
RX block 3 4096 8192 3
RX preview 32 1024 1024 0
RX other 4 3072 3072 0
WEAPONS true 0 0
RESULT 8192 32768 8100 0
BOT 0 80 20 8 2 2 3 1 4 4 300000 true
BOT 1 80 20 8 2 3 4 2 4 4 900000 true
"""
BUILD = SimpleNamespace(map="archipelago", workload="build", duration=8, hz=10)


class BenchTest(unittest.TestCase):
    def test_select_another_tcp_port_if_the_first_is_busy_on_udp(self):
        tcp1, udp1, tcp2, udp2 = sockets = [MagicMock() for _ in range(4)]
        tcp1.__enter__.return_value.getsockname.return_value = ("127.0.0.1", 40000)
        udp1.__enter__.return_value.bind.side_effect = OSError(errno.EADDRINUSE, "busy")
        tcp2.__enter__.return_value.getsockname.return_value = ("127.0.0.1", 40001)
        with patch("bench.socket.socket", side_effect=sockets):
            self.assertEqual(local_port(), 40001)
        udp2.__enter__.return_value.bind.assert_called_once_with(("127.0.0.1", 40001))
        for sock in sockets:
            sock.__exit__.assert_called_once()

    def test_port_selection_propagates_other_errors(self):
        tcp, udp = MagicMock(), MagicMock()
        udp.__enter__.return_value.bind.side_effect = PermissionError(errno.EACCES, "unavailable")
        with patch("bench.socket.socket", side_effect=[tcp, udp]), self.assertRaises(PermissionError):
            local_port()

    def test_benchmark_map_keeps_world_regions_and_other_tags(self):
        for version, original in [(4, {}), (5, {b"genfilters": b"[{class:scatter}]"}),
                                  (7, {b"genfilters": b"[]"}), (13, {b"tags": b"sector"})]:
            tags = {b"name": b"Original", b"mapname": b"\xc0\x80", **original}
            head = b"MSAV" + version.to_bytes(4)
            meta = len(tags).to_bytes(2) + b"".join(
                len(field).to_bytes(2) + field for t in tags.items() for field in t)
            payload = zlib.compress(head + len(meta).to_bytes(4) + meta + b"world data")
            fixed = zlib.decompress(fixed_map(payload))
            self.assertEqual(fixed[:8], head)
            self.assertEqual(fixed[12+int.from_bytes(fixed[8:12]):], b"world data")
            self.assertIn(b"genfilters\0\x02[]", fixed)
            self.assertIn(b"mapname\0\x02\xc0\x80", fixed)
            self.assertIn(b"BenchArena", fixed)
            self.assertEqual(int.from_bytes(fixed[12:14]), len(set(tags) | {b"genfilters"}))
            if version == 13:
                self.assertIn(b"tags\0\x06sector", fixed)

    def test_cpu_uses_the_whole_interval_and_all_threads(self):
        result = resources([(4, 10, 12), (5, 10.5, 18), (8, 16, 11)])
        self.assertEqual(result["cpu_pct"], 150)
        self.assertEqual(result["rss_mib"]["max"], 18)
        self.assertEqual(result["measured_sec"], 4)

    def test_nearest_rank_and_unit_conversions(self):
        self.assertEqual(distribution(range(1, 101))["p95"], 95)
        self.assertEqual(distribution([1, 2])["p50"], 1)
        result = parse_clients(DATA, BUILD, 2)
        self.assertEqual(result["pings"], 16)
        self.assertEqual(result["replies"], 4)
        self.assertEqual(result["tps"]["mean"], 59.5)
        self.assertEqual(result["max_state_gap_ms"], 900)
        self.assertEqual(result["join_ms"]["mean"], 30)
        self.assertEqual(result["rtt_ms"]["p95"], 5)
        self.assertEqual(result["places"], 4)  # broadcasts reported once
        self.assertEqual(result["upload_kib_s"], 1)
        self.assertEqual(result["download_kib_s"], 4)
        self.assertNotIn("RTT_US", result)

    def test_counts_the_actual_compressed_bytes_for_each_download_class(self):
        traffic = parse_clients(DATA, BUILD, 2)["traffic"]
        self.assertEqual(traffic["preview"], {"bytes": 1024, "packets": 32, "decoded_bytes": 1024, "lz4_packets": 0})
        self.assertEqual(sum(group["bytes"] for group in traffic.values()), 32768)
        for change in ["", "RX other 4 3072 3072 0", "RX unknown 4 3072 3072 0", "RX preview 1 0 0 0",
                       "RX preview -1 1024 1024 0", "RX preview 31 1023 1023 0", "RX preview 0 1024 1024 0"]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                parse_clients(DATA.replace("RX preview 32 1024 1024 0", change), BUILD, 2)

    def test_decoded_totals_include_the_frame_header_and_allow_lz4_growth(self):
        for counters in ["-1 7", "32768 0", "32768 8", "32768 -1", "999999 1", "incomplete"]:
            with self.subTest(counters=counters), self.assertRaises(ValueError):
                parse_clients(DATA.replace("32768 7", counters), BUILD, 2)
        record = parse_clients(DATA.replace("32768 7", "16377 7"), BUILD, 2)
        self.assertEqual(record["traffic"]["entity"]["decoded_bytes"], 16377)

    def test_firing_requires_both_replication_and_no_duplicate_calls(self):
        line = "WEAPONS true 0 0"
        for invalid in ["", "WEAPONS false 0 0", "WEAPONS true 1 0", "WEAPONS true 0 -1", line + "\n" + line]:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                parse_clients(DATA.replace(line, invalid), BUILD, 2)
        result = parse_clients(DATA.replace(line, "WEAPONS true 0 2"), BUILD, 2)
        self.assertTrue(result["firing"])
        self.assertEqual(result["fireballs"], 2)
        self.assertEqual(result["duplicate_calls"], 0)

    def test_flight_requires_each_assigned_ship_in_all_quadrants(self):
        args = SimpleNamespace(map="archipelago", workload="flight", duration=8, hz=10)
        line = "FLIGHT 2 2 300 1 1.25"
        raw = DATA.replace("WEAPONS true", "WEAPONS false").replace("80 20", "80 0") + line + "\n"
        record = parse_clients(raw, args, 2)
        self.assertEqual(record["flight"],
                         dict(ships=2, completed=2, samples=300, corrections=1, rms=1.25))
        for change in ("", line + "\n" + line, "FLIGHT 1 2 300 1 1.25", "FLIGHT 2 1 300 1 1.25",
                       "FLIGHT 2 2 7 1 1.25", "FLIGHT 2 2 8 -1 1.25", "FLIGHT 2 2 8 0 NaN"):
            with self.subTest(change=change), self.assertRaises(ValueError):
                parse_clients(raw.replace(line, change), args, 2)
        with self.assertRaises(ValueError):
            parse_clients(DATA + line, BUILD, 2)

    def test_failed_samples_never_become_a_successful_pair(self):
        for old, new in [
                ("129,93", "123,93"), ("copper-wall true", "copper-wall false"),
                ("129,93", "129,93 123,93"), ("129,93", "500,93"), ("129,93", "0123,93"),
                (TERRAIN, "bad"), ("core-nucleus", "core-bastion"), ("copper-wall", "beryllium-wall"),
                ("500 500", "500 499"), ("126 93", "126 500"), ("SITES", "SITES 10,10\nSITES"),
                ("900000 true", "900000 false"), ("80 20", "79 20"), ("4 4 900000", "0 4 900000"),
                ("TPS [59, 60]", "TPS [59]"), ("8100 0", "1000100 0"), ("RTT_US", "MISSING"),
                ("1000, 1500", "1000"), ("BOT 1", "BOT 0")]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                parse_clients(DATA.replace(old, new), BUILD, 2)

    def test_full_bases_are_required_on_large_sector_maps(self):
        base = "18018 584 17434 16351 768"
        raw = (DATA.replace("500 500", "600 600").replace("core-nucleus copper", "core-acropolis beryllium")
               .replace("90 90 0 80 13", base))
        args = SimpleNamespace(**(vars(BUILD) | {"map": "origin"}))
        self.assertEqual(parse_clients(raw, args, 2)["BASE"], base.split())
        for change in ("18018 584 17434 16351 0", "18018 584 0 16351 768", "1 1 0 1 0", ""):
            with self.subTest(change=change), self.assertRaises(ValueError):
                parse_clients(raw.replace(base, change), args, 2)
        for change in ("MISSING", "BASE 1 1 0 1 0\nBASE"):
            with self.assertRaises(ValueError):
                parse_clients(raw.replace("BASE", change), args, 2)

    def test_erekir_uses_its_own_build_catalog(self):
        args = SimpleNamespace(**(vars(BUILD) | {"map": "domain"}))
        raw = DATA.replace("90 90 0 80 13", "1 1 0 1 0").replace("500 500", "494 494").replace("core-nucleus", "core-bastion")
        with self.assertRaises(ValueError):
            parse_clients(raw, args, 2)
        result = parse_clients(raw.replace("copper-wall", "beryllium-wall"), args, 2)
        self.assertEqual(result["MAP"][5:7], ["core-bastion", "beryllium-wall"])

    def test_idle_has_no_build_acknowledgements(self):
        idle = SimpleNamespace(map="archipelago", workload="idle", duration=8, hz=10)
        raw = DATA.replace("80 20", "80 0").replace("4 4 300000", "0 0 300000").replace("SITES", "IDLE")
        raw = raw.replace("WEAPONS true", "WEAPONS false")
        self.assertEqual(parse_clients(raw, idle, 2)["places"], 0)

    def test_wave_trace_requires_visible_enemies_and_accounts_for_env_deaths(self):
        args = SimpleNamespace(map="domain", workload="waves", duration=18, hz=10)
        raw = (DATA.replace("90 90 0 80 13", "1 1 0 1 0").replace("500 500", "494 494").replace("core-nucleus copper", "core-bastion beryllium")
               .replace("SITES", "UNUSED").replace("80 20 8", "180 0 18")
               .replace("4 4 300000", "0 0 300000").replace("WEAPONS true", "WEAPONS false")
               .replace("8100 0", "8100 48"))
        wave = "WAVES 1,2,3,4,5,6,7,8,9 1 avert=9,merui=16,stell=20 dagger=12 12 2 45 44 1500\n"
        record = parse_clients(raw + wave, args, 2)
        self.assertEqual(record["waves"]["moved"], 44)
        self.assertEqual(record["waves"]["transient"], 2)
        for bad in ("", wave + wave, wave.replace("4,5,6", "4,6"), wave.replace("1 avert", "0 avert"),
                    wave.replace("merui=16", "merui=15"), wave.replace("dagger=12", "-"),
                    wave.replace("12 2", "11 2"), wave.replace("12 2", "12 13"),
                    wave.replace("45 44", "45 0"), wave.replace("45 44", "44 44"),
                    wave.replace("45 44", "45 50"), wave.replace("1500", "45")):
            with self.subTest(trace=bad), self.assertRaises(ValueError):
                parse_clients(raw + bad, args, 2)
        with self.assertRaises(ValueError):
            parse_clients(DATA + wave, BUILD, 2)

    @staticmethod
    def paired_trials():
        data = parse_clients(DATA, BUILD, 2)
        data.update(resources([(0, 5, 16.), (8, 9, 24.)]))
        data.update(players=2, profile="160.9")
        pair = [dict(data, server=s, case=s) for s in ("oxide", "java")]
        options = dict(vars(BUILD), players=[2], trials=2, warmup=10, interval=50)
        return list(rows(dict(options=options, revision="rev", binary_sha256="sha", map_sha256="map",
                              runs=pair + pair[::-1])))

    def test_stability_lists_each_trial_and_rejects_inconsistent_samples(self):
        runs = self.paired_trials()
        runs[-1].update(rss_peak_mib=80, rtt_p99_ms=10)
        details = stability(reversed(runs)).splitlines()
        self.assertEqual(len(details), 6)
        self.assertIn("| Oxide | 1 | 16.00 | 24.00 | 24.00 |", details[2])
        self.assertIn("| Oxide | 2 | 16.00 | 80.00 | 24.00 |", details[3])
        self.assertIn(" 10.00 |", details[3])
        for change in (dict(rss_first_mib=81), dict(min_states=2.5), dict(min_blocks=-1),
                       dict(tps_p05="nan"), dict(rtt_p99_ms="inf"), dict(sites_sha256="other")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                stability(runs[:-1] + [dict(runs[-1], **change)])
        with self.assertRaises(ValueError):
            stability(runs[:-1])

    def test_tables_check_pairing_and_average_trial_percentiles_but_keep_longest_gap(self):
        runs = self.paired_trials()
        runs[-1].update(cpu_pct=10, rtt_p95_ms=7.0, max_state_gap_ms=200)
        output = table([{key: str(value) for key, value in run.items()} for run in runs])
        self.assertIn("Oxide | 30.00 | 20.00 | 59.50 | 6.00 |", output)
        self.assertTrue(output.splitlines()[2].endswith(" 900.00 |"))
        legacy = [dict(row) for row in runs]
        for row in legacy:
            for key in ("original_sha256", "loaded_sha256", "core", "wall", "sites_sha256", *BASE_FIELDS):
                del row[key]
        self.assertEqual(output, table(legacy))
        for change in (dict(trial=1), dict(interval_ms=200), dict(loaded_sha256="other"),
                       dict(sites_sha256="other"), dict(synchronized="0"), dict(server="unpaired"), dict(tps_mean="nan"),
                       dict(rtt_p95_ms=-1), dict(binary_sha256="other")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                table(runs[:-1] + [dict(runs[-1], **change)])
        for incomplete in ([], runs[:-1], runs[1:3], runs[2:]):
            with self.assertRaises(ValueError):
                table(incomplete)

    def test_export_preserves_details_and_rejects_incomplete_pairs(self):
        stats = parse_clients(DATA, BUILD, 2)
        stats.update(resources([(0, 5, 16.), (8, 9, 24.)]))
        stats.update(players=2, profile="160.9")
        records = [dict(stats, case=name, server=name) for name in ("oxide", "java")]
        options = dict(vars(BUILD), players=[2], trials=1, warmup=10, interval=50)
        report = dict(options=options, revision="rev", binary_sha256="sha", map_sha256="map", runs=records)
        first, second = rows(report)
        self.assertEqual((first["server"], second["server"]), ("oxide", "java"))
        twice = dict(report, options=dict(options, trials=2), runs=records + records[::-1])
        self.assertEqual([(row["trial"], row["server"]) for row in rows(twice)],
                         [(1, "oxide"), (1, "java"), (2, "java"), (2, "oxide")])
        with self.assertRaises(ValueError):
            list(rows(dict(twice, runs=twice["runs"][:-1])))
        self.assertEqual(first["loaded_sha256"], TERRAIN)
        self.assertEqual(first["sites_sha256"], hashlib.sha256(b"123,93 129,93").hexdigest())
        self.assertEqual(first["cpu_pct"], 50)
        self.assertEqual(first["rss_mean_mib"], 20)
        self.assertEqual(first["rss_peak_mib"], 24)
        self.assertEqual(first["states_s_client"], 0.312)
        self.assertTrue(first["firing"])
        self.assertEqual(first["flight_rms"], "")
        flight = dict(ships=2, completed=2, samples=10, corrections=0, rms=2.5)
        runs = [dict(rec, firing=False, flight=flight) for rec in records]
        aerial = dict(report, options=dict(options, workload="flight"), runs=runs)
        self.assertEqual(next(rows(aerial))["flight_rms"], 2.5)
        for bad in (None, dict(flight, completed=1), dict(flight, rms=float("inf"))):
            with self.assertRaises(ValueError):
                list(rows(dict(aerial, runs=[runs[0], dict(runs[1], flight=bad)])))
        wave = dict(phases="1,2,3,4,5,6,7,8,9", spawns=1, units="risso=13", disabled="-",
                    rejections=0, transient=0, seen=13, moved=12, samples=390)
        sea = [dict(rec, firing=False, enemies=13, waves=wave, pings=120, measured_sec=60) for rec in records]
        naval = dict(report, options=dict(options, workload="waves", duration=60), runs=sea)
        self.assertEqual(next(rows(naval))["wave_units"], "risso=13")
        self.assertEqual(next(rows(naval))["peak_enemies"], 13)
        for change in ({"waves": None}, {"enemies": 0}, {"enemies": 14}, {"waves": dict(wave, moved=0)}):
            with self.assertRaises(ValueError):
                list(rows(dict(naval, runs=[sea[0], dict(sea[1], **change)])))
        self.assertEqual(first["duplicate_calls"], 0)
        with self.assertRaises(ValueError):
            list(rows(dict(report, runs=[records[0], dict(records[1], duplicate_calls=1)])))
        self.assertEqual(first["preview_packets"], 32)
        self.assertEqual(first["entity_kib_s"], 2)
        self.assertEqual(first["entity_decoded_kib_s"], 4)
        self.assertEqual(first["entity_lz4_packets"], 7)
        self.assertEqual(first["decoded_kib_s"], 6.625)
        historical = [dict(rec) for rec in records]
        for rec in historical:
            rec.pop("traffic")
            for key in ("firing", "duplicate_calls", "fireballs"):
                rec.pop(key)
        for suffix in (["true"], [TERRAIN, "true"]):
            legacy = [dict(rec, MAP=rec["MAP"][:4] + suffix) for rec in historical]
            sample = next(rows(dict(report, runs=legacy)))
            self.assertEqual(sample["loaded_sha256"], TERRAIN if len(suffix) == 2 else "")
            self.assertEqual(sample["core"], "")
            self.assertEqual(sample["firing"], "")
        self.assertEqual(next(rows(dict(report, runs=historical)))["preview_kib_s"], "")
        self.assertEqual(first["pings"] - first["replies"], 12)
        for change in [dict(MAP=[]), dict(SITES=[]), dict(profile="160.5"), dict(server="oxide"),
                       dict(players=20), dict(replies=17), dict(pings=0)]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                list(rows(dict(report, runs=[records[0], dict(records[1], **change)])))
        with self.assertRaises(ValueError):
            list(rows(dict(report, runs=[records[0]])))
