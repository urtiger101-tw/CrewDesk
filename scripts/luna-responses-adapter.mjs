#!/usr/bin/env node
// Optional CrewDesk control-model adapter: one OpenAI Responses API request per decision.
//
// stdin  : {"kind":"route|skills|retrieve|memory_recall|memory_write|compress|orchestrate","input":{...},"mode":"auto|luna",
//           "controller":{"model":"gpt-6-luna","effort":"high"}}
// stdout : one CrewDesk Decision envelope (camelCase)
//
// Controller contract: the caller-selected model (default "gpt-6-luna") and reasoning.effort
// (default "high"), store false, bounded max_output_tokens, one request, no retry, no model
// substitution, official endpoint only. Unsupported selections are refused before any request.
// The API key is read only from the inherited environment (LUNA_API_KEY, then OPENAI_API_KEY);
// no env file, config file or repository is scanned and no key is ever printed.
// An explicitly configured OPENAI_PROJECT_ID / OPENAI_ORG_ID (or OPENAI_ORGANIZATION) becomes
// the OpenAI-Project / OpenAI-Organization header so billing stays on the chosen project.
// Provenance (controllerModel/controllerEffort) is filled by this host side, never by the model.
import fs from 'node:fs';
import { pathToFileURL } from 'node:url';

export const ENDPOINT = 'https://api.openai.com/v1/responses';
// Selectable control models. The default keeps the original fixed contract; the other three
// are opt-in selections that a caller must name explicitly.
export const CONTROLLER_MODELS = ['gpt-6-luna', 'gpt-6.1-sol', 'gpt-6.1-terra', 'gpt-6-astra'];
export const CONTROLLER_MODEL = 'gpt-6-luna';
// Selectable reasoning efforts for the control model, lowest first.
export const CONTROLLER_EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max'];
export const CONTROLLER_EFFORT = 'high';
export const MAX_OUTPUT_TOKENS = 8192;
export const DEFAULT_DEADLINE_MS = 40_000;
export const REDACTED = '[redacted]';

// A selection is honoured only when both halves are known strings; anything else is refused
// before a request exists, so an unsupported name can never be billed or claimed as provenance.
// `controller` must be *absent* to mean "use the documented default": a present-but-wrong shape
// (null, string, array, number) is a caller mistake and must not silently become Luna/high.
export function controllerSelection(request) {
  const envelope = asObject(request);
  const declared = envelope.controller;
  if (declared !== undefined && (declared === null || typeof declared !== 'object')) {
    fail('controller selection must be a JSON object when present');
  }
  if (Array.isArray(declared)) {
    fail('controller selection must be a JSON object, not an array');
  }
  const raw = declared === undefined ? {} : declared;
  if (raw.model !== undefined && typeof raw.model !== 'string') {
    fail('controller.model must be a string');
  }
  if (raw.effort !== undefined && typeof raw.effort !== 'string') {
    fail('controller.effort must be a string');
  }
  const model = raw.model === undefined ? CONTROLLER_MODEL : raw.model;
  const effort = raw.effort === undefined ? CONTROLLER_EFFORT : raw.effort;
  if (!CONTROLLER_MODELS.includes(model)) {
    fail('caller selected an unsupported control model');
  }
  if (!CONTROLLER_EFFORTS.includes(effort)) {
    fail('caller selected an unsupported control-model reasoning effort');
  }
  return { model, effort };
}

const KINDS = [
  'route',
  'skills',
  'retrieve',
  'memory_recall',
  'memory_write',
  'compress',
  'orchestrate',
];
const EFFORTS = ['none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'];
const MEMORY_TYPES = ['user', 'feedback', 'project', 'reference'];
const STEP_LIMIT = 12;
const CHUNK_TEXT_LIMIT = 4_000;
const MEMORY_TEXT_LIMIT = 2_000;
const SEGMENT_TEXT_LIMIT = 1_200;
const CANDIDATE_LIMIT = 60;
const SEGMENT_LIMIT = 80;
const TASK_LIMIT = 12;
const OBJECTIVE_LIMIT = 4_000;
const PROMPT_LIMIT = 2_000;

const ROLE = [
  'You are the CrewDesk control model. Advice only: you never execute, authorize or persist anything.',
  'Reply with exactly one JSON object that matches the supplied schema and nothing else.',
  'Never invent identifiers; choose only from the candidates given by the caller.',
  'Never output cost, prices, token counts, latency, provider names, sources, or commentary.',
  'If no candidate is suitable, choose the safest permitted option rather than inventing one.',
].join(' ');

