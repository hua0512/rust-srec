import { CircleDashed, CornerDownRight } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { SkippedInput } from '@/api/schemas';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { skipReasonText } from '@/components/pipeline/skip-reasons';

function fileName(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

/** The inputs a job passed over, each with why and whether it still went on unchanged. */
export function JobSkippedInputsCard({
  inputs,
}: {
  inputs: readonly SkippedInput[];
}) {
  const { i18n } = useLingui();
  if (inputs.length === 0) return null;

  return (
    <Card className="bg-card/40 backdrop-blur-sm border-border/40 shadow-sm">
      <CardHeader className="pb-3">
        <CardTitle className="text-base font-medium flex items-center gap-2">
          <CircleDashed className="h-4 w-4 text-muted-foreground" />
          <Trans>Skipped files</Trans>
        </CardTitle>
        <CardDescription>
          <Trans>Files this step had nothing to do with, and why.</Trans>
        </CardDescription>
      </CardHeader>
      <CardContent>
        <ul className="space-y-2">
          {inputs.map((input) => (
            <li
              key={input.path}
              className="rounded-lg border border-border/40 bg-muted/30 p-3 text-sm"
            >
              <p
                className="font-mono text-xs break-all text-foreground/90"
                title={input.path}
              >
                {fileName(input.path)}
              </p>
              <p className="mt-1 text-muted-foreground">
                {skipReasonText(i18n, input.reason, input.detail)}
              </p>
              {input.passed_on && (
                <p className="mt-1 flex items-center gap-1 text-xs text-muted-foreground/80">
                  <CornerDownRight className="h-3 w-3" />
                  <Trans>Passed on unchanged to the next steps.</Trans>
                </p>
              )}
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}
