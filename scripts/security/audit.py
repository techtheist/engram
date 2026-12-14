"""Check locked dependencies without running package install scripts. Python 3.11+."""

import json
import subprocess
import sys
import tomllib
from pathlib import Path


def osv(ecosystem, packages):
    """Query public package coordinates only. A failed or short response fails CI."""
    if not packages:
        raise ValueError(f"Empty {ecosystem} inventory")
    print(f"Checking {len(packages)} {ecosystem} versions")
    for start in range(0, len(packages), 100):
        batch = packages[start:start + 100]
        queries = [{"package": {"ecosystem": ecosystem, "name": name}, "version": version}
                   for name, version in batch]
        response = subprocess.check_output(
            ["curl", "--fail", "--silent", "--show-error", "--retry", "3",
             "--max-time", "45", "-H", "Content-Type: application/json",
             "--data-binary", "@-", "https://api.osv.dev/v1/querybatch"],
            input=json.dumps({"queries": queries}).encode(),
        )
        results = json.loads(response)["results"]
        for (name, version), result in zip(batch, results, strict=True):
            if "next_page_token" in result or "error" in result:
                raise ValueError(f"Incomplete OSV result for {name}")
            for issue in result.get("vulns", []):
                yield f"{name}@{version}", issue["id"], "advisory"


def javascript(directory):
    npm = directory == "engram-vscode"
    cmd = ["npm", "audit", "--package-lock-only", "--ignore-scripts"] if npm else ["bun", "audit"]
    run = subprocess.run([*cmd, "--json"], cwd=directory, stdout=subprocess.PIPE)
    report = json.loads(run.stdout)
    if run.returncode not in (0, 1) or "error" in report or (run.returncode and not report):
        raise RuntimeError(f"{directory} audit failed")
    if npm:
        # npm flags parents as well. Each underlying advisory has a URL.
        findings = {name: [v for v in info["via"] if isinstance(v, dict)]
                    for name, info in report["vulnerabilities"].items()}
    else:
        findings = report
    if run.returncode and not any(findings.values()):
        raise ValueError(f"No advisory details from {directory}")
    for name, issues in findings.items():
        for issue in issues:
            yield name, issue["url"].rsplit("/", 1)[-1], issue["severity"]


def findings(scope):
    if scope == "cargo":
        packages = tomllib.loads(Path("Cargo.lock").read_text())["package"]
        return osv("crates.io", [(p["name"], p["version"]) for p in packages
                                 if p.get("source", "").startswith("registry+")])
    if scope == "gradle":
        lines = Path(sys.argv[2]).read_text().splitlines()
        modules = [line.removeprefix("MAVEN ").rsplit(":", 1)
                   for line in lines if line.startswith("MAVEN ")]
        return osv("Maven", modules)
    return javascript(scope)


def main(scope):
    known = json.loads(Path(__file__).with_name("reviewed.json").read_text())[scope]
    blocked = 0
    for name, advisory, severity in findings(scope):
        reviewed = advisory in known.get(name, [])
        if severity == "critical" or (not reviewed and severity not in ("low", "moderate")):
            label = "BLOCK"
            blocked += 1
        else:
            label = "reviewed" if reviewed else "notice"
        print(f"{label} {name} {severity} https://osv.dev/vulnerability/{advisory}")
    print(f"{scope} — {blocked} blocking findings")
    return int(blocked > 0)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
