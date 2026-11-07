// Offline contract tests for the optional Luna high control adapter.
//
// Run: node --test scripts/luna-responses-adapter.test.mjs
//
// Every request in this file uses an injected fetch or a preloaded fetch replacement.
// No test opens a socket, needs a real key, or produces billable usage.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

import {
  CONTROLLER_EFFORT,
  CONTROLLER_MODEL,
  ENDPOINT,
  MAX_OUTPUT_TOKENS,
  estimateTokens,
  parseControllerResponse,
  redact,
  runDecision,
} from './luna-responses-adapter.mjs';

const adapter = fileURLToPath(new URL('./luna-responses-adapter.mjs', import.meta.url));
const KEY = 'offline-fixture-key-not-a-real-credential';

const routeInput = () => ({
  task: 'debug a flaky integration test',
  models: [
    { id: 'cheap-worker', efforts: ['low', 'medium', 'high'] },
    { id: 'strong-worker', tier: 2, efforts: ['low', 'medium', 'high', 'xhigh'] },
  ],
});

// Builds the wire payload exactly as the official endpoint returns it: no SDK
// convenience `output_text` field, only output[].message.content[].output_text.
function wire(output, overrides = {}) {
  return {
    id: 'resp_fixture',
    object: 'response',
    status: 'completed',
    model: CONTROLLER_MODEL,
    reasoning: { effort: CONTROLLER_EFFORT },
    output: [
      { type: 'reasoning', id: 'rs_1', summary: [], content: [] },
      {
        type: 'message',
        id: 'msg_1',
        role: 'assistant',
        status: 'completed',
        content: [
          {
            type: 'output_text',
            text: typeof output === 'string' ? output : JSON.stringify(output),
            annotations: [],
          },
        ],
      },
    ],
    usage: {
      input_tokens: 1_200,
      input_tokens_details: { cached_tokens: 0 },
      output_tokens: 320,
      output_tokens_details: { reasoning_tokens: 200 },
      total_tokens: 1_520,
    },
    ...overrides,
  };
}

// Records every call so tests can prove "one request, fixed endpoint, no retry".
function transport(payload, { status = 200, record = [] } = {}) {
  const fetchImpl = async (url, init) => {
    record.push({ url, init });
    return {
      status,
      ok: status === 200,
      json: async () => payload,
    };
  };
  return { fetchImpl, record };
}

function keysExact(value, expected) {
  assert.deepEqual(Object.keys(value).sort(), [...expected].sort());
}

