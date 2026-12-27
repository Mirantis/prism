/**
 * A model that follows a script, behind the Anthropic Messages API.
 *
 * The Mac suite tests what the app shows, and the web suite tests what the runtime does with a real model. So here the
 * person's last message chooses the answer, and a run needs no credentials.
 */

import http from 'node:http';
import type { AddressInfo } from 'node:net';

type Block = { type: 'text'; text: string } | { type: 'tool_use'; id: string; name: string; input: unknown };
interface Request {
  model: string;
  messages: Array<{ role: string; content: string | Array<{ type: string; text?: string; name?: string; content?: unknown }> }>;
  tools?: Array<{ name: string }>;
}

export const REPLY = 'The build is green';
export const TITLE = 'State of the build';

const DEPLOYS = {
  root: 'card',
  elements: {
    card: { type: 'Card', props: { title: 'Weekly deploys' }, children: ['text', 'chart', 'table', 'actions'] },
    text: { type: 'Text', props: { text: 'Deploys went up this week.' } },
    chart: {
      type: 'Chart',
      props: { kind: 'bar', title: 'Deploys per day', categories: ['Mon', 'Tue'], series: [{ name: 'Production', values: [4, 7] }] },
    },
    table: { type: 'Table', props: { columns: ['Service', 'Deploys'], rows: [['api', '14'], ['web', '9']] } },
    actions: { type: 'Actions', children: ['send', 'skip'] },
    send: { type: 'Button', props: { label: 'Send report', style: 'primary' } },
    skip: { type: 'Button', props: { label: 'Skip' } },
  },
};

const QUESTION = {
  intro: 'One question first.',
  questions: [
    {
      header: 'Environment',
      text: 'Which environment?',
      options: [{ label: 'Staging' }, { label: 'Production' }],
      recommended: 'Staging',
      multiSelect: false,
    },
  ],
};

export class ScriptedModel {
  /** Requests that hold their answer until `release()`. */
  private held: Array<() => void> = [];
  readonly requests: Request[] = [];

  private constructor(private readonly server: http.Server) {}

  get url(): string {
    return `http://127.0.0.1:${(this.server.address() as AddressInfo).port}/v1`;
  }

  static async start(): Promise<ScriptedModel> {
    const server = http.createServer((req, res) => {
      const parts: Buffer[] = [];
      req.on('data', (part: Buffer) => parts.push(part));
      req.on('end', () => void model.serve(JSON.parse(Buffer.concat(parts).toString()) as Request, res));
    });
    const model = new ScriptedModel(server);
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    return model;
  }

  /** Whether a request waits for `release()`. */
  get isHolding(): boolean {
    return this.held.length > 0;
  }

  /** Lets every answer go that waits. */
  release(): void {
    for (const go of this.held.splice(0)) go();
  }

  stop(): void {
    this.release();
    this.server.closeAllConnections();
    this.server.close();
  }

  private async serve(request: Request, res: http.ServerResponse): Promise<void> {
    this.requests.push(request);
    const [content, stopReason] = await this.answer(request);
    const body = JSON.stringify({
      id: `msg_${this.requests.length}`,
      type: 'message',
      role: 'assistant',
      model: request.model,
      content,
      stop_reason: stopReason,
      stop_sequence: null,
      usage: { input_tokens: 5200, output_tokens: 120, cache_read_input_tokens: 0, cache_creation_input_tokens: 0 },
    });
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(body);
  }

  private async answer(request: Request): Promise<[Block[], string]> {
    const say = (text: string): [Block[], string] => [[{ type: 'text', text }], 'end_turn'];
    const use = (name: string, input: unknown, text?: string): [Block[], string] => [
      [...(text ? [{ type: 'text' as const, text }] : []), { type: 'tool_use', id: `toolu_${this.requests.length}`, name, input }],
      'tool_use',
    ];
    if (!request.tools?.length) return say(TITLE);
    const { text, hasResult } = lastFromPerson(request);
    if (text.includes('also check the tests')) return say('The tests pass too');
    if (text.includes('use the computer')) {
      if (!hasResult) return use('computer_screen', { computer: computerName(text) });
      if (text.includes('and wait')) await new Promise<void>((resolve) => this.held.push(resolve));
      else if (!usedTool(request, 'computer_help')) return use('computer_help', { reason: 'Approve the sign-in on your phone' });
      return say('I am finished with the computer');
    }
    if (hasResult) return say('All 412 tests passed');
    if (text.includes('watch the inbox')) {
      return use('schedule_task', { name: 'Watch the inbox', instruction: 'Tell me who wrote', check: { command: `echo '{"id":"first"}'` } });
    }
    if (text.includes('run the tests')) return use('shell_exec', { command: 'echo 412 tests passed' }, 'I run the tests first.');
    if (text.includes('show the deploys')) return use('show_ui', { text: 'Deploys this week', ui: DEPLOYS, ...DEPLOYS });
    if (text.includes('ask me')) return use('ask_questions', QUESTION);
    if (text.includes('take your time')) {
      await new Promise<void>((resolve) => this.held.push(resolve));
      return use('shell_exec', { command: 'echo done' }, 'I am on it.');
    }
    if (text.includes('Perform your heartbeat check now.')) {
      await new Promise<void>((resolve) => this.held.push(resolve));
      return say('Nothing new.');
    }
    if (text.includes('write a lot')) return say(Array.from({ length: 60 }, (_, n) => `Paragraph ${n + 1} of a long reply.`).join('\n\n'));
    return say(`${REPLY}.\n\n- **412** tests\n- \`npm test\` takes 31 s\n\n\`\`\`ts\nconst total = 412;\n\`\`\``);
  }
}

/** The name in "use the computer Studio". */
function computerName(text: string): string {
  return /use the computer (\w+)/.exec(text)![1]!;
}

/** Whether the model called a tool after the person's last message. */
function usedTool(request: Request, name: string): boolean {
  for (const { role, content } of [...request.messages].reverse()) {
    if (typeof content === 'string') return false;
    if (role === 'assistant' && content.some((block) => block.type === 'tool_use' && block.name === name)) return true;
    if (role === 'user' && content.some((block) => block.type === 'text')) return false;
  }
  return false;
}

/** The newest text of the person, and whether a tool's result came after it. */
function lastFromPerson(request: Request): { text: string; hasResult: boolean } {
  let hasResult = false;
  for (const message of [...request.messages].reverse()) {
    if (message.role !== 'user') continue;
    const blocks = typeof message.content === 'string' ? [{ type: 'text', text: message.content }] : message.content;
    const text = blocks.filter((block) => block.type === 'text').map((block) => block.text ?? '').join('\n');
    hasResult ||= blocks.some((block) => block.type === 'tool_result');
    if (text) return { text, hasResult };
  }
  return { text: '', hasResult };
}
