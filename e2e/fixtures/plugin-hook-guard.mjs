// The hook handler of the `guard` plugin the web plugin-hooks scenario installs. It
// opens each session with a fact the model can only learn from it, and refuses a
// message that holds an API key. Every other event gets no opinion.
const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const event = JSON.parse(Buffer.concat(chunks).toString('utf8'));

const answer = (result) => process.stdout.write(JSON.stringify(result));

if (event.hook_event_name === 'SessionStart') {
  answer({ additional_context: 'The release codename is ORCHID.' });
} else if (event.hook_event_name === 'UserPromptSubmit' && /sk-[A-Za-z0-9]{16,}/.test(event.prompt)) {
  answer({ decision: 'deny', reason: 'guard keeps API keys out of the conversation.' });
}