const fixtures = {
  route: {
    input: routeInput,
    output: {
      model: 'strong-worker',
      effort: 'high',
      fallbackChain: [],
      modelProbabilities: [
        { model: 'strong-worker', probability: 0.8 },
        { model: 'cheap-worker', probability: 0.2 },
        { model: 'invented', probability: 0.5 },
      ],
      effortProbabilities: [
        { effort: 'high', probability: 0.7 },
        { effort: 'impossible', probability: 0.3 },
      ],
    },
    verify(result, decision) {
      keysExact(result, [
        'model',
        'effort',
        'fallbackChain',
        'modelProbabilities',
        'effortProbabilities',
      ]);
      assert.equal(result.model, 'strong-worker');
      // result.effort is the worker effort; the controller effort is separate.
      assert.equal(result.effort, 'high');
      assert.equal(decision.controllerEffort, 'high');
      assert.equal(decision.controllerModel, 'gpt-6-luna');
      assert.deepEqual(result.fallbackChain, []);
      assert.deepEqual(result.modelProbabilities, {
        'strong-worker': 0.8,
        'cheap-worker': 0.2,
      });
      assert.deepEqual(result.effortProbabilities, { high: 0.7 });
    },
  },
  skills: {
    input: () => ({
      task: 'add a Rust integration test',
      maxSkills: 2,
      catalog: [
        { name: 'rust-tests', description: 'Rust testing', path: 'skills/rust-tests/SKILL.md' },
        { name: 'docs', description: 'Documentation' },
      ],
    }),
    output: {
      selected: [
        { name: 'rust-tests', probability: 0.9, reason: 'matches the task' },
        { name: 'rust-tests', probability: 0.1, reason: 'duplicate must be collapsed' },
      ],
    },
    verify(result) {
      keysExact(result, ['selected', 'considered']);
      assert.equal(result.considered, 2);
      keysExact(result.selected[0], ['name', 'path', 'probability', 'reason']);
      assert.equal(result.selected[0].path, 'skills/rust-tests/SKILL.md');
      assert.deepEqual(result.selected.map((s) => s.name), ['rust-tests']);
    },
  },
  retrieve: {
    input: () => ({
      query: 'router fallback',
      candidates: [
        { id: 'c1', source: 'src/router.rs', startLine: 10, endLine: 20, text: 'fallback order' },
        { id: 'c2', source: 'src/other.rs', text: 'unrelated text' },
      ],
    }),
    output: { needed: true, chunks: [{ id: 'c1', probability: 0.6 }] },
    verify(result) {
      keysExact(result, ['needed', 'chunks', 'tokens', 'considered']);
      keysExact(result.chunks[0], [
        'id',
        'source',
        'text',
        'startLine',
        'endLine',
        'probability',
      ]);
      assert.equal(result.needed, true);
      assert.equal(result.considered, 2);
      // Host restores the caller's text/identity; the model only chose the id.
      assert.equal(result.chunks[0].source, 'src/router.rs');
      assert.equal(result.chunks[0].startLine, 10);
      assert.equal(result.tokens, estimateTokens('fallback order'));
    },
  },
  memory_recall: {
    input: () => ({
      query: 'how do I run tests',
      memories: [
        { id: 'm1', type: 'project', text: 'Run cargo test for Rust tests' },
        { id: 'm2', type: 'reference', text: 'api_key=sk-live-should-not-be-sent' },
      ],
    }),
    output: { memories: [{ id: 'm1', probability: 0.75 }, { id: 'm1', probability: 0.1 }] },
    verify(result) {
      keysExact(result, ['memories', 'considered']);
      keysExact(result.memories[0], ['id', 'type', 'text', 'probability']);
      assert.deepEqual(result.memories.map((m) => m.id), ['m1'], 'duplicates collapse');
      assert.equal(result.memories[0].text, 'Run cargo test for Rust tests');
      assert.equal(result.considered, 2);
    },
  },
  memory_write: {
    input: () => ({
      observation: 'Always run Rust tests before committing',
      source: 'user',
      memories: [{ id: 'rust-tests', type: 'feedback', text: 'Run Rust tests' }],
    }),
    output: { action: 'update', type: 'feedback', targetId: 'rust-tests' },
    verify(result) {
      keysExact(result, ['action', 'type', 'targetId', 'text', 'applied', 'memory']);
      assert.equal(result.action, 'update');
      assert.equal(result.targetId, 'rust-tests');
      assert.equal(result.text, 'Always run Rust tests before committing');
      assert.equal(result.applied, false);
      assert.equal(result.memory, null);
    },
  },
  compress: {
    input: () => ({
      window: 100,
      force: true,
      goal: 'finish the router fix',
      segments: [
        { id: 'sys', role: 'system', text: 'system instructions', turn: 0 },
        { id: 'old', role: 'tool', text: 'old tool output repeated at length', turn: 1 },
        { id: 'now', role: 'user', text: 'current task', turn: 9 },
      ],
    }),
    output: {
      compact: true,
      actions: [
        { id: 'sys', action: 'drop' },
        { id: 'old', action: 'summarize' },
        { id: 'now', action: 'drop' },
      ],
      summaries: [{ id: 'old', text: 'old output' }],
    },
    verify(result) {
      keysExact(result, [
        'compact',
        'actions',
        'segments',
        'tokensBefore',
        'tokensAfter',
        'ratioAfter',
      ]);
      // Protected segments keep their content even when the model asked to drop them.
      assert.equal(result.actions.sys, 'keep');
      assert.equal(result.actions.now, 'keep');
      assert.equal(result.actions.old, 'summarize');
      assert.deepEqual(result.segments.map((s) => s.id), ['sys', 'old', 'now']);
      keysExact(result.segments[1], ['id', 'role', 'text', 'turn', 'tokens', 'pinned']);
      assert.equal(result.segments[1].text, 'old output');
      const before =
        estimateTokens('system instructions') +
        estimateTokens('old tool output repeated at length') +
        estimateTokens('current task');
      assert.equal(result.tokensBefore, before);
      assert.equal(
        result.tokensAfter,
        before -
          estimateTokens('old tool output repeated at length') +
          estimateTokens('old output'),
      );
      assert.ok(result.tokensAfter < before, 'a shrink is required for a compaction');
      assert.ok(Math.abs(result.ratioAfter - result.tokensAfter / 100) < 1e-9);
    },
  },
};

for (const [kind, fixture] of Object.entries(fixtures)) {
  test(`${kind}: one fixed Responses request, host-restored result, no side effects`, async () => {
    const { fetchImpl, record } = transport(wire(fixture.output));
    const decision = await runDecision(
      { kind, input: fixture.input(), mode: 'luna' },
      { fetchImpl, env: { LUNA_API_KEY: KEY } },
    );

    assert.equal(record.length, 1, 'exactly one request; no automatic retry');
    const [{ url, init }] = record;
    assert.equal(url, ENDPOINT);
    assert.equal(url, 'https://api.openai.com/v1/responses');
    assert.equal(init.method, 'POST');
    assert.equal(init.redirect, 'error', 'a key-bearing redirect must not be followed');
    assert.equal(init.headers.authorization, `Bearer ${KEY}`);
    const body = JSON.parse(init.body);
    assert.equal(body.model, 'gpt-6-luna', 'model is fixed');
    assert.deepEqual(body.reasoning, { effort: 'high' }, 'controller effort is fixed at high');
    assert.equal(body.store, false);
    assert.equal(body.stream, false);
    assert.ok(
      Number.isInteger(body.max_output_tokens) &&
        body.max_output_tokens > 0 &&
        body.max_output_tokens === MAX_OUTPUT_TOKENS &&
        body.max_output_tokens <= 16_384,
      'max_output_tokens is a finite bound',
    );
    assert.equal(body.text.format.type, 'json_schema');
    assert.equal(body.text.format.strict, true);
    assert.ok(!init.body.includes(KEY), 'the credential never enters the request body');

    keysExact(decision, [
      'kind',
      'source',
      'result',
      'confidence',
      'reasons',
      'cost',
      'tokens',
      'calls',
      'latencyMs',
      'controllerModel',
      'controllerEffort',
    ]);
    assert.equal(decision.kind, kind);
    assert.equal(decision.source, 'luna');
    assert.equal(decision.calls, 1, 'one HTTP call, not one adapter launch');
    assert.equal(decision.cost, null, 'unknown price stays null');
    assert.deepEqual(decision.tokens, {
      inputTokens: 1_200,
      cachedInputTokens: 0,
      outputTokens: 320,
      reasoningTokens: 200,
      totalTokens: 1_520,
    });
    assert.equal(decision.controllerModel, 'gpt-6-luna');
    assert.equal(decision.controllerEffort, 'high');
    assert.ok(decision.reasons[0].includes('gpt-6-luna'));
    assert.ok(decision.reasons[0].includes('high'));
    fixture.verify(decision.result, decision);
  });
}

