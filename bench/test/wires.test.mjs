// ADR 0097 W7: the meter serves the three wires, reads each one's usage as adam's wire crates do, and the report
// says the cache hit rate and the cost per wire. The numbers of the fixtures are the crates' own tests':
// crates/adam-model-anthropic/tests/wire.rs (10 + 700 read + 90 written, 5 out), crates/adam-model-responses/tests/wire.rs
// (cached 768, written 100).
import assert from 'node:assert/strict';
import http from 'node:http';
import path from 'node:path';
import { test } from 'node:test';
import { CapBook } from '../lib/cap.mjs';
import { normalizeConfig } from '../lib/config.mjs';
import { Ledger } from '../lib/ledger.mjs';
import { foldRecords } from '../lib/ledger.mjs';
import { createMeter } from '../lib/meter.mjs';
import { buildReport } from '../lib/report.mjs';
import { byWire, wireTableRows } from '../lib/wire-report.mjs';
import { mergeUsage, normalizeWireUsage } from '../lib/wires.mjs';
import { TEST_KEY, rawConfig, tmp } from './helpers.mjs';

const ANTHROPIC_USAGE = { input_tokens: 10, cache_read_input_tokens: 700, cache_creation_input_tokens: 90, output_tokens: 5 };
const RESPONSES_USAGE = { input_tokens: 1000, input_tokens_details: { cached_tokens: 768, cache_write_tokens: 100 }, output_tokens: 50, output_tokens_details: { reasoning_tokens: 20 } };
const CHAT_USAGE = { prompt_tokens: 1000, completion_tokens: 50, prompt_tokens_details: { cached_tokens: 400 } };

test('usage per wire: the fields adam\'s crates read, the cache parts as parts of the input', () => {
  assert.deepEqual(normalizeWireUsage('anthropic', ANTHROPIC_USAGE), { input: 800, output: 5, reasoning: null, cached: 700, cacheWrite: 90 });
  assert.deepEqual(normalizeWireUsage('responses', RESPONSES_USAGE), { input: 1000, output: 50, reasoning: 20, cached: 768, cacheWrite: 100 });
  assert.deepEqual(normalizeWireUsage('chat', CHAT_USAGE), { input: 1000, output: 50, reasoning: null, cached: 400, cacheWrite: null });
  // The write total absent: the breakdown by lifetime says the same.
  const byTtl = normalizeWireUsage('anthropic', { input_tokens: 10, output_tokens: 1, cache_read_input_tokens: 0, cache_creation: { ephemeral_5m_input_tokens: 30, ephemeral_1h_input_tokens: 20 } });
  assert.equal(byTtl.cacheWrite, 50);
  assert.equal(byTtl.input, 60);
});

test('unknown is not 0: a wire that reports no cache number says null, and a reported 0 stays 0', () => {
  assert.deepEqual(normalizeWireUsage('responses', { input_tokens: 10, output_tokens: 2 }), { input: 10, output: 2, reasoning: null, cached: null, cacheWrite: null });
  assert.equal(normalizeWireUsage('responses', { input_tokens: 10, output_tokens: 2, input_tokens_details: { cached_tokens: null } }).cached, null);
  assert.deepEqual(normalizeWireUsage('anthropic', { input_tokens: 10, output_tokens: 2 }), { input: 10, output: 2, reasoning: null, cached: null, cacheWrite: null });
  assert.equal(normalizeWireUsage('anthropic', { input_tokens: 10, output_tokens: 2, cache_read_input_tokens: 0 }).cached, 0);
  // No totals, no usable usage: the call is charged its worst case by the meter.
  assert.equal(normalizeWireUsage('responses', { output_tokens: 2 }), null);
  assert.equal(normalizeWireUsage('anthropic', { input_tokens: 2 }), null);
  assert.equal(normalizeWireUsage('anthropic', null), null);
});

test('a Messages stream: message_start and message_delta merge key by key, a later number replaces an earlier one', () => {
  const merged = {};
  mergeUsage(merged, { input_tokens: 10, cache_read_input_tokens: 700, cache_creation_input_tokens: 90, output_tokens: 1 });
  mergeUsage(merged, { output_tokens: 5 });
  assert.deepEqual(normalizeWireUsage('anthropic', merged), { input: 800, output: 5, reasoning: null, cached: 700, cacheWrite: 90 });
});

// ---- the meter, on each wire, against an upstream of fixtures ----

