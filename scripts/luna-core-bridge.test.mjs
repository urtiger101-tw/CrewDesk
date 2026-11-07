// Run: node scripts/luna-core-bridge.test.mjs /absolute/luna-decision-core
// Every subprocess uses the default offline mode, including when keys are inherited.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const root = process.argv[2];
assert.ok(root && path.isAbsolute(root), 'pass an absolute local core package root');
const bridge = fileURLToPath(new URL('./luna-core-bridge.mjs', import.meta.url));
const models = [{ id: 'configured-model', tier: 1, contextWindow: 200000, capabilities: [], local: true, efforts: ['low', 'medium', 'high'], strengths: '' }];
const fixtures = [
  ['route', { task: 'rename a variable', models }, (r) => assert.equal(r.model, 'configured-model')],
  ['skills', { task: 'use /rust-testing', catalog: [{ name: 'rust-testing', description: 'Rust tests', path: 'skills/rust-testing/SKILL.md' }] }, (r) => assert.equal(r.selected[0].name, 'rust-testing')],
  ['retrieve', { query: 'router selection', candidates: [{ id: 'c1', source: 'router.rs', text: 'router selection implementation' }], force: true }, (r) => assert.equal(r.chunks[0].id, 'c1')],
  ['memory_recall', { query: 'Rust tests', memories: [{ id: 'm1', type: 'feedback', text: 'Always run Rust tests' }] }, (r) => assert.equal(r.memories[0].id, 'm1')],
  ['memory_write', { observation: 'Always run Rust tests', source: 'user', memories: [], dryRun: false }, (r) => { assert.equal(r.action, 'save_new'); assert.equal(r.applied, false); assert.equal(r.memory, null); }],
  ['compress', { window: 100, force: true, segments: [{ id: 'system', role: 'system', text: 'instructions', turn: 0 }, { id: 'old', role: 'tool', text: 'old output', turn: 0 }, { id: 'recent', role: 'user', text: 'current task', turn: 8 }] }, (r) => { assert.equal(r.actions.system, 'keep'); assert.equal(r.actions.old, 'drop'); assert.equal(r.actions.recent, 'keep'); }],
];

for (const [kind, input, verify] of fixtures) {
  test(`offline core subprocess: ${kind}, no filesystem side effects`, () => {
    const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'crew-luna-bridge-'));
    try {
      const run = spawnSync(process.execPath, [bridge, root], {
        input: JSON.stringify({ kind, input }), cwd, encoding: 'utf8', timeout: 10000,
        env: { ...process.env, LUNA_API_KEY: 'offline-fixture-key', OPENAI_API_KEY: 'offline-fixture-key', LUNA_CORE_MODE: 'luna' },
      });
      assert.equal(run.status, 0, run.stderr);
      const decision = JSON.parse(run.stdout);
      assert.equal(decision.kind, kind);
      assert.equal(decision.source, 'rules');
      assert.equal(decision.calls, 0);
      verify(decision.result);
      assert.deepEqual(fs.readdirSync(cwd), []);
    } finally {
      fs.rmSync(cwd, { recursive: true, force: true });
    }
  });
}

test('bridge rejects missing supplied candidates without scanning', () => {
  const run = spawnSync(process.execPath, [bridge, root], {
    input: JSON.stringify({ kind: 'retrieve', input: { query: 'secret task text' } }), encoding: 'utf8', timeout: 10000,
  });
  assert.equal(run.status, 1);
  assert.equal(run.stdout, '');
  assert.ok(!run.stderr.includes('secret task text'));
});

test('auto without keys fails before inference so Rust can preserve its cost-order fallback', () => {
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'crew-luna-bridge-'));
  try {
    const run = spawnSync(process.execPath, [bridge, root], {
      input: JSON.stringify({ kind: 'route', input: { task: 'rename a variable', models }, mode: 'auto' }),
      cwd, encoding: 'utf8', timeout: 10000,
      env: { ...process.env, LUNA_API_KEY: '', OPENAI_API_KEY: '' },
    });
    assert.equal(run.status, 1);
    assert.equal(run.stdout, '');
    assert.deepEqual(fs.readdirSync(cwd), []);
  } finally {
    fs.rmSync(cwd, { recursive: true, force: true });
  }
});

test('supplied memory scores retain their ranking across the core bridge', () => {
  const run = spawnSync(process.execPath, [bridge, root], {
    input: JSON.stringify({ kind: 'memory_recall', input: {
      query: 'rust tests', limit: 1,
      memories: [{ id: 'a', type: 'user', text: 'rust tests', score: 0.01 }, { id: 'b', type: 'user', text: 'rust tests guide', score: 100 }],
    } }), encoding: 'utf8', timeout: 10000,
  });
  assert.equal(run.status, 0, run.stderr);
  const decision = JSON.parse(run.stdout);
  assert.equal(decision.calls, 0);
  assert.equal(decision.result.memories[0].id, 'b');
});
