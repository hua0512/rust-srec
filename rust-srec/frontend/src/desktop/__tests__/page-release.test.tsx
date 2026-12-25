import { act, render, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';

import { useBatchSelection } from '@/hooks/use-batch-selection';
import { stubDesktopBridge } from '@/test/desktop-bridge';
import { newQueryClient } from '@/test/render';

import { invokeDesktop } from '../bridge';
import { canReleasePage } from '../page-release';

vi.mock('@/utils/desktop', () => ({ isDesktopBuild: () => true }));

const SESSIONS = '/_authed/_dashboard/sessions/';

function page(routeId = SESSIONS, search: object = {}, status = 'idle') {
  const queryClient = newQueryClient();
  const router = {
    state: { status, matches: [{ routeId, search }] },
    options: { context: { queryClient } },
  } as unknown as Parameters<typeof canReleasePage>[0];
  return { queryClient, canRelease: () => canReleasePage(router) };
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('whether the shell may end the hidden page', () => {
  it('allows it for a list whose search is part of its address', () => {
    render(
      <>
        <input type="search" defaultValue="night" />
        <input type="checkbox" value="on" defaultChecked />
        <input type="text" />
        <div role="dialog" data-drawer="closed" />
        <div role="dialog" data-state="closed" />
      </>,
    );
    expect(page(SESSIONS, { search: 'night' }).canRelease()).toBe(true);
  });

  it.each([
    ['a form page', '/_authed/_dashboard/pipeline/jobs/new', {}],
    ['the player', '/_authed/_dashboard/player/', {}],
    ['the sign-in page', '/_public/login', {}],
    [
      'the settings of a streamer',
      '/_authed/_dashboard/streamers/$id/',
      { tab: 'settings' },
    ],
  ])('refuses it for %s', (_name, routeId, search) => {
    expect(page(routeId, search).canRelease()).toBe(false);
  });

  it('refuses it while another page is loading', () => {
    expect(page(SESSIONS, {}, 'pending').canRelease()).toBe(false);
  });

  it.each<[string, ReactNode]>([
    ['typed text', <input key="" type="url" defaultValue="https://a.b" />],
    ['a typed paragraph', <textarea key="" defaultValue="draft" />],
    ['a dialog', <div key="" role="dialog" data-state="open" />],
    ['a question', <div key="" role="alertdialog" data-state="open" />],
    ['a native dialog', <dialog key="" open />],
    ['a muted video', <video key="" muted />],
  ])('refuses it for %s until that is gone', (_name, content) => {
    const { canRelease } = page();
    const { unmount } = render(content);
    expect(canRelease()).toBe(false);
    unmount();
    expect(canRelease()).toBe(true);
  });

  it('refuses it while a change is being saved', async () => {
    const { queryClient, canRelease } = page();
    let finish = () => {};
    const saved = new Promise<void>((resolve) => {
      finish = resolve;
    });
    const saving = queryClient
      .getMutationCache()
      .build(queryClient, { mutationFn: () => saved })
      .execute(undefined);
    expect(canRelease()).toBe(false);
    finish();
    await saving;
    expect(canRelease()).toBe(true);
  });

  it('refuses it while the shell works for the page, also if that fails', async () => {
    const { canRelease } = page();
    const { invoke } = stubDesktopBridge();
    let fail = (_error: Error) => {};
    invoke.mockReturnValue(
      new Promise((_resolve, reject) => {
        fail = reject;
      }),
    );
    const picking = invokeDesktop('pick_path');
    expect(canRelease()).toBe(false);
    fail(new Error('gone'));
    await expect(picking).rejects.toThrow('gone');
    expect(canRelease()).toBe(true);
  });

  it('refuses it while rows are selected', () => {
    const { canRelease } = page();
    const { result, unmount } = renderHook(() =>
      useBatchSelection({ pageIds: ['a'], scope: '' }),
    );
    act(() => result.current.selectPage());
    expect(canRelease()).toBe(false);
    unmount();
    expect(canRelease()).toBe(true);
  });
});
