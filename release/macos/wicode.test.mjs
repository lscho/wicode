import { execFileSync } from "node:child_process";
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdirSync, mkdtempSync, copyFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { releaseAssets } from "../common/collect-assets.mjs";
import { channelBase } from "../common/config.mjs";
import { signUpdates } from "../common/sign-updates.mjs";
import { publicKey, signingKey, verificationKey } from "../common/update-signing.mjs";
import { newer, notes, retrySource, verifyAssets, versionForTag } from "./wicode.mjs";

test("stable tag decides the software and asset versions", () => {
  assert.equal(versionForTag("v0.0.1"), "0.0.1");
  assert.equal(versionForTag("v10.20.330"), "10.20.330");
  for (const tag of ["v0.0.0", "0.0.1", "v1.01.0", "v1.0", "v0.0.1-rc.1", "v0.0.1+v", "v0.1.2\n", "v0.0.1/other"]) {
    assert.throws(() => versionForTag(tag));
  }
  assert.ok(newer("0.0.10", "0.0.9"));
  assert.ok(!newer("0.0.9", "0.0.10"));
  assert.ok(!newer("0.0.1", "0.0.1"));
  assert.equal(channelBase(), "https://github.com/lscho/wicode/releases/latest/download");
  for (const lang of ["en", "zh-cn"]) {
    assert.match(notes("9.8.7", lang, "2026-12-19"), /^## 9\.8\.7 · 2026-12-19\n/);
  }
});

test("each architecture needs its own signed feed and matching DMG", t => {
  const dir = mkdtempSync(join(tmpdir(), "wicode-release-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const assets = join(dir, "assets");
  for (const child of ["assets", "dmg"]) mkdirSync(join(dir, child));
  const version = "0.0.1";
  const key = signingKey({ WINC_UPDATE_PRIVATE_KEY: randomBytes(32).toString("base64") });
  const previous = process.env.WINC_UPDATE_PUBLIC_KEY;
  t.after(() => {
    if (previous === undefined) delete process.env.WINC_UPDATE_PUBLIC_KEY;
    else process.env.WINC_UPDATE_PUBLIC_KEY = previous;
  });
  process.env.WINC_UPDATE_PUBLIC_KEY = publicKey(key);
  const verifier = verificationKey(publicKey(key));
  for (const platform of ["macos-arm64", "macos-x64"]) {
    const [dmg, feed] = releaseAssets(platform, version);
    writeFileSync(join(dir, dmg.directory, dmg.name), platform);
    const xml = signUpdates({ platform, version, bundle: dir, key });
    assert.ok(xml.includes("https://github.com/lscho/wicode/releases/download/v0.0.1/WiCode-0.0.1-" + platform + ".dmg"));
    assert.ok(!xml.includes("winc.si"));
    for (const file of [dmg, feed]) copyFileSync(join(dir, file.directory, file.name), join(assets, file.name));
  }
  assert.equal(verifyAssets(assets, version, verifier).length, 4);
  const other = signingKey({ WINC_UPDATE_PRIVATE_KEY: randomBytes(32).toString("base64") });
  assert.throws(() => verifyAssets(assets, version, verificationKey(publicKey(other))));
  assert.throws(() => signUpdates({ platform: "macos-arm64", version, bundle: dir, key: other }));
  writeFileSync(join(assets, "WiCode-0.0.1-macos-arm64.dmg"), "changed");
  assert.throws(() => verifyAssets(assets, version, verifier));
});

test("a packaging retry preserves the tag and rejects changes to code and trust inputs", t => {
  const cwd = mkdtempSync(join(tmpdir(), "wicode-retry-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", args, { cwd, encoding: "utf8", stdio: "pipe" }).trim();
  git("init", "-q", "-b", "main");
  mkdirSync(join(cwd, "release/macos"), { recursive: true });
  const commit = (name, text) => {
    writeFileSync(join(cwd, name), text);
    git("add", name);
    git("-c", "user.name=Fixture", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "test");
  };
  commit("VERSION", "0.0.1");
  git("-c", "tag.gpgSign=false", "tag", "v0.0.1");
  const tagged = git("rev-parse", "HEAD");
  commit("release/macos/package.sh", "# signing fix");
  assert.equal(retrySource("v0.0.1", "HEAD", git), tagged);
  assert.throws(() => retrySource("v0.0.2", "HEAD", git));
  assert.throws(() => retrySource("v0.0.1^{}", "HEAD", git));
  commit("release/macos/updates.pub", "different");
  assert.throws(() => retrySource("v0.0.1", "HEAD", git));
  git("rm", "release/macos/updates.pub");
  commit("main.rs", "changed");
  assert.throws(() => retrySource("v0.0.1", "HEAD", git));
});
