// Sign native payloads and Sparkle feeds before a platform's artifact is uploaded.
import { mkdirSync, readFileSync, writeFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { releaseAssets, requireFile } from "./collect-assets.mjs";
import { downloadBase, version as currentVersion } from "./config.mjs";
import { signingKey, signBytes, signFeed, verifyFeed, verificationKey, publicKey } from "./update-signing.mjs";

const escape = (value) => String(value).replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");

// Pin the payload to the release that was signed.
export function signUpdates({ platform, version, bundle, key, flat = false }) {
  if (process.env.WINC_UPDATE_PUBLIC_KEY && publicKey(key) !== process.env.WINC_UPDATE_PUBLIC_KEY) {
    throw new Error("The update signing key does not match the public key embedded in WiCode");
  }
  const specs = releaseAssets(platform, version);
  const fileFor = spec => join(bundle, flat ? "" : spec.directory, spec.name);
  const packages = specs.filter((spec) => spec.update);
  for (const spec of packages) requireFile(fileFor(spec));
  const items = [];
  for (const spec of packages) {
    const file = fileFor(spec);
    const signature = signBytes(readFileSync(file), key);
    const os = platform.startsWith("macos") ? "macos" : platform.split("-")[0];
    // The value the application compares with its own architecture: Sparkle's name on macOS,
    // Rust's (`std::env::consts::ARCH`) elsewhere.
    const arch = { "macos-arm64": "arm64", "linux-arm64": "aarch64", "windows-arm64": "aarch64" }[platform] ?? "x86_64";
    const installer = os === "windows" ? ` installer="${spec.directory}"` : "";
    const url = `${downloadBase(version)}/${encodeURIComponent(spec.name)}`;
    items.push(`    <item>\n      <title>${escape(version)}</title>\n      <sparkle:version>${escape(version)}</sparkle:version>\n      <sparkle:shortVersionString>${escape(version)}</sparkle:shortVersionString>\n${os === "macos" ? "      <sparkle:minimumSystemVersion>11.0</sparkle:minimumSystemVersion>\n" : ""}      <enclosure url="${escape(url)}" length="${statSync(file).size}" type="application/octet-stream" sparkle:os="${os}" arch="${arch}"${installer} sparkle:edSignature="${signature}"/>\n    </item>\n`);
  }
  const xml = `<?xml version="1.0" encoding="utf-8"?>\n<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">\n  <channel>\n    <title>WiCode</title>\n${items.join("")}  </channel>\n</rss>\n`;
  const feed = signFeed(xml, key);
  if (!verifyFeed(feed, verificationKey(publicKey(key)))) throw new Error("Invalid appcast signature");
  const spec = specs.find((spec) => spec.feed);
  if (!flat) mkdirSync(join(bundle, spec.directory), { recursive: true });
  writeFileSync(fileFor(spec), feed);
  return feed;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const args = process.argv.slice(2);
    const value = (flag) => args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined;
    if (!value("--platform") || !value("--bundle")) throw new Error("--platform and --bundle are required");
    signUpdates({ platform: value("--platform"), version: currentVersion(), bundle: value("--bundle"), key: signingKey() });
  } catch (error) { console.error(error.message); process.exitCode = 1; }
}
