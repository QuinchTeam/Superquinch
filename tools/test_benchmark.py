"""Offline regression tests for benchmark safeguards. Run with python3 -I -B."""

import os
import runpy
import subprocess
import sys
import unittest
from collections import defaultdict
from pathlib import Path
from unittest.mock import Mock, call, patch


benchmark = runpy.run_path(str(Path(__file__).with_name("benchmark.py")))


class Safeguards(unittest.TestCase):
    def setUp(self):
        self.fixture = benchmark["Fixture"](Path("unused"), Path("unused"))
        self.fixture.rpc = Mock()
        self.timings = defaultdict(list)

    @patch("subprocess.Popen")
    def test_failure_drains_and_reaps_our_daemon(self, spawn):
        child = spawn.return_value
        child.poll.side_effect = [None, None, 0]
        child.wait.return_value = 0
        self.fixture.rpc.side_effect = [{"pid": child.pid}, {"type": "stopping"}]
        with self.assertRaisesRegex(RuntimeError, "failed measurement"):
            with self.fixture.daemon(self.timings, "startup"):
                raise RuntimeError("failed measurement")
        self.assertEqual(self.fixture.rpc.call_args, call("daemon", "stop"))
        child.wait.assert_called_once()
        child.kill.assert_not_called()

    @patch("subprocess.Popen")
    def test_wrong_pid_never_receives_stop(self, spawn):
        child = spawn.return_value
        child.pid = 7
        child.poll.return_value = None
        self.fixture.rpc.return_value = {"pid": 8}
        with self.assertRaisesRegex(RuntimeError, "PID mismatch"):
            with self.fixture.daemon(self.timings, "startup"):
                self.fail("unexpectedly accepted the wrong daemon")
        self.fixture.rpc.assert_called_once_with("daemon", "status", starting=True)
        child.kill.assert_called_once()
        child.wait.assert_called_once()

    @patch("subprocess.Popen")
    def test_failed_stop_kills_and_reaps_the_retained_child(self, spawn):
        child = spawn.return_value
        child.poll.return_value = None
        self.fixture.rpc.side_effect = [{"pid": child.pid}, RuntimeError("lost connection")]
        with self.assertRaisesRegex(RuntimeError, "lost connection"):
            with self.fixture.daemon(self.timings, "startup"):
                pass
        child.kill.assert_called_once()
        child.wait.assert_called_once()

    def test_valid_output_requires_matching_receipt(self):
        self.fixture.rpc.side_effect = [
            {"message": "expected"}, {"task": "one"},
            {"type": "completed", "task": "one", "output": "words=3 lines=1 bytes=18",
             "acknowledged_through": "other"},
        ]
        with self.assertRaisesRegex(RuntimeError, "receipt"):
            self.fixture.turn("lead", "worker", self.timings)

    def test_reject_private_recall_by_worker(self):
        self.fixture.rpc.return_value = {"packet": {"ids": ["private"]}}
        with self.assertRaisesRegex(RuntimeError, "recall"):
            self.fixture.query("worker", "marker", [])

    def test_descriptor_growth_is_a_failure(self):
        with self.assertRaisesRegex(RuntimeError, "descriptors grew"):
            benchmark["check_descriptors"]({"available": True, "descriptors": 3},
                                           {"descriptors": 4}, 1)

    @unittest.skipUnless(sys.platform == "linux", "requires Linux procfs")
    def test_child_on_idle_process_is_a_failure(self):
        with subprocess.Popen([sys.executable, "-I", "-B", "-c", "import sys; sys.stdin.read()"],
                              stdin=subprocess.PIPE) as child:
            try:
                with self.assertRaisesRegex(RuntimeError, "still owns a child"):
                    benchmark["resources"](os.getpid())
            finally:
                child.communicate(timeout=5)

    @patch.object(sys, "platform", "darwin")
    def test_non_linux_resource_counts_are_unavailable(self):
        result = benchmark["resources"](os.getpid())
        self.assertFalse(result["available"])
        self.assertNotIn("descriptors", result)
        self.assertNotIn("descendants", result)


if __name__ == "__main__":
    unittest.main()
