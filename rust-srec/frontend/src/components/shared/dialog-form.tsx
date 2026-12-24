import type { ComponentProps } from 'react';

/**
 * A `<form>` for use inside a dialog that may be opened from another form.
 *
 * React hands events up the component tree, not the DOM tree, so a submit in a dialog also reaches
 * the form the dialog was opened from, although the dialog renders outside of it. This one keeps
 * its submit to itself.
 */
export function DialogForm({ onSubmit, ...props }: ComponentProps<'form'>) {
  return (
    <form
      {...props}
      onSubmit={(event) => {
        event.stopPropagation();
        onSubmit?.(event);
      }}
    />
  );
}
