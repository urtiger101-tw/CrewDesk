// Offline contract tests for selecting the control model and its reasoning effort.
//
// Run: node --test scripts/luna-responses-adapter.controller.test.mjs
//
// Every request in this file uses an injected fetch or a preloaded fetch replacement.
// No test opens a socket, needs a real key, or produces billable usage.
import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  CONTROLLER_EFFORTS,
  CONTROLLER_EFFORT,
  CONTROLLER_MODEL,
  CONTROLLER_MODELS,
  ENDPOINT,
  controllerSelection,
  parseControllerResponse,
  runDecision,
} from './luna-responses-adapter.mjs';

const KEY = 'offline-fixture-key-not-a-real-credential';

const routeInput = () => ({
  task: 'debug a flaky integration test',
  models: [{ id: 'worker', efforts: ['low', 'medium', 'high'] }],
});

const routeOutput = () => ({
  model: 'worker',
  effort: 'medium',
  fallbackChain: [],
  modelProbabilities: [],
  effortProbabilities: [],
});

// The wire payload exactly as the official endpoint returns it for the requested identity.
function wire(output, model, effort) {
  return {
    id: 'resp_fixture',
    object: 'response',
    status: 'completed',
    model,
    reasoning: { effort },
    output: [
      { type: 'reasoning', id: 'rs_1', summary: [], content: [] },
      {
        type: 'message',
        id: 'msg_1',
        role: 'assistant',
        status: 'completed',
        content: [
          { type: 'output_text', text: JSON.stringify(output), annotations: [] },
        ],
      },
    ],
    usage: {
      input_tokens: 10,
      input_tokens_details: { cached_tokens: 0 },
      output_tokens: 5,
      output_tokens_details: { reasoning_tokens: 1 },
      total_tokens: 15,
    },
  };
}

function transport(payload, { status = 200, record = [] } = {}) {
  const fetchImpl = async (url, init) => {
    record.push({ url, init });
    return { status, ok: status === 200, json: async () => payload };
  };
  return { fetchImpl, record };
}

test('the documented selectable identities are fixed and default to Luna at high', () => {
  assert.deepEqual(CONTROLLER_MODELS, [
    'gpt-6-luna',
    'gpt-6.1-sol',
    'gpt-6.1-terra',
    'gpt-6-astra',
  ]);
  assert.deepEqual(CONTROLLER_EFFORTS, ['low', 'medium', 'high', 'xhigh', 'max']);
  assert.equal(CONTROLLER_MODEL, 'gpt-6-luna');
  assert.equal(CONTROLLER_EFFORT, 'high');
  // An absent selection is the documented default, so existing configs are unchanged.
  assert.deepEqual(controllerSelection({}), { model: 'gpt-6-luna', effort: 'high' });
  assert.deepEqual(controllerSelection({ controller: {} }), {
    model: 'gpt-6-luna',
    effort: 'high',
  });
});

test('a malformed controller value is refused instead of defaulting to Luna', async () => {
  // A present-but-wrong shape is a caller mistake: it must never be read as "use the default",
  // because that would silently bill Luna/high for a selection the caller did not make.
  const malformed = [null, 'gpt-6.1-sol', ['gpt-6.1-sol', 'max'], 42, true];
  for (const controller of malformed) {
    assert.throws(
      () => controllerSelection({ controller }),
      /controller selection must be a JSON object/,
      JSON.stringify(controller),
    );
  }
  // Non-string members are rejected too, including a numeric effort that could coerce.
  const badMembers = [
    { model: null },
    { model: 42 },
    { effort: null },
    { effort: 5 },
    { model: 'gpt-6.1-sol', effort: ['max'] },
  ];
  for (const controller of badMembers) {
    assert.throws(
      () => controllerSelection({ controller }),
      /must be a string/,
      JSON.stringify(controller),
    );
  }

  // The same values must be refused end to end, with the transport never reached and no key
  // consulted: `fetchImpl` and `env` both throw if the adapter gets that far.
  let calls = 0;
  const fetchImpl = async () => {
    calls += 1;
    throw new Error('no request may be made');
  };
  const forbiddenEnv = new Proxy(
    {},
    {
      get(_target, key) {
        if (typeof key === 'string') throw new Error(`env.${key} must not be read`);
        return undefined;
      },
    },
  );
  for (const controller of [...malformed, ...badMembers]) {
    await assert.rejects(
      async () =>
        runDecision(
          { kind: 'route', input: routeInput(), mode: 'luna', controller },
          { fetchImpl, env: forbiddenEnv },
        ),
      /controller(?: selection must be a JSON object|\.(?:model|effort) must be a string)/,
      JSON.stringify(controller),
    );
  }
  assert.equal(calls, 0, 'the transport must never be called for a malformed selection');
});

test('an unsupported selection is refused before a request or key exists', () => {
  const cases = [
    { model: 'gpt-5' },
    { model: 'gpt-6-luna-extra' },
    { model: 'GPT-6-LUNA' },
    { model: '' },
    { effort: 'ultra' },
    { effort: 'none' },
    { effort: '' },
    { model: 'gpt-6.1-sol', effort: 'minimal' },
  ];
  for (const controller of cases) {
    assert.throws(
      () => controllerSelection({ controller }),
      /unsupported control/,
      JSON.stringify(controller),
    );
  }
  // Without a key the selection is still validated first, so a bad name cannot cost a call.
  return assert.rejects(
    runDecision(
      { kind: 'route', input: routeInput(), mode: 'luna', controller: { effort: 'ultra' } },
      { fetchImpl: async () => assert.fail('no request may be made'), env: {} },
    ),
    /unsupported control/,
  );
});