const KINDS_TEXT = {
  route: [
    'Pick the single best worker model and worker effort for the task.',
    '"model" must be one of the candidate ids.',
    '"effort" must be one of the efforts listed for the chosen model.',
    '"fallbackChain" may only list candidate ids with a strictly higher tier than the chosen model, in preference order.',
    'All probabilities are numbers between 0 and 1.',
  ],
  skills: [
    'Select at most maxSkills skills from the catalog that best help this task.',
    'Only catalog names may be selected, each at most once.',
    'Every item needs a short concrete reason.',
  ],
  retrieve: [
    'Decide whether repository context is needed and, if so, which candidate chunks to read.',
    'Only candidate ids may be chosen, each at most once; prefer few high-signal chunks.',
    'Set needed to false when the task can be answered without any chunk.',
  ],
  memory_recall: [
    'Select at most limit stored memories that apply to the query.',
    'Only candidate memory ids may be chosen, each at most once; prefer none over irrelevance.',
  ],
  memory_write: [
    'Decide whether an observation should be skipped, saved as new memory, or merged into an existing memory.',
    'Use "update" only with a targetId from the supplied memories; otherwise use "save_new" or "skip".',
    'Use "skip" for one-off, non-durable, duplicate or sensitive content.',
  ],
  compress: [
    'Decide how to shrink old context. Pinned and system segments are protected; recent turns are protected.',
    'Actions are "keep", "summarize" or "drop"; drop only when the content is clearly expendable.',
    'For every "summarize" action return one summary that is much shorter than the original text.',
    'Only the listed segments may be named; segments that are not listed stay unchanged.',
    'Set compact to false when no change is worthwhile.',
  ],
  orchestrate: [
    'Split the objective into the smallest useful set of parallel and sequential tasks.',
    'Each task needs a unique nonempty id, one capability from the allowed list, a self-contained prompt,',
    'the ids of tasks that must finish first, at least one approved write scope, and an integer priority.',
    'Prefer few tasks; never exceed maxTasks; never create a dependency cycle.',
    'Never choose models, prices, cwd, argv, budgets, timeouts or state paths: the caller owns those.',
  ],
};