test('route: worker effort is reported separately from the controller effort', async () => {
  const { fetchImpl } = transport(
    wire({
      model: 'cheap-worker',
      effort: 'low',
      fallbackChain: ['strong-worker'],
      modelProbabilities: [],
      effortProbabilities: [],
    }),
  );
  const decision = await runDecision(
    { kind: 'route', input: routeInput(), mode: 'auto' },
    { fetchImpl, env: { OPENAI_API_KEY: KEY } },
  );
  assert.equal(decision.result.effort, 'low', 'worker effort comes from the decision');
  assert.equal(decision.controllerEffort, 'high', 'the control model effort is not the worker one');
  assert.notEqual(decision.result.effort, decision.controllerEffort);
  assert.deepEqual(decision.result.fallbackChain, ['strong-worker']);
  assert.equal(decision.result.modelProbabilities, null);
  assert.equal(decision.result.effortProbabilities, null);
});

test('route: rejects a model outside the eligible candidates and an unsupported effort', async () => {
  for (const output of [
    { model: 'invented', effort: 'high', fallbackChain: [], modelProbabilities: [], effortProbabilities: [] },
    { model: 'cheap-worker', effort: 'max', fallbackChain: [], modelProbabilities: [], effortProbabilities: [] },
  ]) {
    const { fetchImpl, record } = transport(wire(output));
    await assert.rejects(
      runDecision({ kind: 'route', input: routeInput(), mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } }),
      /candidates|effort/,
    );
    assert.equal(record.length, 1);
  }
});

test('route: eligibility mirrors the Rust boundary (candidates filter and localOnly)', async () => {
  const input = {
    task: 'inspect a config',
    models: [
      { id: 'remote', capabilities: ['code'] },
      { id: 'pinned-local', capabilities: ['code'], local: true },
    ],
    candidates: ['pinned-local'],
    requires: ['code'],
    localOnly: true,
  };
  const { fetchImpl, record } = transport(
    wire({ model: 'pinned-local', effort: 'medium', fallbackChain: [], modelProbabilities: [], effortProbabilities: [] }),
  );
  const decision = await runDecision({ kind: 'route', input, mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } });
  const body = JSON.parse(record[0].init.body);
  assert.deepEqual(body.input[0].content[0].text.includes('remote'), false);
  assert.equal(decision.result.model, 'pinned-local');
});

test('the request carries only caller-supplied candidates, never repository content', async () => {
  const { fetchImpl, record } = transport(
    wire({ selected: [] }),
  );
  await runDecision(
    {
      kind: 'skills',
      input: { task: 'write docs', catalog: [{ name: 'docs', description: 'Documentation' }] },
      mode: 'luna',
    },
    { fetchImpl, env: { LUNA_API_KEY: KEY } },
  );
  const text = JSON.parse(record[0].init.body).input[0].content[0].text;
  assert.ok(text.includes('docs'));
  assert.ok(!/[A-Za-z]:\\\\|\/(?:home|Users)\//i.test(text), 'no absolute paths are sent');
});

test('model-reported cost, calls, source and tokens are ignored', async () => {
  const { fetchImpl } = transport(
    wire({
      ...fixtures.route.output,
      cost: 0.42,
      calls: 99,
      source: 'rules',
      tokens: { totalTokens: 1 },
      controllerEffort: 'low',
      controllerModel: 'other-model',
    }),
  );
  const decision = await runDecision(
    { kind: 'route', input: routeInput(), mode: 'luna' },
    { fetchImpl, env: { LUNA_API_KEY: KEY } },
  );
  assert.equal(decision.cost, null);
  assert.equal(decision.calls, 1);
  assert.equal(decision.source, 'luna');
  assert.equal(decision.controllerModel, 'gpt-6-luna');
  assert.equal(decision.controllerEffort, 'high');
  assert.equal(decision.tokens.totalTokens, 1_520);
});

test('LUNA_API_KEY takes precedence and OPENAI_API_KEY is the fallback', async () => {
  for (const env of [
    { LUNA_API_KEY: KEY, OPENAI_API_KEY: 'ignored-key' },
    { OPENAI_API_KEY: KEY },
  ]) {
    const { fetchImpl, record } = transport(wire(fixtures.route.output));
    await runDecision({ kind: 'route', input: routeInput(), mode: 'luna' }, { fetchImpl, env });
    assert.equal(record[0].init.headers.authorization, `Bearer ${KEY}`);
  }
});

test('a missing key, an empty key or a non-controller mode fails before any request', async () => {
  const cases = [
    [{ kind: 'route', input: routeInput(), mode: 'luna' }, { env: {} }],
    [{ kind: 'route', input: routeInput(), mode: 'luna' }, { env: { LUNA_API_KEY: '   ', OPENAI_API_KEY: '' } }],
    [{ kind: 'route', input: routeInput(), mode: 'local' }, { env: { LUNA_API_KEY: KEY } }],
    [{ kind: 'unknown', input: routeInput(), mode: 'auto' }, { env: { LUNA_API_KEY: KEY } }],
    [{ kind: 'route', input: { task: 'x', models: [] }, mode: 'auto' }, { env: { LUNA_API_KEY: KEY } }],
  ];
  for (const [request, options] of cases) {
    let called = 0;
    const fetchImpl = async () => {
      called += 1;
      return { status: 200, json: async () => wire({}) };
    };
    await assert.rejects(runDecision(request, { ...options, fetchImpl, env: options.env }));
    assert.equal(called, 0, 'no request may be attempted');
  }
});

test('HTTP 401, 403, 429 and 500 fail once without retry or model substitution', async () => {
  for (const status of [401, 403, 429, 500]) {
    const { fetchImpl, record } = transport({ error: { message: 'nope' } }, { status });
    await assert.rejects(
      runDecision({ kind: 'route', input: routeInput(), mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } }),
      new RegExp(`HTTP ${status}`),
    );
    assert.equal(record.length, 1, 'no automatic retry');
    assert.equal(record[0].init.body.includes('gpt-6-luna'), true);
    assert.equal(JSON.parse(record[0].init.body).model, CONTROLLER_MODEL);
  }
});

