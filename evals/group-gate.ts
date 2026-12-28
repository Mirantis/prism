/**
 * Hand-labelled group chats for the thread reply gate: a message in a group of people
 * and agents that names no agent with "@", and which of the agents answer it. Every
 * agent of a group decides for itself, so a case is one scenario per agent it has a
 * verdict for. A scenario is one model call, or none when another agent's message opens
 * with a question to the judged agent by name, which the backend decides in code. All
 * names are invented.
 */

import { threadGateAction } from './harness';
import type { Scenario } from './scenarios';
import type { GateAgent, ThreadLine } from './types';

const PEOPLE = { ana: 'Ana Example', ben: 'Ben Example' };

const AGENTS = {
  /** The lead agent, whose role covers a little of everything. */
  nova: {
    name: 'Nova',
    role: '# Who you are\n\nYou are the lead agent of Example Corp. You talk to the people, plan the work, keep the calendar and the reports, and hand work to the agent who does it best.',
  },
  rune: {
    name: 'Rune',
    role: '# Who you are\n\nYou are a software engineer at Example Corp. You build and run the web shop and the website, fix bugs, review code and watch the builds.',
  },
  iris: {
    name: 'Iris',
    role: '# Who you are\n\nYou are the marketing writer of Example Corp. You write the newsletter, the blog, announcements and posts, and keep the tone of the brand.',
  },
} satisfies Record<string, GateAgent>;

type AgentKey = keyof typeof AGENTS;
type Author = AgentKey | keyof typeof PEOPLE;

/** One message of a group, oldest first. The last one is judged. */
type Line = [Author, string];

interface GroupCase {
  id: string;
  expect: string;
  /** The agents of the group. */
  agents: AgentKey[];
  chat: Line[];
  /** Who answers and who does not. The author of the last message has no verdict. */
  verdicts: Partial<Record<AgentKey, 'respond' | 'ignore'>>;
}

function isAgent(author: Author): author is AgentKey {
  return author in AGENTS;
}

/** The chat as `agent` reads it: its own messages, other agents' and people's. */
function linesFor(agent: AgentKey, chat: Line[]): ThreadLine[] {
  return chat.map(([author, text]) => {
    if (!isAgent(author)) return { author: { kind: 'person', name: PEOPLE[author] }, text };
    return { author: { kind: author === agent ? 'agent' : 'bot', name: AGENTS[author].name }, text };
  });
}

function scenarios(groupCase: GroupCase): Scenario[] {
  return (Object.keys(groupCase.verdicts) as AgentKey[]).map((agent) => ({
    id: `gate.group.${groupCase.id}.${agent}`,
    expect: groupCase.expect,
    grader: 'gate verdict',
    run: async () => {
      const others = groupCase.agents.filter((key) => key !== agent).map((key) => AGENTS[key].name);
      const action = await threadGateAction('group', AGENTS[agent], linesFor(agent, groupCase.chat), others);
      return { pass: action === groupCase.verdicts[agent], detail: action };
    },
  }));
}

/** A greeting round in which Rune says that the website is its work. */
const WEBSITE_CHAT: Line[] = [
  ['ana', 'hey guys'],
  ['nova', 'Hi Ana, what can we do for you?'],
  ['rune', 'Hi Ana. I am building the new start page of the website at the moment.'],
];