// Recognized secret shapes. Detection drives rejection (a sensitive observation is never sent);
// redaction masks only the matched span, so ordinary text such as "task-1" or "task-based" survives.
const SECRET_PATTERNS = [
  /-----BEGIN[ A-Z]*PRIVATE KEY-----[\s\S]*?-----END[ A-Z]*PRIVATE KEY-----/gi,
  /\bsk-[A-Za-z0-9_-]{16,}/g,
  /\bgithub_pat_[A-Za-z0-9_]{16,}/g,
  /\bghp_[A-Za-z0-9]{16,}/g,
  /\bxox[abprs]-[A-Za-z0-9-]{10,}/g,
  /\bAKIA[0-9A-Z]{12,}/g,
  /\bBearer\s+[A-Za-z0-9._~+/=-]{8,}/gi,
  // A full key-like assignment is masked as one span, so neither the name nor the value leaves.
  /["']?\b(?:password|passwd|pwd|secret|token|api[_-]?key|access[_-]?key|client[_-]?secret)["']?\s*[:=]\s*(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[^\s,;}\]]+)/gi,
  /(?:密碼|金鑰|權杖)\s*[:=]\s*\S+/g,
];
const SECRET_MARKERS = [
  '-----begin',
  'sk-',
  'github_pat_',
  'ghp_',
  'bearer ',
  'password=',
  'password:',
  'api_key=',
  'api_key:',
  'token=',
  'token:',
  'secret=',
  '密碼=',
];

const fail = (message) => {
  throw new Error(message);
};
const asArray = (value) => (Array.isArray(value) ? value : []);
const asString = (value) => (typeof value === 'string' ? value : '');
const asObject = (value) =>
  value && typeof value === 'object' && !Array.isArray(value) ? value : {};
const count = (value, fallback) =>
  Number.isInteger(value) && value >= 0 ? value : fallback;
const probability = (value) =>
  typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= 1
    ? value
    : null;
const unique = (values) => [...new Set(values)];
const clip = (value, limit) => {
  const chars = [...asString(value)];
  return chars.length > limit ? `${chars.slice(0, limit).join('')}…` : chars.join('');
};
const looksSecret = (value) => {
  const lower = asString(value).toLowerCase();
  return SECRET_MARKERS.some((marker) => lower.includes(marker));
};

/** Masks only recognized secret spans; the rest of the text is preserved verbatim. */
export function redact(value) {
  let text = asString(value);
  for (const pattern of SECRET_PATTERNS) {
    text = text.replace(pattern, REDACTED);
  }
  return text;
}

/** Deep copy with every string redacted. The caller's own objects are never mutated. */
export function redactDeep(value) {
  if (typeof value === 'string') return redact(value);
  if (Array.isArray(value)) return value.map(redactDeep);
  if (value && typeof value === 'object') {
    return Object.fromEntries(
      Object.entries(value).map(([key, entry]) => [key, redactDeep(entry)]),
    );
  }
  return value;
}

// Mirrors the Rust decision boundary (src/automation/decision/local.rs::estimate_tokens)
// so token accounting agrees with the final validator.
export function estimateTokens(value) {
  const text = asString(value);
  let cjk = 0;
  let total = 0;
  for (const char of text) {
    total += 1;
    const code = char.codePointAt(0);
    if ((code >= 0x3400 && code <= 0x9fff) || (code >= 0xf900 && code <= 0xfaff)) {
      cjk += 1;
    }
  }
  return cjk + Math.ceil((total - cjk) / 4);
}

// Mirrors RouteInput::eligible in src/automation/decision/types.rs: the controller may
// only choose among candidates the Rust boundary would accept.
function eligibleModels(input) {
  const contextTokens = count(input.contextTokens, 0);
  const requires = asArray(input.requires).filter((cap) => typeof cap === 'string');
  const candidates = Array.isArray(input.candidates) ? input.candidates : null;
  return asArray(input.models)
    .filter((model) => {
      const id = asString(asObject(model).id);
      if (!id.trim()) return false;
      if (candidates && !candidates.includes(id)) return false;
      const window = count(asObject(model).contextWindow, 200_000);
      if (!(window * 5 >= contextTokens * 6)) return false;
      const capabilities = asArray(asObject(model).capabilities);
      if (!requires.every((capability) => capabilities.includes(capability))) return false;
      if (input.localOnly === true && asObject(model).local !== true) return false;
      return true;
    })
    .map((model) => {
      const declared = asArray(model.efforts).filter((effort) => EFFORTS.includes(effort));
      return {
        id: asString(model.id),
        tier: count(model.tier, 1) || 1,
        // Rust requires a nonempty, known effort list; an absent list means the default ladder.
        // Unknown or empty lists are rejected by the Rust input boundary before this adapter runs.
        efforts: declared.length ? declared : ['low', 'medium', 'high', 'xhigh', 'max'],
        local: model.local === true,
        strengths: clip(model.strengths, 200),
      };
    })
    .sort((left, right) => left.tier - right.tier);
}

function objectSchema(properties) {
  return {
    type: 'object',
    additionalProperties: false,
    required: Object.keys(properties),
    properties,
  };
}
const stringSchema = { type: 'string' };
const booleanSchema = { type: 'boolean' };
const probabilitySchema = { type: 'number' };

function pairsSchema(keys) {
  return {
    type: 'array',
    items: objectSchema({
      [keys]: stringSchema,
      probability: probabilitySchema,
    }),
  };
}

// Each plan turns the caller's typed input into one prompt payload, one strict result
// schema and one host-side finisher. The finisher never trusts model-supplied cost,
// tokens, source, path, text or identity: it restores them from the caller's input.
const PLANS = {
  route(input) {
    const eligible = eligibleModels(input);
    if (!eligible.length) fail('route input has no eligible model');
    const tier = new Map(eligible.map((model) => [model.id, model.tier]));
    const efforts = new Map(eligible.map((model) => [model.id, model.efforts]));
    const payload = {
      task: asString(input.task),
      steps: asArray(input.steps).slice(-STEP_LIMIT),
      contextTokens: count(input.contextTokens, 0),
      requires: asArray(input.requires),
      localOnly: input.localOnly === true,
      models: eligible,
    };
    return {
      payload,
      schema: objectSchema({
        model: stringSchema,
        effort: stringSchema,
        fallbackChain: { type: 'array', items: stringSchema },
        modelProbabilities: pairsSchema('model'),
        effortProbabilities: pairsSchema('effort'),
      }),
      finish(output) {
        const model = asString(output.model);
        if (!tier.has(model)) fail('controller selected a model outside the candidates');
        const effort = asString(output.effort);
        if (!efforts.get(model).includes(effort)) {
          fail('controller selected an effort the model does not offer');
        }
        const chosen = tier.get(model);
        const fallbackChain = unique(
          asArray(output.fallbackChain)
            .map(asString)
            .filter((id) => tier.has(id) && tier.get(id) > chosen),
        );
        const modelProbabilities = {};
        for (const entry of asArray(output.modelProbabilities).slice(0, CANDIDATE_LIMIT)) {
          const id = asString(asObject(entry).model);
          const value = probability(asObject(entry).probability);
          if (tier.has(id) && value !== null && !(id in modelProbabilities)) {
            modelProbabilities[id] = value;
          }
        }
        const effortProbabilities = {};
        for (const entry of asArray(output.effortProbabilities)) {
          const name = asString(asObject(entry).effort);
          const value = probability(asObject(entry).probability);
          if (EFFORTS.includes(name) && value !== null && !(name in effortProbabilities)) {
            effortProbabilities[name] = value;
          }
        }
        return {
          model,
          effort,
          fallbackChain,
          modelProbabilities:
            Object.keys(modelProbabilities).length > 0 ? modelProbabilities : null,
          effortProbabilities:
            Object.keys(effortProbabilities).length > 0 ? effortProbabilities : null,
        };
      },
    };
  },

  skills(input) {
    const catalog = asArray(input.catalog).map((skill) => ({
      name: asString(asObject(skill).name),
      description: clip(asObject(skill).description, 300),
      path: asObject(skill).path ?? null,
    }));
    const maxSkills = Math.max(1, count(input.maxSkills, 3));
    return {
      payload: { task: asString(input.task), maxSkills, catalog },
      schema: objectSchema({
        selected: {
          type: 'array',
          items: objectSchema({
            name: stringSchema,
            probability: probabilitySchema,
            reason: stringSchema,
          }),
        },
      }),
      finish(output) {
        const selected = [];
        const seen = new Set();
        for (const entry of asArray(output.selected)) {
          const name = asString(asObject(entry).name);
          if (seen.has(name)) continue;
          const original = catalog.find((skill) => skill.name === name);
          if (!original) fail('controller selected a skill outside the catalog');
          seen.add(name);
          selected.push({
            name,
            path: original.path,
            probability: probability(asObject(entry).probability),
            reason: asString(asObject(entry).reason).trim() || 'controller gave no reason',
          });
          if (selected.length >= maxSkills) break;
        }
        return { selected, considered: catalog.length };
      },
    };
  },

  retrieve(input) {
    const budgetTokens = Math.max(1, count(input.budgetTokens, 4_000));
    const candidates = asArray(input.candidates).slice(0, CANDIDATE_LIMIT).map((chunk) => ({
      id: asString(asObject(chunk).id),
      source: asString(asObject(chunk).source),
      text: asString(asObject(chunk).text),
      startLine: asObject(chunk).startLine ?? null,
      endLine: asObject(chunk).endLine ?? null,
    }));
    return {
      payload: {
        query: asString(input.query),
        budgetTokens,
        force: input.force === true,
        candidates: candidates.map((chunk) => ({
          ...chunk,
          text: clip(chunk.text, CHUNK_TEXT_LIMIT),
        })),
      },
      schema: objectSchema({ needed: booleanSchema, chunks: pairsSchema('id') }),
      finish(output) {
        const chosen = [];
        const seen = new Set();
        let tokens = 0;
        for (const entry of asArray(output.chunks)) {
          const id = asString(asObject(entry).id);
          if (seen.has(id)) continue;
          const chunk = candidates.find((candidate) => candidate.id === id);
          if (!chunk) fail('controller selected a chunk outside the candidates');
          const cost = estimateTokens(chunk.text);
          if (tokens + cost > budgetTokens) continue;
          seen.add(id);
          tokens += cost;
          chosen.push({
            id: chunk.id,
            source: chunk.source,
            text: chunk.text,
            startLine: chunk.startLine,
            endLine: chunk.endLine,
            probability: probability(asObject(entry).probability),
          });
        }
        // The controller's own `needed` answer decides; the caller's `force` only documents a
        // preference and is never allowed to override a "not needed" answer. Returning chunks
        // together with needed:false is contradictory, so the selection is discarded.
        const needed = output.needed === true;
        return {
          needed,
          chunks: needed ? chosen : [],
          tokens: needed ? tokens : 0,
          considered: candidates.length,
        };
      },
    };
  },

  memory_recall(input) {
    const limit = Math.max(1, count(input.limit, 5));
    const memories = asArray(input.memories)
      .slice(0, CANDIDATE_LIMIT)
      .map((memory) => ({
        id: asString(asObject(memory).id),
        type: asString(asObject(memory).type),
        text: asString(asObject(memory).text),
      }))
      .filter((memory) => !looksSecret(memory.text));
    return {
      payload: {
        query: asString(input.query),
        limit,
        memories: memories.map((memory) => ({
          ...memory,
          text: clip(memory.text, MEMORY_TEXT_LIMIT),
        })),
      },
      schema: objectSchema({ memories: pairsSchema('id') }),
      finish(output) {
        const selected = [];
        const seen = new Set();
        for (const entry of asArray(output.memories)) {
          const id = asString(asObject(entry).id);
          if (seen.has(id)) continue;
          const original = memories.find((memory) => memory.id === id);
          if (!original) fail('controller selected a memory outside the candidates');
          seen.add(id);
          selected.push({
            id,
            type: original.type,
            text: original.text,
            probability: probability(asObject(entry).probability),
          });
          if (selected.length >= limit) break;
        }
        return { memories: selected, considered: asArray(input.memories).length };
      },
    };
  },

  memory_write(input) {
    const observation = asString(input.observation).trim();
    if (!observation) fail('memory observation is empty');
    if (looksSecret(observation)) {
      fail('secret observation is never sent to the controller');
    }
    const memories = asArray(input.memories)
      .slice(0, CANDIDATE_LIMIT)
      .map((memory) => ({
        id: asString(asObject(memory).id),
        type: asString(asObject(memory).type),
        text: asString(asObject(memory).text),
      }))
      .filter((memory) => !looksSecret(memory.text));
    const known = new Set(memories.map((memory) => memory.id));
    const fallbackType = MEMORY_TYPES.includes(asString(input.type))
      ? asString(input.type)
      : 'user';
    return {
      payload: {
        observation,
        source: asString(input.source) || 'user',
        requestedType: MEMORY_TYPES.includes(asString(input.type))
          ? asString(input.type)
          : null,
        memories: memories.map((memory) => ({
          ...memory,
          text: clip(memory.text, MEMORY_TEXT_LIMIT),
        })),
      },
      schema: objectSchema({
        action: { type: 'string', enum: ['skip', 'save_new', 'update'] },
        type: { type: 'string', enum: MEMORY_TYPES },
        // Strict schemas express an optional value as a union with null.
        targetId: { anyOf: [{ type: 'string' }, { type: 'null' }] },
      }),
      finish(output) {
        const action = ['skip', 'save_new', 'update'].includes(asString(output.action))
          ? asString(output.action)
          : 'skip';
        const type = MEMORY_TYPES.includes(asString(output.type))
          ? asString(output.type)
          : fallbackType;
        if (action === 'skip') {
          return {
            action,
            type,
            targetId: null,
            text: null,
            applied: false,
            memory: null,
          };
        }
        const target = asString(output.targetId);
        // An update must name a memory the caller supplied. Coercing it into save_new would
        // silently create a different record, so the whole decision is rejected instead:
        // auto falls back to local rules, luna reports the failure.
        if (action === 'update') {
          if (!known.has(target)) {
            fail('controller chose to update a memory outside the candidates');
          }
          return {
            action,
            type,
            targetId: target,
            text: observation,
            applied: false,
            memory: null,
          };
        }
        return {
          action: 'save_new',
          type,
          targetId: null,
          text: observation,
          applied: false,
          memory: null,
        };
      },
    };
  },

  compress(input) {
    const window = Math.max(1, count(input.window, 1));
    // Every segment is retained for host accounting and for the final proposal; only a bounded
    // window of candidates is sent to the controller. Segments that are not sent stay "keep".
    const segments = asArray(input.segments).map((segment) => {
      const text = asString(asObject(segment).text);
      return {
        id: asString(asObject(segment).id),
        role: asString(asObject(segment).role),
        text,
        turn: count(asObject(segment).turn, 0),
        tokens:
          Number.isInteger(asObject(segment).tokens) && asObject(segment).tokens >= 0
            ? asObject(segment).tokens
            : estimateTokens(text),
        pinned: asObject(segment).pinned === true,
      };
    });
    const newest = segments.reduce((max, segment) => Math.max(max, segment.turn), 0);
    const protectedIds = segments
      .filter(
        (segment) =>
          segment.pinned || segment.role === 'system' || newest - segment.turn < 2,
      )
      .map((segment) => segment.id);
    const offered = segments.slice(0, SEGMENT_LIMIT);
    const offeredIds = new Set(offered.map((segment) => segment.id));
    return {
      payload: {
        window,
        goal: asString(input.goal),
        force: input.force === true,
        newestTurn: newest,
        totalSegments: segments.length,
        protectedIds,
        segments: offered.map((segment) => ({
          ...segment,
          text: clip(segment.text, SEGMENT_TEXT_LIMIT),
        })),
      },
      schema: objectSchema({
        compact: booleanSchema,
        actions: {
          type: 'array',
          items: objectSchema({
            id: stringSchema,
            action: { type: 'string', enum: ['keep', 'summarize', 'drop'] },
          }),
        },
        summaries: {
          type: 'array',
          items: objectSchema({ id: stringSchema, text: stringSchema }),
        },
      }),
      finish(output) {
        const before = segments.reduce((sum, segment) => sum + segment.tokens, 0);
        const requested = new Map();
        for (const entry of asArray(output.actions)) {
          const id = asString(asObject(entry).id);
          const action = asString(asObject(entry).action);
          if (offeredIds.has(id) && !requested.has(id)) {
            requested.set(id, action);
          }
        }
        const summaries = new Map();
        for (const entry of asArray(output.summaries)) {
          const id = asString(asObject(entry).id);
          const body = asString(asObject(entry).text);
          if (offeredIds.has(id) && !summaries.has(id) && body.trim()) {
            summaries.set(id, body.trim());
          }
        }
        const actions = {};
        const proposed = [];
        let changed = false;
        for (const segment of segments) {
          let action = requested.get(segment.id) ?? 'keep';
          if (protectedIds.includes(segment.id)) action = 'keep';
          let text = segment.text;
          let tokens = segment.tokens;
          if (action === 'summarize') {
            const summary = summaries.get(segment.id);
            const estimated = summary ? estimateTokens(summary) : Infinity;
            if (summary && estimated < segment.tokens) {
              text = summary;
              tokens = estimated;
            } else {
              action = 'keep';
            }
          }
          if (action !== 'keep') changed = true;
          actions[segment.id] = action;
          if (action !== 'drop') {
            proposed.push({ ...segment, text, tokens });
          }
        }
        const after = proposed.reduce((sum, segment) => sum + segment.tokens, 0);
        if (output.compact !== true || !changed) {
          return {
            compact: false,
            actions: {},
            segments: null,
            tokensBefore: before,
            tokensAfter: before,
            ratioAfter: before / window,
          };
        }
        return {
          compact: true,
          actions,
          segments: proposed,
          tokensBefore: before,
          tokensAfter: after,
          ratioAfter: after / window,
        };
      },
    };
  },

  orchestrate(input) {
    const objective = asString(input.objective).trim();
    if (!objective) fail('orchestration objective is empty');
    const scopes = asArray(input.writeScopes).map(asString).filter(Boolean);
    if (!scopes.length) fail('orchestration requires at least one approved write scope');
    const capabilities = asArray(input.capabilities).map(asString).filter(Boolean);
    if (!capabilities.length) fail('orchestration requires at least one agent capability');
    const maxTasks = Math.min(
      TASK_LIMIT,
      Math.max(1, count(input.maxTasks, Math.min(8, capabilities.length + 2))),
    );
    return {
      payload: {
        objective: clip(objective, OBJECTIVE_LIMIT),
        maxTasks,
        capabilities,
        writeScopes: scopes,
      },
      schema: objectSchema({
        tasks: {
          type: 'array',
          items: objectSchema({
            id: stringSchema,
            capability: stringSchema,
            prompt: stringSchema,
            dependsOn: { type: 'array', items: stringSchema },
            writeScopes: { type: 'array', items: stringSchema },
            priority: { type: 'integer' },
          }),
        },
      }),
      finish(output) {
        const tasks = [];
        const seen = new Set();
        const proposed = asArray(output.tasks);
        if (proposed.length > maxTasks) fail('controller exceeded the maximum task count');
        for (const entry of proposed) {
          const task = asObject(entry);
          const id = asString(task.id).trim();
          if (!id) fail('controller returned a task without an id');
          if (seen.has(id)) fail('controller returned duplicate task ids');
          const capability = asString(task.capability);
          if (!capabilities.includes(capability)) {
            fail('controller selected a capability no agent offers');
          }
          const prompt = asString(task.prompt).trim();
          if (!prompt) fail('controller returned a task without a prompt');
          const declared = asArray(task.writeScopes).map(asString);
          if (!declared.length) fail('controller returned a task without write scopes');
          // Only whole, already-approved relative scopes are permitted: the controller can
          // narrow the caller's set but never widen it or introduce a new path.
          const chosen = unique(declared);
          for (const scope of chosen) {
            if (!scopes.includes(scope)) {
              fail('controller returned a write scope the caller did not approve');
            }
          }
          seen.add(id);
          tasks.push({
            id,
            capability,
            prompt: clip(prompt, PROMPT_LIMIT),
            dependsOn: unique(asArray(task.dependsOn).map(asString).filter(Boolean)),
            writeScopes: chosen,
            priority: Number.isInteger(task.priority) ? task.priority : 0,
          });
        }
        if (!tasks.length) fail('controller returned no tasks');
        const ids = new Set(tasks.map((task) => task.id));
        for (const task of tasks) {
          for (const dependency of task.dependsOn) {
            if (!ids.has(dependency)) fail('controller returned an unknown task dependency');
            if (dependency === task.id) fail('controller made a task depend on itself');
          }
        }
        // Detached cycle check: the scheduler would otherwise block every task silently.
        const resolved = new Set();
        while (resolved.size < tasks.length) {
          const before = resolved.size;
          for (const task of tasks) {
            if (
              !resolved.has(task.id) &&
              task.dependsOn.every((dependency) => resolved.has(dependency))
            ) {
              resolved.add(task.id);
            }
          }
          if (resolved.size === before) fail('controller returned a dependency cycle');
        }
        return { tasks, considered: asArray(output.tasks).length };
      },
    };
  },
};

const REASONS = {
  route: 'result.effort is the worker effort; controllerEffort is the control model effort',
  memory_write: 'memory decisions are advisory; nothing is persisted',
  compress: 'compression is a proposal; no transcript is modified',
  orchestrate: 'task decomposition only; no task, agent or command is executed',
};

export function readUsage(usage) {
  if (!usage || typeof usage !== 'object' || Array.isArray(usage)) return null;
  const number = (value) =>
    typeof value === 'number' && Number.isFinite(value) && value >= 0
      ? Math.round(value)
      : null;
  return {
    inputTokens: number(usage.input_tokens),
    cachedInputTokens: number(asObject(usage.input_tokens_details).cached_tokens),
    outputTokens: number(usage.output_tokens),
    reasoningTokens: number(asObject(usage.output_tokens_details).reasoning_tokens),
    totalTokens: number(usage.total_tokens),
  };
}

// Parses the raw wire response. `output_text` at the top level is an SDK convenience,
// not part of the HTTP payload, so only output[].message.content[].output_text is used.
export function parseControllerResponse(payload, expected = {}) {
  const model = expected.model ?? CONTROLLER_MODEL;
  const effort = expected.effort ?? CONTROLLER_EFFORT;
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    fail('controller returned a malformed response object');
  }
  if (payload.error) fail('controller reported an error');
  if (payload.status !== 'completed') {
    fail('controller response status is not completed');
  }
  if (payload.incomplete_details) fail('controller response was incomplete');
  // The identity must match what this host actually requested; a different model or effort
  // returned by the service is rejected rather than recorded as the caller's selection.
  if (payload.model !== undefined && payload.model !== model) {
    fail('controller reported an unexpected model identity');
  }
  const reported = asObject(payload.reasoning).effort;
  if (reported !== undefined && reported !== effort) {
    fail('controller reported an unexpected reasoning effort');
  }
  let text = '';
  let found = false;
  for (const item of asArray(payload.output)) {
    if (asObject(item).type !== 'message') continue; // reasoning and other items are ignored
    if (item.role !== undefined && item.role !== 'assistant') continue;
    for (const part of asArray(asObject(item).content)) {
      if (asObject(part).type === 'refusal') fail('controller refused the decision request');
      if (asObject(part).type !== 'output_text') continue;
      if (typeof asObject(part).text !== 'string') {
        fail('controller output_text was not a string');
      }
      text += part.text;
      found = true;
    }
  }
  if (!found) fail('controller returned no output_text content');
  let output;
  try {
    output = JSON.parse(text.trim());
  } catch {
    fail('controller output_text was not JSON');
  }
  if (!output || typeof output !== 'object' || Array.isArray(output)) {
    fail('controller output_text was not a JSON object');
  }
  return { output, usage: readUsage(payload.usage) };
}

