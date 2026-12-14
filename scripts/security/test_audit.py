"""Exercise the CI gate offline, including incomplete responses."""
import json
import subprocess
import unittest
from unittest.mock import patch

import audit


class AuditTests(unittest.TestCase):
    def test_policy(self):
        with patch.object(audit, "findings") as scan, patch("builtins.print"):
            for severity, reviewed, expected in [
                ("critical", True, 1), ("high", False, 1), ("high", True, 0),
                ("moderate", False, 0), ("advisory", False, 1), ("advisory", True, 0),
            ]:
                with self.subTest(severity=severity, reviewed=reviewed):
                    policy = {"demo": {"dep": ["A"]}}
                    scan.return_value = [("dep" if reviewed else "other", "A", severity)]
                    with patch.object(audit.Path, "read_text", return_value=json.dumps(policy)):
                        self.assertEqual(audit.main("demo"), expected)

    @patch("audit.subprocess.check_output")
    def test_incomplete_inventory_or_osv_response_fails(self, query):
        with self.assertRaises(ValueError):
            list(audit.osv("Maven", []))
        for results in [[], [{"next_page_token": "more"}], [{"error": "timeout"}]]:
            query.return_value = json.dumps({"results": results})
            with self.assertRaises(ValueError):
                list(audit.osv("Maven", [("a:b", "1")]))

    @patch("audit.subprocess.run")
    def test_javascript_audit_errors_are_not_clean_reports(self, run):
        for code, data in [(1, {}), (0, {"error": "offline"}), (2, {}), (1, {"vite": []})]:
            run.return_value = subprocess.CompletedProcess([], code, json.dumps(data))
            with self.assertRaises((RuntimeError, ValueError)):
                list(audit.javascript("website"))

    @patch("audit.subprocess.run")
    def test_npm_reports_underlying_advisory_once(self, run):
        issue = {"url": "https://github.com/advisories/GHSA-example", "severity": "high"}
        packages = {"parent": {"via": ["leaf"]}, "leaf": {"via": [issue]}}
        run.return_value = subprocess.CompletedProcess([], 1, json.dumps({"vulnerabilities": packages}))
        self.assertEqual(list(audit.javascript("engram-vscode")), [("leaf", "GHSA-example", "high")])
