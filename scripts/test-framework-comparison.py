"""Offline checks for the sBPF comparison driver."""

import base64
import copy
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import unittest

DRIVER = runpy.run_path(str(Path(__file__).with_name("bench-framework-comparison.py")))
ROOT = DRIVER["REPO"]


class ComparisonTests(unittest.TestCase):
    def test_devnet_offsets_match_measured_layouts(self):
        vault = runpy.run_path(str(ROOT / "scripts/test-vault-treasury-devnet.py"))
        fixtures = vault["F"]
        counter = fixtures["counter_layout"]
        for header in (9, 10, 11, 12, 16):
            hashed = counter("counter-hashed", header + 9)
            self.assertEqual(hashed["disc"], 0x49 if header == 9 else 1)
            self.assertEqual((hashed["bump"], hashed["count"]), (header, header + 1))
            stored = counter("counter-seeded", header + 41)
            self.assertEqual((stored["count"], stored["authority"], stored["bump"]),
                             (header, header + 8, header + 40))
            for case, size in (("vault", header + 49), ("treasury", header + 84)):
                self.assertEqual(vault["header_size"](case, size), header)
                data = bytearray(size)
                data[0] = 0x5d
                data[-33:] = bytes(range(33))
                def check():
                    account = {"owner": "program", "data": [base64.b64encode(data)]}
                    vault["check_created"](case, account, "program", size, bytes(range(32)), 32)
                check()
                for index in (0, -33, -2, -1):
                    data[index] ^= 0x40
                    with self.assertRaises(RuntimeError):
                        check()
                    data[index] ^= 0x40
                data.pop()
                with self.assertRaises(RuntimeError):
                    check()
        with self.assertRaises(ValueError):
            counter("counter-seeded", 49)
        with self.assertRaises(ValueError):
            vault["header_size"]("vault", 57)
        for name, wire in (("counter-raw", "BUMP_THEN_COUNT"), ("counter-hashed", "HOPPER_HEADERED"),
                           ("counter-seeded", "HOPPER_SEEDED")):
            row = DRIVER[wire]
            layout = counter(name, row["size"])
            self.assertEqual(layout["disc"], int(row["discriminator"], 16))
            self.assertEqual(layout["bump"], row["bump_offset"])
            self.assertEqual(layout["count"], row["count_offset"])

    def test_vm_pins(self):
        for path in (ROOT / "Cargo.lock", DRIVER["FIXTURES"].parent / "observer/Cargo.lock"):
            DRIVER["check_lock"](path)
        with tempfile.TemporaryDirectory() as folder:
            lock = Path(folder) / "Cargo.lock"
            lock.write_text('[[package]]\nname = "mollusk-svm"\nversion = "0.15.1"\n', encoding="utf8")
            with self.assertRaises(SystemExit):
                DRIVER["check_lock"](lock)

    def test_elf_arch(self):
        with tempfile.TemporaryDirectory() as folder:
            elf = Path(folder) / "program.so"
            header = bytearray(64)
            header[:6] = b"\x7fELF\x02\x01"
            header[18:20] = (247).to_bytes(2, "little")
            for arch in (0, 1, 2):
                header[48] = arch
                elf.write_bytes(header)
                with self.assertRaises(ValueError):
                    DRIVER["elf_digest"](elf)
            header[48] = 3
            elf.write_bytes(header)
            self.assertEqual(len(DRIVER["elf_digest"](elf)), 64)
            for invalid in (header[:52], header[:18] + b"xx" + header[20:]):
                elf.write_bytes(invalid)
                with self.assertRaises(ValueError):
                    DRIVER["elf_digest"](elf)

    def test_recorded_grid(self):
        path = ROOT / DRIVER["RESULTS_JSON"]
        capture = json.loads(path.read_bytes())
        grid = capture["peer_grid"]
        flows = path.parent / grid["flows"]
        self.assertEqual(hashlib.sha256(flows.read_bytes()).hexdigest(), grid["flows_sha256"])
        self.assertEqual(capture["agave"], DRIVER["AGAVE"])
        self.assertEqual(capture["mollusk"], DRIVER["MOLLUSK"])
        self.assertEqual(capture["lamports_per_byte"], DRIVER["RENT_PER_BYTE"])
        self.assertEqual(capture["toolchain"]["platform-tools"], DRIVER["PLATFORM_TOOLS"])
        self.assertEqual(capture["toolchain"]["cargo-build-sbf"], "cargo-build-sbf " + DRIVER["BUILDER"])
        builds = json.loads(flows.with_name("builds.json").read_bytes())
        DRIVER["check_observations"](builds, json.loads(flows.read_bytes()), capture)

    def test_grid_tampering(self):
        path = ROOT / DRIVER["RESULTS_JSON"]
        capture = json.loads(path.read_bytes())
        flows = path.parent / capture["peer_grid"]["flows"]
        builds = json.loads(flows.with_name("builds.json").read_bytes())
        rows = json.loads(flows.read_bytes())
        for metric in ("sha256", "bytes", "compute_units", "minimumLamports", "ok"):
            changed = copy.deepcopy(rows)
            counter = next(r for r in changed if r["case"] == "counter" and r["framework"] == "hopper")
            if metric == "minimumLamports":
                counter["layouts"]["counter"][metric] += 1
            elif metric == "ok":
                counter["instructions"][0][metric] = False
            elif metric == "compute_units":
                counter["instructions"][0][metric] += 1
            else:
                counter[metric] = None
            with self.subTest(metric=metric), self.assertRaises(SystemExit):
                DRIVER["check_observations"](builds, changed, capture)

    def test_stored_counter_keeps_gains_between_commits(self):
        retained = json.loads((DRIVER["BASELINE"] / "results.json").read_bytes())
        label = "Hopper (macro, stored seeds, any bump, sBPFv3)"

        def changed(metric, delta):
            capture = copy.deepcopy(retained)
            row = next(r for r in capture["counter"] if r["label"] == label)
            row[metric] += delta
            return capture

        check = DRIVER["local_regressions"]
        for metric in ("bytes", "initialize", "increment", "account_size", "minimum_lamports"):
            with self.subTest(metric=metric):
                regression = changed(metric, 1)
                older = changed(metric, 2)
                self.assertFalse(DRIVER["ratchet"](regression, older))
                for committed in (older, None, retained):
                    [issue] = check(regression, committed)
                    self.assertIn(f"{label} / {metric}", issue)
                self.assertFalse(check(retained, older))
                self.assertTrue(check(retained, changed(metric, -1)))

    def test_coverage_compute_size_and_rent(self):
        before = json.loads((ROOT / DRIVER["RESULTS_JSON"]).read_bytes())
        self.assertFalse(DRIVER["ratchet"](before, before))
        for metric in ("bytes", "initialize", "increment", "account_size", "minimum_lamports"):
            after = copy.deepcopy(before)
            after["counter"][0][metric] += 1
            with self.subTest(metric=metric):
                self.assertTrue(DRIVER["ratchet"](after, before))
        after = copy.deepcopy(before)
        after["hello"].pop(0)
        self.assertTrue(DRIVER["ratchet"](after, before))


if __name__ == "__main__":
    unittest.main()
