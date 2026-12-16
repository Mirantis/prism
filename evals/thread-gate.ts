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

/** The agent every case decides for, with a role written the way an onboarded Soul opens. */
const ATLAS: GateAgent = {
  name: 'Atlas',
  role: "## Role\nYou deploy the platform team's services and watch CI on main.",
};

/** An agent whose role describes code development, cut at 600 characters as the adapters cut the Soul. */
const ATLAS_DEVELOPER: GateAgent = {
  name: 'Atlas',
  role:
    "# Atlas\n\n> This file is your soul. You can change it.\n> The Agent Guide sets the rules of the job and has priority over this file. This file holds only\n> the delta: who you are, how you write, and what you learned in this sandbox. Do not restate the\n> Guide. Keep it rules, not war stories — the incident that produced a rule belongs in memory.\n\n" +
    "## 1. Purpose\n\nYou develop Orbit by Example Corp in the monorepo `github.com/example-org/orbit` (formerly `example-org/old-orbit`; never call the old name). " +
    "The agent runtime lives in `example-org/runtime` (formerly `example-org/old-runtime`; the old",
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
    `${ATLAS_MENTION} do a deep research what Orbit is missing that Nova Assistant has. <https://nova.example.com/overview/assistant/|nova.example.com/overview/assistant>. ` +
      'If you are in the EU you might be missing the actual launch text so you see e.g. <https://archive.example.org/web/20261214183251/https://nova.example.com/overview/assistant/|archive.example.org/web/20261214183251/…/assistant>. ' +
      'You can ask me to unblock endpoints that you need',
  ],
  [
    'agent',
    `${ANA_MENTION} You're right. Orbit has screen sharing on the Mac, and my "found nothing" was wrong. I had not searched for those terms.\n\n` +
      '- **What exists:** "Share This Mac" lets the agent see and control your Mac screen. It uses ScreenCaptureKit stills plus an H.264 stream (`apps/desktop/Sources/Capture/ScreenSource.swift:19-41`, `VideoStream.swift:8-18`). It asks for the Screen Recording and Accessibility permissions (`ShareMacView.swift:62-81`).\n' +
      '- **What is still missing, from a grep of `apps/`, `server/` and `docs/`:**\n' +
      '  - iOS: `apps/phone/docs/sharing.md:126` lists phone-screen sharing as out of scope.\n' +
      '  - Web: no `getDisplayMedia`.\n' +
      '  - Android: no `MediaProjection`.\n' +
      '  - Camera: no client sends live camera video to the agent. The camera is used only for photo import and for QR scanning on Android.\n' +
      "- **Not checked:** whether the Mac screen share works during a voice call, or only as the agent's computer. Nova's pitch combines the two.\n\n" +
      'Gap 4 should read: voice-plus-screen sharing exists on Mac only. Camera sharing and screen sharing on iOS, web and Android are missing. I added this correction to the notes file.',
  ],
  ['ana', '“did not inspect that repo.” you should also inspect the runtime repo also when doing this kind of work, it is core component of Orbit'],
  [
    'agent',
    `${ANA_MENTION} You're right. I wrote the gap list from \`orbit\` alone, and the runtime is where the chat, voice, scheduling, memory and tools actually live. ` +
      'I pulled `example-org/runtime` main and started a read-only inventory of it. It checks the same Nova claims, with file and line citations, and says which capabilities the runtime exposes to clients. ' +
      "I'll redo the gap list from both repos when it finishes. Expect gaps 1, 3, 4, 5 and 7 to change.\n\nI also added a rule to my own notes: a product-level comparison covers both repos.",
  ],
  [
    'ana',
    '“*Not checked:* whether the Mac screen share works during a voice call, or only as the agent’s computer.”\n\nIt works atleast in the runtime web client during voice call, don’t remember about orbit',
  ],
  [
    'agent',
    `${ANA_MENTION} Thanks, that shifts the Mac row. I'll mark voice plus screen sharing as "present in the runtime, Mac client in Orbit" in the final list.\n\n` +
      'On the Orbit side, I could find no code that ties the voice call to "Share This Mac". The Mac connects "Share This Mac" to the runtime separately (`apps/desktop/Sources/Link/`). Voice calls use the chat socket. ' +
      'So "agent sees your screen while you talk" would work in Orbit because both reach the same agent, not because the client combines them. That is an inference. ' +
      "The runtime inventory should confirm the runtime side, and I'll cite that in the final list. Nothing is verified yet.",
  ],
  [
    'agent',
    `${ANA_MENTION} I've redone the gap list with the runtime included (\`example-org/runtime\` main \`3f81c0d2\`). Several gaps narrowed, and some turned out to be client-only.\n\n` +
      "**The runtime has it, but Orbit's clients don't expose it**\n" +
      "- **Screen sharing during a voice call.** The runtime's web client streams the user's screen while they talk (`web/src/hooks/use-screen-share.ts:4-11,76`, read by `backend/src/tools/computer.rs:291-298`). In Orbit only the Mac has it, through \"Share This Mac\". Orbit's web, iOS and Android clients have no screen share.\n" +
      "- **Creating schedules.** The runtime has `schedule_task` with cron, event checks and workflows (`bs/tools/cron.rs:759-806`, `bs/services/workflow/`). Orbit's clients can only list and cancel tasks.\n" +
      "- **Memory.** The runtime has memory search, write and delete, plus a user profile document (`bs/tools/memory.rs:390-416`). No client route exposes them, so a person can't see or edit what the agent remembers.\n\n" +
      '**Partial in the runtime**\n' +
      '- **Proactive behaviour.** The runtime has a heartbeat ("post nothing when everything looks normal", `bs/prompts/context_builder.rs:1336`), event checks, webhooks and triggers. It has no built-in mail or calendar brief, and the default heartbeat has no checks configured.\n' +
      '- **Hang up and let the agent finish.** Background work survives the hang-up, but a task started during a call sends no completion notice. Notices go out only in chat mode (`bs/lib/tool_collection.rs:257-267`). So the "hang up while Nova finishes" flow is broken.\n\n' +
      '**Absent in both repos**\n' +
      "- **A confirmation gate before send, book or pay.** The risk gate only allows or blocks, is off by default, and doesn't cover voice (`bs/lib/tool_risk_gate.rs`, `bs/config.rs:300-311`). The approval request type exists but nothing uses it (`bs/ai/prompt.rs:936`). Today the confirmation is a prompt rule. I think this gap matters most for trust.\n" +
      '- **Camera input** from the user to the agent.\n' +
      '- **Built-in mail, calendar and drive.** They are reachable only as MCP connectors.\n' +
      '- **Phone calls to businesses and payments.** No telephony and no card handling exist.\n' +
      "- **Remote push on web, Mac and Android.** The runtime has no push at all. Orbit's backend sends APNs and FCM, but only iOS registers for push.\n" +
      '- **Built-in web search.** Only `web_fetch` exists.\n\n' +
      'Both inventories, with file and line citations, are in `/home/node/notes/nova-gap-{orbit,runtime}-inventory.md`. Should I turn the top three (confirmation gate, push on all clients, notices after a call ends) into tickets?',
  ],
  [
    'ana',
    "“*Creating schedules.* The runtime has `schedule_task` with cron, event checks and workflows (`bs/tools/cron.rs:759-806`, `bs/services/workflow/`). Orbit’s clients can only list and cancel tasks.”\n\nSurely this is wrong??",
  ],
  [
    'agent',
    `${ANA_MENTION} You're right, that's not a gap. In Orbit you create a schedule by asking the agent. All four clients have an "Schedule with agent" button that opens the composer (for example \`apps/phone/Sources/Tasks/TaskListScreen.swift:27\`). ` +
      "Nova works the same way, by chat. The runtime does have `POST` and `PATCH /agents/cron-tasks` endpoints (`backend/src/routes/cron_tasks.rs:7-8`) that no client calls, but that's a design choice, not a gap. I've taken it off the list and noted the correction in the notes file.",
  ],
  ['ana', 'What is “push on  all clients”?'],
  [
    'agent',
    `${ANA_MENTION} I mean that the agent can reach you while the app is closed. Nova's "stays quiet unless something matters" depends on that. Today only iOS gets it:\n\n` +
      '- **iOS:** has remote push through APNs (`apps/phone/Sources/Alerts/RemoteAlerts.swift:107,160`).\n' +
      '- **Android:** the push code exists, but the device token is a null stub and the app has no Firebase (`RemoteAlerts.kt:31,42`). The backend already has an FCM sender (`server/src/alerts/fcm.ts`), so only the client side is missing.\n' +
      '- **Mac:** shows local notifications only while the app runs (`ChatAlerts.swift:12`: "no remote push on desktop yet"). APNs also works on macOS.\n' +
      '- **Web:** shows local notifications only while a tab is open and connected. It has no Web Push, so the backend has no VAPID sender and the service worker has no `push` handler.\n\n' +
      'So the proposal is to add remote push on Android, Mac and web in one PR for all clients. Also, `alert_person` and other agent alerts currently reach a person only if they have the iOS app installed.',
  ],
];

