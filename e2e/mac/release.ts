/** A release of the Mac app on a local server: the archive, its checksum and the signed update feed. */

import { execFileSync } from 'node:child_process';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import type { AddressInfo } from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { MAC_APP } from './app';

/** The identity of a test copy, so that a test leaves the settings and caches of an installed Prism alone. */
const BUNDLE_ID = 'com.mirantis.prism.e2e';
const keys = generateKeyPairSync('ed25519');
const publicKey = keys.publicKey.export({ format: 'der', type: 'spki' }).subarray(-32).toString('base64');

export class ReleaseServer {
  readonly files = new Map<string, Buffer>();
  private constructor(private readonly server: http.Server) {}

  static async start(): Promise<ReleaseServer> {
    const server = http.createServer((req, res) => {
      const file = release.files.get(req.url ?? '');
      res.writeHead(file ? 200 : 404, { 'content-length': file?.length ?? 0 });
      res.end(file);
    });
    const release = new ReleaseServer(server);
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    return release;
  }

  get url(): string {
    return `http://127.0.0.1:${(this.server.address() as AddressInfo).port}`;
  }

  /** Puts a copy of the app in a folder, with a version and with this server as the source of its updates. */
  copyApp(folder: string, version: string): string {
    const app = path.join(folder, 'Prism.app');
    execFileSync('/usr/bin/ditto', [MAC_APP, app]);
    const values = { CFBundleIdentifier: BUNDLE_ID, CFBundleVersion: version, CFBundleShortVersionString: version, SUFeedURL: `${this.url}/appcast.xml`, SUPublicEDKey: publicKey };
    for (const [key, value] of Object.entries(values)) {
      execFileSync('/usr/bin/plutil', ['-replace', key, '-string', value, path.join(app, 'Contents/Info.plist')]);
    }
    execFileSync('/usr/bin/codesign', ['--force', '--preserve-metadata=entitlements', '--sign', '-', app], { stdio: 'ignore' });
    return app;
  }

  /** The archive of a version, as the release has it. */
  archive(version: string): Buffer {
    const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'mac-e2e-release-'));
    try {
      const zip = path.join(folder, 'app.zip');
      execFileSync('/usr/bin/ditto', ['-c', '-k', '--keepParent', '--norsrc', this.copyApp(folder, version), zip]);
      return fs.readFileSync(zip);
    } finally {
      fs.rmSync(folder, { recursive: true, force: true });
    }
  }

  /** Writes the feed for a version. The signature is of `archive`, whatever the server sends for it. */
  publish(version: string, archive: Buffer): void {
    this.files.set(`/${version}.zip`, archive);
    const signature = sign(null, archive, keys.privateKey).toString('base64');
    this.files.set(
      '/appcast.xml',
      Buffer.from(`<?xml version="1.0"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><title>Prism</title><item>
<title>${version}</title><sparkle:version>${version}</sparkle:version><sparkle:shortVersionString>${version}</sparkle:shortVersionString>
<enclosure url="${this.url}/${version}.zip" length="${archive.length}" type="application/octet-stream" sparkle:edSignature="${signature}"/>
</item></channel></rss>`),
    );
  }

  /** Puts an archive and its checksum where install-mac.sh downloads them. */
  publishForInstaller(version: string, archive: Buffer): void {
    const name = `prism-${version}-mac-app.zip`;
    this.files.set(`/${name}`, archive);
    this.files.set(`/${name}.sha256`, Buffer.from(`${createHash('sha256').update(archive).digest('hex')}  ${name}\n`));
  }

  stop(): void {
    this.server.closeAllConnections();
    this.server.close();
    forgetCopies();
  }
}

/** Removes what the test copies left in this account, such as the time of the last check for updates. */
export function forgetCopies(): void {
  try {
    execFileSync('/usr/bin/defaults', ['delete', BUNDLE_ID], { stdio: 'ignore' });
  } catch {
    // No copy wrote a value.
  }
  for (const folder of ['Caches', 'HTTPStorages']) fs.rmSync(path.join(os.homedir(), 'Library', folder, BUNDLE_ID), { recursive: true, force: true, maxRetries: 10 });
}

export function versionOf(app: string): string {
  return execFileSync('/usr/bin/plutil', ['-extract', 'CFBundleVersion', 'raw', path.join(app, 'Contents/Info.plist')], { encoding: 'utf8' }).trim();
}
