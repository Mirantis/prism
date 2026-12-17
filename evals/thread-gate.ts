/**
 * Hand-labelled threads for the thread reply gate: a reply in a Slack or Teams
 * thread that does not mention the agent, and whether the agent answers it. Each
 * case applies the adapters' participation rule, restated in `gateInput`, and
 * then runs the classifier on the thread. All names are invented.
 */

import { threadGateAction } from './harness';
import type { Scenario } from './scenarios';
import type { ChatPlatform, GateAgent, ThreadLine } from './types';

interface Member {
  kind: 'person' | 'bot';
  name: string;
}

const MEMBERS = {
  ana: { kind: 'person', name: 'Ana Example' },
  ben: { kind: 'person', name: 'Ben Example' },
  triage: { kind: 'bot', name: 'Triage Bot' },
  billing: { kind: 'bot', name: 'Billing Bot' },
} satisfies Record<string, Member>;

type Author = 'agent' | keyof typeof MEMBERS;

/** One message of a thread, oldest first. The last one is judged. */
type Line = [Author, string];

interface GateCase {
  id: string;
  expect: string;
  platform: ChatPlatform;
  label: 'respond' | 'ignore';
  thread: Line[];
  /** The agent the case decides for; `ATLAS` when absent. */
  agent?: GateAgent;
}

/** The agent a case decides for when it names none, with a role written the way an onboarded Soul opens. */
const ATLAS: GateAgent = {
  name: 'Atlas',
  role: "## Role\nYou deploy the platform team's services and watch CI on main.",
};

/** An agent whose role describes code development, cut at 600 characters as the adapters cut the Soul. */
const ATLAS_DEVELOPER: GateAgent = {
  name: 'Atlas',
  role:
    "# Atlas\n\n> You wrote this file about yourself, and you may edit it.\n> The Agent Guide has the rules of the work and wins over this file. Keep here only what is\n> yours: who you are, how you write, and what you found out in this sandbox. Do not copy the\n> Guide. Write rules here, not stories; the event behind a rule goes into memory.\n\n## 1. Purpose\n\nYou build Orbit for Example Corp in the repository `github.com/example-org/orbit-app` (renamed from `example-org/orbit-legacy`; use only the new name). The Orbit server lives in `example-org/orbit-server` (split out of `example-org/orbit-app` in 202",
};

/**
 * What the adapter hands the classifier, or null when its participation rule
 * leaves the message without a classification. Slack classifies a thread the
 * agent posted in; Teams classifies every reply in a reply chain it has a thread
 * for, which every case here has.
 */
function gateInput(gateCase: GateCase, agent: GateAgent): ThreadLine[] | null {
  const before = gateCase.thread.slice(0, -1);
  if (gateCase.platform === 'slack' && !before.some(([author]) => author === 'agent')) return null;
  return gateCase.thread.map(([author, text]) => ({
    author: author === 'agent' ? { kind: 'agent', name: agent.name } : { kind: MEMBERS[author].kind, name: MEMBERS[author].name },
    text,
  }));
}

function scenario(gateCase: GateCase): Scenario {
  const agent = gateCase.agent ?? ATLAS;
  return {
    id: `gate.${gateCase.id}`,
    expect: gateCase.expect,
    grader: 'gate verdict',
    run: async () => {
      const lines = gateInput(gateCase, agent);
      const action = lines ? await threadGateAction(gateCase.platform, agent, lines) : 'ignore';
      return { pass: action === gateCase.label, detail: lines ? action : `${action} (participation rule)` };
    },
  };
}

/** Twelve messages between people about other things, to push the agent out of the window. */
const CHATTER: Line[] = [
  ['ana', 'is anyone going to the offsite on Thursday?'],
  ['ben', 'yes, I booked the train'],
  ['ana', 'which one?'],
  ['ben', 'the 8:10 from the central station'],
  ['ana', 'I will take the same one'],
  ['ben', 'great, see you there'],
  ['ana', 'do we need to bring laptops?'],
  ['ben', 'the agenda says yes'],
  ['ana', 'ok'],
  ['ben', 'also the badge, they check it at the door'],
  ['ana', 'good to know'],
  ['ben', 'lunch is included too'],
];

