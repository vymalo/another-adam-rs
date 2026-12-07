import assert from 'node:assert/strict';
import path from 'node:path';
import { test } from 'node:test';
import { CapBook } from '../lib/cap.mjs';
import { ConfigError, normalizeConfig } from '../lib/config.mjs';
import { Ledger, foldRecords } from '../lib/ledger.mjs';
import { createMeter } from '../lib/meter.mjs';
import { buildReport } from '../lib/report.mjs';
import { createScriptedModel } from '../lib/scripted-model.mjs';
import { byMechanism, mechanismTableRows, servedBy } from '../lib/urgency.mjs';
import { TEST_KEY, rawConfig, tmp } from './helpers.mjs';

// servedBy: what the configuration says, checked against the wire.
test('servedBy: as asked has no note; configured more immediate has one; a stream overrides the mechanism', () => {
  assert.deepEqual(servedBy(undefined, false), { urgency: 'interactive', mechanism: 'stream' });
  assert.deepEqual(servedBy({ asked: 'bulk', mechanism: 'batch' }, false), { urgency: 'bulk', mechanism: 'batch' });
  assert.deepEqual(servedBy({ asked: 'bulk', mechanism: 'tier' }, false).note, { asked: 'bulk', served: 'deferred', mechanism: 'tier', cause: 'configured' });
  const seen = servedBy({ asked: 'bulk', mechanism: 'batch' }, true);
  assert.equal(seen.mechanism, 'stream');
  assert.deepEqual(seen.note, { asked: 'bulk', served: 'interactive', mechanism: 'stream', cause: 'observed' });
});

// The configuration shape.
test('config: urgency defaults, a lazier mechanism is refused, multipliers are bounded', () => {
  const base = normalizeConfig(rawConfig());
  assert.deepEqual(base.urgency, { asked: 'interactive', mechanism: 'stream' });
  assert.deepEqual(base.mechanismPrices, {});
  const ok = normalizeConfig(rawConfig({ urgency: { asked: 'bulk', mechanism: 'batch' }, mechanismPrices: { batch: { multiplier: 0.5 } } }));
  assert.equal(ok.mechanismPrices.batch.multiplier, 0.5);
  const bad = (over, field) => assert.throws(() => normalizeConfig(rawConfig(over)), (e) => e instanceof ConfigError && e.field === field);
  bad({ urgency: { asked: 'interactive', mechanism: 'batch' } }, 'urgency.mechanism');
  bad({ urgency: { asked: 'soon' } }, 'urgency.asked');
  bad({ urgency: { mechanism: 'carrier_pigeon' } }, 'urgency.mechanism');
  bad({ mechanismPrices: { batch: { multiplier: 0 } } }, 'mechanismPrices.batch.multiplier');
  bad({ mechanismPrices: { batch: { multiplier: 1.5 } } }, 'mechanismPrices.batch.multiplier');
  bad({ mechanismPrices: { pigeon: { multiplier: 0.5 } } }, 'mechanismPrices.pigeon');
});

