import { act, renderHook } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import type { DagStepDefinition } from '@/api/schemas';
import { useWorkflowSteps } from '../use-workflow-steps';

const steps: DagStepDefinition[] = [
  {
    id: 'download-0',
    step: { type: 'preset', name: 'download' },
    depends_on: [],
  },
  {
    id: 'remux-1',
    step: { type: 'inline', processor: 'remux', config: {} },
    depends_on: ['download-0'],
  },
  {
    id: 'upload-2',
    step: { type: 'workflow', name: 'upload' },
    depends_on: ['remux-1'],
  },
];

function setup(initialSteps: DagStepDefinition[] = steps) {
  const onChange = vi.fn();
  const { rerender, result } = renderHook(
    (props: { steps: DagStepDefinition[] }) =>
      useWorkflowSteps({ steps: props.steps, onChange }),
    { initialProps: { steps: initialSteps } },
  );
  return { onChange, rerender, result };
}

describe('useWorkflowSteps', () => {
  it('appends a selected step after the last one', () => {
    const { onChange, result } = setup();

    act(() => result.current.selectStep({ type: 'preset', name: 'notify' }));

    expect(onChange).toHaveBeenCalledWith([
      ...steps,
      {
        id: 'notify-3',
        step: { type: 'preset', name: 'notify' },
        depends_on: ['upload-2'],
      },
    ]);
  });

  it('adds after the step that runs last, wherever that one is stored', () => {
    const { onChange, result } = setup([steps[2], steps[0], steps[1]]);

    act(() => result.current.selectStep({ type: 'preset', name: 'notify' }));

    expect(onChange.mock.calls[0][0].at(-1).depends_on).toEqual(['upload-2']);
  });

  it('runs the steps in the order they were dragged into', () => {
    const { onChange, result } = setup();

    act(() => result.current.reorder(['remux-1', 'download-0', 'upload-2']));

    expect(onChange).toHaveBeenCalledWith([
      { ...steps[1], depends_on: [] },
      { ...steps[0], depends_on: ['remux-1'] },
      { ...steps[2], depends_on: ['download-0'] },
    ]);
  });

  it('swaps the step being replaced and closes the library', () => {
    const { onChange, result } = setup();

    act(() => result.current.replaceStepById('remux-1'));
    expect(result.current.libraryOpen).toBe(true);
    expect(result.current.selectionMode).toBe('replace');

    act(() => result.current.selectStep({ type: 'preset', name: 'notify' }));

    expect(onChange).toHaveBeenCalledWith([
      steps[0],
      { ...steps[1], step: { type: 'preset', name: 'notify' } },
      steps[2],
    ]);
    expect(result.current.libraryOpen).toBe(false);
    expect(result.current.selectionMode).toBe('add');
  });

  it('forgets the step being replaced when the library is dismissed', () => {
    const { result } = setup();

    act(() => result.current.replaceStepById('remux-1'));
    act(() => result.current.setLibraryOpen(false));

    expect(result.current.selectionMode).toBe('add');
  });

  it('closes the editor when the edited step is removed and does not reopen it', () => {
    const { rerender, result } = setup();

    act(() => result.current.editStepById('upload-2'));
    rerender({ steps: steps.slice(0, 2) });

    expect(result.current.editingStep).toBeNull();
    expect(result.current.editingIndex).toBe(-1);

    rerender({ steps });

    expect(result.current.editingStep).toBeNull();
    expect(result.current.editingIndex).toBe(-1);
  });
});