const sse = (events) => events.map((e) => `event: ${e.type}\ndata: ${JSON.stringify(e)}\n\n`).join('');
const FIXTURES = {
  responses: {
    json: { id: 'resp_1', status: 'completed', output: [{ type: 'function_call', call_id: 'c1', name: 'bash', arguments: '{}' }, { type: 'message', content: [] }], usage: RESPONSES_USAGE },
    stream: sse([
      { type: 'response.created', response: { id: 'resp_1' } },
      { type: 'response.output_item.added', output_index: 0, item: { type: 'function_call', call_id: 'c1', name: 'bash' } },
      { type: 'response.output_item.done', output_index: 0, item: { type: 'function_call', call_id: 'c1', name: 'bash', arguments: '{}' } },
      { type: 'response.completed', response: { id: 'resp_1', usage: RESPONSES_USAGE } },
    ]),
  },
  anthropic: {
    json: { type: 'message', role: 'assistant', stop_reason: 'tool_use', content: [{ type: 'text', text: 'ok' }, { type: 'tool_use', id: 'tu1', name: 'bash', input: {} }], usage: ANTHROPIC_USAGE },
    stream: sse([
      { type: 'message_start', message: { id: 'm1', usage: { input_tokens: 10, cache_read_input_tokens: 700, cache_creation_input_tokens: 90, output_tokens: 1 } } },
      { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } },
      { type: 'content_block_start', index: 1, content_block: { type: 'tool_use', id: 'tu1', name: 'bash', input: {} } },
      { type: 'message_delta', delta: { stop_reason: 'tool_use' }, usage: { output_tokens: 5 } },
      { type: 'message_stop' },
    ]),
  },
};
const SUFFIX = { responses: '/responses', anthropic: '/messages' };

async function upstream(t, wire) {
  const seen = [];
  const server = http.createServer((req, res) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
      seen.push({ url: req.url, headers: req.headers, body });
      const f = FIXTURES[wire];
      if (body.stream === true) {
        res.writeHead(200, { 'content-type': 'text/event-stream' });
        return res.end(f.stream);
      }
      const text = JSON.stringify(f.json);
      res.writeHead(200, { 'content-type': 'application/json', 'content-length': Buffer.byteLength(text) });
      res.end(text);
    });
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  t.after(() => new Promise((r) => (server.closeAllConnections(), server.close(r))));
  return { seen, url: `http://127.0.0.1:${server.address().port}` };
}

async function meterFor(t, wire, extra = {}) {
  const up = await upstream(t, wire);
  const cfg = normalizeConfig(rawConfig({ endpoint: `${up.url}/v1`, wire, ...extra }));
  const ledger = Ledger.open(path.join(tmp(t), 'ledger.jsonl'));
  const book = new CapBook(10_000_000);
  const meter = createMeter({ config: cfg, ledger, book, env: { BENCH_MODEL_API_KEY: TEST_KEY } });
  await meter.listen();
  t.after(async () => {
    await meter.close();
    ledger.close();
  });
  assert.equal(book.reserve('r1', 3_000_000), true);
  for (const state of ['Planned', 'Reserved', 'Preparing', 'Running']) ledger.append({ kind: 'state', run: 'r1', state, ...(state === 'Planned' ? { task: 'T1', agent: 'adam', arm: 'max' } : {}), ...(state === 'Reserved' ? { reservedMicro: 3_000_000 } : {}) });
  return { up, ledger, cfg, meter, run: meter.openRun({ run: 'r1', arm: 'max', wire }) };
}

