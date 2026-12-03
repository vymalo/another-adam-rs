// The three wires a model call can speak (ADR 0097) and what the meter reads of each one's usage.
//
// The fields are the ones adam's own wire crates read, so the bench and adam count the same thing:
//   chat       `usage.prompt_tokens`, `completion_tokens`, `prompt_tokens_details.cached_tokens` / `cache_write_tokens`,
//              `completion_tokens_details.reasoning_tokens`            (crates/adam-model-openai/src/wire.rs)
//   responses  `usage.input_tokens`, `output_tokens`, `input_tokens_details.cached_tokens` / `cache_write_tokens`,
//              `output_tokens_details.reasoning_tokens`                (crates/adam-model-responses/src/wire.rs, `usage`)
//   anthropic  `usage.input_tokens` (what was neither read from nor written to the cache), `output_tokens`,
//              `cache_read_input_tokens`, `cache_creation_input_tokens` or, without it, the sum of
//              `cache_creation.ephemeral_5m_input_tokens` and `ephemeral_1h_input_tokens`
//                                                                       (crates/adam-model-anthropic/src/wire.rs, `usage`)
// A part the wire does not report is null: unknown, never 0. A call whose totals are missing has no usable usage.
// *Verified 2026-12-03*: the field names above, read from those crates in this repository (their own notes cite the
// providers' references as verified 2026-11-29). The streaming events are read as the crates read them: Responses
// `response.completed` / `response.incomplete` / `response.failed` carry `response.usage`; Anthropic `message_start`
// (`message.usage`) and `message_delta` (`usage`) are merged key by key, a later number replacing an earlier one.
import { normalizeUsage } from './cost.mjs';

export const WIRES = Object.freeze(['chat', 'responses', 'anthropic']);
export const DEFAULT_WIRE = 'responses';
/** The path each wire adds to the endpoint's base (which ends with /v1), and what the agent adds to the meter's. */
export const WIRE_SUFFIX = Object.freeze({ chat: '/chat/completions', responses: '/responses', anthropic: '/messages' });
/** The `anthropic-version` adam sends by default (crates/adam-model-anthropic/src/lib.rs, `DEFAULT_VERSION`). */
export const ANTHROPIC_VERSION = '2023-06-01';

const isObject = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);
const isCount = (v) => Number.isSafeInteger(v) && v >= 0;
const count = (obj, name) => (isObject(obj) && isCount(obj[name]) ? obj[name] : null);

/** The wire of a request path (the part after `/v1`), or null. */
export function wireOfSuffix(suffix) {
  return WIRES.find((w) => WIRE_SUFFIX[w] === suffix) ?? null;
}

/**
 * The usage of a response of `wire`, normalised as `Usage::accounted` does (the same shape as `normalizeUsage`):
 * `{input, output, reasoning, cached, cacheWrite}`, a part the wire does not report null. Null when the totals are
 * missing.
 */
export function normalizeWireUsage(wire, raw) {
  if (!isObject(raw)) return null;
  if (wire === 'chat') return normalizeUsage(raw);
  if (wire === 'responses') {
    const input = count(raw, 'input_tokens');
    const output = count(raw, 'output_tokens');
    if (input === null || output === null) return null;
    return accounted({ input, output, reasoning: count(raw.output_tokens_details, 'reasoning_tokens'), cached: count(raw.input_tokens_details, 'cached_tokens'), cacheWrite: count(raw.input_tokens_details, 'cache_write_tokens') });
  }
  if (wire === 'anthropic') {
    const plain = count(raw, 'input_tokens');
    const output = count(raw, 'output_tokens');
    if (plain === null || output === null) return null;
    const read = count(raw, 'cache_read_input_tokens');
    let write = count(raw, 'cache_creation_input_tokens');
    if (write === null && isObject(raw.cache_creation)) {
      const five = count(raw.cache_creation, 'ephemeral_5m_input_tokens');
      const hour = count(raw.cache_creation, 'ephemeral_1h_input_tokens');
      if (five !== null || hour !== null) write = (five ?? 0) + (hour ?? 0);
    }
    // `input_tokens` counts neither cache part: the total is the three added, as the crate does.
    return { input: plain + (read ?? 0) + (write ?? 0), output, reasoning: null, cached: read, cacheWrite: write };
  }
  return null;
}

function accounted({ input, output, reasoning, cached, cacheWrite }) {
  if (reasoning !== null && reasoning > output) output += reasoning;
  if ((cached ?? 0) + (cacheWrite ?? 0) > input) input += (cached ?? 0) + (cacheWrite ?? 0);
  return { input, output, reasoning, cached, cacheWrite };
}

/** Merge the numeric fields of a stream's `usage` objects, later over earlier (Anthropic's `merge_usage`). Nested objects merge the same way. */
export function mergeUsage(into, usage) {
  if (!isObject(usage)) return into;
  for (const [k, v] of Object.entries(usage)) {
    if (typeof v === 'number') into[k] = v;
    else if (isObject(v)) into[k] = mergeUsage(isObject(into[k]) ? into[k] : {}, v);
  }
  return into;
}
