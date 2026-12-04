import { fireEvent, screen, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';

import {
  isValidModuleTarget,
  LOG_FILTER_PRESETS,
  matchLogFilterPreset,
  parseLogFilterState,
  serializeLogFilterState,
  validateRawFilterDirective,
} from '@/api/schemas/logging';
import { TooltipProvider } from '@/components/ui/tooltip';
import { chooseOption, renderWithProviders } from '@/test/render';
import { ModuleLogLevelsCard } from '../module-log-levels-card';

const mocks = vi.hoisted(() => ({
  getLoggingConfig: vi.fn(),
  updateLoggingFilter: vi.fn(),
  toast: { info: vi.fn(), success: vi.fn(), error: vi.fn() },
}));

vi.mock('@/server/functions', () => ({
  getLoggingConfig: mocks.getLoggingConfig,
  updateLoggingFilter: mocks.updateLoggingFilter,
}));

vi.mock('@/components/shared/unsaved-changes-guard', () => ({
  UnsavedChangesGuard: () => null,
}));

vi.mock('sonner', () => ({ toast: mocks.toast }));

vi.mock('motion/react', () => ({
  AnimatePresence: ({ children }: PropsWithChildren) => <>{children}</>,
  motion: {
    div: ({
      children,
      className,
    }: PropsWithChildren<{ className?: string }>) => (
      <div className={className}>{children}</div>
    ),
  },
}));

const INITIAL_CONFIG = {
  filter: 'rust_srec=info,sqlx=warn,mesio_engine=debug',
  available_modules: [
    { name: 'rust_srec', description: 'Main application' },
    { name: 'mesio_engine', description: 'Download engine (mesio)' },
    { name: 'sqlx', description: 'Database queries' },
    { name: 'flv', description: 'FLV parser' },
    { name: 'hls', description: 'HLS parser' },
  ],
};

function renderCard() {
  return renderWithProviders(
    <TooltipProvider>
      <ModuleLogLevelsCard />
    </TooltipProvider>,
  );
}

describe('log filter directive parsing and serialization', () => {
  it('preserves bare global levels, normalizes case, deduplicates modules, and keeps span filters intact', () => {
    const parsed = parseLogFilterState(
      'WARN, rust_srec = DEBUG, rust_srec[download{a=1,b=2}]=trace, sqlx=error, rust_srec=info',
    );

    expect(parsed).toEqual({
      defaultLevel: 'warn',
      modules: [
        { module: 'rust_srec', level: 'info' },
        { module: 'sqlx', level: 'error' },
      ],
      extraDirectives: ['rust_srec[download{a=1,b=2}]=trace'],
    });
    expect(serializeLogFilterState(parsed)).toBe(
      'warn,rust_srec=info,sqlx=error,rust_srec[download{a=1,b=2}]=trace',
    );
  });

  it('validates raw directive syntax while allowing span filters', () => {
    expect(validateRawFilterDirective('')).toEqual({ kind: 'empty' });
    expect(validateRawFilterDirective('rust_srec[span=debug')).toEqual({
      kind: 'unbalanced_brackets',
    });
    expect(validateRawFilterDirective('rust_srec=verbose')).toEqual({
      kind: 'invalid_token',
      token: 'rust_srec=verbose',
    });
    expect(
      validateRawFilterDirective(
        'warn,srec_recorder::monitor=debug,rust_srec[download{id=1,k=2}]=trace',
      ),
    ).toBeNull();
  });

  it('matches presets regardless of module order and rejects states with extra rules', () => {
    const reorderedDefault = parseLogFilterState(
      LOG_FILTER_PRESETS.default.split(',').reverse().join(','),
    );
    expect(matchLogFilterPreset(reorderedDefault)).toBe('default');

    const withFallback = parseLogFilterState(
      `warn,${LOG_FILTER_PRESETS.default}`,
    );
    expect(matchLogFilterPreset(withFallback)).toBeNull();
  });

  it('rejects bare log levels and malformed paths as custom module targets', () => {
    expect(isValidModuleTarget('srec_recorder::monitor')).toBe(true);
    expect(isValidModuleTarget('h2')).toBe(true);
    expect(isValidModuleTarget('debug')).toBe(false);
    expect(isValidModuleTarget('rust_srec=debug')).toBe(false);
    expect(isValidModuleTarget('rust_srec::')).toBe(false);
  });
});

describe('ModuleLogLevelsCard', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.getLoggingConfig.mockResolvedValue(INITIAL_CONFIG);
    mocks.updateLoggingFilter.mockImplementation(
      async ({ data }: { data: { filter: string } }) => ({
        ...INITIAL_CONFIG,
        filter: data.filter,
      }),
    );
  });

  it('tracks dirty state accurately, clears when reverted, and saves updated levels', async () => {
    renderCard();

    const trigger = await screen.findByRole('combobox', {
      name: 'Log level for rust_srec',
    });
    expect(
      screen.queryByRole('button', { name: 'Save Changes' }),
    ).not.toBeInTheDocument();

    await chooseOption(trigger, /^Debug/);
    expect(screen.getByRole('button', { name: 'Save Changes' })).toBeEnabled();

    // Reverting back to the original server value clears dirty state.
    await chooseOption(trigger, /^Info/);
    expect(
      screen.queryByRole('button', { name: 'Save Changes' }),
    ).not.toBeInTheDocument();

    await chooseOption(trigger, /^Trace/);
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    await waitFor(() =>
      expect(mocks.updateLoggingFilter).toHaveBeenCalledWith({
        data: { filter: 'rust_srec=trace,sqlx=warn,mesio_engine=debug' },
      }),
    );
  });

  it('prevents saving an empty directive and restores defaults from the empty state', async () => {
    renderCard();

    await screen.findByRole('combobox', { name: 'Log level for rust_srec' });
    fireEvent.click(screen.getByRole('button', { name: 'Remove rust_srec' }));
    fireEvent.click(screen.getByRole('button', { name: 'Remove sqlx' }));
    fireEvent.click(
      screen.getByRole('button', { name: 'Remove mesio_engine' }),
    );

    expect(screen.getByRole('button', { name: 'Save Changes' })).toBeDisabled();

    fireEvent.click(
      screen.getByRole('button', { name: 'Apply default preset' }),
    );
    expect(screen.getByRole('button', { name: 'Save Changes' })).toBeEnabled();
  });

  it('validates raw directive edits and saves directly when valid', async () => {
    renderCard();

    await screen.findByRole('combobox', { name: 'Log level for rust_srec' });
    fireEvent.click(screen.getByRole('button', { name: 'Edit' }));

    const input = screen.getByRole('textbox', { name: 'Filter directive' });
    fireEvent.change(input, { target: { value: 'rust_srec=notalevel' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    expect(screen.getByRole('alert')).toBeInTheDocument();
    expect(mocks.updateLoggingFilter).not.toHaveBeenCalled();

    fireEvent.change(input, {
      target: { value: 'warn,srec_recorder::monitor=debug' },
    });
    // Clicking Save Changes directly commits and validates the raw draft.
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    await waitFor(() =>
      expect(mocks.updateLoggingFilter).toHaveBeenCalledWith({
        data: { filter: 'warn,srec_recorder::monitor=debug' },
      }),
    );
  });
});
