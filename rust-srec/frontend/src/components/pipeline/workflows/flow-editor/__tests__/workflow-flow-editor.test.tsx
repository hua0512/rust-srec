import { fireEvent, waitFor } from '@testing-library/react';
import { useState } from 'react';
import type { DagStepDefinition } from '@/api/schemas';
import { renderWithProviders } from '@/test/render';
import { WorkflowFlowEditor } from '../workflow-flow-editor';

vi.mock('@/server/functions/job', () => ({
  listJobPresets: vi.fn(async () => ({
    presets: [],
    categories: [],
    total: 0,
    limit: 100,
    offset: 0,
  })),
}));

function step(
  id: string,
  processor: string,
  depends_on: string[],
): DagStepDefinition {
  return { id, step: { type: 'inline', processor, config: {} }, depends_on };
}

describe('WorkflowFlowEditor', () => {
  it('removes the selected step on Backspace the way its trash button does', async () => {
    let current: DagStepDefinition[] = [];
    function Editor() {
      const [steps, setSteps] = useState([
        step('remux', 'remux', []),
        step('upload', 'rclone', ['remux']),
        step('cleanup', 'delete', ['upload']),
      ]);
      current = steps;
      return <WorkflowFlowEditor steps={steps} onUpdateSteps={setSteps} />;
    }
    renderWithProviders(<Editor />);

    const deleteWithKeyboard = async (id: string) => {
      const node = `.react-flow__node[data-id="${id}"]`;
      await waitFor(() =>
        expect(document.querySelector(node)).toBeInTheDocument(),
      );
      fireEvent.click(document.querySelector(node)!);
      await waitFor(() =>
        expect(document.querySelector(node)).toHaveClass('selected'),
      );
      fireEvent.keyDown(document.body, { key: 'Backspace', code: 'Backspace' });
      fireEvent.keyUp(document.body, { key: 'Backspace', code: 'Backspace' });
      await waitFor(() =>
        expect(document.querySelector(node)).not.toBeInTheDocument(),
      );
      return current.map(({ id: left, depends_on }) => [left, depends_on]);
    };

    // The step after the removed one takes over what it depended on.
    expect(await deleteWithKeyboard('upload')).toEqual([
      ['remux', []],
      ['cleanup', ['remux']],
    ]);
    expect(await deleteWithKeyboard('cleanup')).toEqual([['remux', []]]);
    // Only the Start edge leads to this one.
    expect(await deleteWithKeyboard('remux')).toEqual([]);
  });
});
