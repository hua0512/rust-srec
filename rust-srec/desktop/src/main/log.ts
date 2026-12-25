import fs from 'node:fs';
import path from 'node:path';
import { format } from 'node:util';

/** The file is moved aside at the next start once it is larger than this. */
const LOG_LIMIT_BYTES = 1024 * 1024;

let file: string | null = null;

/** Keeps the shell's problems in `folder`, next to the backend's logs. */
export function startLog(folder: string): void {
  const target = path.join(folder, 'desktop.log');
  try {
    fs.mkdirSync(folder, { recursive: true });
    const size = fs.statSync(target, { throwIfNoEntry: false })?.size ?? 0;
    if (size > LOG_LIMIT_BYTES) fs.renameSync(target, `${target}.old`);
    file = target;
  } catch (error) {
    logProblem('Cannot write a log file:', error);
  }
}

/** Never pass a link: license links carry their token. */
export function logProblem(message: string, detail?: unknown): void {
  const text = detail === undefined ? message : format(message, detail);
  console.error(text);
  if (!file) return;
  try {
    fs.appendFileSync(file, `${new Date().toISOString()} ${text}\n`);
  } catch {
    // It was already printed, and there is no better place to say so.
  }
}
