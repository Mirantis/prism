// The hero's backdrop: a still of the client the hero shows, the web UI or the terminal replica,
// on a tilted plane, sharp in a band across the middle and blurred before and behind it, like a
// close photograph of a screen.
import { WebUI, toolsHtml } from './webui.js';
import { Player } from './player.js';
import { heroTuiStill } from './scenes.js';

const RECENTS = ['EU rollout', 'Kubernetes cost review', 'Set up nightly backups', 'Weekly on-call summary'];

function still(host) {
  const ui = new WebUI(host, new Player({ instant: true }));
  ui.chat({ crumbs: ['EU rollout'], recents: RECENTS, active: 'EU rollout' });
  ui.userMessage('Roll out the retry fix to the EU region and tell me when it is done.', '09:12 AM');
  ui.agentMessage(`<p>The retry fix runs in <strong>eu-west-1</strong>. All six pods are ready, and the checkout error rate is 0.3%, down from 2.1%.</p>`, '09:19 AM')
    .querySelector('.pw-ab').insertAdjacentHTML('beforeend', toolsHtml([
      ['shell_exec', 'kubectl rollout status deploy/payments -n eu-west-1'],
      ['shell_exec', 'curl -s https://eu.example.com/health'],
      ['send_message', '#deploys'],
    ], true));
  ui.userMessage('Great. Check it again every weekday at 9:00.', '09:20 AM');
  ui.agentMessage('', '09:20 AM', [['schedule_task', 'Weekday EU health check', 'run']]);
  ui.status = 'working';
}

export function heroBackdrop(root) {
  root.querySelectorAll('[data-bg="web"] .hero-ui').forEach(still);
  root.querySelectorAll('[data-bg="tui"] .hero-ui').forEach((host) => heroTuiStill(host));
}