function apiKey(env) {
  const key = asString(env.LUNA_API_KEY) || asString(env.OPENAI_API_KEY);
  if (!key.trim()) fail('no controller key in the inherited environment');
  return key;
}

// An explicitly configured project/organization is forwarded so a multi-project key cannot
// silently bill the default project. Only these opt-in headers are added; nothing is guessed
// and no other credential source is consulted.
function attributionHeaders(env) {
  const headers = {};
  const project = asString(env.OPENAI_PROJECT_ID).trim();
  const organization =
    asString(env.OPENAI_ORG_ID).trim() || asString(env.OPENAI_ORGANIZATION).trim();
  if (project) headers['OpenAI-Project'] = project;
  if (organization) headers['OpenAI-Organization'] = organization;
  return headers;
}

async function requestOnce({ fetchImpl, key, body, deadlineMs, headers = {} }) {
  const controller = new AbortController();
  let timer;
  const deadline = new Promise((_, reject) => {
    timer = setTimeout(() => {
      controller.abort();
      reject(new Error('controller request exceeded its deadline'));
    }, deadlineMs);
    timer.unref?.();
  });
  try {
    const response = await Promise.race([
      fetchImpl(ENDPOINT, {
        method: 'POST',
        headers: {
          authorization: `Bearer ${key}`,
          'content-type': 'application/json',
          ...headers,
        },
        body: JSON.stringify(body),
        redirect: 'error',
        signal: controller.signal,
      }),
      deadline,
    ]);
    if (!response || typeof response.status !== 'number') {
      fail('controller transport returned an unusable response');
    }
    if (response.status !== 200) {
      fail(`controller request failed with HTTP ${response.status}`);
    }
    if (typeof response.json !== 'function') {
      fail('controller transport cannot decode JSON');
    }
    try {
      return await response.json();
    } catch {
      fail('controller returned a malformed response body');
    }
  } finally {
    clearTimeout(timer);
  }
}

