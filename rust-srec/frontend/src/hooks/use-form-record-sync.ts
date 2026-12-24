import { useEffect, useRef } from 'react';
import type { FieldValues, UseFormReturn } from 'react-hook-form';

type Fields = Record<string, unknown>;

function isFields(value: unknown): value is Fields {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** The keys that name the variant of a tagged union, whose other keys only fit that variant. */
const TAGS = ['kind', 'mode', 'type'];

function isMergeable(value: unknown): value is Fields {
  return isFields(value) && !TAGS.some((tag) => typeof value[tag] === 'string');
}

/** Deep equality in which a key holding `undefined` is the same as no key. */
function sameValue(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((item, i) => sameValue(item, b[i]));
  }
  if (!isFields(a) || !isFields(b)) return false;
  return [...new Set([...Object.keys(a), ...Object.keys(b)])].every((key) =>
    sameValue(a[key], b[key]),
  );
}

/**
 * `next` with every edit that turned `loaded` into `edited` made again. Groups are merged field by
 * field; a list or a tagged union is one value, since a mix of two of them can be neither.
 */
function reapplyEdits(loaded: unknown, edited: unknown, next: unknown) {
  if (!isMergeable(edited) || !isMergeable(next)) return edited;
  const loadedFields = isFields(loaded) ? loaded : {};
  const merged: Fields = { ...next };
  for (const key of Object.keys({ ...loadedFields, ...edited })) {
    if (sameValue(edited[key], loadedFields[key])) continue;
    if (key in edited) {
      merged[key] = reapplyEdits(loadedFields[key], edited[key], next[key]);
    } else {
      delete merged[key];
    }
  }
  return merged;
}

/** Fills `form` with `values`, keeping the edits made since it held `loaded`. */
function fillAround<
  TFieldValues extends FieldValues,
  TContext,
  TTransformedValues,
>(
  form: UseFormReturn<TFieldValues, TContext, TTransformedValues>,
  loaded: unknown,
  values: TFieldValues,
) {
  const merged = reapplyEdits(loaded, form.getValues(), values) as TFieldValues;
  if (sameValue(merged, values)) {
    form.reset(values);
    return;
  }
  // Two steps, because `keepDirtyValues` goes by `dirtyFields`, which misses edits below a
  // `null` group and keys no field is registered for.
  form.resetDefaultValues(values);
  form.reset(merged, {
    keepDefaultValues: true,
    // A field registered anew takes the default for a value the user cleared to `undefined`.
    keepFieldsRef: true,
    keepErrors: true,
    keepTouched: true,
    keepIsSubmitted: true,
    keepSubmitCount: true,
  });
}

/**
 * Call when a form is submitted, and the function it returns with the values of the saved record.
 *
 * The form then holds no edits, also when the save left the record as it was, except those made
 * while the save was under way.
 */
export function startSave<
  TFieldValues extends FieldValues,
  TContext,
  TTransformedValues,
>(form: UseFormReturn<TFieldValues, TContext, TTransformedValues>) {
  // Copied, because the form changes nested values in place.
  const submitted = structuredClone(form.getValues());
  return (saved: TFieldValues) => fillAround(form, submitted, saved);
}

/**
 * Keeps a form in step with the stored record it edits.
 *
 * Another `recordId` fills the form from `values`. Newer `values` of the same record replace what
 * the user has not edited; edited fields keep the user's value and stay unsaved changes, measured
 * against the newer record. Pass the same `values` object until the record changes, and start the
 * form from it (`defaultValues`). See `startSave` for what to do on a save.
 */
export function useFormRecordSync<
  TFieldValues extends FieldValues,
  TContext,
  TTransformedValues,
>(
  form: UseFormReturn<TFieldValues, TContext, TTransformedValues>,
  recordId: string | undefined,
  values: TFieldValues,
): void {
  const filledId = useRef(recordId);

  useEffect(() => {
    if (filledId.current !== recordId) {
      filledId.current = recordId;
      form.reset(values);
      return;
    }
    // What the form was last filled with, by this hook or by a reset after a save.
    const loaded = form.formState.defaultValues;
    if (sameValue(loaded, values)) return;
    fillAround(form, loaded, values);
  }, [form, recordId, values]);
}
