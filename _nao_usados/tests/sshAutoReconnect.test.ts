// Renderer side of DarkHub SSH sessions: flow-control acknowledgements, automatic reconnection after a drop (never
// after a refused login), scrollback kept across a reconnection, and a reason in words for every failure code.
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import {
  openTerminal, startSession, attachOutput, getSshState, cancelAutoReconnect, setAutoReconnect, rememberTypedPassword,
  closePane, statusOfCode, RECONNECT_DELAYS_S, type TermTab
} from '../src/components/ssh/sshStore';
import { sshErrorText } from '../src/components/ssh/ui';
import pt from '../src/i18n/locales/pt-BR/ssh';
import en from '../src/i18n/locales/en-US/ssh';

const handlers: Record<string, (p: any) => void> = {};
const ack = vi.fn();
const connect = vi.fn(async (_p: any) => ({ ok: true }));
const disconnect = vi.fn(async () => ({ ok: true }));
(window as any).darkhub = { ssh: { on: (ch: string, fn: (p: any) => void) => { handlers[ch] = fn; return () => {}; }, ack, connect, disconnect } };

const tabOf = (sessionId: string) => getSshState().tabs.find((t) => t.kind === 'terminal' && t.panes.some((p) => p.sessionId === sessionId)) as TermTab;
const paneOfTab = (tabId: string) => (getSshState().tabs.find((t) => t.id === tabId) as TermTab).panes[0];
const status = (sessionId: string, e: Record<string, unknown>) => handlers['ssh:session:status']({ sessionId, ...e });

beforeEach(() => { vi.useFakeTimers(); ack.mockClear(); connect.mockClear(); setAutoReconnect(true); });
afterEach(() => { vi.useRealTimers(); });

describe('flow control', () => {
  it('acknowledges output at once when no terminal is attached, and only after it is drawn when one is', () => {
    const pane = openTerminal('h1', 'h1');
    handlers['ssh:session:data']({ sessionId: pane.sessionId, data: 'abc' });
    vi.advanceTimersByTime(50);
    expect(ack).toHaveBeenCalledWith(pane.sessionId, 3);

    ack.mockClear();
    const drawn: Array<() => void> = [];
    const { backlog } = attachOutput(pane.sessionId, (_d, done) => { drawn.push(done); });
    expect(backlog).toBe('abc');
    handlers['ssh:session:data']({ sessionId: pane.sessionId, data: 'defgh' });
    vi.advanceTimersByTime(50);
    expect(ack).not.toHaveBeenCalled(); // the terminal has not parsed it yet
    drawn[0]();
    vi.advanceTimersByTime(50);
    expect(ack).toHaveBeenCalledWith(pane.sessionId, 5);
  });

  it('a terminal that throws still acknowledges, so the session never stalls', () => {
    const pane = openTerminal('h1', 'h1');
    attachOutput(pane.sessionId, () => { throw new Error('terminal disposed'); });
    handlers['ssh:session:data']({ sessionId: pane.sessionId, data: 'xy' });
    vi.advanceTimersByTime(50);
    expect(ack).toHaveBeenCalledWith(pane.sessionId, 2);
  });
});

