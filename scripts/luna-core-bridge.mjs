#!/usr/bin/env node
// Optional one-shot adapter: node luna-core-bridge.mjs /absolute/luna-decision-core
// Imports the configured local package. Does not load env/config files, scan repos,
// start a service, append a ledger or write memories. All results are advisory.
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const main = async () => {
  const root = process.argv[2];
  if (!root || !path.isAbsolute(root)) throw new Error('provide an absolute local luna-decision-core package root');
  const { kind, input: request, mode = 'local' } = JSON.parse(fs.readFileSync(0, 'utf8'));
  if (!['local', 'auto', 'luna'].includes(mode)) throw new Error('mode must be local, auto or luna');
  if (!['route', 'skills', 'retrieve', 'memory_recall', 'memory_write', 'compress'].includes(kind)) throw new Error('unknown decision kind');
  const load = (file) => import(pathToFileURL(path.join(root, 'src', file)).href);
  const [{ createEngine }, { DEFAULTS }, { validateConfig }, { createBm25 }] = await Promise.all([
    load('engine.js'), load('defaults.js'), load('config.js'), load('text.js'),
  ]);
  const config = structuredClone(DEFAULTS);
  // Rust owns Auto fallback. Core's own rules sort equal-tier models by ID,
  // which would lose the caller's cost order, so external attempts stay strict.
  config.mode = mode === 'local' ? 'heuristic' : 'luna';
  config.cwd = process.cwd();
  config.home = '';
  config.ledger.enabled = false;
  // Keys come only from the explicitly opted-in caller's process environment.
  config.apiKey = mode === 'local' ? '' : process.env.LUNA_API_KEY || process.env.OPENAI_API_KEY || '';
  let input = { ...request };
  if (kind === 'route') {
    const { models, ...route } = input;
    config.route.models = models;
    input = route;
  }
  const memories = request.memories ?? [];
  const records = memories.map((m) => ({ ...m, source: 'user', created: '', updated: '' }));
  const index = createBm25(records.map((m) => ({ id: m.id, text: m.text })));
  const store = {
    list: () => records.map((m) => ({ ...m })),
    search: (query, limit) => {
      const lexical = new Map(index.search(query, records.length).map((hit) => [hit.id, hit.score]));
      return records.map((m) => ({ ...m, score: m.score ?? lexical.get(m.id) ?? 0 }))
        .filter((m) => m.score > 0)
        .sort((a, b) => b.score - a.score || a.id.localeCompare(b.id))
        .slice(0, limit);
    },
    add: () => { throw new Error('memory writes are disabled'); },
    update: () => { throw new Error('memory writes are disabled'); },
  };
  if (kind === 'skills' && !Array.isArray(request.catalog)) throw new Error('skills requires supplied catalog');
  if (kind === 'retrieve' && !Array.isArray(request.candidates)) throw new Error('retrieve requires supplied candidates');
  if (kind === 'memory_recall') input = { query: request.query, limit: request.limit };
  if (kind === 'memory_write') input = { observation: request.observation, source: request.source, type: request.type, dryRun: true };
  validateConfig(config);
  const noScan = () => { throw new Error('automatic filesystem scanning is disabled'); };
  const engine = createEngine({ config, deps: { store, loadCatalog: noScan, repoIndex: noScan }, ledger: { append: () => {} } });
  process.stdout.write(`${JSON.stringify(await engine.decide(kind, input))}\n`);
};

main().catch(() => {
  // Do not echo model responses, supplied task text or environment credentials.
  process.stderr.write('luna-core bridge failed; check the configured local package, input and mode\n');
  process.exitCode = 1;
});
