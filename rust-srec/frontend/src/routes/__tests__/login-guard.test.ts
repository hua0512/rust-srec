import type { QueryClient } from '@tanstack/react-query';
import { isRedirect } from '@tanstack/react-router';

import { sessionQueryOptions } from '@/api/session';
import { Route } from '../_public/login';
import { newQueryClient } from '@/test/render';
import { testSession } from '@/test/session';

const checkAuthFnMock = vi.hoisted(() => vi.fn());

vi.mock('@/server/functions/auth', () => ({
  checkAuthFn: checkAuthFnMock,
}));

function runGuard(
  queryClient: QueryClient,
  search: { redirect?: string } = {},
) {
  const beforeLoad = Route.options.beforeLoad as (args: {
    context: { queryClient: QueryClient };
    search: { redirect?: string };
  }) => Promise<unknown>;
  return beforeLoad({ context: { queryClient }, search });
}

type RedirectOptions = {
  to?: string;
  href?: string;
  replace?: boolean;
};

async function redirectOptions(
  promise: Promise<unknown>,
): Promise<RedirectOptions | undefined> {
  try {
    await promise;
  } catch (error) {
    if (isRedirect(error)) {
      return (error as Response & { options: RedirectOptions }).options;
    }
    throw error;
  }
  return undefined;
}

describe('/login guard', () => {
  beforeEach(() => {
    checkAuthFnMock.mockReset();
  });

  it('sends a signed-in visitor to the dashboard', async () => {
    checkAuthFnMock.mockResolvedValue(testSession());

    await expect(
      redirectOptions(runGuard(newQueryClient())),
    ).resolves.toMatchObject({ to: '/dashboard', replace: true });
  });

  it('keeps a visitor who still has to change their password', async () => {
    checkAuthFnMock.mockResolvedValue(
      testSession({ mustChangePassword: true }),
    );

    await expect(
      redirectOptions(runGuard(newQueryClient())),
    ).resolves.toBeUndefined();
  });

  it('re-checks instead of trusting a cached signed-out result', async () => {
    const queryClient = newQueryClient();
    queryClient.setQueryData(sessionQueryOptions.queryKey, null);
    checkAuthFnMock.mockResolvedValue(testSession());

    await expect(redirectOptions(runGuard(queryClient))).resolves.toMatchObject(
      { to: '/dashboard', replace: true },
    );
    expect(checkAuthFnMock).toHaveBeenCalledTimes(1);
  });

  it('preserves a safe redirect via href and falls back to /dashboard for disallowed targets', async () => {
    checkAuthFnMock.mockResolvedValue(testSession());

    const allowed = await redirectOptions(
      runGuard(newQueryClient(), { redirect: '/streamers?page=2' }),
    );
    expect(allowed?.href).toBe('/streamers?page=2');
    expect(allowed?.to).toBeUndefined();
    expect(allowed?.replace).toBe(true);

    await expect(
      redirectOptions(runGuard(newQueryClient(), { redirect: '/logout' })),
    ).resolves.toMatchObject({ to: '/dashboard', replace: true });
  });
});
