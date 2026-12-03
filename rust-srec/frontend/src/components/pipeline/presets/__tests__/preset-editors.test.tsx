import { fireEvent, screen, waitFor } from '@testing-library/react';

import type { DagStepDefinition, JobPreset } from '@/api/schemas';
import { StepConfigDialog } from '@/components/pipeline/workflows/step-config-dialog';
import { PresetEditor } from '../preset-editor';
import { chooseOption, renderWithProviders } from '@/test/render';

vi.mock('@tanstack/react-router', async () => ({
  Link: (await import('@/test/router')).MockLink,
}));
// The editors render outside a router here, which the navigation guard needs.
vi.mock('@/components/shared/unsaved-changes-guard', () => ({
  UnsavedChangesGuard: () => null,
}));

// Exercise the editors and their actual registry schemas without any backend
// connection or process execution.
vi.mock('@/server/functions/job', () => ({
  listJobPresets: vi.fn(async () => ({ presets: [], total: 0 })),
  createJobPreset: vi.fn(),
}));
vi.mock('@/server/functions/ffmpeg', () => ({
  getFfmpegCapabilities: vi.fn(async () => {
    throw new Error('offline');
  }),
}));

type Editor = 'preset' | 'workflow';

function renderEditor(
  editor: Editor,
  config: Record<string, unknown>,
  processor = 'execute',
) {
  const onSave = vi.fn();
  const renderContent = (nextConfig: Record<string, unknown>) => {
    const preset: JobPreset = {
      id: `${processor}-test`,
      name: `${processor} example`,
      processor,
      config: nextConfig,
      created_at: '2026-01-01T00:00:00Z',
      updated_at: '2026-01-01T00:00:00Z',
    };
    const step: DagStepDefinition = {
      id: `${processor}-test`,
      depends_on: [],
      step: { type: 'inline', processor, config: nextConfig },
    };
    return editor === 'preset' ? (
      <PresetEditor
        initialData={preset}
        title="Edit preset"
        onSubmit={(values) => onSave(values.config)}
      />
    ) : (
      <StepConfigDialog
        open
        onOpenChange={() => {}}
        dagStep={step}
        allSteps={[step]}
        currentStepIndex={0}
        onSave={(values) => {
          if (values.step.type === 'inline') onSave(values.step.config);
        }}
      />
    );
  };
  const result = renderWithProviders(renderContent(config));
  return {
    onSave,
    reload: (nextConfig: Record<string, unknown>) =>
      result.rerender(renderContent(nextConfig)),
  };
}

function selectMode(name: 'Shell command' | 'Program and arguments') {
  return chooseOption(
    screen.getByRole('combobox', { name: 'Execution mode' }),
    name,
  );
}

function makePresetDirty(editor: Editor) {
  if (editor === 'preset') {
    fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), {
      target: { value: 'Edited execute example' },
    });
  }
}

// Each case renders a full editor and queries it by accessible role, which is
// CPU-bound in jsdom: the slowest case takes about 3 s of the default 5 s
// budget in a normal parallel run and times out under any extra load.
vi.setConfig({ testTimeout: 15_000 });