for (const wire of ['responses', 'anthropic']) {
  for (const stream of [false, true]) {
    test(`${wire}, ${stream ? 'streamed' : 'plain'}: forwarded to its own path, usage and tool calls read, the wire in the ledger`, async (t) => {
      const { up, ledger, run, cfg } = await meterFor(t, wire);
      const body = wire === 'responses' ? { model: 'x', input: [{ role: 'user', content: 'hi' }], instructions: 'be brief', stream } : { model: 'x', max_tokens: 99999, system: 'be brief', messages: [{ role: 'user', content: 'hi' }], stream };
      const r = await fetch(`${run.baseUrl}${SUFFIX[wire]}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
      assert.equal(r.status, 200);
      await r.text();
      assert.equal(up.seen[0].url, `/v1${SUFFIX[wire]}`);
      assert.equal(up.seen[0].headers.authorization, `Bearer ${TEST_KEY}`);
      if (wire === 'anthropic') assert.equal(up.seen[0].headers['anthropic-version'], '2023-06-01');
      assert.equal(up.seen[0].body.model, cfg.modelId, 'the configured model id');
      assert.equal(up.seen[0].body[wire === 'responses' ? 'max_output_tokens' : 'max_tokens'], 8192, 'the output limit is the clamp');
      const pending = ledger.records.find((x) => x.kind === 'call' && x.phase === 'pending');
      const settled = ledger.records.find((x) => x.kind === 'call' && x.phase === 'settled');
      assert.equal(pending.wire, wire);
      assert.equal(pending.stream, stream);
      assert.notEqual(pending.prompt, null, 'the system prompt is fingerprinted');
      assert.equal(settled.usageMissing, false);
      assert.deepEqual(settled.usage, wire === 'responses' ? { input: 1000, output: 50, reasoning: 20, cached: 768, cacheWrite: 100 } : { input: 800, output: 5, reasoning: null, cached: 700, cacheWrite: 90 });
      assert.equal(settled.toolCalls, 1);
      assert.deepEqual(settled.toolNames, ['bash']);
    });
  }
}

test('a run speaks its own wire: another wire\'s path is a 404 and nothing is forwarded', async (t) => {
  const { up, run } = await meterFor(t, 'responses');
  for (const suffix of ['/chat/completions', '/messages']) {
    const r = await fetch(`${run.baseUrl}${suffix}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' });
    assert.equal(r.status, 404);
  }
  assert.equal(up.seen.length, 0);
});

test('the gateway\'s own path for a wire, and the price of the wire', async (t) => {
  const { up, ledger, run } = await meterFor(t, 'anthropic', {
    wirePaths: { anthropic: '/anthropic/v1/messages' },
    wirePrices: { anthropic: { cachedInputPerMTok: 0.5, cacheWritePerMTok: 4 } },
  });
  const r = await fetch(`${run.baseUrl}/messages`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ model: 'x', messages: [] }) });
  assert.equal(r.status, 200);
  await r.text();
  assert.equal(up.seen[0].url, '/anthropic/v1/messages');
  const settled = ledger.records.find((x) => x.kind === 'call' && x.phase === 'settled');
  // 10 plain * 3 + 700 * 0.5 + 90 * 4 + 5 * 15 USD per million = 30 + 350 + 360 + 75 = 815 micro-dollars
  assert.equal(settled.costMicro, 815);
});

test('a usage without totals is charged its worst case and flagged, on a new wire as on chat', async (t) => {
  const { ledger, run } = await meterFor(t, 'responses');
  FIXTURES.responses.json.usage = { output_tokens: 3 };
  t.after(() => { FIXTURES.responses.json.usage = RESPONSES_USAGE; });
  const r = await fetch(`${run.baseUrl}/responses`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ model: 'x', input: 'hi' }) });
  await r.text();
  const settled = ledger.records.find((x) => x.kind === 'call' && x.phase === 'settled');
  assert.equal(settled.usageMissing, true);
  assert.equal(settled.usage, null);
});

test('the configuration: the wire defaults to responses, is one of the three, and the paths are plain', () => {
  assert.equal(normalizeConfig(rawConfig()).wire, 'responses');
  assert.equal(normalizeConfig(rawConfig({ wire: 'anthropic' })).wire, 'anthropic');
  assert.throws(() => normalizeConfig(rawConfig({ wire: 'grpc' })), /wire: must be one of/);
  assert.throws(() => normalizeConfig(rawConfig({ wirePaths: { anthropic: 'messages' } })), /wirePaths.anthropic/);
  assert.throws(() => normalizeConfig(rawConfig({ wirePaths: { anthropic: '/a/../b' } })), /wirePaths.anthropic/);
  assert.throws(() => normalizeConfig(rawConfig({ wirePrices: { grpc: {} } })), /unknown field/);
  const cfg = normalizeConfig(rawConfig({ wirePrices: { responses: { cachedInputPerMTok: 0.1 } } }));
  assert.equal(cfg.pricesByWire.responses.cachedInput, 100_000);
  assert.equal(cfg.pricesByWire.chat.cachedInput, 300_000);
});

// ---- the report ----