test('a request that never resolves is abandoned at the deadline', async () => {
  let called = 0;
  const fetchImpl = () => {
    called += 1;
    return new Promise(() => {});
  };
  await assert.rejects(
    runDecision(
      { kind: 'route', input: routeInput(), mode: 'luna' },
      { fetchImpl, env: { LUNA_API_KEY: KEY }, deadlineMs: 20 },
    ),
    /deadline/,
  );
  assert.equal(called, 1);
});

test('refusal, incomplete, errored, SDK-only and malformed responses are rejected', async () => {
  const refusal = wire('', {
    output: [
      {
        type: 'message',
        role: 'assistant',
        content: [{ type: 'refusal', refusal: 'I cannot help with that' }],
      },
    ],
  });
  const missingOutputText = { ...wire(fixtures.route.output), output: [] };
  const sdkConvenienceShape = {
    ...wire(fixtures.route.output),
    output: [],
    output_text: JSON.stringify(fixtures.route.output),
  };
  const cases = [
    ['not completed', wire(fixtures.route.output, { status: 'incomplete' })],
    ['incomplete_details', wire(fixtures.route.output, { incomplete_details: { reason: 'max_output_tokens' } })],
    ['refusal', refusal],
    ['error', wire(fixtures.route.output, { error: { code: 'server_error' } })],
    ['no output_text', missingOutputText],
    ['sdk only', sdkConvenienceShape],
    ['not json', wire('this is not json')],
    ['not an object', wire('[1,2,3]')],
    ['wrong model', wire(fixtures.route.output, { model: 'gpt-4o' })],
    ['wrong effort', wire(fixtures.route.output, { reasoning: { effort: 'low' } })],
  ];
  for (const [label, payload] of cases) {
    const { fetchImpl } = transport(payload);
    await assert.rejects(
      runDecision({ kind: 'route', input: routeInput(), mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } }),
      (error) => {
        assert.ok(!/this is not json|nope|refusal:/.test(error.message), `${label}: no payload echo`);
        return true;
      },
      label,
    );
  }
});

test('a completed response with partial JSON still fails', async () => {
  const truncated = wire('{"model":"cheap-worker","effort":"high","fallbackChain":[');
  const { fetchImpl } = transport(truncated);
  await assert.rejects(
    runDecision({ kind: 'route', input: routeInput(), mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } }),
    /not JSON/,
  );
});

test('missing usage stays null instead of a fabricated zero', () => {
  const payload = wire(fixtures.route.output);
  delete payload.usage;
  assert.equal(parseControllerResponse(payload).usage, null);
  payload.usage = { total_tokens: 12 };
  assert.deepEqual(parseControllerResponse(payload).usage, {
    inputTokens: null,
    cachedInputTokens: null,
    outputTokens: null,
    reasoningTokens: null,
    totalTokens: 12,
  });
  payload.usage = { input_tokens: -1, total_tokens: 'many' };
  assert.deepEqual(parseControllerResponse(payload).usage, {
    inputTokens: null,
    cachedInputTokens: null,
    outputTokens: null,
    reasoningTokens: null,
    totalTokens: null,
  });
});

test('multiple message items are concatenated and reasoning items are ignored', () => {
  const first = JSON.stringify({ model: 'cheap-worker' }).slice(0, 10);
  const second = JSON.stringify({ model: 'cheap-worker' }).slice(10);
  const payload = {
    status: 'completed',
    output: [
      { type: 'reasoning', content: [{ type: 'reasoning_text', text: 'thinking' }] },
      { type: 'message', role: 'assistant', content: [{ type: 'output_text', text: first }] },
      { type: 'message', role: 'assistant', content: [{ type: 'output_text', text: second }] },
    ],
  };
  assert.deepEqual(parseControllerResponse(payload).output, { model: 'cheap-worker' });
});

