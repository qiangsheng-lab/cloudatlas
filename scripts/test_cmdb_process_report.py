"""Synthetic /proc fixture and signed upload format coverage for the CMDB collector."""
import base64
from contextlib import redirect_stderr, redirect_stdout
from datetime import datetime
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import uuid

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey

from cmdb_process_report import main, read_listeners


class ProcessReportTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)
        self.proc = self.directory / "proc"
        (self.proc / "net").mkdir(parents=True)
        raw_ip = int.from_bytes(bytes([127, 0, 0, 1]), sys.byteorder)
        (self.proc / "net/tcp").write_text(
            f"header\n 1: {raw_ip:08X}:24E3 00000000:0000 0A 0000:0000 00:0000 0000 123 0 42\n"
        )
        (self.proc / "net/udp").write_text("header\n")
        (self.proc / "345/fd").mkdir(parents=True)
        (self.proc / "345/fd/0").symlink_to("socket:[42]")
        (self.proc / "345/exe").symlink_to("/opt/fixture/orders")

    def test_unowned_listeners_prevent_absence_claims(self):
        listeners, complete = read_listeners(self.proc)
        self.assertTrue(complete)
        self.assertEqual(listeners, [dict(binary="orders", address="127.0.0.1",
                                           port=9443, protocol="tcp", pid=345)])
        (self.proc / "345/fd/0").unlink()
        self.assertEqual(read_listeners(self.proc), ([], False))

    def test_signed_report_matches_upload_format_and_omits_process_arguments(self):
        (self.proc / "345/cmdline").write_bytes(b"orders\0--token=synthetic-argument\0")
        (self.proc / "345/environ").write_bytes(b"EXAMPLE_KEY=synthetic-environment\0")
        org = str(uuid.uuid4())
        host_ci = str(uuid.uuid4())
        key_arguments = self.key_arguments()

        public_key = io.StringIO()
        with patch.object(sys, "argv", [*key_arguments, "--public-key"]), redirect_stdout(public_key):
            main()

        output = io.StringIO()
        with patch.object(sys, "argv", [*key_arguments, "--org", org, "--ci", host_ci]), \
             patch("cmdb_process_report.read_listeners", return_value=read_listeners(self.proc)), \
             redirect_stdout(output):
            main()

        envelope = json.loads(output.getvalue())
        self.assertCountEqual(envelope, ("payload_b64", "signature_b64"))
        payload = base64.b64decode(envelope["payload_b64"], validate=True)
        signature = base64.b64decode(envelope["signature_b64"], validate=True)
        material = base64.b64decode(public_key.getvalue().strip(), validate=True)
        self.assertEqual((len(material), len(signature)), (32, 64))
        Ed25519PublicKey.from_public_bytes(material).verify(signature, payload)

        report = json.loads(payload)
        self.assertCountEqual(
            report, ("schema", "org_id", "ci_id", "report_id", "observed_at", "complete", "listeners")
        )
        self.assertEqual((report["schema"], report["org_id"], report["ci_id"]), (1, org, host_ci))
        self.assertIsInstance(uuid.UUID(report["report_id"]), uuid.UUID)
        self.assertIsNotNone(datetime.fromisoformat(report["observed_at"]).utcoffset())
        self.assertIs(report["complete"], True)
        self.assertEqual(report["listeners"], [dict(binary="orders", address="127.0.0.1",
                                                     port=9443, protocol="tcp", pid=345)])
        for omitted in (b"/opt/fixture", b"synthetic-argument", b"synthetic-environment"):
            self.assertNotIn(omitted, payload)

    def test_oversize_report_fails_without_writing_output(self):
        listener = dict(binary="x" * 255, address="127.0.0.1", port=9443, protocol="tcp", pid=345)
        arguments = [*self.key_arguments(), "--org", str(uuid.uuid4()), "--ci", str(uuid.uuid4())]
        output = io.StringIO()
        errors = io.StringIO()
        with patch.object(sys, "argv", arguments), \
             patch("cmdb_process_report.read_listeners", return_value=([listener] * 4096, True)), \
             redirect_stdout(output), redirect_stderr(errors), self.assertRaises(SystemExit):
            main()
        self.assertEqual(output.getvalue(), "")
        self.assertIn("Encoded report exceeds", errors.getvalue())

    def key_arguments(self):
        key_file = self.directory / "observer.pem"
        private_key = Ed25519PrivateKey.generate()
        key_file.write_bytes(private_key.private_bytes(
            serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()
        ))
        return ["cmdb_process_report.py", "--key", str(key_file)]


if __name__ == "__main__":
    unittest.main()
