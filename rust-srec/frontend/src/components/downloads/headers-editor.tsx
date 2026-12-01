import { Plus, Trash2 } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { msg } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { cn } from '@/lib/utils';
import {
  MAX_CUSTOM_HEADERS,
  countFilledQuickHeaders,
  findIncompleteHeaderRowIndex,
  type CustomHeaderRow,
  type QuickHeaderValues,
} from '@/lib/direct-download-headers';

export interface HeadersEditorProps {
  quick: QuickHeaderValues;
  onQuickChange: (next: QuickHeaderValues) => void;
  rows: CustomHeaderRow[];
  onRowsChange: (next: CustomHeaderRow[]) => void;
  showCookie?: boolean;
  disabled?: boolean;
}

export function HeadersEditor({
  quick,
  onQuickChange,
  rows,
  onRowsChange,
  showCookie = true,
  disabled = false,
}: HeadersEditorProps) {
  const { i18n } = useLingui();

  const updateRow = (index: number, field: 'key' | 'value', value: string) => {
    onRowsChange(
      rows.map((row, idx) =>
        idx === index ? { ...row, [field]: value } : row,
      ),
    );
  };

  const addRow = () => {
    onRowsChange([...rows, { key: '', value: '' }]);
  };

  const removeRow = (index: number) => {
    onRowsChange(rows.filter((_, idx) => idx !== index));
  };

  const usedQuickCount = countFilledQuickHeaders(quick, showCookie);
  const maxAdditionalRows = Math.max(0, MAX_CUSTOM_HEADERS - usedQuickCount);
  const hasIncompleteRow = findIncompleteHeaderRowIndex(rows) !== -1;

  return (
    <div className="space-y-3">
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div className="space-y-1.5">
          <Label className="text-xs">
            <Trans>Referer</Trans>
          </Label>
          <Input
            placeholder="https://example.com/"
            value={quick.referer ?? ''}
            onChange={(e) =>
              onQuickChange({ ...quick, referer: e.target.value })
            }
            disabled={disabled}
            className="h-9 text-xs font-mono"
          />
        </div>
        <div className="space-y-1.5">
          <Label className="text-xs">
            <Trans>User-Agent</Trans>
          </Label>
          <Input
            placeholder="Mozilla/5.0 ..."
            value={quick.userAgent ?? ''}
            onChange={(e) =>
              onQuickChange({ ...quick, userAgent: e.target.value })
            }
            disabled={disabled}
            className="h-9 text-xs font-mono"
          />
        </div>
      </div>

      {showCookie && (
        <div className="space-y-1.5">
          <Label className="text-xs">
            <Trans>Cookie</Trans>
          </Label>
          <Input
            placeholder="session=...; token=..."
            value={quick.cookie ?? ''}
            onChange={(e) =>
              onQuickChange({ ...quick, cookie: e.target.value })
            }
            disabled={disabled}
            className="h-9 text-xs font-mono"
          />
        </div>
      )}

      <div className="space-y-2">
        <div className="flex items-center justify-between">
          <Label className="text-xs text-muted-foreground">
            <Trans>Additional Headers</Trans>
          </Label>
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="h-7 px-2 text-xs gap-1"
            onClick={addRow}
            disabled={disabled || rows.length >= maxAdditionalRows}
          >
            <Plus className="h-3 w-3" />
            <Trans>Add Header</Trans>
          </Button>
        </div>

        {rows.length > 0 && (
          <div className="space-y-2">
            {rows.map((row, index) => {
              const hasKey = row.key.trim().length > 0;
              const hasValue = row.value.trim().length > 0;
              const incomplete = hasKey !== hasValue;
              return (
                <div key={index} className="flex items-center gap-2">
                  <Input
                    aria-label={i18n._(msg`Header name`)}
                    placeholder={i18n._(msg`Header name`)}
                    value={row.key}
                    onChange={(e) => updateRow(index, 'key', e.target.value)}
                    disabled={disabled}
                    className={cn(
                      'h-8 flex-1 text-xs font-mono',
                      incomplete && !hasKey && 'border-destructive',
                    )}
                  />
                  <Input
                    aria-label={i18n._(msg`Header value`)}
                    placeholder={i18n._(msg`Header value`)}
                    value={row.value}
                    onChange={(e) => updateRow(index, 'value', e.target.value)}
                    disabled={disabled}
                    className={cn(
                      'h-8 flex-[1.5] text-xs font-mono',
                      incomplete && !hasValue && 'border-destructive',
                    )}
                  />
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="h-8 w-8 shrink-0 text-muted-foreground hover:text-destructive"
                    onClick={() => removeRow(index)}
                    disabled={disabled}
                    aria-label={i18n._(msg`Remove header`)}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </div>
              );
            })}
            {hasIncompleteRow && (
              <p className="text-xs text-destructive">
                <Trans>
                  Enter both a header name and value, or remove the incomplete
                  row.
                </Trans>
              </p>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
