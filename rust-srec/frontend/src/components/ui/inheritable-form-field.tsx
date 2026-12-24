import type {
  ControllerProps,
  ControllerRenderProps,
  FieldPath,
  FieldValues,
} from 'react-hook-form';
import { useWatch } from 'react-hook-form';
import { FormField } from './form';

/** What the field stores for `next`, an input's change event or a plain value. */
function storedValue(next: unknown): unknown {
  const value =
    typeof next === 'object' && next !== null && 'target' in next
      ? (next.target as HTMLInputElement).value
      : next;
  return value === undefined || value === '' ? null : value;
}

/**
 * A `FormField` whose value can be left unset, such as a setting a template leaves to the platform.
 *
 * While the field is unset, `field.value` is `null`. `field.onChange` stores `null` for `undefined`
 * and for an emptied text input. `null` is the unset value of every configuration layer; the
 * schemas of the few that take only a missing key drop it.
 *
 * `undefined` cannot stand for "unset" in react-hook-form: a controller shows the value it mounted
 * with in its place, and a field that mounts again, as on returning to a tab, takes the saved value
 * back.
 */
export function InheritableFormField<
  TFieldValues extends FieldValues = FieldValues,
  TName extends FieldPath<TFieldValues> = FieldPath<TFieldValues>,
>({ render, ...props }: ControllerProps<TFieldValues, TName>) {
  // Unlike the controller's own value, this one is `undefined` while the field is.
  const value: unknown = useWatch({ control: props.control, name: props.name });
  return (
    <FormField
      {...props}
      render={(controller) => {
        const { field } = controller;
        return render({
          ...controller,
          field: {
            ...field,
            value: value ?? null,
            onChange: (next: unknown) => field.onChange(storedValue(next)),
          } as ControllerRenderProps<TFieldValues, TName>,
        });
      }}
    />
  );
}