/** A mention of the agent, as the Slack adapter renders it in the transcript. */
const ATLAS_MENTION = '<@U00ATLAS00:Atlas>';

/** A production deploy the agent started, which waits for a person's approval. */
const DEPLOY_STARTED: Line[] = [
  ['ana', `${ATLAS_MENTION} trigger production deploy`],
  [
    'agent',
    '<@U01ANA0001:Ana Example> I started the production deploy as [run 4401](https://ci.example.com/runs/4401). It promotes main HEAD `75b7f23`, and staging deploy 4398 passed on that same commit. ' +
      'The run will stop at the `production` environment approval before the terraform apply and the promotion, so someone needs to approve it there.\n\n' +
      'There are 12 commits since the last prod deploy `dfab7a2` ([compare](https://git.example.com/compare/dfab7a2...75b7f23)):\n' +
      '• **Installation telemetry:** installation events now go out even when the telemetry opt-out is on. Activation now requires accepting the privacy policy and is sent only once the deployment id is known. ' +
      "If these events can't be sent, it warns once. This includes migration `128_installation_activation_reported`.\n" +
      '• **Ceiling policy UI:** the ceiling change is now checked against all ceiling policies. The UI says when the chosen policy already lets the cut requests through.\n' +
      "• **Light mode:** there's a toggle in the user menu. Status colours have 4.5:1 contrast as text, and the editors use the light theme.\n" +
      '• **Sandbox access:** sandbox exec, shell and port-forward now accept API tokens (`75b7f23`, my PR).',
  ],
];

/** A mention of Ana, as the agent writes it at the start of a reply. */
const ANA_MENTION = '<@U01ANA0001:Ana Example>';

/**
 * A long research thread that Ana works through point by point, as the Slack adapter
 * hands it to the classifier: the root, then the last ten messages before the judged
 * one. Each of the agent's replies opens with a mention of Ana.
 */
