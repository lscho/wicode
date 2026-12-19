// Tag preparation and final release checks. Only publishing needs write access.
import { execFileSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { channelBase, msiVersion, releases } from "./config.mjs";
import { collectReleaseAssets, releaseAssets } from "./collect-assets.mjs";
import { currentReleaseSource } from "./source.mjs";
import { publicKey, signingKey, verificationKey } from "./update-signing.mjs";
import { nativePlatforms, signNative, verifyAssets } from "./verify-assets.mjs";
import { root, workspaceVersion } from "./version.mjs";

const repository = "lscho/wicode";
const keyFile = join(root, "release/common/updates.pub");
const read = file => readFileSync(file, "utf8").trim();
const run = (cmd, ...args) => execFileSync(cmd, args, { encoding: "utf8" }).trim();

export function versionForTag(tag) {
  if (!/^v(0|[1-9]\d{0,2})\.(0|[1-9]\d{0,2})\.(0|[1-9]\d{0,4})$/.test(tag) || tag === "v0.0.0") {
    throw new Error("Expected a stable version tag such as v0.0.1");
  }
  const version = tag.slice(1);
  releaseAssets("macos-arm64", version); // Same numeric bounds at packaging and collection.
  return version;
}

export function newer(version, previous) {
  const parts = previous.split(".").map(Number);
  for (const [i, n] of version.split(".").map(Number).entries()) {
    if (n !== parts[i]) return n > parts[i];
  }
  return false;
}

// A retry can change the release workflow and scripts, while the product,
// version, dependency lockfile, release notes and pinned update key must match.
export function retrySource(tag, head, git = (...args) => run("git", ...args)) {
  versionForTag(tag);
  const commit = git("rev-parse", "--verify", "refs/tags/" + tag + "^{commit}");
  git("merge-base", "--is-ancestor", commit, head);
  git("diff", "--quiet", commit, head, "--", ".",
    ":(exclude).github/workflows/wicode-macos.yml",
    ":(exclude).github/workflows/wicode-native.yml",
    ":(exclude)release/common/verify-assets.mjs",
    ":(exclude)release/common/collect-assets.mjs",
    ":(exclude)release/common/sign-updates.mjs",
    ":(exclude)release/linux",
    ":(exclude)release/windows",
    ":(exclude)docs/macos-release.zh-CN.md",
    ":(exclude)release/macos/package.sh",
    ":(exclude)release/macos/check-apple.sh",
    ":(exclude)release/common/wicode.mjs",
    ":(exclude)release/common/wicode.test.mjs");
  return commit;
}

function source() {
  const { sha, releaseTag } = currentReleaseSource();
  if (process.env.GITHUB_REPOSITORY !== repository) throw new Error("Unexpected release repository");
  run("git", "merge-base", "--is-ancestor", sha, "refs/remotes/origin/main");
  if (!releaseTag && process.env.GITHUB_REF !== "refs/heads/main") throw new Error("Rehearsals require main");
  const retry = process.env.WICODE_RETRY_TAG;
  if (retry) {
    if (releaseTag || process.env.GITHUB_EVENT_NAME !== "workflow_dispatch") throw new Error("Retry requires a manual run on main");
    return { version: versionForTag(retry), releaseTag: retry, sha: retrySource(retry, sha) };
  }
  const version = versionForTag(releaseTag || "v" + workspaceVersion());
  if (releaseTag && run("git", "rev-parse", "refs/tags/" + releaseTag + "^{commit}") !== sha) {
    throw new Error("The tag no longer points to this commit");
  }
  return { version, releaseTag, sha };
}

function prepare() {
  const { version, releaseTag } = source();
  // Only the build checkout changes. Both Rust and xtask include this file at compile time.
  writeFileSync(join(root, "VERSION"), version + "\n");
  let key = read(keyFile);
  if (!releaseTag) {
    // Manual rehearsals have neither Apple credentials nor the real update private key.
    const seed = randomBytes(32).toString("base64");
    writeFileSync(join(process.env.RUNNER_TEMP, "test-update-key"), seed, { mode: 0o600, flag: "wx" });
    key = publicKey(signingKey({ WINC_UPDATE_PRIVATE_KEY: seed }));
  }
  verificationKey(key);
  if (process.platform === "win32") {
    writeFileSync(join(process.env.RUNNER_TEMP, "build-config.json"),
      JSON.stringify({ version, msiVersion: msiVersion(version) }));
  }
  appendFileSync(process.env.GITHUB_ENV, [
    "VERSION=" + version, "WINC_UPDATE_CHANNELS=stable=" + channelBase(),
    "WINC_UPDATE_PUBLIC_KEY=" + key, "",
  ].join("\n"));
  console.log("WiCode " + version + (releaseTag ? " release" : " rehearsal"));
}

// Native builders never receive the production Ed25519 private key. Rehearsals
// exercise the same feed generator and verifier with a per-runner temporary key.
function stageNative(platform, bundle, out) {
  if (!nativePlatforms.includes(platform)) throw new Error("Unexpected build target");
  const { version, releaseTag } = source();
  collectReleaseAssets({ platform, version, bundle, out, packagesOnly: true });
  if (!releaseTag) {
    const key = signingKey({ WINC_UPDATE_PRIVATE_KEY: read(join(process.env.RUNNER_TEMP, "test-update-key")) });
    signNative(out, version, key, [platform]);
    const names = verifyAssets(out, version, verificationKey(publicKey(key)), [platform]);
    console.log("Verified " + names.join(", "));
  }
}

function signNativeRelease(directory) {
  const { version, releaseTag } = source();
  if (!releaseTag) throw new Error("Signing requires a release tag");
  const key = signingKey();
  if (publicKey(key) !== read(keyFile)) throw new Error("Incorrect WiCode signing key");
  signNative(directory, version, key);
}

export function notes(version, locale, date) {
  const history = read(join(root, "release/common/notes-" + locale + ".md"));
  if (history.startsWith("## " + version + " ")) return history + "\n";
  return "## " + version + " · " + date + "\n\n[WiCode " + version + "](" +
    releases + "/tag/v" + version + ")\n\n" + history + "\n";
}

function publish(directory) {
  const { version, releaseTag, sha } = source();
  if (!releaseTag) throw new Error("Cannot publish without a tag");
  const gh = (...args) => run("gh", ...args);
  const files = verifyAssets(directory, version, verificationKey(read(keyFile)));
  const date = run("git", "show", "-s", "--format=%cs", sha);
  for (const locale of ["en", "zh-cn"]) {
    const file = "notes-" + locale + ".md";
    writeFileSync(join(directory, file), notes(version, locale, date));
    files.push(file);
  }
  const sums = files.map(name => createHash("sha256").update(readFileSync(join(directory, name))).digest("hex") + "  " + name);
  writeFileSync(join(directory, "SHA256SUMS"), sums.join("\n") + "\n");
  files.push("SHA256SUMS");
  if (gh("api", "repos/" + repository + "/commits/" + releaseTag, "--jq", ".sha") !== sha) {
    throw new Error("Remote tag moved during the build");
  }
  const list = JSON.parse(gh("release", "list", "-R", repository, "--limit", "100",
    "--json", "tagName,isDraft,isPrerelease"));
  const existing = list.find(r => r.tagName === releaseTag);
  if (list.some(r => !r.isDraft && !r.isPrerelease && !newer(version, versionForTag(r.tagName)))) {
    throw new Error("Refusing to overwrite a published release or downgrade the update channel");
  }
  const title = "WiCode " + releaseTag;
  const body = "macOS · Windows · Linux | ARM64 / x64\n\n" +
    notes(version, "zh-cn", date).split("\n## ")[0] + "\n\n" + notes(version, "en", date).split("\n## ")[0];
  if (!existing) {
    gh("release", "create", releaseTag, "-R", repository, "--verify-tag", "--draft", "--title", title, "--notes", body);
  } else if (!existing.isDraft) {
    throw new Error("Release already exists");
  }
  gh("release", "upload", releaseTag, "-R", repository, "--clobber", ...files.map(name => join(directory, name)));
  const uploaded = JSON.parse(gh("api", "repos/" + repository + "/releases", "--paginate", "--slurp")).flat()
    .find(r => r.tag_name === releaseTag && r.draft);
  if (uploaded?.assets.length !== files.length || uploaded.assets.some(file =>
    !files.includes(file.name) || file.digest !== "sha256:" +
      createHash("sha256").update(readFileSync(join(directory, file.name))).digest("hex")
  )) throw new Error("Release asset verification failed; leaving the release in draft");
  gh("release", "edit", releaseTag, "-R", repository, "--draft=false", "--latest", "--title", title, "--notes", body);
  console.log(releases + "/tag/" + releaseTag);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv[2] === "prepare") prepare();
  else if (process.argv[2] === "stage-native") stageNative(...process.argv.slice(3));
  else if (process.argv[2] === "sign-native") signNativeRelease(process.argv[3]);
  else if (process.argv[2] === "publish") publish(process.argv[3]);
  else throw new Error("Unknown release action");
}
