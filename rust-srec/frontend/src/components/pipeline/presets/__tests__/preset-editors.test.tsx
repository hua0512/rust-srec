import { fireEvent, screen, waitFor, within } from '@testing-library/react';

import type { DagStepDefinition, JobPreset } from '@/api/schemas';
import { StepConfigDialog } from '@/components/pipeline/workflows/step-config-dialog';
import { PresetEditor } from '../preset-editor';
import { connectCloudDrive2 } from '@/server/functions/clouddrive2';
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
vi.mock('@/server/functions/clouddrive2', () => ({
  getCloudDrive2Status: vi.fn(async () => ({
    configured: false,
    server_url: null,
    status: null,
  })),
  connectCloudDrive2: vi.fn(),
  disconnectCloudDrive2: vi.fn(),
}));
vi.mock('@/server/functions/openlist', () => ({
  getOpenListStatus: vi.fn(async () => ({
    configured: false,
    server_url: null,
    state: null,
    error: null,
  })),
  connectOpenList: vi.fn(),
  disconnectOpenList: vi.fn(),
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

function openPresetDetails(editor: Editor) {
  if (editor !== 'preset') return;
  const trigger = screen.queryByRole('button', { name: /Details/i });
  if (trigger && trigger.getAttribute('aria-expanded') !== 'true') {
    fireEvent.click(trigger);
  }
}

function makePresetDirty(editor: Editor) {
  if (editor === 'preset') {
    openPresetDetails(editor);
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

  it('chooses the files to run on and keeps the choice when the mode changes', async () => {
    const { onSave } = renderEditor(editor, {
      command: 'ffmpeg -version',
      input_kinds: ['video'],
    });
    const choice = (name: string) => screen.getByRole('button', { name });
    const save = async (config: Record<string, unknown>) => {
      fireEvent.click(choice('Save Changes'));
      await waitFor(() => expect(onSave).toHaveBeenLastCalledWith(config));
    };
    expect(choice('Videos')).toHaveAttribute('aria-pressed', 'true');
    expect(choice('All files')).toHaveAttribute('aria-pressed', 'false');

    fireEvent.click(choice('Audio'));
    await selectMode('Program and arguments');
    fireEvent.change(screen.getByRole('textbox', { name: 'Program' }), {
      target: { value: 'ffprobe' },
    });
    await save({
      program: 'ffprobe',
      args: [],
      input_kinds: ['video', 'audio'],
    });

    fireEvent.click(choice('All files'));
    expect(choice('Videos')).toHaveAttribute('aria-pressed', 'false');
    await save({ program: 'ffprobe', args: [] });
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
  it('keeps unsaved edits when the same preset is read again, but not when another one opens', async () => {
    const preset: JobPreset = {
      id: 'one',
      name: 'One',
      processor: 'execute',
      config: { command: 'true' },
      created_at: '2026-01-01T00:00:00Z',
      updated_at: '2026-01-01T00:00:00Z',
    };
    const renderContent = (initialData: JobPreset) => (
      <PresetEditor
        initialData={initialData}
        title="Edit preset"
        onSubmit={vi.fn()}
      />
    );
    const { rerender } = renderWithProviders(renderContent(preset));
    openPresetDetails('preset');
    const name = () => screen.findByRole('textbox', { name: 'Name' });
    fireEvent.change(await name(), { target: { value: 'Edited' } });
    expect(
      await screen.findByRole('button', { name: 'Save Changes' }),
    ).toBeInTheDocument();

    rerender(renderContent({ ...preset, updated_at: '2026-01-02T00:00:00Z' }));
    expect(await name()).toHaveValue('Edited');

    rerender(renderContent({ ...preset, id: 'two', name: 'Two' }));
    expect(await name()).toHaveValue('Two');
    await waitFor(() =>
      expect(
        screen.queryByRole('button', { name: 'Save Changes' }),
      ).not.toBeInTheDocument(),
    );
  });

  // A saved config holds only what was set: optional fields left blank are absent. The remux
  // and merge ones also keep Web Optimize on for a container it does not apply to.
  it.each<[string, Record<string, unknown>]>([
    ['remux', { format: 'mkv', faststart: true }],
    ['merge', { format: 'mkv', faststart: true }],
    ['rclone', {}],
    ['rship', {}],
    ['baidupcs', {}],
    ['aliyunpan', {}],
    ['clouddrive2', { destination_root: '/115/Recordings' }],
    ['thumbnail', {}],
    ['audio_extract', {}],
    ['compression', {}],
    ['copy_move', { destination: '/archive' }],
    ['strm', { destination: '/media/strm', content: '/mnt/cloud/{filename}' }],
    ['delete', {}],
    ['metadata', {}],
    ['execute', { command: 'true' }],
    ['danmaku_factory', {}],
    ['ass_burnin', {}],
  ])(
    'has no unsaved changes once an edit to a saved %s preset is undone',
    async (processor, config) => {
      renderEditor('preset', config, processor);
      openPresetDetails('preset');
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

  it('re-expands a collapsed invalid disclosure on repeated submit attempts', async () => {
    const { onSave } = renderEditor(
      editor,
      {
        destination_root: 'gdrive:archive',
        transfers: 0,
      },
      'rship',
    );

    await screen.findByRole('textbox', { name: 'Destination Root' });
    const throughputTrigger = screen.getByRole('button', {
      name: /Throughput/i,
    });
    expect(throughputTrigger).toHaveAttribute('aria-expanded', 'false');

    makePresetDirty(editor);
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    await waitFor(() => {
      expect(throughputTrigger).toHaveAttribute('aria-invalid', 'true');
      expect(throughputTrigger).toHaveAttribute('aria-expanded', 'true');
    });

    // Manually collapse the invalid disclosure and submit again; it must re-expand.
    fireEvent.click(throughputTrigger);
    await waitFor(() =>
      expect(throughputTrigger).toHaveAttribute('aria-expanded', 'false'),
    );
    fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

    await waitFor(() =>
      expect(throughputTrigger).toHaveAttribute('aria-expanded', 'true'),
    );
    expect(onSave).not.toHaveBeenCalled();

    if (editor === 'preset') {
      // Metadata errors must also re-expand Details when collapsed between submits.
      const detailsTrigger = screen.getByRole('button', { name: /Details/i });
      openPresetDetails(editor);
      fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), {
        target: { value: '' },
      });
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
      await waitFor(() => {
        expect(detailsTrigger).toHaveAttribute('aria-invalid', 'true');
        expect(detailsTrigger).toHaveAttribute('aria-expanded', 'true');
      });

      fireEvent.click(detailsTrigger);
      await waitFor(() =>
        expect(detailsTrigger).toHaveAttribute('aria-expanded', 'false'),
      );
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
      await waitFor(() =>
        expect(detailsTrigger).toHaveAttribute('aria-expanded', 'true'),
      );
    }
  });
});

describe.each<Editor>(['preset', 'workflow'])(
  'Aliyunpan %s editor',
  (editor) => {
    it('normalizes API null optionals, auto-expands invalid Transfer Tuning, and saves after fix', async () => {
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
      const tuningTrigger = screen.getByRole('button', {
        name: /Transfer Tuning/i,
      });
      const toolTrigger = screen.getByRole('button', {
        name: /Tool Location & Extra Arguments/i,
      });
      expect(tuningTrigger).toHaveAttribute('aria-expanded', 'false');

      makePresetDirty(editor);
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));

      await waitFor(() => {
        expect(tuningTrigger).toHaveAttribute('aria-invalid', 'true');
        expect(tuningTrigger).toHaveAttribute('aria-expanded', 'true');
      });
      expect(toolTrigger).not.toHaveAttribute('aria-invalid', 'true');
      expect(toolTrigger).toHaveAttribute('aria-expanded', 'false');
      expect(onSave).not.toHaveBeenCalled();

      // Fix the invalid field inside the auto-expanded section and verify null optionals normalize cleanly on save.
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
  'CloudDrive2 %s editor',
  (editor) => {
    it('connects on Enter in the card, requires a destination starting with a drive, and saves no connection fields', async () => {
      vi.mocked(connectCloudDrive2).mockClear();
      const { onSave } = renderEditor(
        editor,
        {
          destination_root: '115/Recordings',
          remove_source_after_upload: true,
        },
        'clouddrive2',
      );

      const destination = await screen.findByRole('textbox', {
        name: 'Destination Folder',
      });
      // Enter in the connection card connects. Its default action, which
      // would submit the step form around the card, is prevented.
      fireEvent.change(
        await screen.findByRole('textbox', { name: 'Server URL' }),
        { target: { value: 'http://192.168.1.10:19798' } },
      );
      const token = screen.getByLabelText('API Token');
      fireEvent.change(token, { target: { value: 'secret-token' } });
      expect(fireEvent.keyDown(token, { key: 'Enter' })).toBe(false);
      await waitFor(() => expect(connectCloudDrive2).toHaveBeenCalledTimes(1));
      expect(onSave).not.toHaveBeenCalled();

      // The connection card's inputs live inside the step form.
      fireEvent.change(await screen.findByLabelText('API Token'), {
        target: { value: 'secret-token' },
      });
      makePresetDirty(editor);
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
      await waitFor(() =>
        expect(destination).toHaveAttribute('aria-invalid', 'true'),
      );
      expect(onSave).not.toHaveBeenCalled();

      fireEvent.change(destination, { target: { value: ' /115/Recordings ' } });
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
      await waitFor(() =>
        expect(onSave).toHaveBeenCalledWith({
          destination_root: '/115/Recordings',
          time_anchor: 'job_created',
          max_retries: 3,
          remove_source_after_upload: true,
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

      // Open the Filtering disclosure and toggle an extra block mode chip ('Top') on top of 'REPEAT'.
      fireEvent.click(
        screen.getByRole('button', { name: /Filtering, Paid Events & Stats/i }),
      );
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

    it('switches resolution modes, previews portrait auto layout, and strips default mode on reset', async () => {
      const { onSave } = renderEditor(
        editor,
        {
          resolution_mode: null,
          width: null,
          height: null,
        },
        'danmaku_factory',
      );

      // Default auto mode shows the 16:9 / 9:16 preview switcher and flips canvas dimensions.
      const portraitTab = await screen.findByRole('tab', { name: '9:16' });
      expect(screen.getByText('Auto · 1920×1080')).toBeInTheDocument();
      fireEvent.mouseDown(portraitTab);
      fireEvent.click(portraitTab);
      await waitFor(() =>
        expect(screen.getByText('Auto · 1080×1920')).toBeInTheDocument(),
      );

      // Choosing an explicit mode saves it alongside fallback dimensions.
      await chooseOption(
        screen.getByRole('combobox', { name: 'Canvas Resolution' }),
        'Match video pixel resolution',
      );
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
      await waitFor(() =>
        expect(onSave).toHaveBeenCalledWith(
          expect.objectContaining({ resolution_mode: 'match_video' }),
        ),
      );

      // Switching to Fixed resolution hides the auto preview orientation switcher.
      onSave.mockClear();
      await chooseOption(
        screen.getByRole('combobox', { name: 'Canvas Resolution' }),
        'Fixed resolution',
      );
      await waitFor(() =>
        expect(
          screen.queryByRole('tab', { name: '9:16' }),
        ).not.toBeInTheDocument(),
      );
      expect(screen.getByText('1920×1080')).toBeInTheDocument();

      // Custom canvas dimensions survive applying a visual style preset.
      const widthInput = screen.getByLabelText('Canvas Width');
      const heightInput = screen.getByLabelText('Canvas Height');
      fireEvent.change(widthInput, { target: { value: '1080' } });
      fireEvent.change(heightInput, { target: { value: '1920' } });
      fireEvent.click(
        screen.getByRole('button', { name: /Bilibili Web Style/i }),
      );
      expect(widthInput).toHaveValue(1080);
      expect(heightInput).toHaveValue(1920);

      // Returning resolution_mode to default while custom dimensions remain displays implicit fixed mode.
      await chooseOption(
        screen.getByRole('combobox', { name: 'Canvas Resolution' }),
        'Fixed resolution (from custom width/height)',
      );
      expect(
        screen.getByRole('combobox', { name: 'Canvas Resolution' }),
      ).toHaveTextContent('Fixed resolution (from custom width/height)');

      // Clearing custom dimensions restores auto mode and strips resolution_mode on save.
      fireEvent.change(widthInput, { target: { value: '' } });
      fireEvent.change(heightInput, { target: { value: '' } });
      await waitFor(() =>
        expect(
          screen.getByRole('combobox', { name: 'Canvas Resolution' }),
        ).toHaveTextContent('Auto — match video aspect ratio (default)'),
      );
      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
      await waitFor(() => {
        expect(onSave).toHaveBeenCalledTimes(1);
        const saved = onSave.mock.calls[0]?.[0] as Record<string, unknown>;
        expect(saved.resolution_mode).toBeUndefined();
        expect(saved.width).toBeUndefined();
        expect(saved.height).toBeUndefined();
      });
    });
  },
);

describe('Preset editor filtering, resets, and codec transitions', () => {
  it('filters disclosures by search or modified state, resets text and proxy fields, and discards unsaved edits', async () => {
    renderEditor(
      'preset',
      {
        drive: 'backup',
        destination_root: '/records',
        parallel: 4,
        proxy_route: { kind: 'direct' },
      },
      'aliyunpan',
    );

    const destInput = await screen.findByRole('textbox', {
      name: 'Destination Folder',
    });
    const tuningTrigger = screen.getByRole('button', {
      name: /Transfer Tuning/i,
    });
    const toolTrigger = screen.getByRole('button', {
      name: /Tool Location & Extra Arguments/i,
    });
    expect(tuningTrigger).toHaveAttribute('aria-expanded', 'false');

    // Searching for a field inside a collapsed disclosure auto-expands it and hides unrelated sections.
    const filterInput = screen.getByRole('searchbox', {
      name: 'Filter settings',
    });
    fireEvent.change(filterInput, { target: { value: 'Concurrent Workers' } });

    await waitFor(() =>
      expect(tuningTrigger).toHaveAttribute('aria-expanded', 'true'),
    );
    expect(destInput.closest('section')).toHaveClass('hidden');

    // Unmatched query renders the empty filter state and Clear filters restores everything.
    fireEvent.change(filterInput, { target: { value: 'no-such-setting-xyz' } });
    expect(
      await screen.findByText('No settings match the current filter.'),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Clear filters' }));
    await waitFor(() =>
      expect(tuningTrigger).toHaveAttribute('aria-expanded', 'false'),
    );
    expect(destInput.closest('section')).not.toHaveClass('hidden');

    // Modified only expands disclosures with overrides and hides untouched disclosures.
    const modifiedToggle = screen.getByRole('button', {
      name: /Modified only/i,
    });
    fireEvent.click(modifiedToggle);
    await waitFor(() =>
      expect(tuningTrigger).toHaveAttribute('aria-expanded', 'true'),
    );
    expect(toolTrigger.closest('div.hidden')).toBeInTheDocument();
    fireEvent.click(modifiedToggle);

    // Single-field reset on UploadProxySection clears Direct back to Inherit in the combobox UI.
    const proxyTrigger = screen.getByRole('button', { name: /Proxy/i });
    fireEvent.click(proxyTrigger);
    const proxyCombo = screen.getByRole('combobox', { name: 'Proxy' });
    expect(proxyCombo).toHaveTextContent(/Direct/i);
    const proxyReset = within(
      proxyCombo.closest('[data-slot="form-item"]') as HTMLElement,
    ).getByRole('button', { name: 'Reset' });
    fireEvent.click(proxyReset);
    await waitFor(() => expect(proxyCombo).toHaveTextContent(/Inherit/i));

    // Single-field reset clears Destination Folder to its schema default and enables Save / Discard.
    fireEvent.change(destInput, { target: { value: '/changed' } });
    expect(
      screen.getByRole('button', { name: 'Save Changes' }),
    ).toBeInTheDocument();

    const destReset = within(
      destInput.closest('[data-slot="form-item"]') as HTMLElement,
    ).getByRole('button', { name: 'Reset' });
    fireEvent.click(destReset);
    expect(destInput).toHaveValue('');

    // Discarding restores the initial saved values and clears dirty state.
    fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
    expect(destInput).toHaveValue('/records');
    await waitFor(() => expect(proxyCombo).toHaveTextContent(/Direct/i));
    await waitFor(() =>
      expect(
        screen.queryByRole('button', { name: 'Save Changes' }),
      ).not.toBeInTheDocument(),
    );
  });

  it('switches remux codecs via H.264 recipe, clears trim bounds without saving 0, and exits custom encoder mode on reset', async () => {
    const consoleError = vi
      .spyOn(console, 'error')
      .mockImplementation(() => {});
    try {
      const { onSave } = renderEditor(
        'preset',
        {
          video_codec: 'copy',
          audio_codec: 'copy',
          start_time: 30,
          duration: 60,
        },
        'remux',
      );

      // Clicking H.264 switches from Copy to h264 (mounting Encoding Preset + CRF cleanly)
      // and clears the saved trim bounds in the UI.
      await screen.findByRole('button', { name: 'H.264' });
      fireEvent.click(screen.getByRole('button', { name: 'H.264' }));
      expect(await screen.findByText('Encoding Preset')).toBeInTheDocument();
      expect(
        screen.getByText('CRF (Constant Rate Factor)'),
      ).toBeInTheDocument();
      expect(consoleError).not.toHaveBeenCalled();

      // Open Trimming & Filters: saved values were cleared; typing and clearing Duration omits duration (never 0).
      fireEvent.click(
        screen.getByRole('button', { name: /Trimming & Filters/i }),
      );
      const startInput = screen.getByLabelText('Start Time');
      const durationInput = screen.getByLabelText('Duration');
      expect(startInput).toHaveValue(null);
      expect(durationInput).toHaveValue(null);

      fireEvent.change(durationInput, { target: { value: '15' } });
      expect(durationInput).toHaveValue(15);
      fireEvent.change(durationInput, { target: { value: '' } });
      expect(durationInput).toHaveValue(null);

      // Entering custom encoder mode and clicking single-field Reset exits custom mode cleanly.
      await chooseOption(
        screen.getByRole('combobox', { name: 'Video Codec' }),
        'Custom FFmpeg encoder…',
      );
      const customInput = screen.getByRole('textbox', {
        name: 'Custom FFmpeg encoder',
      });
      fireEvent.change(customInput, { target: { value: 'h264_v4l2m2m' } });
      const codecReset = within(
        customInput.closest('[data-slot="form-item"]') as HTMLElement,
      ).getByRole('button', { name: 'Reset' });
      fireEvent.click(codecReset);
      await waitFor(() =>
        expect(
          screen.queryByRole('textbox', { name: 'Custom FFmpeg encoder' }),
        ).not.toBeInTheDocument(),
      );

      fireEvent.click(screen.getByRole('button', { name: 'Save Changes' }));
      await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
      const saved = onSave.mock.calls[0]?.[0] as Record<string, unknown>;
      expect(saved.video_codec).toBe('copy');
      expect(saved.duration).toBeUndefined();
      expect(saved.start_time).toBeUndefined();
      expect(consoleError).not.toHaveBeenCalled();
    } finally {
      consoleError.mockRestore();
    }
  });
});