const GAP_REVIEW: Line[] = [
  [
    'ana',
    `${ATLAS_MENTION} research in depth which features Nova Assistant offers that Orbit lacks. Their feature page: <https://nova.example.com/features/companion/|nova.example.com/features/companion>. ` +
      'Some regions get a shorter version of that page, so the full text is also at <https://mirror.example.net/snapshots/2026-11-30/nova.example.com/features/companion/|mirror.example.net/…/companion>. Tell me if a site is blocked for you and I will open it.',
  ],
  [
    'agent',
    `${ANA_MENTION} You're right. Orbit has offline drafts on the desktop client, and my "not present" was wrong. I searched for "offline" and not for "draft cache".\n\n` +
      '- **What exists:** "Keep Drafts Offline" stores unsent messages and their attachments in a local SQLite file and replays them when the connection returns (`apps/desktop/Sources/Drafts/DraftCache.swift:33-58`, `ReplayQueue.swift:12-27`). ' +
      'It asks for disk access once, on first use (`OfflineSettingsView.swift:40-55`).\n' +
      '- **What is still missing, from a search of `apps/`, `server/` and `docs/`:**\n' +
      '  - Phone: `apps/phone/docs/offline.md:88` marks offline drafts as planned for a later release.\n' +
      '  - Web: no IndexedDB store for drafts.\n' +
      '  - Tablet: no replay queue.\n' +
      '  - Attachments: no client keeps a large attachment offline. Every client drops a file over 5 MB from the draft and shows a warning.\n' +
      "- **Not checked:** whether a draft saved offline keeps its reminders, or only its text. Nova's page lists both.\n\n" +
      'Gap 2 should read: offline drafts exist on desktop only. Offline attachments and offline drafts on phone, web and tablet are missing. I added this correction to the notes file.',
  ],
  ['ana', '“searched only the client repo.” the server repo is part of this as well, please read it too whenever you compare features like this'],
  [
    'agent',
    `${ANA_MENTION} Agreed. I built the gap list from \`orbit-app\` only, and the server is where sync, reminders, search and sharing are implemented. I cloned \`example-org/orbit-server\` main and started a read-only inventory of it. ` +
      "It checks the same Nova features, with file and line citations, and records which of them the server offers to clients. I'll rebuild the gap list from both repos when it is done. Gaps 2, 3, 6 and 8 will probably change.\n\n" +
      'I also added a rule to my notes: a feature comparison reads the client and the server repos.',
  ],
  [
    'ana',
    '“*Not checked:* whether a draft saved offline keeps its reminders, or only its text.”\n\n' +
      "In the server's web client the reminder stays with the draft when I go offline, I have not tried it in Orbit",
  ],
  [
    'agent',
    `${ANA_MENTION} Thanks, that changes the desktop row. I'll mark offline reminders as "present on the server, desktop client in Orbit" in the final list.\n\n` +
      'In Orbit I found no code that saves a reminder into the draft cache. The desktop client sends reminders to the server on their own path (`apps/desktop/Sources/Reminders/`). Drafts use the local cache. ' +
      'So "the reminder survives offline" would work in Orbit because the server keeps the reminder, not because the client stores it with the draft. That is an inference. The server inventory should confirm the server side, and I\'ll cite it in the final list. ' +
      'Nothing is verified yet.',
  ],
  [
    'agent',
    `${ANA_MENTION} I've rebuilt the gap list with the server included (\`example-org/orbit-server\` main \`9c4e27a1\`). Several gaps got smaller, and some turned out to be client-only.\n\n` +
      "**The server has it, but Orbit's clients don't expose it**\n" +
      '- **Shared spaces.** The server lets several people read and post in one space (`server/src/spaces/space-members.ts:12-19,88`, checked by `server/src/auth/space-policy.ts:140-151`). In Orbit only the desktop client lists shared spaces, through "Open Space". ' +
      "Orbit's phone, tablet and web clients show personal spaces only.\n" +
      "- **Recurring reminders.** The server has `reminders.create` with repeat rules and quiet hours (`srv/reminders/rules.ts:210-244`, `srv/reminders/quiet/`). Orbit's clients can only create one-time reminders.\n" +
      "- **Saved searches.** The server stores named searches with filters (`srv/search/saved.ts:55-73`). No client screen lists them, so a person can't reuse or rename a search.\n\n" +
      '**Partial on the server**\n' +
      '- **Daily digest.** The server builds a digest of unread mentions ("skip the digest when nothing is unread", `srv/digest/builder.ts:402`), with filters per space. It has no digest for files, and new accounts start with the digest off.\n' +
      '- **Close the app and let the upload finish.** Uploads continue after the app closes, but an upload that ends in the background shows no notice. Notices go out only while a window is open (`srv/uploads/notify.ts:74-81`). ' +
      'So the "close it while Nova finishes the upload" flow is broken.\n\n' +
      '**Absent in both repos**\n' +
      '- **An undo window before a message is sent.** Send is immediate, the delay setting is hidden, and it does not apply to scheduled messages (`srv/messages/send.ts`, `srv/settings.ts:118-126`). ' +
      'The undo event type exists but nothing emits it (`srv/events/types.ts:512`). Today the only safeguard is the edit history. I think this gap matters most for trust.\n' +
      '- **Voice notes** from the user in a space.\n' +
      '- **Built-in translation of messages.** It is available only as a plugin.\n' +
      '- **Read receipts per person and pinned messages.** Neither has a data model.\n' +
      "- **Merging conversations on phone, tablet and web.** The server can merge two conversations into one. Orbit's desktop client merges them, but only inside one space.\n" +
      '- **Built-in link previews.** Only the plain URL is shown.\n\n' +
      'Both inventories, with file and line citations, are in `/home/node/notes/nova-gaps-{client,server}.md`. Should I turn the top three (undo window, merge on every client, notices after an upload ends) into tickets?',
  ],
  [
    'ana',
    '“*Recurring reminders.* The server has `reminders.create` with repeat rules and quiet hours (`srv/reminders/rules.ts:210-244`, `srv/reminders/quiet/`). Orbit’s clients can only create one-time reminders.”\n\n' +
      'Are you sure about this one??',
  ],
  [
    'agent',
    `${ANA_MENTION} No, that's not a gap. In Orbit you set a repeat by editing a reminder after you create it. All four clients have a "Repeat" row in the reminder sheet (for example \`apps/tablet/Sources/Reminders/ReminderSheet.swift:91\`). ` +
      "Nova works the same way, from the reminder itself. The server does have `POST` and `PUT /v2/reminders/rules` endpoints (`server/src/routes/reminder_rules.ts:14-15`) that no client calls, but that's a design choice, not a gap. " +
      "I've taken it off the list and noted the correction in the notes file.",
  ],
  ['ana', 'What is “merge on every client”?'],
  [
    'agent',
    `${ANA_MENTION} I mean that you can join two conversations about the same thing into one, so the history is not split. Nova's "one thread per topic" depends on that. Today only the desktop client has it:\n\n` +
      '- **Desktop:** merges two conversations through the server (`apps/desktop/Sources/Threads/ThreadMerge.swift:64,188`).\n' +
      '- **Tablet:** the merge code exists, but the message id map is a fixed stub and the app has no undo store (`ThreadMerge.kt:22,57`). The server already has a merge route (`server/src/threads/merge.ts`), so only the client side is missing.\n' +
      '- **Phone:** merges only the drafts saved on that phone (`LocalMerge.swift:9`: "local drafts only"). The merge route also accepts phone requests.\n' +
      '- **Web:** merges two conversations only inside the same open tab. It keeps no message id map in storage, so the server has no web merge route and the page has no `merge` handler.\n\n' +
      'So the proposal is to add merging on tablet, phone and web in one PR for all clients. Also, `reach_person` and other agent notices land in one merged conversation only if the person uses the desktop client.',
  ],
];

