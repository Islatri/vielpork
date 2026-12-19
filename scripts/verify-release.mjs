import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import {
  CRATE_NAME,
  assertCargoPackageMetadata,
  assertReadmeInstallVersion,
  assertStableVersion,
  extractReleaseNotes,
} from "./release-tools.mjs";

const version = assertStableVersion(process.argv[2]);
const root = process.cwd();

const metadata = JSON.parse(
  execFileSync(
    "cargo",
    ["metadata", "--format-version", "1", "--no-deps", "--locked"],
    { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
  ),
);
const pkg = metadata.packages.find((candidate) => candidate.name === CRATE_NAME);
assertCargoPackageMetadata(pkg, version);

const changelog = readFileSync(join(root, "CHANGELOG.md"), "utf8");
const notes = extractReleaseNotes(changelog, version);
for (const name of ["README.md", "README_EN.md"]) {
  assertReadmeInstallVersion(readFileSync(join(root, name), "utf8"), version, name);
}

console.log(
  `Cargo package ${CRATE_NAME}, README install snippets and CHANGELOG.md match ${version} (${notes.split("\n").length} changelog lines).`,
);