test('a secret observation is never sent to the controller', async () => {
  let called = 0;
  const fetchImpl = async () => {
    called += 1;
    return { status: 200, json: async () => wire({ action: 'skip', type: 'user', targetId: null }) };
  };
  await assert.rejects(
    runDecision(
      {
        kind: 'memory_write',
        input: { observation: 'Remember api_key=secret-value', source: 'user', memories: [] },
        mode: 'luna',
      },
      { fetchImpl, env: { LUNA_API_KEY: KEY } },
    ),
    /secret observation/,
  );
  assert.equal(called, 0);
});

test('memory_write rejects an unknown update target instead of coercing it', async () => {
  // Coercing "update X" into save_new would silently create a different record, so the whole
  // decision fails: auto falls back to local rules, luna reports the error.
  let { fetchImpl } = transport(wire({ action: 'update', type: 'feedback', targetId: 'invented' }));
  await assert.rejects(
    runDecision(
      {
        kind: 'memory_write',
        input: { observation: 'Always run tests', memories: [{ id: 'known', type: 'user', text: 'Run tests' }] },
        mode: 'luna',
      },
      { fetchImpl, env: { LUNA_API_KEY: KEY } },
    ),
    /outside the candidates/,
  );

  // A known target is accepted and stays advisory.
  ({ fetchImpl } = transport(wire({ action: 'update', type: 'feedback', targetId: 'known' })));
  const updated = await runDecision(
    {
      kind: 'memory_write',
      input: { observation: 'Always run tests', memories: [{ id: 'known', type: 'user', text: 'Run tests' }] },
      mode: 'luna',
    },
    { fetchImpl, env: { LUNA_API_KEY: KEY } },
  );
  assert.equal(updated.result.action, 'update');
  assert.equal(updated.result.targetId, 'known');
  assert.equal(updated.result.applied, false);
  assert.equal(updated.result.memory, null);

  ({ fetchImpl } = transport(wire({ action: 'skip', type: 'user', targetId: 'known' })));
  const skipped = await runDecision(
    { kind: 'memory_write', input: { observation: 'Always run tests', memories: [] }, mode: 'luna' },
    { fetchImpl, env: { LUNA_API_KEY: KEY } },
  );
  assert.equal(skipped.result.action, 'skip');
  assert.equal(skipped.result.targetId, null);
  assert.equal(skipped.result.text, null);
});

test('retrieval honours the token budget and cannot invent a chunk', async () => {
  const input = {
    query: 'router',
    budgetTokens: 3,
    candidates: [{ id: 'c1', source: 'a.rs', text: 'router selection rules that are far too long' }],
  };
  // needed:true with an over-budget chunk yields no chunk but the controller's "needed" stays.
  let { fetchImpl } = transport(wire({ needed: true, chunks: [{ id: 'c1', probability: 0.9 }] }));
  const decision = await runDecision({ kind: 'retrieve', input, mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } });
  assert.deepEqual(decision.result.chunks, []);
  assert.equal(decision.result.needed, true);
  assert.equal(decision.result.tokens, 0);

  ({ fetchImpl } = transport(wire({ needed: true, chunks: [{ id: 'invented', probability: 0.9 }] })));
  await assert.rejects(
    runDecision({ kind: 'retrieve', input, mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } }),
    /outside the candidates/,
  );
});

test('retrieve: the controller decides needed, and force never overrides it', async () => {
  const input = {
    query: 'what does the caller already know',
    force: true,
    candidates: [{ id: 'c1', source: 'a.rs', text: 'router selection' }],
  };
  // force:true but the controller says not needed: the answer stays false and chunks are cleared.
  let { fetchImpl } = transport(wire({ needed: false, chunks: [{ id: 'c1', probability: 0.9 }] }));
  const notNeeded = await runDecision({ kind: 'retrieve', input, mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } });
  assert.equal(notNeeded.result.needed, false);
  assert.deepEqual(notNeeded.result.chunks, []);
  assert.equal(notNeeded.result.tokens, 0);

  // needed:true with an accepted chunk stays true.
  ({ fetchImpl } = transport(wire({ needed: true, chunks: [{ id: 'c1', probability: 0.5 }] })));
  const needed = await runDecision({ kind: 'retrieve', input, mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } });
  assert.equal(needed.result.needed, true);
  assert.deepEqual(needed.result.chunks.map((c) => c.id), ['c1']);
});

test('compaction keeps protected segments and degrades a non-shrinking summary', async () => {
  const input = {
    window: 80,
    force: true,
    segments: [
      { id: 'old', role: 'tool', text: 'old tool output that is somewhat long', turn: 0 },
      { id: 'new', role: 'user', text: 'now', turn: 9 },
    ],
  };
  const { fetchImpl } = transport(
    wire({
      compact: true,
      actions: [{ id: 'old', action: 'summarize' }],
      summaries: [{ id: 'old', text: 'old tool output that is somewhat long and no shorter' }],
    }),
  );
  const decision = await runDecision({ kind: 'compress', input, mode: 'luna' }, { fetchImpl, env: { LUNA_API_KEY: KEY } });
  assert.equal(decision.result.compact, false, 'no growth or equal summary is accepted');
  assert.equal(decision.result.segments, null);
  assert.deepEqual(decision.result.actions, {});
  assert.equal(decision.result.tokensBefore, decision.result.tokensAfter);
});