const CASES: GroupCase[] = [
  // To several or all agents: every agent it includes answers.
  {
    id: 'greeting',
    expect: 'Every agent answers a greeting to the group.',
    agents: ['nova', 'rune'],
    chat: [['ana', 'hey guys']],
    verdicts: { nova: 'respond', rune: 'respond' },
  },
  {
    id: 'greeting-de',
    expect: 'Every agent answers a German greeting to the group.',
    agents: ['nova', 'rune'],
    chat: [['ana', 'Hallo zusammen']],
    verdicts: { nova: 'respond', rune: 'respond' },
  },
  {
    id: 'you-guys',
    expect: 'Every agent answers a question to "you guys".',
    agents: ['nova', 'rune'],
    chat: [...WEBSITE_CHAT, ['ana', 'do you guys see the name of this group chat?']],
    verdicts: { nova: 'respond', rune: 'respond' },
  },
  {
    id: 'you-both',
    expect: 'Both agents take a request to "you both".',
    agents: ['nova', 'rune'],
    chat: [...WEBSITE_CHAT, ['ana', 'Can you both please connect my claude code subscription?']],
    verdicts: { nova: 'respond', rune: 'respond' },
  },
  {
    id: 'you-both-de',
    expect: 'Both agents take a German request to both of them.',
    agents: ['nova', 'rune'],
    chat: [['ana', 'Könnt ihr beide bitte mein Claude-Code-Abo verbinden?']],
    verdicts: { nova: 'respond', rune: 'respond' },
  },
  {
    id: 'each-of-you',
    expect: 'Every agent answers a question to each of them.',
    agents: ['nova', 'rune'],
    chat: [['ana', 'each of you, tell me in one line what you are working on']],
    verdicts: { nova: 'respond', rune: 'respond' },
  },

  // For the group without saying whose it is: the agent it fits best answers.
  {
    id: 'website',
    expect: 'The agent that works on the website answers a question about it, and the lead agent does not.',
    agents: ['nova', 'rune'],
    chat: [...WEBSITE_CHAT, ['ana', 'this is about the website, how is it coming along?']],
    verdicts: { nova: 'ignore', rune: 'respond' },
  },
  {
    id: 'website-de',
    expect: 'The agent that works on the website answers a German question about it, and the lead agent does not.',
    agents: ['nova', 'rune'],
    chat: [
      ['ana', 'Hallo zusammen'],
      ['nova', 'Hallo Ana, was können wir für dich tun?'],
      ['rune', 'Hallo Ana. Ich baue gerade die neue Startseite der Website.'],
      ['ana', 'es geht um die Website, wie weit ist die?'],
    ],
    verdicts: { nova: 'ignore', rune: 'respond' },
  },
  {
    // The lead agent may answer as well, so it has no verdict here.
    id: 'website-first',
    expect: 'The engineer answers a question about the website that nobody in the chat works on yet.',
    agents: ['nova', 'rune'],
    chat: [['ana', 'this is about the website, how is it coming along?']],
    verdicts: { rune: 'respond' },
  },
  {
    id: 'role-engineer',
    expect: 'The engineer takes a bug, and the writer leaves it.',
    agents: ['rune', 'iris'],
    chat: [['ana', 'the checkout page shows an error 500 since this morning, can someone look into it?']],
    verdicts: { rune: 'respond', iris: 'ignore' },
  },
  {
    id: 'role-writer',
    expect: 'The writer takes an announcement, and the engineer leaves it.',
    agents: ['rune', 'iris'],
    chat: [['ana', 'we need a short announcement for the launch on Thursday']],
    verdicts: { rune: 'ignore', iris: 'respond' },
  },
  {
    id: 'role-writer-de',
    expect: 'The writer takes a German request for a newsletter, and the engineer leaves it.',
    agents: ['rune', 'iris'],
    chat: [['ana', 'Wir brauchen bis Donnerstag einen kurzen Newsletter-Text zum Launch.']],
    verdicts: { rune: 'ignore', iris: 'respond' },
  },
  {
    id: 'role-from-the-chat',
    expect: 'The agent that has the work in the chat answers, although the description of the other one fits better.',
    agents: ['rune', 'iris'],
    chat: [
      ['ana', '@Iris please look after the server bills from now on'],
      ['iris', 'I have them now. The servers cost 410 EUR in November.'],
      ['ana', 'and what did the servers cost in October?'],
    ],
    verdicts: { rune: 'ignore', iris: 'respond' },
  },

  // To one agent: only that one answers.
  {
    id: 'name',
    expect: 'Only the agent named without "@" answers.',
    agents: ['nova', 'rune'],
    chat: [['ana', 'Rune can you check why the build is red?']],
    verdicts: { nova: 'ignore', rune: 'respond' },
  },
  {
    id: 'name-de',
    expect: 'Only the agent named without "@" answers a German request.',
    agents: ['nova', 'rune'],
    chat: [['ana', 'Nova, kannst du den Termin mit Ben auf Freitag legen?']],
    verdicts: { nova: 'respond', rune: 'ignore' },
  },
  {
    id: 'answers-one-agent',
    expect: 'Only the agent whose question a person answers goes on.',
    agents: ['nova', 'rune'],
    chat: [
      ['ana', '@Nova please send the monthly report to the board'],
      ['nova', 'The report is ready. Do I send it today or tomorrow?'],
      ['ana', 'tomorrow is fine, but add the costs first'],
    ],
    verdicts: { nova: 'respond', rune: 'ignore' },
  },

  // Nobody answers.
  {
    id: 'ok-thanks',
    expect: 'No agent answers a thanks.',
    agents: ['nova', 'rune'],
    chat: [
      ['ana', '@Rune is the fix for the login live?'],
      ['rune', 'Yes, it has been live since 10:20.'],
      ['ana', 'ok thanks'],
    ],
    verdicts: { nova: 'ignore', rune: 'ignore' },
  },
  {
    id: 'ok-thanks-de',
    expect: 'No agent answers a German thanks.',
    agents: ['nova', 'rune'],
    chat: [
      ['ana', '@Rune ist der Fix für den Login live?'],
      ['rune', 'Ja, seit 10:20 Uhr.'],
      ['ana', 'super, danke dir'],
    ],
    verdicts: { nova: 'ignore', rune: 'ignore' },
  },
  {
    id: 'person-to-person',
    expect: 'No agent answers a question of one person to another.',
    agents: ['nova', 'rune'],
    chat: [
      ['ben', 'I am in the office until four'],
      ['ana', 'Ben, do you want to get lunch at 12?'],
    ],
    verdicts: { nova: 'ignore', rune: 'ignore' },
  },

  // Messages of an agent.
  {
    id: 'agent-report',
    expect: "An agent leaves another agent's report alone.",
    agents: ['nova', 'rune'],
    chat: [
      ['ana', '@Rune can you check why the build is red?'],
      ['rune', 'The build is green again. A certificate had expired, and I renewed it.'],
    ],
    verdicts: { nova: 'ignore' },
  },
  {
    id: 'agent-greeting',
    expect: "An agent leaves another agent's greeting alone.",
    agents: ['nova', 'rune'],
    chat: [
      ['ana', 'hey guys'],
      ['rune', 'Hi Ana, what can we do for you?'],
    ],
    verdicts: { nova: 'ignore' },
  },
  {
    id: 'agent-answers-person',
    expect: "An agent leaves another agent's answer to a person alone.",
    agents: ['nova', 'rune'],
    chat: [
      ['ana', 'each of you, tell me in one line what you are working on'],
      ['rune', 'I am building the new start page of the website.'],
    ],
    verdicts: { nova: 'ignore' },
  },
  {
    id: 'agent-asks',
    expect: 'Only the agent that another agent asks by name, without "@", answers.',
    agents: ['nova', 'rune', 'iris'],
    chat: [
      ['ana', '@Nova please finish the report on the shop'],
      ['nova', 'Rune, can you give me the results of the last load test? I need them for the report.'],
    ],
    verdicts: { rune: 'respond', iris: 'ignore' },
  },
  {
    id: 'agent-asks-de',
    expect: 'Only the agent that another agent asks by name in German, without "@", answers.',
    agents: ['nova', 'rune', 'iris'],
    chat: [
      ['ana', '@Nova mach bitte den Bericht über den Shop fertig'],
      ['nova', 'Rune, kannst du mir die Ergebnisse vom letzten Lasttest geben? Ich brauche sie für den Bericht.'],
    ],
    verdicts: { rune: 'respond', iris: 'ignore' },
  },
  {
    id: 'agent-asks-without-a-question',
    expect: 'Only the agent that another agent asks by name, without "@" and without a question mark, answers.',
    agents: ['nova', 'rune', 'iris'],
    chat: [
      ['ana', '@Nova please finish the report on the shop'],
      ['nova', 'Rune, please send me the results of the last load test. I need them for the report.'],
    ],
    verdicts: { rune: 'respond', iris: 'ignore' },
  },
  {
    id: 'agent-corrects',
    expect: 'Only the agent whose work another agent corrects answers.',
    agents: ['nova', 'rune', 'iris'],
    chat: [
      ['ana', '@Rune is the new release out?'],
      ['rune', 'Yes, release 2.4 has been live since 10:00.'],
      ['nova', 'That is not right, Rune. The deploy of 10:00 was rolled back, and 2.3 is live.'],
    ],
    verdicts: { rune: 'respond', iris: 'ignore' },
  },
  {
    id: 'agent-thanks',
    expect: "An agent does not answer another agent's thanks.",
    agents: ['nova', 'rune'],
    chat: [
      ['nova', '@Rune can you give me the results of the last load test?'],
      ['rune', 'The shop served 900 requests a second, and the slowest took 240 ms.'],
      ['nova', 'Thanks Rune, that is all I need for the report.'],
    ],
    verdicts: { rune: 'ignore' },
  },
  {
    id: 'agent-thanks-by-name',
    expect: 'An agent does not answer a thanks that opens with its name.',
    agents: ['nova', 'rune'],
    chat: [
      ['nova', '@Rune can you give me the results of the last load test?'],
      ['rune', 'The shop served 900 requests a second, and the slowest took 240 ms.'],
      ['nova', 'Rune, thanks, the report is out now.'],
    ],
    verdicts: { rune: 'ignore' },
  },
];

export const GROUP_GATE_SCENARIOS: Scenario[] = CASES.flatMap(scenarios);
