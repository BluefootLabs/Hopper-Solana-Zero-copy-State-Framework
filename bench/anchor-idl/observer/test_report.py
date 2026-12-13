import copy
import json
import unittest

from report import report, TEMPLATE


def attempt():
    row = copy.deepcopy(TEMPLATE)
    row.update(participant="private-alias", aggregateConsent=True, machine="test",
               toolchain="test", revision="test", snapshotHash="a" * 64, warmCache=False,
               buildWaitSeconds=0, downloadWaitSeconds=0, stoppedAt="private stop")
    row["experience"] = dict.fromkeys(row["experience"], "none")
    row["elapsedSeconds"]["end"] = row["activeSeconds"]["end"] = 20
    return row


class ReportTests(unittest.TestCase):
    def test_stops_counts_and_privacy(self):
        first = attempt()
        first["friction"] = [dict(code="build", trigger="private diagnostic", help="none")] * 2
        second = attempt()
        second.update(order=2, framework="Anchor")
        other = attempt()
        other.update(participant="other", deploymentSignature="private signature",
                     verifiedElfHash="d" * 64, receipt="private receipt", stoppedAt="")
        other["checks"] = dict.fromkeys(other["checks"], True)
        other["elapsedSeconds"] = dict.fromkeys(other["elapsedSeconds"], 10)
        other["activeSeconds"] = dict.fromkeys(other["activeSeconds"], 6)
        result = report([first, second, other])
        self.assertNotIn("private", json.dumps(result))
        self.assertEqual(result["Hopper"]["all"], dict(
            started=2, deployed=1, completed=1, medianDeployWallSeconds=10,
            medianDeployActiveSeconds=6, frictionParticipants={"build": 1}))
        self.assertEqual(result["Anchor"]["first"]["started"], 0)
        self.assertIsNone(result["Anchor"]["all"]["medianDeployWallSeconds"])

    def test_refuse_missing_or_misleading_data(self):
        for changes in (dict(order=2), dict(aggregateConsent=False), dict(aggregateConsent="yes"),
                        dict(verifiedElfHash="a" * 64), dict(buildWaitSeconds=-1),
                        dict(checks={}), dict(stoppedAt=""), dict(warmCache=None)):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                report([{**attempt(), **changes}])
        for rows in ([], [attempt(), attempt()]):
            with self.assertRaises(ValueError):
                report(rows)

    def test_deploy_does_not_imply_completion(self):
        row = attempt()
        for key in ("elapsedSeconds", "activeSeconds"):
            row[key].update(build=1, deploy=3)
        with self.assertRaises(ValueError):
            report([row])
        row.update(deploymentSignature="private signature", verifiedElfHash="0" * 64)
        result = report([row])["Hopper"]["first"]
        self.assertEqual((result["deployed"], result["completed"]), (1, 0))

    def test_clocks_must_agree_between_milestones(self):
        for build, deploy in [(4, 3), (1, 5)]:
            row = attempt()
            row.update(deploymentSignature="private signature", verifiedElfHash="b" * 64)
            row["elapsedSeconds"].update(build=4, deploy=5)
            row["activeSeconds"].update(build=build, deploy=deploy, end=15)
            with self.assertRaisesRegex(ValueError, "clock"):
                report([row])

    def test_snapshot_and_milestone_evidence(self):
        row = attempt()
        row["checks"]["upgrade"] = True
        with self.assertRaisesRegex(ValueError, "missing time"):
            report([row])
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            report([{**attempt(), "snapshotHash": "unknown"}])
        with self.assertRaisesRegex(ValueError, "same starting snapshot"):
            report([attempt(), {**attempt(), "participant": "other", "snapshotHash": "b" * 64}])


if __name__ == "__main__":
    unittest.main()