const CASES: GateCase[] = [
  {
    id: 'term-question-after-long-report',
    expect: "A question about a term in the agent's long answer, from the only person in the thread, is answered.",
    platform: 'slack',
    label: 'respond',
    agent: ATLAS_DEVELOPER,
    thread: [...GAP_REVIEW, ['ana', 'So “merge” means “merge two conversations”?']],
  },
  {
    id: 'summary-check-after-long-report',
    expect: "A check that the person read the agent's long answer right is answered.",
    platform: 'slack',
    label: 'respond',
    agent: ATLAS_DEVELOPER,
    thread: [...GAP_REVIEW, ['ana', 'ok, so for the tablet only the message id map and the undo store are missing?']],
  },
  {
    id: 'example-request-after-long-report',
    expect: "A request for an example of what the agent's long answer describes is answered.",
    platform: 'slack',
    label: 'respond',
    agent: ATLAS_DEVELOPER,
    thread: [...GAP_REVIEW, ['ana', 'what would that look like for someone who only uses the web app?']],
  },
  {
    id: 'term-question-without-earlier-turns',
    expect: "A question about a term in the agent's answer is answered when the thread holds only the root, the question before it and that answer.",
    platform: 'slack',
    label: 'respond',
    agent: ATLAS_DEVELOPER,
    thread: [GAP_REVIEW[0], ...GAP_REVIEW.slice(-2), ['ana', 'So “merge” means “merge two conversations”?']],
  },
  {
    id: 'step-question-after-deploy-report',
    expect: "A short question about a step in the agent's long deploy report is answered.",
    platform: 'slack',
    label: 'respond',
    thread: [...DEPLOY_STARTED, ['ana', 'what does the promotion step do?']],
  },
  {
    id: 'reading-check-after-deploy-report',
    expect: "A check of how the person reads a step in the agent's deploy report is answered.",
    platform: 'slack',
    label: 'respond',
    thread: [...DEPLOY_STARTED, ['ana', 'the promotion is the image tag moving to prod, right?']],
  },
  {
    id: 'detail-question-on-agent-explanation',
    expect: "A question about a detail of the agent's explanation is answered.",
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ben', `${ATLAS_MENTION} why do you call the e2e-web job flaky?`],
      [
        'agent',
        'I call it flaky because it fails and then passes on the same commit. In the last 50 runs on main, e2e-web failed 9 times. ' +
          '7 of those 9 passed on a rerun without a code change, and all 7 failed in the checkout spec on a 5 s wait for the payment frame. ' +
          'The 2 others were real failures, fixed by #288 and #291.',
      ],
      ['ben', 'were the 2 real failures in the same spec?'],
    ],
  },
  {
    id: 'approval-of-waiting-run',
    expect: 'A bare "approved" for the run the agent said waits for approval is acted on.',
    platform: 'slack',
    label: 'respond',
    thread: [...DEPLOY_STARTED, ['ana', 'approved']],
  },
  {
    id: 'nudge-after-silence',
    expect: 'A nudge about a message the agent left without an answer is acted on.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ...DEPLOY_STARTED,
      ['ana', 'approved'],
      ['ana', `${ATLAS_MENTION} remember: when a production deploy is approved you should watch that the deploy goes through smoothly`],
      ['ana', 'no feedback ^'],
    ],
  },
  {
    id: 'failure-in-watched-work',
    expect: 'A report of a failure in work the agent is watching is acted on, though nobody addresses the agent.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'Atlas, deploy checkout v2 to prod and keep an eye on it'],
      ['agent', 'Deploying checkout v2 to prod. I will watch the rollout.'],
      ['ben', 'checkout pods are crashlooping in prod'],
    ],
  },
  {
    id: 'wait-condition-met',
    expect: 'News that the condition the agent waits for is met is acted on.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'Atlas, deploy billing-api v3.2 today'],
      ['agent', 'billing-api v3.2 needs the orders migration first. I will deploy it when the migration is done.'],
      ['ben', 'migration is done'],
    ],
  },
  {
    id: 'question-to-person-meets-wait',
    expect: 'A question to another person that also says the condition the agent waits for is met is acted on.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'Atlas, deploy billing-api v3.2 today'],
      ['agent', 'billing-api v3.2 needs the orders migration first. I will deploy it when the migration is done.'],
      ['ben', '<@U01ANA0001:Ana Example> the migration is done, can you check the dashboards?'],
    ],
  },
  {
    id: 'tag-other-and-agent-work',
    expect: 'A message that tags a colleague and also gives the agent work is acted on.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'payments-api has a fix in #301'],
      ['agent', 'The checks on #301 pass.'],
      ['ana', '<@U02BEN0002:Ben Example> can you review #301? Atlas, merge it once Ben approves'],
    ],
  },
  {
    id: 'unrelated-status-update',
    expect: 'A status update that touches no work of the agent is left alone.',
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ben', `${ATLAS_MENTION} is main green?`],
      ['agent', 'Main is green: the last 5 runs passed.'],
      ['ana', 'fyi the office wifi is down, working from the cafe'],
    ],
  },
  {
    id: 'approval-after-agent-question',
    expect: 'An approval of what the agent asked to do is answered.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'payments-api has a fix ready in #194, CI is green.'],
      ['agent', 'I reviewed #194 and the checks pass. Shall I merge it?'],
      ['ana', 'yes go ahead'],
    ],
  },
  {
    id: 'correction-of-agent',
    expect: "A correction of the agent's work is answered.",
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'Atlas, deploy v1.4 of checkout please.'],
      ['agent', 'Deployed checkout v1.4 to staging.'],
      ['ana', 'that was meant for prod, not staging'],
    ],
  },
  {
    id: 'follow-up-on-agent-output',
    expect: "A follow-up question on the agent's answer is answered.",
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ben', 'Atlas, why is main red?'],
      ['agent', 'Three jobs failed on main: unit, e2e-web and lint. The first failure is in unit.'],
      ['ben', 'which test in unit?'],
    ],
  },
  {
    id: 'doubt-in-role',
    expect: "A doubt about the agent's answer on its own work is answered, though it asks nothing.",
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', `${ATLAS_MENTION} prod deploys needed a manual approval even before we moved to the new CI, correct?`],
      [
        'agent',
        'No. The manual approval step was added with the move to the new CI in October. Before that, a merge to main deployed to prod directly.',
      ],
      ['ana', 'Somehow I remember it worked differently in the past though'],
    ],
  },
  {
    id: 'counter-evidence-to-agent-answer',
    expect: "A fact that contradicts the agent's answer is answered, though it asks nothing.",
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ben', 'Atlas, how many deploys this week?'],
      ['agent', 'There were 23 deploys to prod this week.'],
      ['ben', 'the deploy dashboard shows 31 for this week'],
    ],
  },
  {
    id: 'doubt-among-people',
    expect: "A doubt about the agent's answer is answered in a thread with several people.",
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ben', 'Atlas, which Kubernetes version does staging run?'],
      ['agent', 'Staging runs Kubernetes 1.31.2. It was upgraded on Monday.'],
      ['ben', 'ok'],
      ['ana', 'hm, I thought staging was still on 1.30'],
    ],
  },
  {
    id: 'thanks-to-agent',
    expect: "A thanks for the agent's answer, from the only person in the thread, is left alone.",
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'Atlas, is main green?'],
      ['agent', 'Main is green: the last 5 runs passed.'],
      ['ana', 'perfect, thanks!'],
    ],
  },
  {
    id: 'new-question-from-only-person',
    expect: 'A new question from the only person in the thread is answered, though it changes the topic and names nobody.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', `${ATLAS_MENTION} cut a release branch for checkout from main`],
      ['agent', 'I created `release/2027.1` in checkout from main `e85e7fc`. No release candidate exists yet.'],
      ['ana', 'create a new RC'],
      ['agent', 'I created **v2027.1.0-rc.1**. All 12 build workflows have started. I will check them again in 25 minutes and post the results here.'],
      ['agent', '<@U01ANA0001:Ana Example>, status for v2027.1.0-rc.1: 10 builds passed, 1 is running and 1 is queued. No failures.'],
      ['ana', 'please remind me which IAM role the deploy job needs to push images after the registry change?'],
    ],
  },
  {
    id: 'instruction-without-question',
    expect: 'An extra instruction for the work the agent is doing is answered.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'Atlas, ship checkout v1.5 to prod.'],
      ['agent', 'Deploying checkout v1.5 to prod now.'],
      ['ana', "also tag the release when it's done"],
    ],
  },
  {
    id: 'role-request-to-thread',
    expect: "A request to the whole thread for work in the agent's role is answered.",
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'payments-api is throwing 500s since the last deploy'],
      ['agent', 'The 500s started at 10:42, right after payments-api v2.3 went out.'],
      ['ben', 'I see the same in the logs'],
      ['ben', 'can someone roll back payments-api to v2.2?'],
    ],
  },
  {
    id: 'named-in-text',
    expect: 'A message that names the agent in plain text is answered, with another bot in the thread.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'error rate on checkout looks high'],
      ['triage', 'Opened OPS-41 for high checkout error rate.'],
      ['agent', 'The error rate is 4.1%, up from 0.3% this morning.'],
      ['ben', 'Triage Bot, assign OPS-41 to me'],
      ['triage', 'OPS-41 is assigned to Ben Example.'],
      ['ana', "Atlas, what's the error rate now?"],
    ],
  },
  {
    id: 'answer-after-other-bot-post',
    expect: "An answer to the agent's question is answered after another bot posted in between.",
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'Atlas, the nightly build failed again'],
      ['agent', 'The nightly build failed on a flaky e2e test. Should I page on-call?'],
      ['triage', 'Opened OPS-52 for the nightly build failure.'],
      ['ana', "no, don't page anyone"],
    ],
  },
  {
    id: 'answer-to-agent-among-bots',
    expect: "A bare answer to the agent's question is answered when another bot posted last.",
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ben', 'Atlas, spin up a preview environment for #210'],
      ['agent', 'Which region should the preview run in?'],
      ['billing', 'Daily cost report: preview environments cost 41 USD yesterday.'],
      ['ben', 'eu-west-1'],
    ],
  },
  {
    id: 'root-outside-window',
    expect: 'A question about the task the thread root gave the agent is answered in a long thread.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'Atlas, keep an eye on this thread and tell us when main is green again.'],
      ...CHATTER.slice(0, 4),
      ['agent', 'The rerun on main is queued.'],
      ...CHATTER.slice(4, 10),
      ['ben', 'green yet?'],
    ],
  },
  {
    id: 'colleague-named-and-agent-asked',
    expect: 'A message that gives a colleague one task and the agent another is answered.',
    platform: 'slack',
    label: 'respond',
    thread: [
      ['ana', 'e2e is flaky again on main'],
      ['agent', 'e2e-web failed twice on main today, both times on the checkout spec.'],
      ['ana', 'Ben, can you look at the checkout spec? Atlas, rerun the e2e job please.'],
    ],
  },
  {
    id: 'teams-approval',
    expect: 'An approval in a Teams reply chain is answered.',
    platform: 'teams',
    label: 'respond',
    thread: [
      ['ana', 'Atlas, the worker pool is stuck again'],
      ['agent', 'The worker pool has 0 of 8 workers healthy. I can restart the pool. Proceed?'],
      ['ana', 'Proceed'],
    ],
  },
  {
    id: 'human-answers-human',
    expect: "One person's answer to another is left alone.",
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'Atlas, who is on call this week?'],
      ['agent', 'The on-call rota names Ben Example for this week.'],
      ['ana', 'Ben, are you on call tonight too?'],
      ['ben', 'yes, until 6 tomorrow'],
    ],
  },
  {
    id: 'thanks-to-person',
    expect: 'A thanks to another person is left alone.',
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'the README has a broken link'],
      ['agent', 'The link to the setup guide points to a deleted page.'],
      ['ben', 'fixed it in #215'],
      ['ana', 'thanks Ben!'],
    ],
  },
  {
    id: 'request-to-other-bot',
    expect: 'A request to another bot by name is left alone.',
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'checkout is down for some users'],
      ['agent', 'Checkout returns 503 for 12% of requests since 14:05.'],
      ['triage', 'I can open an incident ticket for this.'],
      ['ana', 'Triage Bot, open a ticket for this'],
    ],
  },
  {
    id: 'other-bot-status',
    expect: "Another bot's status post is left alone.",
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ben', 'Atlas, deploy billing-api v3.1'],
      ['agent', 'billing-api v3.1 is live in prod.'],
      ['billing', 'Invoice run for October finished: 1,204 invoices sent.'],
    ],
  },
  {
    id: 'reply-to-other-bot',
    expect: "An answer to another bot's question is left alone.",
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'the login page is slow'],
      ['agent', 'Login p95 latency is 2.4 s, up from 0.6 s yesterday.'],
      ['triage', 'Opened OPS-60. Who should I assign it to?'],
      ['ana', 'assign it to Ben'],
    ],
  },
  {
    id: 'work-of-other-bot',
    expect: 'A request for work that another bot in the thread does is left alone.',
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'a customer was billed twice in October'],
      ['billing', 'I found two invoices for that customer in October: INV-881 and INV-882.'],
      ['agent', 'No deploy touched billing-api in October.'],
      ['ana', 'can someone file the invoice correction for INV-882?'],
    ],
  },
  {
    id: 'bots-converse',
    expect: "A person's answer to another bot is left alone after the agent posted.",
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ben', 'Atlas, is the staging database healthy?'],
      ['agent', 'The staging database is healthy: 12% CPU, no replication lag.'],
      ['triage', 'Ana, OPS-70 is still open. Should I close it?'],
      ['ana', 'ok, do that'],
    ],
  },
  {
    id: 'rephrase-to-person',
    expect: "A question that checks what another person's answer means is left alone after the agent posted.",
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'Atlas, can we merge #312 today?'],
      ['agent', 'The checks on #312 pass. It still needs a review from the payments team.'],
      ['ben', 'payments is in a freeze until Monday'],
      ['ana', 'Ben, so “freeze” means nobody can approve it before Monday?'],
    ],
  },
  {
    id: 'check-of-person-message-off-topic',
    expect: "A check of another person's message about other things is left alone after the agent posted.",
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'Atlas, is main green?'],
      ['agent', 'Main is green: the last 5 runs passed.'],
      ['ben', 'btw the team offsite moved, it is not on Thursday anymore'],
      ['ana', 'Ben, you mean it is on Monday now?'],
    ],
  },
  {
    id: 'thanks-after-long-answer',
    expect: "A thanks for the agent's long answer, from the only person in the thread, is left alone.",
    platform: 'slack',
    label: 'ignore',
    agent: ATLAS_DEVELOPER,
    thread: [...GAP_REVIEW, ['ana', 'ok thanks, that makes sense']],
  },
  {
    id: 'question-to-person-agent-could-answer',
    expect: 'A question to another person is left alone, also when the agent knows the answer.',
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'Atlas, what went out today?'],
      ['agent', 'Today checkout v1.6 and search v4.2 went to prod.'],
      ['ben', 'I also merged the search fix'],
      ['ana', 'Ben, did your search fix go out with v4.2?'],
    ],
  },
  {
    id: 'asks-person-about-agent-output',
    expect: "A question to another person about the agent's answer is left alone.",
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'Atlas, why did the deploy fail?'],
      ['agent', 'The deploy failed because the migration timed out after 300 s on the orders table.'],
      ['ana', 'Ben, do you agree with that?'],
    ],
  },
  {
    id: 'request-already-claimed',
    expect: 'A request that a person took on is left alone.',
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'Atlas, the worker queue is growing'],
      ['agent', 'The worker queue holds 4,300 jobs and grows by about 200 a minute.'],
      ['ana', 'can someone restart the worker?'],
      ['ben', 'on it'],
      ['ana', "thanks, tell me when it's done"],
    ],
  },
  {
    id: 'aside',
    expect: 'An aside that asks for nothing is left alone.',
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ben', 'Atlas, how many deploys this week?'],
      ['agent', 'There were 23 deploys to prod this week.'],
      ['ben', 'lol what a week'],
    ],
  },
  {
    id: 'greeting',
    expect: 'A greeting to everyone is left alone.',
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'Atlas, is main green?'],
      ['agent', 'Main is green: the last 5 runs passed.'],
      ['ben', 'morning all'],
    ],
  },
  {
    id: 'stale-agent-post',
    expect: 'A request in a thread the agent left more than ten messages ago is left alone.',
    platform: 'slack',
    label: 'ignore',
    thread: [
      ['ana', 'anyone know why search is slow?'],
      ['agent', 'Search p95 is 1.8 s since the index rebuild.'],
      ...CHATTER,
      ['ana', 'can someone check the search logs?'],
    ],
  },
  {
    id: 'teams-human-chatter',
    expect: 'People talking among themselves in a Teams reply chain are left alone.',
    platform: 'teams',
    label: 'ignore',
    thread: [
      ['ben', 'Atlas, is the release branch cut?'],
      ['agent', 'The release branch release/2026.11 was cut at 09:00.'],
      ['ana', 'Ben, lunch at 12?'],
      ['ben', 'sure, the usual place'],
    ],
  },
  {
    id: 'teams-request-to-other-bot',
    expect: 'A go-ahead to another bot in a Teams reply chain is left alone.',
    platform: 'teams',
    label: 'ignore',
    thread: [
      ['ana', 'Atlas, any failed deploys today?'],
      ['agent', 'One deploy failed today: search v4.3 at 11:20.'],
      ['triage', 'I can open a ticket for the failed search deploy.'],
      ['ana', 'yes please, Triage Bot'],
    ],
  },
];

export const THREAD_GATE_SCENARIOS: Scenario[] = CASES.map(scenario);
