import { fireEvent, screen, waitFor } from '@testing-library/react';
import type { FormEvent, ReactNode } from 'react';
import { SaveAsRecipeDialog } from '../recipes/save-as-recipe-dialog';
import { SaveAsPresetDialog } from '../workflows/save-as-preset-dialog';
import { saveStagesAsRecipe } from '../recipes/use-recipes';
import { createJobPreset } from '@/server/functions/job';
import { renderWithProviders } from '@/test/render';

vi.mock('../recipes/use-recipes', () => ({
  saveStagesAsRecipe: vi.fn(async () => ({ id: 'recipe', name: 'Mine' })),
}));
vi.mock('@/server/functions/job', () => ({
  createJobPreset: vi.fn(async () => ({ id: 'preset', name: 'Mine' })),
}));

describe('dialogs opened from a settings form', () => {
  const dialogs: [string, ReactNode, string, unknown][] = [
    [
      'recipe',
      <SaveAsRecipeDialog
        key="recipe"
        open
        onOpenChange={() => {}}
        stages={{
          segment: [
            {
              id: 'remux',
              step: { type: 'preset', name: 'remux' },
              depends_on: [],
            },
          ],
          paired: [],
          session: [],
        }}
      />,
      'Recipe name',
      saveStagesAsRecipe,
    ],
    [
      'preset',
      <SaveAsPresetDialog
        key="preset"
        draft={{
          processor: 'remux',
          config: {},
          defaultName: '',
          defaultDescription: '',
        }}
        onClose={() => {}}
        onSaved={() => {}}
      />,
      'Preset Name',
      createJobPreset,
    ],
  ];

  it.each(dialogs)('saves the %s only', async (_, dialog, nameLabel, save) => {
    const saveSettings = vi.fn((event: FormEvent) => event.preventDefault());
    renderWithProviders(<form onSubmit={saveSettings}>{dialog}</form>);

    fireEvent.change(await screen.findByLabelText(nameLabel), {
      target: { value: 'Mine' },
    });
    fireEvent.submit(document.querySelector('[role="dialog"] form')!);

    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(saveSettings).not.toHaveBeenCalled();
  });
});
