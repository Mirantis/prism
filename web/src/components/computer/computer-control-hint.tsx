/** The line under a computer's screen that says who has the mouse and keyboard, and how to take or hand them back. */
export function ComputerControlHint({
  agentName,
  computerName,
  controller,
  ownControl,
  anotherController,
}: {
  agentName: string;
  computerName: string;
  controller?: string | null;
  ownControl: boolean;
  anotherController: boolean;
}) {
  return (
    <p className="text-xs leading-relaxed text-muted-foreground">
      {controller === 'local' ? (
        `You’re watching. Somebody at ${computerName} is using it.`
      ) : anotherController ? (
        'You’re watching. Another viewer is using the computer.'
      ) : ownControl ? (
        'You have the mouse and keyboard. Press Esc to hand control back.'
      ) : (
        <>
          Click the screen to take control.{' '}
          <kbd className="rounded border bg-muted px-1 py-0.5 text-[10px]">Esc</kbd> hands it back to {agentName}.
        </>
      )}
    </p>
  );
}
