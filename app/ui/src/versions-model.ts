/** How far from an edge, in percent, the line leaves a side worth its label. */
export const VISIBLE_LINE = 8;

/** Where the line may go: anywhere its handle can still be taken hold of. */
export const moveLine = (to: number) => Math.min(Math.max(to, 2), 98);
