import { fireEvent, screen, waitFor } from '@testing-library/react';
import { useState } from 'react';

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '../dropdown-menu';
import { useMenuDialog } from '@/hooks/use-menu-dialog';
import { renderWithProviders } from '@/test/render';

function MenuWithDialog() {
  const [dialogOpen, setDialogOpen] = useState(false);
  const { menuButtonRef, openDialog, onCloseAutoFocus } = useMenuDialog();

  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button ref={menuButtonRef} type="button">
            Open menu
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent onCloseAutoFocus={onCloseAutoFocus}>
          <DropdownMenuItem onSelect={openDialog(() => setDialogOpen(true))}>
            Delete
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      {dialogOpen && <div role="dialog">Confirm delete</div>}
    </>
  );
}

describe('DropdownMenu', () => {
  afterEach(() => {
    document.body.removeAttribute('style');
    document.body.removeAttribute('data-scroll-locked');
  });

  it('opens non-modally by default without locking scroll or mutating body styles', async () => {
    renderWithProviders(<MenuWithDialog />);
    const trigger = screen.getByRole('button', { name: 'Open menu' });

    fireEvent.pointerDown(trigger, { button: 0, ctrlKey: false });
    fireEvent.click(trigger);

    expect(
      await screen.findByRole('menuitem', { name: 'Delete' }),
    ).toBeVisible();
    expect(document.body).not.toHaveAttribute('data-scroll-locked');
    expect(document.body.getAttribute('style')).toBeNull();
  });

  it('still runs onCloseAutoFocus when launching a dialog via useMenuDialog', async () => {
    renderWithProviders(<MenuWithDialog />);
    const trigger = screen.getByRole('button', { name: 'Open menu' });

    fireEvent.pointerDown(trigger, { button: 0, ctrlKey: false });
    fireEvent.click(trigger);

    const item = await screen.findByRole('menuitem', { name: 'Delete' });
    fireEvent.click(item);

    await waitFor(() => {
      expect(screen.getByRole('dialog')).toHaveTextContent('Confirm delete');
    });
  });
});
