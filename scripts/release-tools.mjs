export const CRATE_NAME = "vielpork";
export const RELEASE_REPO = "Islatri/vielpork";
export const RELEASE_WORKFLOW = "publish.yml";
export const RELEASE_BRANCH = "master";
export const CANONICAL_REPOSITORY_URL = "https://github.com/Islatri/vielpork";

const STABLE_VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const COMMIT_SHA = /^[0-9a-f]{40}$/;

export function assertStableVersion(value) {
  const version = String(value ?? "").trim();
  if (!STABLE_VERSION.test(version)) {
    throw new Error(
      `Invalid release version "${value}". Use a stable version such as 0.2.0.`,
    );
  }
  return version;
}

function versionParts(version) {
  return assertStableVersion(version).split(".").map(Number);
}

export function compareStableVersions(left, right) {
  const a = versionParts(left);
  const b = versionParts(right);
  for (let index = 0; index < a.length; index += 1) {
    if (a[index] !== b[index]) {
      return a[index] < b[index] ? -1 : 1;
    }
  }
  return 0;
}

export function assertCommitSha(value) {
  const commit = String(value ?? "").trim();
  if (!COMMIT_SHA.test(commit)) {
    throw new Error(
      `Invalid commit SHA "${value}". Use a full 40-character lowercase SHA.`,
    );
  }
  return commit;
}

export function extractReleaseNotes(changelog, version) {
  const expectedVersion = assertStableVersion(version);
  const lines = String(changelog).replace(/\r\n?/g, "\n").split("\n");
  const prefix = `## [${expectedVersion}] - `;
  const start = lines.findIndex(
    (line) =>
      line.startsWith(prefix) &&
      /^\d{4}-\d{2}-\d{2}$/.test(line.slice(prefix.length).trim()),
  );
  if (start === -1) {
    throw new Error(
      `CHANGELOG.md has no dated "## [${expectedVersion}] - YYYY-MM-DD" section.`,
    );
  }

  let end = start + 1;
  while (end < lines.length && !lines[end].startsWith("## ")) {
    end += 1;
  }
  const notes = lines.slice(start + 1, end).join("\n").trim();
  if (!notes) {
    throw new Error(`CHANGELOG.md section for ${expectedVersion} is empty.`);
  }
  return notes;
}

export function normalizeRepositoryUrl(url) {
  return String(url ?? "")
    .trim()
    .replace(/^git\+/, "")
    .replace(/\.git\/?$/, "")
    .replace(/\/$/, "");
}

export function assertCargoPackageMetadata(pkg, version) {
  const expectedVersion = assertStableVersion(version);
  if (!pkg || pkg.name !== CRATE_NAME) {
    throw new Error(
      `Cargo metadata does not contain package "${CRATE_NAME}".`,
    );
  }
  if (pkg.version !== expectedVersion) {
    throw new Error(
      `Cargo package "${CRATE_NAME}" is ${pkg.version}; requested release is ${expectedVersion}.`,
    );
  }
  if (pkg.license !== "MIT") {
    throw new Error(`Unexpected Cargo license "${pkg.license}".`);
  }
  if (Array.isArray(pkg.publish) && pkg.publish.length === 0) {
    throw new Error(`Cargo package "${CRATE_NAME}" is not publishable.`);
  }
  const repository = normalizeRepositoryUrl(pkg.repository);
  if (repository !== CANONICAL_REPOSITORY_URL) {
    throw new Error(
      `Unexpected Cargo repository URL "${pkg.repository}"; expected "${CANONICAL_REPOSITORY_URL}".`,
    );
  }
}

export function assertReadmeInstallVersion(readme, version, name = "README") {
  const expectedVersion = assertStableVersion(version);
  if (!String(readme).includes(`vielpork = "${expectedVersion}"`)) {
    throw new Error(
      `${name} does not show the requested install version "vielpork = \\"${expectedVersion}\\"" in its Cargo snippet.`,
    );
  }
}

export function assertReleaseState({
  version,
  crateExists,
  tagExists,
  recovery = false,
  preflight = false,
}) {
  const expectedVersion = assertStableVersion(version);
  if (tagExists && !crateExists) {
    throw new Error(
      `Tag refs/tags/v${expectedVersion} exists but this version is not on crates.io; refusing to continue.`,
    );
  }
  if (preflight && crateExists && !tagExists && !recovery) {
    throw new Error(
      `Version ${expectedVersion} already exists on crates.io but has no Git tag. Choose a new version, or pass release_commit to resume the original release commit (do not tag a later commit).`,
    );
  }
}

export function parseTriggerArgs(args) {
  let version;
  let mode = "dry-run";
  let modeWasExplicit = false;
  let watch = false;
  let help = false;
  let releaseCommit = "";

  for (let index = 0; index < args.length; index += 1) {
    const arg = args[index];
    if (arg === "--help" || arg === "-h") {
      help = true;
      continue;
    }
    if (arg === "--watch") {
      watch = true;
      continue;
    }
    if (arg === "--dry-run" || arg === "--live") {
      const requestedMode = arg === "--live" ? "live" : "dry-run";
      if (modeWasExplicit && mode !== requestedMode) {
        throw new Error("--dry-run and --live cannot be combined.");
      }
      mode = requestedMode;
      modeWasExplicit = true;
      continue;
    }
    if (arg === "--commit" || arg.startsWith("--commit=")) {
      const value = arg === "--commit" ? args[index + 1] : arg.slice("--commit=".length);
      if (value === undefined || value.startsWith("-")) {
        throw new Error("--commit requires a full 40-character lowercase commit SHA.");
      }
      releaseCommit = assertCommitSha(value);
      if (arg === "--commit") {
        index += 1;
      }
      continue;
    }
    if (arg.startsWith("-")) {
      throw new Error(`Unknown option "${arg}". Run with --help for usage.`);
    }
    if (version !== undefined) {
      throw new Error(`Unexpected extra argument "${arg}".`);
    }
    version = arg;
  }

  if (help) {
    return { help: true };
  }
  if (version === undefined) {
    throw new Error("Missing release version. Example: node scripts/trigger-release.mjs 0.2.0");
  }

  return {
    help: false,
    version: assertStableVersion(version),
    live: mode === "live",
    dryRun: mode !== "live",
    watch,
    releaseCommit,
  };
}

export function buildWorkflowRunArgs({ version, dryRun, releaseCommit = "" }) {
  const expectedVersion = assertStableVersion(version);
  const args = [
    "workflow",
    "run",
    RELEASE_WORKFLOW,
    "--repo",
    RELEASE_REPO,
    "--ref",
    RELEASE_BRANCH,
    "-f",
    `version=${expectedVersion}`,
    "-f",
    `dry_run=${dryRun ? "true" : "false"}`,
  ];
  if (releaseCommit) {
    args.push("-f", `release_commit=${assertCommitSha(releaseCommit)}`);
  }
  return args;
}