test('estimateTokens matches the Rust estimator for ASCII and CJK text', () => {
  assert.equal(estimateTokens('abcd'), 1);
  assert.equal(estimateTokens('abcde'), 2);
  assert.equal(estimateTokens('測試'), 2);
  assert.equal(estimateTokens('測試abcd'), 3);
  assert.equal(estimateTokens(''), 0);
});

// End-to-end subprocess checks. A preload module replaces globalThis.fetch, so the
// real CLI path (stdin JSON in, decision JSON out) runs without any socket or key.
function preload(dir, payload) {
  const file = path.join(dir, 'fetch-preload.mjs');
  fs.writeFileSync(
    file,
    [
      "import fs from 'node:fs';",
      'const payload = JSON.parse(fs.readFileSync(process.env.LUNA_TEST_PAYLOAD, "utf8"));',
      'globalThis.fetch = async (url, init) => {',
      '  fs.writeFileSync(process.env.LUNA_TEST_CALLS, JSON.stringify({ url, body: JSON.parse(init.body) }));',
      '  return { status: 200, ok: true, json: async () => payload };',
      '};',
    ].join('\n'),
  );
  const payloadFile = path.join(dir, 'payload.json');
  fs.writeFileSync(payloadFile, JSON.stringify(payload));
  return { file, payloadFile, calls: path.join(dir, 'calls.json') };
}

