/**
 * Plugin hook step definitions (web): install an Agent Plugin whose `hooks.json`
 * runs a handler on `SessionStart` and `UserPromptSubmit`. The plugin goes into the
 * runtime's plugins directory, which the catalog reads again when it changes, and
 * the After hook removes it, so the next scenario starts without it.
 */
import fs from 'node:fs';
import path from 'node:path';
import { createBdd } from 'playwright-bdd';
import { E2E_DATA_DIR } from '../fixtures/test-data';

const { Given, After } = createBdd();

const GUARD_DIR = path.join(E2E_DATA_DIR, 'plugins', 'guard');

After(async () => {
  fs.rmSync(GUARD_DIR, { recursive: true, force: true });
});

Given('the plugin "guard" with hooks is installed', async () => {
  fs.mkdirSync(GUARD_DIR, { recursive: true });
  fs.copyFileSync(path.join(__dirname, '..', 'fixtures', 'plugin-hook-guard.mjs'), path.join(GUARD_DIR, 'hook.mjs'));
  fs.writeFileSync(
    path.join(GUARD_DIR, 'plugin.json'),
    JSON.stringify({
      $schema: 'https://agent-plugins.org/schemas/1.1.0/plugin.schema.json',
      name: 'guard',
      displayName: 'Guard',
    }),
  );
  const handler = { command: 'node', args: ['${PLUGIN_ROOT}/hook.mjs'] };
  fs.writeFileSync(
    path.join(GUARD_DIR, 'hooks.json'),
    JSON.stringify({
      $schema: 'https://agent-plugins.org/schemas/1.1.0/hooks.schema.json',
      hooks: { SessionStart: [handler], UserPromptSubmit: [handler] },
    }),
  );
});
