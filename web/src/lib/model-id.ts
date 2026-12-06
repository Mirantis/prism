/** The model ID format the runtime accepts, so a field can refuse a bad ID before saving. */
export const MODEL_ID_MAX_LEN = 200;
const MODEL_ID_PATTERN = /^[A-Za-z0-9._:\-/]+$/;

export function isValidModelId(id: string): boolean {
  return id.length > 0 && id.length <= MODEL_ID_MAX_LEN && MODEL_ID_PATTERN.test(id);
}

const MODEL_NAME = /claude-(opus|sonnet|haiku)-(\d+)(?:-(\d{1,2})(?:-|$))?/;

/** A model's short name, "Opus 5.5" for any id naming `claude-opus-5-5`; any other id as it is. */
export function modelDisplayName(id: string): string {
  const match = MODEL_NAME.exec(id);
  if (!match) return id;
  const [, family, major, minor] = match;
  const name = family[0].toUpperCase() + family.slice(1);
  return minor ? `${name} ${major}.${minor}` : `${name} ${major}`;
}
