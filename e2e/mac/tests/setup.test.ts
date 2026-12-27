import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { findFreePort } from '../../tui/setup';
import { runFeature } from '../run-feature';

let port = 0;
let door: net.Server | undefined;

/** The agent's address, which answers once the installer has run. */
const openDoor = (target: number) =>
  new Promise<void>((resolve) => {
    door = net.createServer((client) => {
      const agent = net.connect(target, '127.0.0.1');
      client.pipe(agent).pipe(client);
      for (const side of [client, agent]) side.on('error', () => side.destroy());
    });
    door.listen(port, '127.0.0.1', resolve);
  });

runFeature('setup', {
  opensApp: false,
  async before(world) {
    port = await findFreePort();
    world.folder = fs.mkdtempSync('/tmp/mac-e2e-setup-');
    // Stands in for install.sh, which registers a service on this Mac.
    fs.writeFileSync(
      path.join(world.folder, 'install.sh'),
      `echo "Downloading"\nif [ ! -f "${world.folder}/online" ]; then echo "Download failed" >&2; exit 1; fi\nmkdir -p "$PRISM_HOME"; touch "$PRISM_HOME/prism-server"; echo "Done"\n`,
    );
  },
  after() {
    door?.close();
    door = undefined;
  },
  steps(step, world) {
    step('there is no agent on this Mac and no network', () => {});
    step('the agent runs on this Mac', () => openDoor(world.runtime.port));
    step('I open the app', () =>
      world.openAgain({
        address: undefined,
        env: { PRISM_INSTALLED_ADDRESS: `http://127.0.0.1:${port}`, PRISM_HOME: path.join(world.folder, 'home'), PRISM_INSTALLER: path.join(world.folder, 'install.sh') },
      }),
    );
    step('the network is back', async () => {
      fs.writeFileSync(path.join(world.folder, 'online'), '');
      await openDoor(world.runtime.port);
    });
    step('the app is connected', () => world.app.wait({ id: 'connection', value: '' }, 30));
  },
});
