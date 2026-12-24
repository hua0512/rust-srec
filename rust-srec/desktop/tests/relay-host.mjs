#!/usr/bin/env node
// Runs the real backend process and passes everything on. A line on the socket
// either is an event, which reaches the shell as if the backend had sent it, or
// `{"answer": method, "ok": ...}`, the answer to every later call of that
// method. Each is confirmed with an empty line once it applies.
import { spawn } from 'node:child_process';
import net from 'node:net';
import { createInterface } from 'node:readline';

const { RELAY_TARGET, RELAY_SOCKET } = process.env;
const answers = new Map();
const host = spawn(RELAY_TARGET, process.argv.slice(2), {
  stdio: ['pipe', 'pipe', 'inherit'],
});
const toShell = (line) => process.stdout.write(`${line}\n`);

createInterface({ input: process.stdin })
  .on('line', (line) => {
    const { id, method } = JSON.parse(line);
    if (answers.has(method)) {
      toShell(JSON.stringify({ id, ok: answers.get(method) }));
    } else {
      host.stdin.write(`${line}\n`);
    }
  })
  .on('close', () => host.stdin.end());
createInterface({ input: host.stdout }).on('line', toShell);
// Once its last lines are passed on.
host.on('close', (code) => process.exit(code ?? 1));

net
  .createServer((client) => {
    createInterface({ input: client }).on('line', (line) => {
      const { answer, ok } = JSON.parse(line);
      if (answer) answers.set(answer, ok);
      else toShell(line);
      client.write('\n');
    });
  })
  .listen(RELAY_SOCKET)
  .unref();
