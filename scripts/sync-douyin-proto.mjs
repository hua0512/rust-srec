#!/usr/bin/env node
// Sync the Douyin chat schema with the one live.douyin.com uses.
//
//   node scripts/sync-douyin-proto.mjs              update crates/platforms/proto/douyin.proto
//   node scripts/sync-douyin-proto.mjs --check      report differences, change nothing
//   node scripts/sync-douyin-proto.mjs --full FILE  save Douyin's entire schema to FILE
//
// The first two cover only the messages and fields that douyin.proto already
// declares, and match them by name. To start using another field, find it in the
// `--full` output, or declare it with any number and type, then sync.
//
// Douyin publishes no .proto files. Its web client loads generated decoders in
// script chunks named `*schema*`, which list each field's name, number and type.
// They are read as text and never executed.

import fs from 'node:fs';
import path from 'node:path';

const SITE = 'https://live.douyin.com/';
const SCHEMA = path.resolve(import.meta.dirname, '../crates/platforms/proto/douyin.proto');
const USER_AGENT =
  'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36';
const REGENERATE =
  "UPDATE_GENERATED_PROTOS=1 cargo nextest run --locked -p platforms-parser --lib -E 'test(generated_protos)'";
const SCALARS = {
  int64String: 'int64',
  uint64String: 'uint64',
  sint64String: 'sint64',
  fixed64String: 'fixed64',
  sfixed64String: 'sfixed64',
};

function die(message) {
  process.stderr.write(`${message}\n`);
  process.exit(1);
}

async function download(url) {
  const response = await fetch(url, {
    headers: { 'user-agent': USER_AGENT },
    signal: AbortSignal.timeout(60_000),
  });
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
  return response.text();
}

function match(text, pattern, what) {
  const found = text.match(pattern);
  if (!found) throw new Error(`${what} not found; live.douyin.com may have changed its build`);
  return found;
}

/** Downloads the schema chunks: `[name, source]` pairs. */
async function downloadChunks() {
  const page = await download(SITE);
  const [runtimeUrl] = match(page, /https:\/\/[^"\s]+\/runtime~client-entry\.\w+\.js/, 'script runtime');
  const runtime = await download(runtimeUrl);
  const [, base] = match(runtime, /\w+\.p="(https:\/\/[^"]+)"/, 'script base URL');
  const [, nameMap, hashMap] = match(
    runtime,
    /return"chunks\/"\+\(\(?(\{[^}]*\})\)?\[\w+\]\|\|\w+\)\+"\."\+\(?(\{[^}]*\})\)?\[\w+\]\+"\.js"/,
    'script chunk list',
  );
  // Number() also reads the minifier's short forms, such as 5e3.
  const entries = (map) => [...map.matchAll(/(\w+):"([^"]*)"/g)].map(([, id, text]) => [Number(id), text]);
  const hashes = new Map(entries(hashMap));
  const names = entries(nameMap).filter(([, name]) => /schema/.test(name));
  if (names.length === 0) throw new Error('no schema chunks listed; live.douyin.com may have changed its build');
  // The `-im` chunks decode live chat, so mergeChunks() gets them first.
  names.sort(([, a], [, b]) => b.endsWith('-im') - a.endsWith('-im') || (a < b ? -1 : 1));
  return Promise.all(
    names.map(async ([id, name]) => [name, await download(`${base}chunks/${name}.${hashes.get(id)}.js`)]),
  );
}

function fieldType(decoder) {
  const reference = decoder.match(/^\w+\.(.+)\.decode$/);
  if (reference) return { message: reference[1] };
  const scalar = decoder.replace(/^\w+\./, '');
  return { scalar: SCALARS[scalar] ?? scalar };
}