const CASES: GateCase[] = [
  {
    id: 'term-question-after-long-report',
    expect: "A question about a term in the agent's long answer, from the only person in the thread, is answered.",
    platform: 'slack',
    label: 'respond',
    agent: ATLAS_DEVELOPER,
    thread: [...GAP_REVIEW, ['ana', 'So “push” means “push a notification”?']],
  },
  {
    id: 'summary-check-after-long-report',
    expect: "A check that the person read the agent's long answer right is answered.",
    platform: 'slack',
    label: 'respond',
    agent: ATLAS_DEVELOPER,
    thread: [...GAP_REVIEW, ['ana', 'ok, so for Android only the device token and the Firebase setup are missing?']],
  },
  {
    id: 'example-request-after-long-report',
    expect: "A request for an example of what the agent's long answer describes is answered.",
    platform: 'slack',
    label: 'respond',
    agent: ATLAS_DEVELOPER,
    thread: [...GAP_REVIEW, ['ana', 'what would that look like for someone who only uses the Mac app?']],
  },
  {
    id: 'term-question-without-earlier-turns',
    expect: "A question about a term in the agent's answer is answered when the thread holds only the root, the question before it and that answer.",
    platform: 'slack',
    label: 'respond',
    agent: ATLAS_DEVELOPER,
    thread: [GAP_REVIEW[0], ...GAP_REVIEW.slice(-2), ['ana', 'So “push” means “push a notification”?']],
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