/**
 * Runs one advisory decision through the fixed Responses controller.
 * `options.fetchImpl`, `options.env`, `options.now` and `options.deadlineMs` exist for
 * offline tests; the CLI always uses the Node built-in fetch, the process environment,
 * the default deadline and the constant endpoint.
 */
export async function runDecision(request, options = {}) {
  const {
    fetchImpl = globalThis.fetch,
    env = process.env,
    now = () => Date.now(),
    deadlineMs = DEFAULT_DEADLINE_MS,
  } = options;
  const started = now();
  if (!request || typeof request !== 'object' || Array.isArray(request)) {
    fail('adapter stdin must be one JSON object');
  }
  const kind = asString(request.kind);
  if (!KINDS.includes(kind)) fail('unknown decision kind');
  const mode = request.mode ?? 'auto';
  if (mode !== 'auto' && mode !== 'luna') {
    fail('the controller adapter only runs in auto or luna mode');
  }
  const input = asObject(request.input);
  const plan = PLANS[kind](input);
  // The caller's selection decides the actual wire model and reasoning effort. An absent
  // `controller` object keeps the documented default, so existing configs stay unchanged.
  const selection = controllerSelection(request);
  const key = apiKey(env);
  if (typeof fetchImpl !== 'function') {
    fail('fetch is unavailable; Node 22 or newer is required');
  }
  // Deep-redact only the outbound payload: recognized secrets never leave the machine, while
  // the host still keeps the caller's original text for rebuilding the result.
  const sent = redactDeep(plan.payload);
  const body = {
    model: selection.model,
    reasoning: { effort: selection.effort },
    store: false,
    stream: false,
    max_output_tokens: MAX_OUTPUT_TOKENS,
    instructions: redact(`${ROLE} ${KINDS_TEXT[kind].join(' ')}`),
    input: [
      {
        role: 'user',
        content: [{ type: 'input_text', text: JSON.stringify(sent) }],
      },
    ],
    text: {
      format: {
        type: 'json_schema',
        name: `${kind}_decision`,
        strict: true,
        schema: plan.schema,
      },
    },
  };
  const payload = await requestOnce({
    fetchImpl,
    key,
    body,
    deadlineMs,
    headers: attributionHeaders(env),
  });
  const { output, usage } = parseControllerResponse(payload, selection);
  const result = plan.finish(output);
  const reasons = [
    `OpenAI Responses controller ${selection.model} at reasoning effort ${selection.effort}; advisory only`,
  ];
  if (REASONS[kind]) reasons.push(REASONS[kind]);
  const elapsed = Number(now()) - Number(started);
  return {
    kind,
    source: 'luna',
    result,
    confidence: null,
    reasons,
    cost: null,
    tokens: usage,
    calls: 1,
    latencyMs: Number.isFinite(elapsed) && elapsed > 0 ? Math.round(elapsed) : 0,
    // Host-generated provenance: exactly the values this process put on the wire.
    controllerModel: selection.model,
    controllerEffort: selection.effort,
  };
}

const main = async () => {
  const raw = fs.readFileSync(0, 'utf8');
  let request;
  try {
    request = JSON.parse(raw);
  } catch {
    fail('adapter stdin must be one JSON object');
  }
  const decision = await runDecision(request);
  process.stdout.write(`${JSON.stringify(decision)}\n`);
};

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(() => {
    // Fixed text only: never echo task text, model output or credentials.
    process.stderr.write(
      'luna responses adapter failed; check Node 22+, the inherited controller key, network and mode\n',
    );
    process.exitCode = 1;
  });
}