test('all fifteen new model and effort combinations reach the wire and the provenance', async () => {
  const combinations = [];
  for (const model of CONTROLLER_MODELS.filter((id) => id !== 'gpt-6-luna')) {
    for (const effort of CONTROLLER_EFFORTS) combinations.push([model, effort]);
  }
  assert.equal(combinations.length, 15, 'fifteen new combinations');
  for (const [model, effort] of combinations) {
    const { fetchImpl, record } = transport(wire(routeOutput(), model, effort));
    const decision = await runDecision(
      { kind: 'route', input: routeInput(), mode: 'luna', controller: { model, effort } },
      { fetchImpl, env: { LUNA_API_KEY: KEY } },
    );
    assert.equal(record.length, 1, 'exactly one request');
    assert.equal(record[0].url, ENDPOINT, 'official endpoint only');
    const body = JSON.parse(record[0].init.body);
    assert.equal(body.model, model, 'the selected model is what is requested');
    assert.deepEqual(body.reasoning, { effort }, 'the selected effort is what is requested');
    assert.equal(body.store, false);
    assert.equal(body.stream, false);
    // Host-generated provenance describes the request, not the model's own words.
    assert.equal(decision.controllerModel, model);
    assert.equal(decision.controllerEffort, effort);
    // The worker effort inside the result is untouched by the controller selection.
    assert.equal(decision.result.effort, 'medium');
    assert.ok(
      decision.reasons[0].includes(`${model} at reasoning effort ${effort}`),
      decision.reasons[0],
    );
  }
});

test('the retained Luna default keeps working for every selectable effort', async () => {
  for (const effort of CONTROLLER_EFFORTS) {
    const { fetchImpl, record } = transport(wire(routeOutput(), 'gpt-6-luna', effort));
    const decision = await runDecision(
      { kind: 'route', input: routeInput(), mode: 'luna', controller: { effort } },
      { fetchImpl, env: { LUNA_API_KEY: KEY } },
    );
    const body = JSON.parse(record[0].init.body);
    assert.equal(body.model, 'gpt-6-luna');
    assert.deepEqual(body.reasoning, { effort });
    assert.equal(decision.controllerModel, 'gpt-6-luna');
    assert.equal(decision.controllerEffort, effort);
  }
});

test('a response for a different controller identity is rejected', async () => {
  const effort = 'xhigh';
  const model = 'gpt-6.1-terra';
  // The service answered for another model.
  await assert.rejects(
    runDecision(
      { kind: 'route', input: routeInput(), mode: 'luna', controller: { model, effort } },
      {
        fetchImpl: transport(wire(routeOutput(), 'gpt-6-luna', effort)).fetchImpl,
        env: { LUNA_API_KEY: KEY },
      },
    ),
    /unexpected model identity/,
  );
  // The service answered at another reasoning effort.
  await assert.rejects(
    runDecision(
      { kind: 'route', input: routeInput(), mode: 'luna', controller: { model, effort } },
      {
        fetchImpl: transport(wire(routeOutput(), model, 'low')).fetchImpl,
        env: { LUNA_API_KEY: KEY },
      },
    ),
    /unexpected reasoning effort/,
  );
});

test('a response that omits the identity is accepted only for the values requested', () => {
  const payload = wire(routeOutput(), 'gpt-6.1-sol', 'max');
  delete payload.model;
  delete payload.reasoning;
  const { usage } = parseControllerResponse(payload, { model: 'gpt-6.1-sol', effort: 'max' });
  assert.equal(usage.totalTokens, 15);
  // Without an expectation the documented default still applies.
  assert.throws(
    () => parseControllerResponse({ ...wire(routeOutput(), 'gpt-6.1-sol', 'max'), model: 'gpt-6.1-sol' }),
    /unexpected model identity/,
  );
});

test('orchestrate carries the selected controller as well', async () => {
  const model = 'gpt-6.1-sol';
  const effort = 'low';
  const { fetchImpl, record } = transport(
    wire(
      {
        tasks: [
          {
            id: 'implement',
            capability: 'code',
            prompt: 'add search',
            dependsOn: [],
            writeScopes: ['src'],
            priority: 0,
          },
        ],
      },
      model,
      effort,
    ),
  );
  const decision = await runDecision(
    {
      kind: 'orchestrate',
      input: { objective: 'add search', capabilities: ['code'], writeScopes: ['src'], maxTasks: 2 },
      mode: 'luna',
      controller: { model, effort },
    },
    { fetchImpl, env: { LUNA_API_KEY: KEY } },
  );
  const body = JSON.parse(record[0].init.body);
  assert.equal(body.model, model);
  assert.deepEqual(body.reasoning, { effort });
  assert.equal(decision.controllerModel, model);
  assert.equal(decision.controllerEffort, effort);
  assert.equal(decision.result.tasks[0].id, 'implement');
});

test('a non-default selection never degrades to the default silently', async () => {
  // The adapter must not fall back to Luna/high when the caller asked for something else; the
  // only permitted outcome is a request for exactly what was selected.
  for (const [model, effort] of [
    ['gpt-6-astra', 'max'],
    ['gpt-6.1-terra', 'low'],
  ]) {
    const { fetchImpl, record } = transport(wire(routeOutput(), model, effort));
    const decision = await runDecision(
      { kind: 'route', input: routeInput(), mode: 'auto', controller: { model, effort } },
      { fetchImpl, env: { LUNA_API_KEY: KEY } },
    );
    const body = JSON.parse(record[0].init.body);
    assert.equal(body.model, model);
    assert.equal(decision.controllerModel, model);
    assert.equal(decision.controllerEffort, effort);
    assert.notEqual(body.model, CONTROLLER_MODEL);
  }
});