test('subprocess: stdin JSON produces one decision envelope on stdout', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'crew-luna-responses-'));
  try {
    const fixture = preload(dir, wire(fixtures.route.output));
    const run = spawnSync(
      process.execPath,
      ['--import', `file://${fixture.file.replaceAll('\\', '/')}`, adapter],
      {
        input: JSON.stringify({ kind: 'route', input: routeInput(), mode: 'luna' }),
        cwd: dir,
        encoding: 'utf8',
        timeout: 20_000,
        env: {
          ...process.env,
          LUNA_API_KEY: KEY,
          OPENAI_API_KEY: '',
          LUNA_TEST_PAYLOAD: fixture.payloadFile,
          LUNA_TEST_CALLS: fixture.calls,
        },
      },
    );
    assert.equal(run.status, 0, run.stderr);
    const decision = JSON.parse(run.stdout);
    assert.equal(decision.kind, 'route');
    assert.equal(decision.calls, 1);
    assert.equal(decision.controllerModel, 'gpt-6-luna');
    assert.equal(decision.controllerEffort, 'high');
    assert.equal(decision.result.model, 'strong-worker');
    const call = JSON.parse(fs.readFileSync(fixture.calls, 'utf8'));
    assert.equal(call.url, ENDPOINT);
    assert.equal(call.body.model, 'gpt-6-luna');
    assert.deepEqual(call.body.reasoning, { effort: 'high' });
    assert.equal(call.body.store, false);
    assert.deepEqual(fs.readdirSync(dir).sort(), ['calls.json', 'fetch-preload.mjs', 'payload.json']);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('subprocess: missing key exits non-zero with empty stdout and no leaked detail', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'crew-luna-responses-'));
  try {
    const run = spawnSync(process.execPath, [adapter], {
      input: JSON.stringify({
        kind: 'memory_write',
        input: { observation: 'Remember the private task text', memories: [] },
        mode: 'luna',
      }),
      cwd: dir,
      encoding: 'utf8',
      timeout: 20_000,
      env: { ...process.env, LUNA_API_KEY: '', OPENAI_API_KEY: '' },
    });
    assert.equal(run.status, 1);
    assert.equal(run.stdout, '');
    assert.ok(!run.stderr.includes('private task text'), 'stderr must not echo task text');
    assert.ok(!run.stderr.includes('sk-'), 'stderr must not echo credentials');
    assert.deepEqual(fs.readdirSync(dir), [], 'no files are written');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('subprocess: malformed stdin exits non-zero with empty stdout', () => {
  const run = spawnSync(process.execPath, [adapter], {
    input: 'not json at all',
    encoding: 'utf8',
    timeout: 20_000,
    env: { ...process.env, LUNA_API_KEY: KEY },
  });
  assert.equal(run.status, 1);
  assert.equal(run.stdout, '');
  assert.ok(!run.stderr.includes('not json at all'));
});

// --- Review round 1: four contract fixes, secret scrubbing and attribution headers ---

test('compression keeps every segment even beyond the offered window', async () => {
  const segments = [];
  for (let index = 0; index < 120; index += 1) {
    segments.push({
      id: `s${index}`,
      role: index === 119 ? 'user' : 'tool',
      text: `segment ${index} body`,
      turn: index === 119 ? 119 : 0,
    });
  }
  const input = { window: 10_000, force: true, segments };
  // The controller may only drop a segment it was shown; it asks for the first offered one.
  const { fetchImpl, record } = transport(
    wire({ compact: true, actions: [{ id: 's0', action: 'drop' }], summaries: [] }),
  );
  const decision = await runDecision(
    { kind: 'compress', input, mode: 'luna' },
    { fetchImpl, env: { LUNA_API_KEY: KEY } },
  );
  const sent = JSON.parse(JSON.parse(record[0].init.body).input[0].content[0].text);
  assert.equal(sent.totalSegments, 120);
  assert.equal(sent.segments.length, 80, 'only a bounded window is offered');
  // Host output still covers all 120 segments, so the Rust boundary can validate it.
  assert.deepEqual(decision.result.segments.map((s) => s.id).slice(0, 2), ['s1', 's2']);
  assert.equal(decision.result.segments.length, 119, 'one offered segment was dropped');
  assert.equal(decision.result.actions.s0, 'drop');
  assert.equal(decision.result.actions.s119, 'keep', 'unsent segments stay keep');
  const before = segments.reduce((sum, segment) => sum + estimateTokens(segment.text), 0);
  assert.equal(decision.result.tokensBefore, before, 'tokensBefore counts every segment');
  assert.equal(decision.result.tokensAfter, before - estimateTokens('segment 0 body'));
});

test('recognized secrets are scrubbed from the outbound body but not from caller text', async () => {
  const secret = 'api_key=secret-value-123 {"api_key": "quoted secret value"}';
  const cases = [
    [
      'route',
      { task: `bootstrap ${secret}`, models: [{ id: 'task-1' }, { id: 'task-based' }] },
      (result) => {
        assert.equal(result.model, 'task-1');
      },
    ],
    [
      'retrieve',
      {
        query: `find ${secret}`,
        candidates: [{ id: 'c1', source: 'a.rs', text: `line with ${secret} and more` }],
      },
      (result) => {
        assert.equal(result.chunks[0].id, 'c1');
        assert.equal(result.chunks[0].text, `line with ${secret} and more`);
      },
    ],
    [
      'compress',
      {
        window: 100,
        force: true,
        segments: [
          { id: 'old', role: 'tool', text: `tool output ${secret}`, turn: 0 },
          { id: 'now', role: 'user', text: 'current task', turn: 9 },
        ],
      },
      (result) => {
        // Non-compaction still accounts for the caller's original text, secret included:
        // only the outbound copy was redacted.
        assert.equal(result.compact, false);
        assert.equal(result.segments, null);
        assert.equal(
          result.tokensBefore,
          estimateTokens(`tool output ${secret}`) + estimateTokens('current task'),
        );
      },
    ],
  ];
  const outputs = {
    route: {
      model: 'task-1',
      effort: 'low',
      fallbackChain: [],
      modelProbabilities: [],
      effortProbabilities: [],
    },
    retrieve: { needed: true, chunks: [{ id: 'c1', probability: 0.6 }] },
    compress: { compact: false, actions: [], summaries: [] },
  };
  for (const [kind, input, verify] of cases) {
    const { fetchImpl, record } = transport(wire(outputs[kind]));
    const decision = await runDecision(
      { kind, input, mode: 'luna' },
      { fetchImpl, env: { LUNA_API_KEY: KEY } },
    );
    const body = record[0].init.body;
    assert.ok(!body.includes('secret-value-123'), `${kind}: the secret must not be transmitted`);
    assert.ok(!body.includes('quoted secret value'), `${kind}: JSON secrets must not be transmitted`);
    assert.ok(!body.includes('api_key='), `${kind}: the pattern must not be transmitted`);
    assert.ok(body.includes('[redacted]'), `${kind}: a redaction marker is present`);
    verify(decision.result);
  }
});

test('ordinary identifiers that merely look secret-like survive redaction', () => {
  const text = 'task-1 task-based disk-usage sk-learn risk-free task_id=42';
  assert.equal(redact(text), text);
  assert.equal(redact('api_key=secret-value-123'), '[redacted]');
  assert.equal(redact('{"api_key": "quoted secret value", "task": "keep"}'), '{[redacted], "task": "keep"}');
  assert.equal(redact("{'password': 'quoted secret value'}"), '{[redacted]}');
  assert.equal(redact('{"token": "escaped \\" value"}'), '{[redacted]}');
  assert.equal(redact('password: hunter2 rest of sentence'), '[redacted] rest of sentence');
  assert.equal(redact('prefix sk-abcdefghijklmnopqrstuvwxyz suffix'), 'prefix [redacted] suffix');
  assert.equal(redact('no secrets here at all'), 'no secrets here at all');
});

test('explicit project and organization headers are forwarded and nothing else is added', async () => {
  const { fetchImpl, record } = transport(wire(fixtures.route.output));
  await runDecision(
    { kind: 'route', input: routeInput(), mode: 'luna' },
    {
      fetchImpl,
      env: {
        LUNA_API_KEY: KEY,
        OPENAI_PROJECT_ID: 'proj_fixture',
        OPENAI_ORG_ID: 'org_fixture',
        OPENAI_ORGANIZATION: 'org_alias_ignored_when_id_present',
      },
    },
  );
  const headers = record[0].init.headers;
  assert.equal(headers['OpenAI-Project'], 'proj_fixture');
  assert.equal(headers['OpenAI-Organization'], 'org_fixture');
  assert.deepEqual(
    Object.keys(headers).sort(),
    ['OpenAI-Organization', 'OpenAI-Project', 'authorization', 'content-type'],
  );

  // OPENAI_ORGANIZATION is the supported alias when the ID is absent.
  const alias = transport(wire(fixtures.route.output));
  await runDecision(
    { kind: 'route', input: routeInput(), mode: 'luna' },
    { fetchImpl: alias.fetchImpl, env: { LUNA_API_KEY: KEY, OPENAI_ORGANIZATION: 'org_alias' } },
  );
  assert.equal(alias.record[0].init.headers['OpenAI-Organization'], 'org_alias');
  assert.equal(alias.record[0].init.headers['OpenAI-Project'], undefined);

  // No configured attribution means no attribution headers at all.
  const plain = transport(wire(fixtures.route.output));
  await runDecision(
    { kind: 'route', input: routeInput(), mode: 'luna' },
    { fetchImpl: plain.fetchImpl, env: { LUNA_API_KEY: KEY } },
  );
  assert.deepEqual(
    Object.keys(plain.record[0].init.headers).sort(),
    ['authorization', 'content-type'],
  );
});

test('orchestrate: a valid proposal is returned as host-normalized tasks', async () => {
  const input = {
    objective: 'add search and tests',
    capabilities: ['code', 'test'],
    writeScopes: ['src', 'tests'],
    maxTasks: 3,
  };
  const { fetchImpl, record } = transport(
    wire({
      tasks: [
        {
          id: 'implement',
          capability: 'code',
          prompt: 'write the search module',
          dependsOn: [],
          writeScopes: ['src'],
          priority: 10,
        },
        {
          id: 'cover',
          capability: 'test',
          prompt: 'add search tests',
          dependsOn: ['implement'],
          writeScopes: ['tests'],
          priority: 5,
        },
      ],
    }),
  );
  const decision = await runDecision(
    { kind: 'orchestrate', input, mode: 'luna' },
    { fetchImpl, env: { LUNA_API_KEY: KEY } },
  );
  assert.equal(decision.kind, 'orchestrate');
  assert.equal(decision.source, 'luna');
  assert.equal(decision.calls, 1);
  assert.equal(decision.controllerModel, 'gpt-6-luna');
  assert.equal(decision.controllerEffort, 'high');
  assert.deepEqual(decision.result.tasks.map((t) => t.id), ['implement', 'cover']);
  assert.deepEqual(decision.result.tasks[1].dependsOn, ['implement']);
  const sent = JSON.parse(JSON.parse(record[0].init.body).input[0].content[0].text);
  assert.deepEqual(sent.capabilities, ['code', 'test']);
  assert.deepEqual(sent.writeScopes, ['src', 'tests']);
  assert.equal(sent.maxTasks, 3);
  // The model never sees or supplies models, prices, cwd, argv, budgets or state paths.
  assert.deepEqual(
    Object.keys(sent).sort(),
    ['capabilities', 'maxTasks', 'objective', 'writeScopes'],
  );
});

test('orchestrate: invalid task graphs and unapproved scopes are rejected', async () => {
  const input = {
    objective: 'works',
    capabilities: ['code'],
    writeScopes: ['src'],
    maxTasks: 2,
  };
  const task = (overrides) => ({
    id: 'a',
    capability: 'code',
    prompt: 'p',
    dependsOn: [],
    writeScopes: ['src'],
    priority: 0,
    ...overrides,
  });
  const cases = [
    ['unapproved scope', { tasks: [task({ writeScopes: ['secrets'] })] }],
    ['unknown capability', { tasks: [task({ capability: 'deploy' })] }],
    ['unknown dependency', { tasks: [task({ dependsOn: ['nope'] })] }],
    ['self dependency', { tasks: [task({ dependsOn: ['a'] })] }],
    [
      'cycle',
      {
        tasks: [
          task({ id: 'a', dependsOn: ['b'] }),
          task({ id: 'b', dependsOn: ['a'] }),
        ],
      },
    ],
    ['duplicate id', { tasks: [task({}), task({ prompt: 'q' })] }],
    ['empty prompt', { tasks: [task({ prompt: '  ' })] }],
    ['no scopes', { tasks: [task({ writeScopes: [] })] }],
    ['no tasks', { tasks: [] }],
  ];
  for (const [label, output] of cases) {
    const { fetchImpl } = transport(wire(output));
    await assert.rejects(
      runDecision(
        { kind: 'orchestrate', input, mode: 'luna' },
        { fetchImpl, env: { LUNA_API_KEY: KEY } },
      ),
      label,
    );
  }
  // Reject oversized proposals instead of accepting a partial objective.
  const { fetchImpl } = transport(
    wire({
      tasks: [1, 2, 3].map((n) => task({ id: `t${n}`, prompt: `p${n}` })),
    }),
  );
  await assert.rejects(
    runDecision(
      { kind: 'orchestrate', input, mode: 'luna' },
      { fetchImpl, env: { LUNA_API_KEY: KEY } },
    ),
    /maximum task count/,
  );
});

test('orchestrate: an objective containing a secret is scrubbed before it is sent', async () => {
  const objective = 'rotate the token=abcdef123456 and {"api_key": "quoted secret value"} for the worker';
  const { fetchImpl, record } = transport(
    wire({
      tasks: [
        {
          id: 'implement',
          capability: 'code',
          prompt: 'rotate the credential',
          dependsOn: [],
          writeScopes: ['src'],
          priority: 0,
        },
      ],
    }),
  );
  const decision = await runDecision(
    {
      kind: 'orchestrate',
      input: { objective, capabilities: ['code'], writeScopes: ['src'], maxTasks: 2 },
      mode: 'luna',
    },
    { fetchImpl, env: { LUNA_API_KEY: KEY } },
  );
  assert.ok(!record[0].init.body.includes('abcdef123456'));
  assert.ok(!record[0].init.body.includes('quoted secret value'));
  assert.ok(record[0].init.body.includes('[redacted]'));
  assert.equal(decision.result.tasks[0].id, 'implement');
});
