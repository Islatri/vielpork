import assert from "node:assert/strict";
import test from "node:test";

import {
  CANONICAL_REPOSITORY_URL,
  CRATE_NAME,
  RELEASE_BRANCH,
  RELEASE_REPO,
  RELEASE_WORKFLOW,
  assertCargoPackageMetadata,
  assertCommitSha,
  assertReadmeInstallVersion,
  assertReleaseState,
  assertStableVersion,
  buildWorkflowRunArgs,
  compareStableVersions,
  extractReleaseNotes,
  normalizeRepositoryUrl,
  parseTriggerArgs,
} from "./release-tools.mjs";

test("accepts stable SemVer release versions only", () => {
  assert.equal(assertStableVersion("0.2.0"), "0.2.0");
  assert.equal(assertStableVersion("1.0.0"), "1.0.0");
  for (const invalid of ["", "v0.1.6", "0.1", "0.1.6-rc.1", "01.2.3"]) {
    assert.throws(() => assertStableVersion(invalid), /Invalid release version/);
  }
});

test("orders stable versions numerically", () => {
  assert.equal(compareStableVersions("0.1.6", "0.1.5"), 1);
  assert.equal(compareStableVersions("0.2.0", "0.10.0"), -1);
  assert.equal(compareStableVersions("1.2.3", "1.2.3"), 0);
});

