import { Wrench } from 'lucide-react';
import { Trans } from '@lingui/react/macro';
import { useLingui } from '@lingui/react';
import type { ValidationIssue } from '@/api/schemas';
import { Callout } from '@/components/shared/callout';
import { toolName } from './issue-text';

/** The tools a stage's steps need but the server cannot find, rolled up from validation. */
export function MissingToolsBanner({ issues }: { issues: ValidationIssue[] }) {
  const tools = [
    ...new Set(
      issues
        .filter((issue) => issue.code === 'tool_not_found')
        .map((issue) => issue.params?.tool)
        .filter((tool): tool is string => !!tool),
    ),
  ];
  return tools.length > 0 ? <MissingToolsCallout tools={tools} /> : null;
}

function MissingToolsCallout({ tools }: { tools: string[] }) {
  const { i18n } = useLingui();
  const list = new Intl.ListFormat(i18n.locale).format(tools.map(toolName));

  return (
    <Callout
      tone="warning"
      icon={Wrench}
      title={<Trans>Not found on the server: {list}</Trans>}
    >
      <Trans>
        Steps here that need it will fail until it is installed or its path is
        set in the action's settings.
      </Trans>
    </Callout>
  );
}
