# Dependency checks

Run from the repository root with Python 3.11+, curl, Bun, npm and JDK 21.
The native JavaScript audits use the lockfiles. Gradle resolves settings
plugins, build plugins and project runtime classpaths. The Rust and Maven
checks send public package coordinates and versions to OSV.

```sh
python3 -m unittest discover -s scripts/security
python3 scripts/security/audit.py cargo
python3 scripts/security/audit.py frontend
python3 scripts/security/audit.py website
python3 scripts/security/audit.py engram-vscode
log=$(mktemp)
(cd engram-jetbrains && ./gradlew --no-configuration-cache --console=plain \
  -I ../scripts/security/classpath.gradle securityClasspath) > "$log" &&
  python3 scripts/security/audit.py gradle "$log"
```

The workflow runs on pull requests, weekly and on demand. Main branch
pushes also run the checks, with Pages covering pane and site changes.
Drafting, artifact publication and Pages deployment require a passing scan.
On a manual rebuild, the workflow scans the requested tag with the policy
from the workflow revision.

## Reading results

- **BLOCK** means a new OSV match, a new high JavaScript advisory or any
  critical JavaScript advisory. Failed queries and incomplete inventories
  also fail the job. OSV's batch endpoint supplies IDs without severity,
  so even a new maintenance notice needs review.
- **notice** means low or moderate JavaScript severity.
- **reviewed** identifies an exception in `reviewed.json`. JavaScript
  exceptions match the workspace, package and advisory. Rust and Maven
  exceptions also match the resolved version. Check each exception on
  dependency changes and delete it once the corresponding finding is gone.

The initial Rust exceptions track unmaintained transitive crates `chrono`
and `paste`. The other exceptions concern the VitePress build, VS Code
packaging and JetBrains build dependencies. Keep the docs dev server on
loopback. Check whether any affected package starts shipping in an artifact
before carrying an exception forward. The scan excludes local Python eval
environments, downloaded models, IDE platform binaries and tools fetched
outside the lockfiles.

## GitHub setup

1. In repository **Settings → Advanced Security**, enable **Dependency graph**,
   **Dependabot alerts** and **Dependabot security updates**.
2. Merge `.github/dependabot.yml` to the default branch for weekly version
   updates. Review major upgrades individually. For an Actions update,
   compare the old and new commits in the upstream repository, check the
   release tag and review changes to permissions, entry points and downloads.
   Keep the full SHA and the release comment together.
3. Run **Actions → Dependency security → Run workflow** on main. To require
   the scan before merging, add the two successful jobs to required status
   checks in the main branch ruleset. Select the standalone workflow's
   `audit` and `jetbrains` jobs, since release jobs do not run on every PR.

See GitHub's [security update settings](https://docs.github.com/en/code-security/how-tos/secure-your-supply-chain/secure-your-dependencies/configure-security-updates)
and [action pinning guidance](https://docs.github.com/en/actions/reference/security/secure-use#pin-actions-to-a-full-length-commit-sha).