test("extracts the dated changelog section for the requested version", () => {
  const changelog = [
    "# Change Log",
    "",
    "## [Unreleased]",
    "",
    "- not released yet",
    "",
    "## [0.2.0] - 2026-12-19",
    "",
    "### Fixed",
    "- a bug",
    "",
    "## [0.1.3] - 2026-04-08",
    "",
    "- previous release",
  ].join("\n");

  const notes = extractReleaseNotes(changelog, "0.2.0");
  assert.match(notes, /### Fixed/);
  assert.match(notes, /- a bug/);
  assert.doesNotMatch(notes, /previous release/);
  assert.throws(() => extractReleaseNotes(changelog, "0.2.1"), /no dated/);
  assert.throws(() => extractReleaseNotes("## [0.2.0] - 2026-12-19\n", "0.2.0"), /empty/);
});

test("validates the Cargo package metadata used for a crates.io release", () => {
  const pkg = {
    name: CRATE_NAME,
    version: "0.2.0",
    license: "MIT",
    repository: CANONICAL_REPOSITORY_URL,
    publish: null,
  };
  assert.doesNotThrow(() => assertCargoPackageMetadata(pkg, "0.2.0"));
  assert.throws(
    () => assertCargoPackageMetadata({ ...pkg, version: "0.1.3" }, "0.2.0"),
    /requested release is 0.2.0/,
  );
  assert.throws(
    () =>
      assertCargoPackageMetadata(
        { ...pkg, repository: "https://github.com/islatri/vielpork" },
        "0.2.0",
      ),
    /Unexpected Cargo repository URL/,
  );
  assert.throws(
    () => assertCargoPackageMetadata({ ...pkg, license: "Apache-2.0" }, "0.2.0"),
    /Unexpected Cargo license/,
  );
  assert.throws(
    () => assertCargoPackageMetadata({ ...pkg, publish: [] }, "0.2.0"),
    /not publishable/,
  );
  assert.throws(() => assertCargoPackageMetadata({ ...pkg, name: "other" }, "0.2.0"), /does not contain/);
});

test("repository URL normalization tolerates git+ and .git suffixes only", () => {
  assert.equal(
    normalizeRepositoryUrl("git+https://github.com/Islatri/vielpork.git"),
    CANONICAL_REPOSITORY_URL,
  );
  assert.equal(
    normalizeRepositoryUrl("https://github.com/Islatri/vielpork/"),
    CANONICAL_REPOSITORY_URL,
  );
  assert.equal(
    normalizeRepositoryUrl("https://github.com/Islatri/vielpork"),
    CANONICAL_REPOSITORY_URL,
  );
});

test("README install snippets must show the requested version", () => {
  assert.doesNotThrow(() =>
    assertReadmeInstallVersion('vielpork = "0.2.0"\n', "0.2.0", "README.md"),
  );
  assert.throws(
    () => assertReadmeInstallVersion('vielpork = "0.1.3"\n', "0.2.0", "README.md"),
    /README\.md does not show/,
  );
});

test("release state invariants guard tags, existing versions and recovery", () => {
  assert.doesNotThrow(() =>
    assertReleaseState({ version: "0.2.0", crateExists: false, tagExists: false, preflight: true }),
  );
  assert.doesNotThrow(() =>
    assertReleaseState({ version: "0.2.0", crateExists: true, tagExists: true, preflight: true }),
  );
  assert.doesNotThrow(() =>
    assertReleaseState({
      version: "0.2.0",
      crateExists: true,
      tagExists: false,
      recovery: true,
      preflight: true,
    }),
  );
  assert.throws(
    () => assertReleaseState({ version: "0.2.0", crateExists: false, tagExists: true }),
    /not on crates\.io/,
  );
  assert.throws(
    () =>
      assertReleaseState({
        version: "0.2.0",
        crateExists: true,
        tagExists: false,
        preflight: true,
      }),
    /already exists on crates\.io but has no Git tag/,
  );
});

test("manual trigger defaults to dry-run and requires --live to publish", () => {
  assert.deepEqual(parseTriggerArgs(["0.2.0"]), {
    help: false,
    version: "0.2.0",
    live: false,
    dryRun: true,
    watch: false,
    releaseCommit: "",
  });
  assert.deepEqual(parseTriggerArgs(["0.2.0", "--live", "--watch"]), {
    help: false,
    version: "0.2.0",
    live: true,
    dryRun: false,
    watch: true,
    releaseCommit: "",
  });
  assert.deepEqual(parseTriggerArgs(["--help"]), { help: true });
  assert.throws(() => parseTriggerArgs([]), /Missing release version/);
  assert.throws(() => parseTriggerArgs(["0.2.0", "--dry-run", "--live"]), /cannot be combined/);
  assert.throws(() => parseTriggerArgs(["0.2.0", "--unknown"]), /Unknown option/);
  assert.throws(() => parseTriggerArgs(["0.2.0", "0.2.1"]), /Unexpected extra argument/);
  assert.throws(() => parseTriggerArgs(["v0.2.0"]), /Invalid release version/);
});

test("builds the gh workflow dispatch arguments from validated options", () => {
  const resumeCommit = "ba756665ca5ffe4279e370586ab3dd141700d0c5";
  assert.deepEqual(buildWorkflowRunArgs({ version: "0.2.0", dryRun: true }), [
    "workflow",
    "run",
    RELEASE_WORKFLOW,
    "--repo",
    RELEASE_REPO,
    "--ref",
    RELEASE_BRANCH,
    "-f",
    "version=0.2.0",
    "-f",
    "dry_run=true",
  ]);
  assert.equal(
    buildWorkflowRunArgs({ version: "0.2.0", dryRun: false }).at(-1),
    "dry_run=false",
  );
  assert.deepEqual(parseTriggerArgs(["0.2.0", "--commit", resumeCommit]), {
    help: false,
    version: "0.2.0",
    live: false,
    dryRun: true,
    watch: false,
    releaseCommit: resumeCommit,
  });
  assert.deepEqual(
    buildWorkflowRunArgs({ version: "0.2.0", dryRun: false, releaseCommit: resumeCommit }).slice(-2),
    ["-f", `release_commit=${resumeCommit}`],
  );
  assert.equal(assertCommitSha(resumeCommit), resumeCommit);
  assert.throws(() => parseTriggerArgs(["0.2.0", "--commit", "not-a-sha"]), /Invalid commit SHA/);
  assert.throws(() => parseTriggerArgs(["0.2.0", "--commit"]), /requires a full/);
});