describe('automatic reconnection', () => {
  it('reconnects a session that dropped, keeping the scrollback and the typed password', async () => {
    const pane = openTerminal('h2', 'h2', undefined, undefined, 'first-pw');
    const tab = tabOf(pane.sessionId);
    await startSession(pane, 80, 24);
    status(pane.sessionId, { status: 'connected' });
    handlers['ssh:session:data']({ sessionId: pane.sessionId, data: 'old output' });
    rememberTypedPassword(pane.sessionId, 'typed-later'); // the right one, typed in the in-connection prompt

    status(pane.sessionId, { status: 'error', code: 'CONNECTION_LOST', error: 'read ECONNRESET', wasConnected: true });
    expect(paneOfTab(tab.id)).toMatchObject({ status: 'error', code: 'CONNECTION_LOST', reconnect: { attempt: 1 } });

    vi.advanceTimersByTime(RECONNECT_DELAYS_S[0] * 1000);
    const next = paneOfTab(tab.id);
    expect(next.sessionId).not.toBe(pane.sessionId);
    expect(next).toMatchObject({ status: 'connecting', autoTries: 1 });
    expect(next.reconnect).toBeUndefined();
    expect(attachOutput(next.sessionId, () => {}).backlog).toContain('old output');
    await startSession(next, 80, 24);
    expect(connect.mock.calls.at(-1)![0]).toMatchObject({ sessionId: next.sessionId, password: 'typed-later' });

    // the server is still down: keep trying, a little later each time
    status(next.sessionId, { status: 'error', code: 'CONNECTION_REFUSED', error: 'connect ECONNREFUSED' });
    expect(paneOfTab(tab.id).reconnect).toMatchObject({ attempt: 2 });
    vi.advanceTimersByTime(RECONNECT_DELAYS_S[1] * 1000);
    const third = paneOfTab(tab.id);
    expect(third.autoTries).toBe(2);

    // back: the counter starts over
    status(third.sessionId, { status: 'connected' });
    expect(paneOfTab(tab.id)).toMatchObject({ status: 'connected', autoTries: 0 });
    closePane(tab.id, third.sessionId);
  });

  it('never retries by itself a refused login, a first connection that failed, or a clean exit', () => {
    const a = openTerminal('h3', 'h3');
    status(a.sessionId, { status: 'auth_failed', code: 'AUTH_FAILED' });
    expect(paneOfTab(tabOf(a.sessionId).id).reconnect).toBeUndefined();

    const b = openTerminal('h3', 'h3');
    status(b.sessionId, { status: 'error', code: 'CONNECTION_REFUSED' }); // first try, not a drop
    expect(paneOfTab(tabOf(b.sessionId).id).reconnect).toBeUndefined();

    const c = openTerminal('h3', 'h3');
    status(c.sessionId, { status: 'connected' });
    status(c.sessionId, { status: 'closed', exitCode: 0 });
    expect(paneOfTab(tabOf(c.sessionId).id).reconnect).toBeUndefined();

    // a reconnection that reaches the server but is refused stops the loop
    const d = openTerminal('h3', 'h3');
    const tab = tabOf(d.sessionId);
    status(d.sessionId, { status: 'connected' });
    status(d.sessionId, { status: 'error', code: 'CONNECTION_LOST', wasConnected: true });
    vi.advanceTimersByTime(1000);
    status(paneOfTab(tab.id).sessionId, { status: 'auth_failed', code: 'AUTH_FAILED' });
    expect(paneOfTab(tab.id).reconnect).toBeUndefined();
    vi.advanceTimersByTime(60_000);
    expect(paneOfTab(tab.id).status).toBe('auth_failed');
  });

  it('can be cancelled, and can be turned off in the settings', () => {
    const a = openTerminal('h4', 'h4');
    const tab = tabOf(a.sessionId);
    status(a.sessionId, { status: 'connected' });
    status(a.sessionId, { status: 'error', code: 'CONNECTION_LOST', wasConnected: true });
    expect(paneOfTab(tab.id).reconnect).toBeTruthy();
    cancelAutoReconnect(a.sessionId);
    vi.advanceTimersByTime(60_000);
    expect(paneOfTab(tab.id)).toMatchObject({ sessionId: a.sessionId, status: 'error' });
    expect(paneOfTab(tab.id).reconnect).toBeUndefined();

    setAutoReconnect(false);
    const b = openTerminal('h4', 'h4');
    status(b.sessionId, { status: 'connected' });
    status(b.sessionId, { status: 'error', code: 'CONNECTION_LOST', wasConnected: true });
    expect(paneOfTab(tabOf(b.sessionId).id).reconnect).toBeUndefined();
  });

  it('gives up after the last delay instead of looping forever', () => {
    const a = openTerminal('h5', 'h5');
    const tab = tabOf(a.sessionId);
    status(a.sessionId, { status: 'connected' });
    status(a.sessionId, { status: 'error', code: 'CONNECTION_LOST', wasConnected: true });
    for (const s of RECONNECT_DELAYS_S) {
      vi.advanceTimersByTime(s * 1000);
      status(paneOfTab(tab.id).sessionId, { status: 'error', code: 'CONNECT_TIMEOUT' });
    }
    expect(paneOfTab(tab.id)).toMatchObject({ status: 'error', autoTries: RECONNECT_DELAYS_S.length });
    expect(paneOfTab(tab.id).reconnect).toBeUndefined();
  });
});

describe('failure reasons', () => {
  const codes = ['CONNECTION_REFUSED', 'CONNECT_TIMEOUT', 'HOST_UNREACHABLE', 'DNS_FAILED', 'DNS_TEMPORARY', 'CONNECTION_RESET', 'CLOSED_EARLY', 'HANDSHAKE_TIMEOUT', 'NOT_SSH', 'KEX_FAILED',
    'SERVER_DISCONNECT', 'AUTH_FAILED', 'AUTH_TOO_MANY', 'AUTH_CANCELLED', 'AUTH_CLOSED', 'AUTH_TIMEOUT', 'AGENT_UNAVAILABLE', 'KEY_INVALID', 'HOSTKEY_REJECTED', 'HOSTKEY_MISMATCH', 'JUMP_FAILED',
    'SHELL_TIMEOUT', 'SHELL_FAILED', 'CONNECTION_LOST', 'VAULT_LOCKED', 'NOT_FOUND', 'LIMIT'];

  it.each([['pt-BR', pt], ['en-US', en]] as const)('every code has its own sentence in %s', (_lang, dict) => {
    const t = (key: string, fallback: string) => dict[key] ?? `MISSING ${fallback}`;
    const texts = codes.map((c) => sshErrorText(t, c, { host: 'srv.lan:2222', via: 'bastion', raw: 'raw text' }));
    expect(texts.filter((x) => x.startsWith('MISSING'))).toEqual([]);
    expect(new Set(texts).size).toBe(codes.length);
    expect(texts.every((x) => !/\{[hv]\}/.test(x))).toBe(true);
    expect(sshErrorText(t, 'CONNECTION_REFUSED', { host: 'srv.lan:2222' })).toContain('srv.lan:2222');
    expect(sshErrorText(t, 'JUMP_FAILED', { host: 'db.lan', via: 'bastion' })).toContain('bastion');
  });

  it('an unknown code still says what the system said, never a bare "error"', () => {
    const t = (_k: string, fallback: string) => fallback;
    expect(sshErrorText(t, 'EWHATEVER', { raw: 'socket hang up' })).toContain('socket hang up');
    expect(sshErrorText(t, undefined, { status: 'auth_failed' })).toMatch(/autenticação/);
  });

  it('maps codes to the pane status', () => {
    expect(statusOfCode('AUTH_TOO_MANY')).toBe('auth_failed');
    expect(statusOfCode('HOSTKEY_MISMATCH')).toBe('hostkey_rejected');
    expect(statusOfCode('CONNECTION_REFUSED')).toBe('error');
  });
});
