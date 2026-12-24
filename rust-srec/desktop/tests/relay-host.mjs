#!/usr/bin/env node
// Runs the real backend process and passes everything on. Lines written to the
// socket reach the shell as if the backend had sent them, for events a test
// cannot cause otherwise.
import { spawn } from 'node:child_process';
import net from 'node:net';

const { RELAY_TARGET, RELAY_SOCKET } = process.env;
const host = spawn(RELAY_TARGET, process.argv.slice(2), {
  stdio: ['pipe', 'pipe', 'inherit'],
});
process.stdin.pipe(host.stdin);
host.stdout.pipe(process.stdout);
host.on('exit', (code) => process.exit(code ?? 1));
net
  .createServer((client) => client.pipe(process.stdout, { end: false }))
  .listen(RELAY_SOCKET)
  .unref();
