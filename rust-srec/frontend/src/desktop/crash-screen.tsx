import { RefreshCw } from 'lucide-react';

import { FirstContent } from './first-content';
import { ProblemPage } from './problem-page';
import { reportLines } from './start-failed';

// The catalogs may be what failed, so this page brings its own texts.
const TEXTS = {
  en: {
    title: 'The window stopped working.',
    lead: 'Recordings go on in the background. Load the window again. If that does not help, restart Rust-Srec.',
    again: 'Load again',
    quit: 'Quit',
    logs: 'Logs',
    copy: 'Copy details',
    copied: 'Copied',
    details: 'Technical details',
    failed: 'That did not work.',
  },
  zh: {
    title: '窗口出错了。',
    lead: '录制仍在后台继续。请重新加载窗口。如果无效，请重启 Rust-Srec。',
    again: '重新加载',
    quit: '退出',
    logs: '日志',
    copy: '复制详情',
    copied: '已复制',
    details: '技术详情',
    failed: '操作未成功。',
  },
};

function crashDetails(error: unknown): string {
  if (!(error instanceof Error)) return String(error);
  return `${error.name}: ${error.message}\n\n${error.stack ?? ''}`.trim();
}

/** The page itself failed. The backend is a process of its own and goes on. */
export function CrashScreen({
  error,
  locale,
}: {
  error: unknown;
  locale: string | undefined;
}) {
  const { title, lead, ...labels } = (locale ?? navigator.language).startsWith(
    'zh',
  )
    ? TEXTS.zh
    : TEXTS.en;
  return (
    <FirstContent>
      <ProblemPage
        state={null}
        title={title}
        lead={lead}
        labels={labels}
        onAgain={() => window.location.reload()}
        details={crashDetails(error)}
        report={reportLines('The page failed')}
        aside={
          <RefreshCw
            className="size-24 text-white/40"
            strokeWidth={1.2}
            aria-hidden="true"
          />
        }
      />
    </FirstContent>
  );
}
