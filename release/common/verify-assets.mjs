// Only the publisher has the production update key for the Windows and Linux feeds.
import { verify } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { releaseAssets, releasePlatforms, requireFile } from "./collect-assets.mjs";
import { downloadBase } from "./config.mjs";
import { signUpdates } from "./sign-updates.mjs";
import { verifyFeed } from "./update-signing.mjs";

export const nativePlatforms = releasePlatforms.filter(platform => !platform.startsWith("macos-"));

function checkFeed(directory, platform, version, specs, key) {
  const xml = readFileSync(join(directory, specs.find(s => s.feed).name), "utf8");
  const payloads = specs.filter(s => s.update);
  const [os, cpu] = platform.split("-");
  const arch = cpu === "x64" ? "x86_64" : os === "macos" ? "arm64" : "aarch64";
  if (!verifyFeed(xml, key)) throw new Error("Invalid update feed signature for " + platform);
  const items = [...xml.matchAll(/<item>([\s\S]*?)<\/item>/g)];
  if (items.length !== payloads.length) throw new Error("Unexpected update count for " + platform);
  for (const [index, spec] of payloads.entries()) {
    const item = items[index][1];
    const bytes = readFileSync(join(directory, spec.name));
    const signature = item.match(/sparkle:edSignature="([^"]+)"/)?.[1];
    if (!signature || !verify(null, bytes, key, Buffer.from(signature, "base64")) ||
        !item.includes('url="' + downloadBase(version) + "/" + spec.name + '"') ||
        !item.includes('sparkle:os="' + os + '"') || !item.includes('arch="' + arch + '"') ||
        !item.includes('length="' + bytes.length + '"') ||
        (os === "windows" && !item.includes('installer="' + spec.directory + '"')) ||
        !item.includes("<sparkle:version>" + version + "</sparkle:version>")) {
      throw new Error("Invalid update for " + spec.name);
    }
  }
}

export function verifyAssets(directory, version, key, platforms = releasePlatforms) {
  const files = [];
  for (const platform of platforms) {
    const specs = releaseAssets(platform, version);
    for (const { name } of specs) {
      requireFile(join(directory, name));
      files.push(name);
    }
    checkFeed(directory, platform, version, specs, key);
  }
  if (readdirSync(directory).some(name => !files.includes(name))) throw new Error("Unexpected release files");
  return files;
}

export function signNative(directory, version, key, platforms = nativePlatforms) {
  for (const platform of platforms) {
    if (!nativePlatforms.includes(platform)) throw new Error("Unexpected platform");
    signUpdates({ platform, version, bundle: directory, key, flat: true });
  }
}
