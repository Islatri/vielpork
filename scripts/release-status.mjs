import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";

import {
  CRATE_NAME,
  assertReleaseState,
  assertStableVersion,
} from "./release-tools.mjs";

const args = process.argv.slice(2);
const version = assertStableVersion(args[0]);
const preflight = args.includes("--preflight");
const requirePublished = args.includes("--require-published");
const recovery = process.env.RELEASE_RECOVERY === "true";
const headers = {
  Accept: "application/json",
  "User-Agent": "vielpork-release-check",
};

async function crateVersionExists(url) {
  const response = await fetch(url, { headers });
  if (response.status === 404) {
    return false;
  }
  if (!response.ok) {
    throw new Error(`GET ${url} failed with HTTP ${response.status}.`);
  }
  return true;
}

const crateUrl = `https://crates.io/api/v1/crates/${CRATE_NAME}/${version}`;
const crateExists = await crateVersionExists(crateUrl);

const tagRef = `refs/tags/v${version}`;
const remoteTag = execFileSync("git", ["ls-remote", "--tags", "origin", tagRef], {
  encoding: "utf8",
}).trim();
const tagExists = remoteTag.length > 0;

assertReleaseState({
  version,
  crateExists,
  tagExists,
  recovery,
  preflight,
});

if (requirePublished && !crateExists) {
  throw new Error(`Release ${version} is not present on crates.io yet.`);
}

const result = {
  crate_exists: crateExists,
  tag_exists: tagExists,
};
console.log(JSON.stringify({ version, ...result }));

if (process.env.GITHUB_OUTPUT) {
  const lines = Object.entries(result)
    .map(([key, value]) => `${key}=${value}`)
    .join("\n");
  appendFileSync(process.env.GITHUB_OUTPUT, `${lines}\n`);
}
