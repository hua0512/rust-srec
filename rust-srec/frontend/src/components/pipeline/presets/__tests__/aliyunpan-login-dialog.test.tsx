import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { renderWithProviders } from '@/test/render';
import { AliyunPanLoginDialog } from '../processors/aliyunpan-login-dialog';

const startMock = vi.fn();
const completeMock = vi.fn();
const cancelMock = vi.fn();

vi.mock('@/server/functions/aliyunpan', () => ({
  startAliyunPanLogin: (...args: unknown[]) => startMock(...args),
  completeAliyunPanLogin: (...args: unknown[]) => completeMock(...args),
  cancelAliyunPanLogin: (...args: unknown[]) => cancelMock(...args),
}));

describe('AliyunPanLoginDialog', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    cancelMock.mockResolvedValue({ cancelled: true });
  });

  it('starts an OAuth session on open and cancels it if closed before completion', async () => {
    startMock.mockResolvedValue({
      session_id: 'sess-1',
      auth_url: 'https://openapi.alipan.com/oauth/authorize?client_id=test',
      expires_at_ms: Date.now() + 300_000,
    });

    const onOpenChange = vi.fn();
    const { rerender } = renderWithProviders(
      <AliyunPanLoginDialog open onOpenChange={onOpenChange} />,
    );

    const urlInput = await screen.findByLabelText('Authorization link');
    expect(urlInput).toHaveValue(
      'https://openapi.alipan.com/oauth/authorize?client_id=test',
    );
    expect(
      screen.getByRole('link', { name: /Open authorization page/i }),
    ).toHaveAttribute(
      'href',
      'https://openapi.alipan.com/oauth/authorize?client_id=test',
    );

    rerender(<AliyunPanLoginDialog open={false} onOpenChange={onOpenChange} />);

    await waitFor(() =>
      expect(cancelMock).toHaveBeenCalledWith({
        data: { session_id: 'sess-1' },
      }),
    );
  });

  it('completes login without cancelling the finished session', async () => {
    startMock.mockResolvedValue({
      session_id: 'sess-2',
      auth_url: 'https://openapi.alipan.com/oauth/authorize?client_id=test2',
      expires_at_ms: Date.now() + 300_000,
    });
    completeMock.mockResolvedValue({
      success: true,
      user_id: 'u1',
      nickname: 'Alice',
      active_drive_id: 'd1',
      drives: [],
      message: 'ok',
    });

    const onOpenChange = vi.fn();
    const { rerender, unmount } = renderWithProviders(
      <AliyunPanLoginDialog open onOpenChange={onOpenChange} />,
    );

    await screen.findByLabelText('Authorization link');
    fireEvent.click(screen.getByRole('button', { name: 'Complete login' }));

    await waitFor(() =>
      expect(completeMock).toHaveBeenCalledWith({
        data: { session_id: 'sess-2' },
      }),
    );
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));

    // Closing and unmounting after completion must not fire a cancel for the finished session.
    rerender(<AliyunPanLoginDialog open={false} onOpenChange={onOpenChange} />);
    unmount();
    expect(cancelMock).not.toHaveBeenCalled();
  });

  it('cancels a late start response when closed before the request finishes', async () => {
    let resolveStart!: (value: {
      session_id: string;
      auth_url: string;
      expires_at_ms: number;
    }) => void;
    startMock.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveStart = resolve;
        }),
    );

    const onOpenChange = vi.fn();
    const { rerender } = renderWithProviders(
      <AliyunPanLoginDialog open onOpenChange={onOpenChange} />,
    );

    await waitFor(() => expect(startMock).toHaveBeenCalledTimes(1));
    rerender(<AliyunPanLoginDialog open={false} onOpenChange={onOpenChange} />);

    resolveStart({
      session_id: 'sess-late',
      auth_url: 'https://openapi.alipan.com/oauth/authorize?client_id=late',
      expires_at_ms: Date.now() + 300_000,
    });

    await waitFor(() =>
      expect(cancelMock).toHaveBeenCalledWith({
        data: { session_id: 'sess-late' },
      }),
    );
  });

  it('ignores stale completion settlement after forced close and reopen', async () => {
    let rejectFirstComplete!: (error: Error) => void;
    startMock
      .mockResolvedValueOnce({
        session_id: 'sess-1',
        auth_url: 'https://openapi.alipan.com/oauth/authorize?client_id=1',
        expires_at_ms: Date.now() + 300_000,
      })
      .mockResolvedValueOnce({
        session_id: 'sess-2',
        auth_url: 'https://openapi.alipan.com/oauth/authorize?client_id=2',
        expires_at_ms: Date.now() + 300_000,
      });
    completeMock.mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectFirstComplete = reject;
        }),
    );

    const onOpenChange = vi.fn();
    const { rerender } = renderWithProviders(
      <AliyunPanLoginDialog open onOpenChange={onOpenChange} />,
    );

    await screen.findByLabelText('Authorization link');
    fireEvent.click(screen.getByRole('button', { name: 'Complete login' }));
    await waitFor(() => expect(completeMock).toHaveBeenCalledTimes(1));

    // Pressing Escape while completion is pending must not dismiss the dialog.
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(onOpenChange).not.toHaveBeenCalled();

    // If the parent forces close + reopen, sess-1's late failure must not clobber sess-2.
    rerender(<AliyunPanLoginDialog open={false} onOpenChange={onOpenChange} />);
    rerender(<AliyunPanLoginDialog open onOpenChange={onOpenChange} />);

    await waitFor(() =>
      expect(screen.getByLabelText('Authorization link')).toHaveValue(
        'https://openapi.alipan.com/oauth/authorize?client_id=2',
      ),
    );

    await act(async () => {
      rejectFirstComplete(new Error('stale sess-1 failure'));
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(screen.getByLabelText('Authorization link')).toHaveValue(
      'https://openapi.alipan.com/oauth/authorize?client_id=2',
    );

    // Closing now still cancels sess-2 cleanly (not leaked on the backend).
    rerender(<AliyunPanLoginDialog open={false} onOpenChange={onOpenChange} />);
    await waitFor(() =>
      expect(cancelMock).toHaveBeenCalledWith({
        data: { session_id: 'sess-2' },
      }),
    );
  });
});
