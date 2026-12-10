import { motion } from 'motion/react';
import { SessionCard } from './session-card';
import type { Session } from '@/api/schemas/session';
import { containerVariants, itemVariants } from '@/lib/animation';
import { COMPACT_CARD_GRID } from '@/lib/grid';
import { cn } from '@/lib/utils';

interface SessionListProps {
  sessions: Session[];
  /** Access token the backend expects on thumbnail requests. */
  token?: string;
  selectionMode?: boolean;
  selectedIds?: Set<string>;
  onSelectionChange?: (id: string, selected: boolean) => void;
}

const GRID = cn(COMPACT_CARD_GRID, 'gap-4');

export function SessionList({
  sessions,
  token,
  selectionMode,
  selectedIds,
  onSelectionChange,
}: SessionListProps) {
  return (
    <motion.div
      key="list"
      className={GRID}
      variants={containerVariants}
      initial="hidden"
      animate="visible"
      exit="exit"
    >
      {sessions.map((session) => (
        <motion.div key={session.id} variants={itemVariants}>
          <SessionCard
            session={session}
            token={token}
            selectionMode={selectionMode}
            isSelected={selectedIds?.has(session.id)}
            onSelectChange={onSelectionChange}
          />
        </motion.div>
      ))}
    </motion.div>
  );
}
