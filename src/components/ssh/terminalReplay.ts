import type { Terminal } from '@xterm/xterm';

/**
 * Replays a session's scrollback into a fresh terminal and wires its input. Programs ask the terminal questions
 * (cursor position, device attributes); replaying old output asks them again, and xterm answers through onData. Those
 * answers would be typed into the live shell, so nothing is sent until the replay has been parsed.
 */
export function replayAndWire(xt: Pick<Terminal, 'write' | 'onData'>, backlog: string, send: (data: string) => void) {
  let replaying = backlog !== '';
  if (replaying) xt.write(backlog, () => { replaying = false; });
  return xt.onData((d) => { if (!replaying) send(d); });
}