let tick = 0;
const iso = (ms) => new Date(Date.UTC(2026, 11, 3, 0, 0, 0) + ms).toISOString();
function ledgerOf(calls) {
  const recs = [];
  const runs = new Set(calls.map((c) => c.run));
  for (const run of runs) {
    recs.push({ kind: 'state', run, state: 'Planned', task: 'T1', agent: 'adam', arm: 'max', t: iso(0) }, { kind: 'state', run, state: 'Done', result: { pass: true, exit: 'done' }, t: iso(1) });
  }
  let n = 0;
  for (const c of calls) {
    n += 1;
    const start = tick;
    tick += 1000;
    recs.push({ kind: 'call', run: c.run, attempt: 1, call: n, phase: 'pending', worstMicro: 1, ...(c.wire ? { wire: c.wire } : {}), t: iso(start) });
    recs.push({ kind: 'call', run: c.run, attempt: 1, call: n, phase: 'settled', costMicro: c.cost ?? 100, usage: c.usage, usageMissing: c.usage === null, t: iso(start + (c.ms ?? 500)) });
  }
  return recs;
}
const U = (input, cached, cacheWrite, output) => ({ input, cached, cacheWrite, output, reasoning: null });

test('aggregation per wire: rates over the calls that reported, unknown when none did, 0 stays 0', () => {
  const records = ledgerOf([
    { run: 'a', wire: 'responses', usage: U(1000, 768, 100, 50), cost: 400, ms: 200 },
    { run: 'a', wire: 'responses', usage: U(1000, 0, 0, 50), cost: 600, ms: 400 },
    { run: 'a', wire: 'responses', usage: U(1000, null, null, 50), cost: 600, ms: 600 },
    { run: 'b', wire: 'anthropic', usage: U(800, 700, 90, 5), cost: 100 },
    { run: 'b', wire: 'chat', usage: U(500, null, null, 5), cost: 50 },
    { run: 'c', usage: U(10, 5, null, 1), cost: 1 },
    { run: 'c', wire: 'chat', usage: null, cost: 9999 },
  ]);
  const rows = byWire(foldRecords(records).values());
  assert.deepEqual(rows.map((r) => r.wire), ['chat', 'responses', 'anthropic', 'not recorded']);
  const [chat, responses, anthropic, old] = rows;
  assert.equal(responses.calls, 3);
  assert.equal(responses.input, 3000);
  assert.equal(responses.cached, 768, 'the sum of the calls that reported');
  assert.equal(responses.hitRate, 768 / 2000, 'the denominator is the input of the calls that reported, not all of them');
  assert.equal(responses.cacheWrite, 100);
  assert.equal(responses.p50Ms, 400);
  assert.equal(anthropic.hitRate, 700 / 800);
  assert.equal(chat.cached, null);
  assert.equal(chat.hitRate, null, 'no call reported: unknown, not 0');
  assert.equal(chat.noUsage, 1);
  assert.equal(chat.meterMicro, 10049);
  assert.equal(old.calls, 1, 'an old ledger has no wire: not recorded');
});

test('the table says unknown, never 0, and the cost is unknown without a cached-input price', () => {
  const rows = byWire(foldRecords(ledgerOf([
    { run: 'a', wire: 'chat', usage: U(500, null, null, 5), cost: 50 },
    { run: 'a', wire: 'responses', usage: U(1000, 768, 100, 50), cost: 400 },
    { run: 'a', wire: 'responses', usage: U(1000, null, null, 50), cost: 600 },
  ])).values());
  const priced = { chat: { cachedInput: 300_000 }, responses: { cachedInput: 100_000 } };
  const [chat, responses] = wireTableRows(rows, priced);
  assert.equal(chat[4], 'unknown (not reported)');
  assert.equal(chat[5], 'unknown');
  assert.equal(chat[6], 'unknown (not reported)');
  assert.equal(responses[5], '76.8% (1 of 2 calls report it)');
  assert.match(responses[8], /^\$0\.0010 \(1 of 2 calls did not report cached tokens: charged as uncached\)$/);
  assert.match(wireTableRows(rows)[0][8], /^unknown \(no cached-input price configured\)/);
});

test('the report holds the section, the D9 mechanism table beside it, and says how the text-delta path is decided', () => {
  const md = buildReport(ledgerOf([{ run: 'a', wire: 'responses', usage: U(1000, 768, 100, 50), cost: 400 }]), { pricesByWire: { responses: { cachedInput: 1 } } });
  assert.match(md, /\n## Cache and cost by wire\n/);
  assert.match(md, /\| Wire \| Runs \| Calls \| Input tokens \| Cached input tokens \| Cache hit rate \| Cache write tokens \| Output tokens \| Cost \| Latency p50 \| Latency p95 \| Calls without usage \|/);
  assert.match(md, /\| responses \| 1 \| 1 \| 1000 \| 768 \| 76\.8% \| 100 \| 50 \| \$0\.0004 \|/);
  assert.match(md, /\n## Cost and latency by mechanism\n/);
  assert.match(md, /opt-in text-delta path is decided from this table/);
});