// The meter stamps the pending record; the fold keeps it.
async function metered(t, over, body) {
  const model = createScriptedModel({ expectKey: TEST_KEY });
  const { url } = await model.listen();
  const cfg = normalizeConfig(rawConfig({ endpoint: url, ...over }));
  const dir = tmp(t);
  const ledger = Ledger.open(path.join(dir, 'ledger.jsonl'));
  const book = new CapBook(10_000_000);
  const meter = createMeter({ config: cfg, ledger, book, env: { BENCH_MODEL_API_KEY: TEST_KEY }, log: () => {} });
  await meter.listen();
  t.after(async () => {
    await meter.close();
    await model.close();
    ledger.close();
  });
  book.reserve('r1', 3_000_000);
  for (const state of ['Planned', 'Reserved', 'Preparing', 'Running']) ledger.append({ kind: 'state', run: 'r1', state, ...(state === 'Reserved' ? { reservedMicro: 3_000_000 } : {}) });
  const { baseUrl } = meter.openRun({ run: 'r1', arm: 'max' });
  const res = await fetch(`${baseUrl}/chat/completions`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  await res.text();
  return ledger;
}

test('the meter records urgency and mechanism, and the note when the wire disagrees', async (t) => {
  const ledger = await metered(t, { urgency: { asked: 'bulk', mechanism: 'batch' } }, { messages: [], stream: true });
  const pending = ledger.records.find((r) => r.kind === 'call' && r.phase === 'pending');
  assert.equal(pending.urgency, 'bulk');
  assert.equal(pending.mechanism, 'stream');
  assert.equal(pending.note.cause, 'observed');
  const call = [...foldRecords(ledger.records).get('r1').attempts[0].calls.values()][0];
  assert.equal(call.mechanism, 'stream');
  assert.equal(call.usage.input, 1000, 'the settled usage is kept per call');
});

test('the default is interactive over stream, without a note', async (t) => {
  const ledger = await metered(t, {}, { messages: [] });
  const pending = ledger.records.find((r) => r.kind === 'call' && r.phase === 'pending');
  assert.equal(pending.urgency, 'interactive');
  assert.equal(pending.mechanism, 'stream');
  assert.equal(pending.note, undefined);
});

// Aggregation and the report.
const at = (s) => new Date(Date.UTC(2026, 10, 17, 0, 0, s)).toISOString();
function ledgerOf() {
  const records = [];
  let n = 0;
  const run = (id, mech, urgency, calls) => {
    for (const state of ['Planned', 'Reserved', 'Preparing', 'Running', 'Collecting', 'Grading']) records.push({ kind: 'state', run: id, state, task: id, agent: 'a', arm: 'max', ...(state === 'Reserved' ? { reservedMicro: 1 } : {}), t: at(n++) });
    calls.forEach(([ms, cost], i) => {
      const t0 = Date.UTC(2026, 10, 18, 0, 0, 0);
      const base = { kind: 'call', run: id, attempt: 1, call: i + 1 };
      records.push({ ...base, phase: 'pending', worstMicro: 9, ...(mech ? { mechanism: mech, urgency } : {}), t: new Date(t0).toISOString() });
      records.push({ ...base, phase: 'settled', costMicro: cost, usage: { input: 100, output: 10, cached: 0, cacheWrite: 0, reasoning: 0 }, usageMissing: false, t: new Date(t0 + ms).toISOString() });
    });
    records.push({ kind: 'state', run: id, state: 'Done', result: { pass: true, exit: 'done', wallMs: 1000 }, t: at(n++) });
  };
  run('r-stream', 'stream', 'interactive', [[1000, 4000], [3000, 6000]]);
  run('r-batch', 'batch', 'bulk', [[60000, 8000]]);
  run('r-tier', 'tier', 'deferred', [[2000, 1000]]);
  run('r-old', null, null, [[500, 500]]);
  return records;
}

test('byMechanism: counts, tokens, cost by multiplier, percentiles, and unknown, never zero', () => {
  const rows = byMechanism(foldRecords(ledgerOf()).values(), { batch: { multiplier: 0.5 } });
  const by = Object.fromEntries(rows.map((r) => [r.mechanism, r]));
  assert.deepEqual(rows.map((r) => r.mechanism), ['stream', 'tier', 'batch', 'not recorded']);
  assert.equal(by.stream.calls, 2);
  assert.equal(by.stream.input, 200);
  assert.equal(by.stream.output, 20);
  assert.equal(by.stream.costMicro, 10_000, 'stream is the base price');
  assert.equal(by.stream.p50Ms, 2000);
  assert.equal(by.stream.p95Ms, 3000);
  assert.equal(by.batch.costMicro, 4000);
  assert.equal(by.batch.meterMicro, 8000);
  assert.equal(by.tier.costMicro, null, 'no price: unknown');
  assert.equal(by['not recorded'].costMicro, null);
  assert.deepEqual(by.batch.urgencies, ['bulk']);
});

test('the table rows say unknown for a mechanism with no price', () => {
  const rows = mechanismTableRows(byMechanism(foldRecords(ledgerOf()).values(), {}));
  const tier = rows.find((r) => r[0] === 'tier');
  assert.match(tier[7], /^unknown/);
  assert.ok(!rows.some((r) => r[0] !== 'stream' && r[7] === '$0.0000'));
});

test('the report has the mechanism table, from the configured prices', () => {
  const text = buildReport(ledgerOf(), { mechanismPrices: { batch: { multiplier: 0.5 } } });
  assert.match(text, /## Cost and latency by mechanism/);
  assert.match(text, /\| stream \| interactive \| 1 \| 2 \| 200 \| 20 \| \$0\.0100 \| \$0\.0100 \| 2\.0 s \| 3\.0 s \| 0 \|/);
  assert.match(text, /\| batch \| bulk \| 1 \| 1 \| 100 \| 10 \| \$0\.0080 \| \$0\.0040 \| 60\.0 s \| 60\.0 s \| 0 \|/);
  assert.match(text, /\| tier \| deferred \|.*\| unknown \(no price configured\) \|/);
});