describe.each<Editor>(['preset', 'workflow'])('Execute %s editor', (editor) => {
  it('loads and saves existing program arguments and null scan settings unchanged', async () => {
    const config = {
      program: 'ffmpeg',
      args: ['', '  ', 'a b', '"quoted"', 'first\nsecond', '{inputs_json}'],
      scan_output_dir: null,
      scan_extension: null,
    };
    const { onSave } = renderEditor(editor, config);

    expect(await screen.findByRole('textbox', { name: 'Program' })).toHaveValue(
      'ffmpeg',
    );
    expect(
      screen.queryByRole('textbox', { name: 'Command' }),
    ).not.toBeInTheDocument();
    for (const [index, value] of config.args.entries()) {
      expect(
        screen.getByRole('textbox', { name: `Argument ${index + 1}` }),
      ).toHaveValue(value);
    }
    makePresetDirty(editor);
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => expect(onSave).toHaveBeenCalledWith(config));
  });

  it('keeps legacy shell commands editable without conversion', async () => {
    const config = {
      command: 'ffmpeg -i "{input}" -c copy "{output}"',
      scan_output_dir: '/output',
      scan_extension: 'mkv',
    };
    const { onSave } = renderEditor(editor, config);

    expect(await screen.findByRole('textbox', { name: 'Command' })).toHaveValue(
      config.command,
    );
    expect(
      screen.queryByRole('textbox', { name: 'Program' }),
    ).not.toBeInTheDocument();
    makePresetDirty(editor);
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() => expect(onSave).toHaveBeenCalledWith(config));
  });

  it('switches both ways without saving inactive fields or losing scanning settings', async () => {
    const scanning = { scan_output_dir: '/output', scan_extension: 'mp4' };
    const { onSave } = renderEditor(editor, {
      command: 'ffmpeg -version',
      ...scanning,
    });
    await selectMode('Program and arguments');
    fireEvent.change(screen.getByRole('textbox', { name: 'Program' }), {
      target: { value: 'ffprobe' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Add argument' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Argument 1' }), {
      target: { value: '{input}' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() =>
      expect(onSave).toHaveBeenLastCalledWith({
        program: 'ffprobe',
        args: ['{input}'],
        ...scanning,
      }),
    );

    await selectMode('Shell command');
    expect(screen.getByRole('textbox', { name: 'Command' })).toHaveValue('');
    fireEvent.change(screen.getByRole('textbox', { name: 'Command' }), {
      target: { value: 'ffmpeg -version' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() =>
      expect(onSave).toHaveBeenLastCalledWith({
        command: 'ffmpeg -version',
        ...scanning,
      }),
    );
  });

  it('adds and removes argument boxes without trimming or splitting their contents', async () => {
    const { onSave } = renderEditor(editor, {
      program: 'ffmpeg',
      args: ['remove', 'keep'],
    });
    fireEvent.click(screen.getByRole('button', { name: 'Remove argument 1' }));
    fireEvent.click(screen.getByRole('button', { name: 'Add argument' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Argument 2' }), {
      target: { value: '  "one argument"\nnext line  ' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Add argument' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() =>
      expect(onSave).toHaveBeenCalledWith({
        program: 'ffmpeg',
        args: ['keep', '  "one argument"\nnext line  ', ''],
      }),
    );
  });

  it('places a non-string argument error on its own box and saves after correction', async () => {
    const { onSave } = renderEditor(editor, {
      program: 'ffmpeg',
      args: ['-i', 42],
    });
    makePresetDirty(editor);
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    const invalid = screen.getByRole('textbox', { name: 'Argument 2' });
    await waitFor(() =>
      expect(invalid).toHaveAttribute('aria-invalid', 'true'),
    );
    expect(invalid).toHaveAccessibleDescription(/expected string/i);
    expect(screen.getByRole('textbox', { name: 'Argument 1' })).toHaveAttribute(
      'aria-invalid',
      'false',
    );
    expect(onSave).not.toHaveBeenCalled();

    fireEvent.change(invalid, { target: { value: '{input}' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() =>
      expect(onSave).toHaveBeenCalledWith({
        program: 'ffmpeg',
        args: ['-i', '{input}'],
      }),
    );
  });

  it('removes the last argument without restoring its loaded default', async () => {
    const { onSave } = renderEditor(editor, {
      program: 'ffmpeg',
      args: ['{input}'],
    });
    fireEvent.click(screen.getByRole('button', { name: 'Remove argument 1' }));
    expect(
      screen.queryByRole('textbox', { name: 'Argument 1' }),
    ).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() =>
      expect(onSave).toHaveBeenCalledWith({ program: 'ffmpeg', args: [] }),
    );
  });

  it('requires a nonblank program and clears its errors when switching to shell', async () => {
    const { onSave } = renderEditor(editor, { program: 'ffmpeg' });
    fireEvent.change(screen.getByRole('textbox', { name: 'Program' }), {
      target: { value: '  ' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    expect(await screen.findByText('Program is required')).toBeInTheDocument();
    expect(onSave).not.toHaveBeenCalled();
    await selectMode('Shell command');
    expect(screen.queryByText('Program is required')).not.toBeInTheDocument();
    fireEvent.change(screen.getByRole('textbox', { name: 'Command' }), {
      target: { value: 'ffmpeg -version' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
    await waitFor(() =>
      expect(onSave).toHaveBeenCalledWith({ command: 'ffmpeg -version' }),
    );
  });

  it('follows loaded form values when another configuration is opened', async () => {
    const { reload } = renderEditor(editor, {
      program: 'ffmpeg',
      args: ['{input}'],
    });
    expect(await screen.findByRole('textbox', { name: 'Program' })).toHaveValue(
      'ffmpeg',
    );
    reload({ command: 'ffmpeg -version' });
    expect(await screen.findByRole('textbox', { name: 'Command' })).toHaveValue(
      'ffmpeg -version',
    );
    expect(
      screen.queryByRole('textbox', { name: 'Argument 1' }),
    ).not.toBeInTheDocument();
    reload({ program: 'ffprobe', args: [''] });
    expect(await screen.findByRole('textbox', { name: 'Program' })).toHaveValue(
      'ffprobe',
    );
    expect(screen.getByRole('textbox', { name: 'Argument 1' })).toHaveValue('');
  });
});

describe('Preset editor', () => {
  // A saved config holds only what was set: optional fields left blank are absent. The remux
  // and merge ones also keep Web Optimize on for a container it does not apply to.
  it.each<[string, Record<string, unknown>]>([
    ['remux', { format: 'mkv', faststart: true }],
    ['merge', { format: 'mkv', faststart: true }],
    ['rclone', {}],
    ['rship', {}],
    ['baidupcs', {}],
    ['aliyunpan', {}],
    ['thumbnail', {}],
    ['audio_extract', {}],
    ['compression', {}],
    ['copy_move', { destination: '/archive' }],
    ['delete', {}],
    ['metadata', {}],
    ['execute', { command: 'true' }],
    ['danmaku_factory', {}],
    ['ass_burnin', {}],
  ])(
    'has no unsaved changes once an edit to a saved %s preset is undone',
    async (processor, config) => {
      renderEditor('preset', config, processor);
      const name = await screen.findByRole('textbox', { name: 'Name' });
      // The processor form's fields register once its lazily loaded module renders.
      await waitFor(() =>
        expect(
          document.querySelector('[data-slot="skeleton"]'),
        ).not.toBeInTheDocument(),
      );

      fireEvent.change(name, { target: { value: 'Edited' } });
      expect(
        screen.getByRole('button', { name: 'Save Changes' }),
      ).toBeInTheDocument();
      fireEvent.change(name, { target: { value: `${processor} example` } });

      await waitFor(() =>
        expect(
          screen.queryByRole('button', { name: 'Save Changes' }),
        ).not.toBeInTheDocument(),
      );
    },
  );
});

describe.each<Editor>(['preset', 'workflow'])('Rship %s editor', (editor) => {
  it('normalizes API null optionals, keeps tpslimit 0, and drops cleared text overrides', async () => {
    const { onSave } = renderEditor(
      editor,
      {
        binary_path: null,
        destination_root: 'gdrive:archive',
        config_path: null,
        state_dir: null,
        bwlimit: null,
        transfers: null,
        part_concurrency: null,
        chunk_size: null,
        max_buffer_mem: null,
        tpslimit: 0,
        proxy_route: null,
      },
      'rship',
    );

    const destination = await screen.findByRole('textbox', {
      name: 'Destination Root',
    });
    expect(destination).toHaveValue('gdrive:archive');
    fireEvent.change(destination, { target: { value: '   ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    await waitFor(() =>
      expect(onSave).toHaveBeenCalledWith({
        operation: 'copy',
        time_anchor: 'job_created',
        max_retries: 3,
        args: [],
        adaptive: false,
        tpslimit: 0,
        drive_stop_on_upload_limit: false,
        checksum: false,
        strict_source: false,
      }),
    );
  });

  it('flags validation errors on the unmounted Advanced tab so invalid saves are visible', async () => {
    const { onSave } = renderEditor(
      editor,
      {
        destination_root: 'gdrive:archive',
        transfers: 0,
      },
      'rship',
    );

    await screen.findByRole('textbox', { name: 'Destination Root' });
    makePresetDirty(editor);
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    const advancedTab = screen.getByRole('tab', { name: 'Advanced' });
    await waitFor(() =>
      expect(advancedTab).toHaveAttribute('aria-invalid', 'true'),
    );
    expect(onSave).not.toHaveBeenCalled();
  });
});

describe.each<Editor>(['preset', 'workflow'])(
  'Aliyunpan %s editor',
  (editor) => {
    it('normalizes API null optionals and flags out-of-range parallel on the Advanced tab', async () => {
      const { onSave } = renderEditor(
        editor,
        {
          binary_path: null,
          config_dir: null,
          drive: 'backup',
          drive_id: null,
          destination_root: '/records',
          parallel: 25,
          block_size_kb: null,
          timeout_secs: null,
          proxy_route: null,
        },
        'aliyunpan',
      );

      await screen.findByRole('textbox', { name: 'Destination Folder' });
      makePresetDirty(editor);
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

      const generalTab = screen.getByRole('tab', { name: 'General' });
      const advancedTab = screen.getByRole('tab', { name: 'Advanced' });
      await waitFor(() =>
        expect(advancedTab).toHaveAttribute('aria-invalid', 'true'),
      );
      expect(generalTab).not.toHaveAttribute('aria-invalid', 'true');
      expect(onSave).not.toHaveBeenCalled();

      // Fix the invalid Advanced field and verify null optionals normalize cleanly on save.
      fireEvent.mouseDown(advancedTab);
      fireEvent.click(advancedTab);
      const parallelInput = await screen.findByLabelText('Concurrent Workers');
      fireEvent.change(parallelInput, { target: { value: '4' } });
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

      await waitFor(() =>
        expect(onSave).toHaveBeenCalledWith({
          drive: 'backup',
          destination_root: '/records',
          time_anchor: 'job_created',
          policy: 'skip',
          norapid: false,
          parallel: 4,
          max_retries: 3,
          args: [],
          remove_source_after_upload: false,
        }),
      );
    });
  },
);

describe.each<Editor>(['preset', 'workflow'])(
  'DanmakuFactory %s editor',
  (editor) => {
    it('applies one-click visual presets, toggles filter chips, and strips unset overrides on reset', async () => {
      const { onSave } = renderEditor(
        editor,
        {
          binary_path: null,
          font_name: null,
          opacity: null,
        },
        'danmaku_factory',
      );

      const biliPreset = await screen.findByRole('button', {
        name: /Bilibili Web Style/i,
      });
      fireEvent.click(biliPreset);
      expect(biliPreset).toHaveAttribute('aria-pressed', 'true');

      // Toggle an extra block mode chip ('Top') on top of the preset's 'REPEAT'.
      fireEvent.click(screen.getByRole('button', { name: 'Top' }));
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

      await waitFor(() =>
        expect(onSave).toHaveBeenCalledWith({
          args: ['-i', '{input}', '-o', '{output}'],
          extra_args: [],
          overwrite: true,
          verify_output_exists: true,
          prefer_manifest: true,
          passthrough_inputs: true,
          delete_source_xml_on_success: false,
          font_name: 'SimHei',
          font_size: 38,
          bold: true,
          opacity: 204,
          outline: 1,
          shadow: 0,
          display_area: 0.75,
          density: -1,
          block_modes: ['REPEAT', 'TOP'],
          stat_modes: [],
        }),
      );

      // Clicking Soft Default resets all style overrides so they strip cleanly on save.
      onSave.mockClear();
      fireEvent.click(screen.getByRole('button', { name: /Soft Default/i }));
      makePresetDirty(editor);
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

      await waitFor(() =>
        expect(onSave).toHaveBeenCalledWith({
          args: ['-i', '{input}', '-o', '{output}'],
          extra_args: [],
          overwrite: true,
          verify_output_exists: true,
          prefer_manifest: true,
          passthrough_inputs: true,
          delete_source_xml_on_success: false,
          block_modes: [],
          stat_modes: [],
        }),
      );
    });
  },
);
