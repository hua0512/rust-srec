import { Link } from '@tanstack/react-router';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { Skeleton } from '@/components/ui/skeleton';
import { Trans } from '@lingui/react/macro';
import { plural, t } from '@lingui/core/macro';
import { useLingui } from '@lingui/react';
import { motion, AnimatePresence } from 'motion/react';
import { staggerDelay } from '@/lib/animation';
import { cn } from '@/lib/utils';
import { Server, Clock } from 'lucide-react';
import { ListPagination } from '@/components/shared/list-pagination';
import { ListPanelEmpty } from '@/components/shared/list-panel';
import {
  getStatusConfig,
  getStatusLabel,
  withOutcome,
} from '@/components/pipeline/status-config';
import type { DagSummary } from '@/api/schemas';
import { formatDate } from '@/lib/datetime';

interface JobsTabProps {
  isLoading: boolean;
  /** The workflows of the page on screen. */
  dags: DagSummary[];
  /** Workflows across every page, or `undefined` until the first answer. */
  totalCount: number | undefined;
  /** Zero-based index of the page on screen. */
  pageIndex: number;
  pageSize: number;
  onPageIndexChange: (pageIndex: number) => void;
}

export function JobsTab({
  isLoading,
  dags,
  totalCount,
  pageIndex,
  pageSize,
  onPageIndexChange,
}: JobsTabProps) {
  const { i18n } = useLingui();

  return (
    <motion.div
      initial={{ opacity: 0, y: 10 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ delay: 0.2 }}
    >
      <Card>
        <CardHeader className="border-b border-border/40 pb-4">
          <CardTitle className="text-lg font-semibold flex items-center gap-2">
            <Server className="h-5 w-5 text-primary/70" />
            <Trans>Pipeline Jobs</Trans>
          </CardTitle>
        </CardHeader>
        <CardContent className="p-0">
          {isLoading ? (
            <div className="p-6 space-y-4">
              <Skeleton className="h-12 w-full" />
            </div>
          ) : dags.length === 0 ? (
            <ListPanelEmpty
              icon={Server}
              title={<Trans>No pipeline DAGs found.</Trans>}
            />
          ) : (
            <div className="divide-y divide-border/40">
              <AnimatePresence mode="popLayout">
                {dags.map((dag, index) => (
                  <motion.div
                    key={dag.id}
                    initial={{ opacity: 0, x: -10 }}
                    animate={{ opacity: 1, x: 0 }}
                    transition={{ delay: staggerDelay(index, 0.05) }}
                  >
                    {(() => {
                      const status = withOutcome(dag.status, dag.outcome);
                      const statusConfig = getStatusConfig(status);
                      const nothingToDo = dag.steps_nothing_to_do ?? 0;

                      return (
                        <Link
                          to="/pipeline/executions/$pipelineId"
                          params={{ pipelineId: dag.id }}
                          className="flex flex-col sm:flex-row sm:items-center justify-between p-4 hover:bg-muted/30 transition-colors group gap-4"
                        >
                          <div className="flex items-center gap-4">
                            <Badge
                              variant={statusConfig.badgeVariant}
                              className={cn(
                                'min-w-24 justify-center',
                                statusConfig.bgColor,
                              )}
                            >
                              {getStatusLabel(i18n, status)}
                            </Badge>
                            <div>
                              <p className="font-medium text-sm group-hover:text-primary transition-colors">
                                {dag.name}
                                <span className="text-xs text-muted-foreground font-normal ml-2">
                                  {t(
                                    i18n,
                                  )`${dag.completed_steps}/${plural(dag.total_steps, { one: '# step', other: '# steps' })}`}
                                </span>
                              </p>
                              <p className="text-xs text-muted-foreground font-mono mt-0.5">
                                ID: {dag.id}
                              </p>
                              {nothingToDo > 0 && (
                                <p className="text-xs text-muted-foreground mt-0.5">
                                  {t(
                                    i18n,
                                  )`${plural(nothingToDo, { one: '# step had nothing to do', other: '# steps had nothing to do' })}`}
                                </p>
                              )}
                            </div>
                          </div>
                          <div className="flex flex-wrap items-center gap-x-6 gap-y-2 text-xs md:text-sm text-muted-foreground sm:justify-end">
                            <div className="flex items-center gap-1.5 min-w-max">
                              <Clock className="h-3.5 w-3.5" />
                              {formatDate(
                                i18n.locale,
                                new Date(dag.created_at),
                                {
                                  month: 'short',
                                  day: 'numeric',
                                  hour: 'numeric',
                                  minute: 'numeric',
                                  second: 'numeric',
                                },
                              )}
                            </div>
                            {dag.progress_percent !== undefined && (
                              <div className="font-mono bg-primary/10 text-primary px-2 py-0.5 rounded text-[10px] md:text-xs">
                                {(dag.progress_percent || 0).toFixed(1)}%
                              </div>
                            )}
                          </div>
                        </Link>
                      );
                    })()}
                  </motion.div>
                ))}
              </AnimatePresence>
            </div>
          )}
        </CardContent>
      </Card>
      <ListPagination
        pageIndex={pageIndex}
        pageSize={pageSize}
        totalCount={totalCount}
        onPageIndexChange={onPageIndexChange}
      />
    </motion.div>
  );
}
