#!/usr/bin/env node
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { buildApiDemoSpec, renderApiPack } from './lib/api_template.mjs';
import { buildDecisionDemoSpec, renderDecisionPack } from './lib/decision_template.mjs';
import { buildEtlDemoSpec, renderEtlPack } from './lib/etl_template.mjs';
import { buildStoryDemoSpec, renderStoryPack } from './lib/story_template.mjs';
import { buildUiDemoSpec, renderUiPack } from './lib/ui_template.mjs';

export function generatePack(kind, spec) {
  switch (kind) {
    case 'ui':
      return renderUiPack(spec);
    case 'etl':
      return renderEtlPack(spec);
    case 'api':
      return renderApiPack(spec);
    case 'decision_matrix':
      return renderDecisionPack(spec);
    case 'diff_story':
      return renderStoryPack(spec);
    default:
      throw new Error(
        `Unsupported pack kind: ${kind} (expected ui | etl | api | decision_matrix | diff_story)`,
      );
  }
}

export function generateDemoPacks(outDir) {
  const dir = resolve(outDir || '.');
  mkdirSync(dir, { recursive: true });
  const files = [
    { kind: 'ui', file: 'ui-review.html', spec: buildUiDemoSpec() },
    { kind: 'etl', file: 'etl-review.html', spec: buildEtlDemoSpec() },
    { kind: 'api', file: 'api-review.html', spec: buildApiDemoSpec() },
    { kind: 'decision_matrix', file: 'decision-review.html', spec: buildDecisionDemoSpec() },
    { kind: 'diff_story', file: 'story-review.html', spec: buildStoryDemoSpec() },
  ];
  return files.map((entry) => {
    const html = generatePack(entry.kind, entry.spec);
    const dest = join(dir, entry.file);
    writeFileSync(dest, html, 'utf8');
    return { kind: entry.kind, path: dest, bytes: Buffer.byteLength(html, 'utf8') };
  });
}

function parseArgs(argv) {
  const out = {};
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--demo') out.demo = true;
    else if (arg === '--kind') out.kind = argv[++i];
    else if (arg === '--in') out.inFile = argv[++i];
    else if (arg === '--out') out.outFile = argv[++i];
    else if (arg === '--out-dir') out.outDir = argv[++i];
    else if (arg === '--help' || arg === '-h') out.help = true;
    else throw new Error(`Unknown argument: ${arg}`);
  }
  return out;
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  if (args.help) {
    console.log(
      'Usage:\n' +
        '  node generate_pack.mjs --demo [--out-dir <dir>]\n' +
        '  node generate_pack.mjs --kind <ui|etl|api> --in <spec.json> --out <review.html>',
    );
    return;
  }
  if (args.demo) {
    const results = generateDemoPacks(args.outDir || '.');
    console.log(JSON.stringify({ demo: true, files: results }, null, 2));
    return;
  }
  if (!args.kind || !args.inFile || !args.outFile) {
    throw new Error('Required: --kind <ui|etl|api> --in <spec.json> --out <review.html> (or --demo)');
  }
  const spec = JSON.parse(readFileSync(resolve(args.inFile), 'utf8'));
  const html = generatePack(args.kind, spec);
  const outPath = resolve(args.outFile);
  mkdirSync(dirname(outPath), { recursive: true });
  writeFileSync(outPath, html, 'utf8');
  console.log(JSON.stringify({ kind: args.kind, path: outPath, bytes: Buffer.byteLength(html, 'utf8') }));
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    main();
  } catch (err) {
    console.error(err instanceof Error ? err.message : String(err));
    process.exit(1);
  }
}