/** Reads the decoders in one chunk: message name -> field name -> field. */
function parseChunk(source) {
  const messages = new Map();
  const decoders = [...source.matchAll(/new \w+\.([\w.]+)\(\w+\.\1\.prototype\)/g)];
  for (const [index, decoder] of decoders.entries()) {
    const body = source.slice(decoder.index + decoder[0].length, decoders[index + 1]?.index);
    const fields = new Map();
    // {5:["repeat_count",e.int64String,0], ...}; flags: 1 message, 2 repeated, 4 packable
    for (const [, number, name, type, flags] of body.matchAll(/([\de]+):\["(\w+)",([\w.]+),(\d)\]/g)) {
      fields.set(name, { number: Number(number), repeated: (flags & 2) !== 0, ...fieldType(type) });
    }
    // Map fields are decoded by hand: `if(26===x){`, `if(x>>>3==26){` or `case 26:`,
    // then the key as 1 and the value as 2.
    const maps = body.matchAll(
      /(?:if\((?:\w+>>>3==)?([\de]+)(?:===\w+)?\)\{|case ([\de]+):)\w+\.(\w+)===\w+\.emptyObject&&.*?case 1:\w+=([\w.]+)\(.*?case 2:\w+=([\w.]+)\(/gs,
    );
    let mapCount = 0;
    for (const [, single, listed, name, key, value] of maps) {
      fields.set(name, { number: Number(single ?? listed), key: fieldType(key).scalar, ...fieldType(value) });
      mapCount += 1;
    }
    if (mapCount !== body.split('.emptyObject&&').length - 1) {
      throw new Error(`${decoder[1]}: unrecognised map field; update parseChunk()`);
    }
    messages.set(decoder[1], fields);
  }
  return messages;
}

const sameType = (a, b) =>
  a.scalar === b.scalar && a.message === b.message && a.key === b.key && Boolean(a.repeated) === Boolean(b.repeated);

/**
 * Merges the chunks, which repeat many messages with different sets of fields.
 * The first definition of a field wins.
 */
function mergeChunks(chunks) {
  const schema = new Map();
  const conflicts = [];
  for (const [chunk, source] of chunks) {
    for (const [name, fields] of parseChunk(source)) {
      const merged = schema.get(name) ?? new Map();
      schema.set(name, merged);
      for (const [field, definition] of fields) {
        const known = merged.get(field);
        if (!known) merged.set(field, definition);
        else if (known.number !== definition.number || !sameType(known, definition)) {
          conflicts.push(`${name}.${field} differs in ${chunk}`);
        }
      }
    }
  }
  if (schema.size === 0) throw new Error('the schema chunks contain no decoders; update parseChunk()');
  return { schema, conflicts };
}

// Douyin's `webcast.im` and `webcast.data` packages are outer messages in our
// file, since one .proto file can only have one package.
const capitalize = (text) => text[0].toUpperCase() + text.slice(1);
const toProtoName = (name) => name.split('.').map(capitalize).join('.');

function formatType(field, reference) {
  const type = field.scalar ?? reference(toProtoName(field.message));
  if (field.key) return `map<${field.key}, ${type}>`;
  return field.repeated ? `repeated ${type}` : type;
}

/** Updates the declarations in `text`; returns the new text and what changed. */
function syncDeclared(text, schema) {
  const byProtoName = new Map([...schema].map(([name, fields]) => [toProtoName(name), fields]));
  const scope = [];
  const changes = [];
  const missing = [];
  const lines = text.split('\n').map((line) => {
    const opened = line.match(/^\s*message (\w+) \{(\})?/);
    if (opened) {
      if (!opened[2]) scope.push(opened[1]);
      return line;
    }
    if (/^\s*\}/.test(line)) {
      scope.pop();
      return line;
    }
    const declared = line.match(/^(\s*(?:optional )?)((?:repeated )?[\w.]+|map<\w+, [\w.]+>) (\w+) = (\d+);(.*)$/);
    if (!declared) return line;

    const [, indent, type, name, number, rest] = declared;
    const message = scope.join('.');
    const field = byProtoName.get(message)?.get(name);
    if (!field) {
      missing.push(`${message}.${name}`);
      return line;
    }
    // Refer to other messages from the innermost scope both share.
    const wanted = formatType(field, (target) => {
      const parts = target.split('.');
      const shared = parts.findIndex((part, depth) => part !== scope[depth] || depth === parts.length - 1);
      return parts.slice(shared).join('.');
    });
    if (wanted === type && field.number === Number(number)) return line;
    changes.push(`${message}: ${type} ${name} = ${number} -> ${wanted} ${name} = ${field.number}`);
    return `${indent}${wanted} ${name} = ${field.number};${rest}`;
  });
  return { text: lines.join('\n'), changes, missing };
}

/** Writes every message as one .proto file. */
function formatFull(schema, chunkNames, date) {
  const root = { children: new Map() };
  for (const [name, fields] of schema) {
    let node = root;
    for (const part of toProtoName(name).split('.')) {
      if (!node.children.has(part)) node.children.set(part, { children: new Map() });
      node = node.children.get(part);
    }
    node.fields = fields;
  }
  const lines = [
    `// Douyin's entire web client schema, from the script chunks ${chunkNames.join(', ')}`,
    `// of ${SITE} (${date}). Written by scripts/sync-douyin-proto.mjs --full.`,
    'syntax = "proto3";',
    '',
    'package douyin;',
  ];
  const write = (node, depth) => {
    const indent = '  '.repeat(depth);
    for (const [name, child] of [...node.children].sort(([a], [b]) => (a < b ? -1 : 1))) {
      lines.push('', `${indent}message ${name} {`);
      for (const [field, definition] of [...(child.fields ?? [])].sort(([, a], [, b]) => a.number - b.number)) {
        // Absolute names, because nested messages reuse names such as `User`.
        const type = formatType(definition, (target) => `.douyin.${target}`);
        lines.push(`${indent}  ${type} ${field} = ${definition.number};`);
      }
      write(child, depth + 1);
      lines.push(`${indent}}`);
    }
  };
  write(root, 0);
  return `${lines.join('\n')}\n`;
}

const args = process.argv.slice(2);
const mode = args[0] ?? 'sync';
if (!(args.length === 0 || (mode === '--check' && args.length === 1) || (mode === '--full' && args.length === 2))) {
  die('usage: node scripts/sync-douyin-proto.mjs [--check | --full FILE]');
}

try {
  const chunks = await downloadChunks();
  const { schema, conflicts } = mergeChunks(chunks);
  const date = new Date().toISOString().slice(0, 10);

  if (mode === '--full') {
    fs.writeFileSync(args[1], formatFull(schema, chunks.map(([name]) => name), date));
    for (const conflict of conflicts) console.error(`warning: ${conflict}; kept the chat definition`);
    console.log(`Saved ${schema.size} messages to ${args[1]}`);
  } else {
    const current = fs.readFileSync(SCHEMA, 'utf8');
    const { text, changes, missing } = syncDeclared(current, schema);
    for (const change of changes) console.log(change);
    if (missing.length > 0) die(`Not in Douyin's schema (renamed or removed?):\n  ${missing.join('\n  ')}`);
    if (changes.length === 0) console.log(`${path.basename(SCHEMA)} matches Douyin's schema.`);
    if (mode === '--check') {
      process.exitCode = changes.length > 0 ? 1 : 0;
    } else {
      fs.writeFileSync(SCHEMA, text.replace(/\(checked \d{4}-\d{2}-\d{2}\)/, `(checked ${date})`));
      if (changes.length > 0) console.log(`Now regenerate the Rust code:\n  ${REGENERATE}`);
    }
  }
} catch (error) {
  die(`error: ${error.message}`);
}
