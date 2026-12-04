/** The six agent colours, in the order the pickers show them. */
export const AGENT_ACCENTS = ['coral', 'mint', 'sky', 'lemon', 'lilac', 'peach'] as const;
export type AgentAccent = (typeof AGENT_ACCENTS)[number];

/** The colour fewest agents already wear (ties: picker order), so a new
 *  company does not come out all in one colour. */
export function leastUsedAccent(taken: readonly (string | undefined)[]): AgentAccent {
  const count = new Map<string, number>(AGENT_ACCENTS.map((a) => [a, 0]));
  for (const a of taken) if (a && count.has(a)) count.set(a, count.get(a)! + 1);
  let best: AgentAccent = AGENT_ACCENTS[0];
  for (const a of AGENT_ACCENTS) if (count.get(a)! < count.get(best)!) best = a;
  return best;
}
