// Cache hit rate and cost per wire (ADR 0097, slice W7): one row per wire the calls of the counted runs spoke.
//
// The numbers are the meter's, read from each wire's own usage fields (lib/wires.mjs). A part a wire does not report is
// unknown, never 0: a hit rate counts only the calls that reported a cached number (its denominator is their input),
// and a row where none did says `unknown`. A call with no usable usage is out of every token column, and counted apart.
import { formatUSD } from './cost.mjs';
import { median, percentile } from './stats.mjs';
import { NOT_RECORDED } from './urgency.mjs';
import { WIRES } from './wires.mjs';

const timeMs = (iso) => {
  const n = Date.parse(iso);
  return Number.isFinite(n) ? n : null;
};
const known = (v) => Number.isSafeInteger(v) && v >= 0;

/** One row per wire, in the order chat, responses, anthropic, not recorded. Only calls that ended count. */
export function byWire(runs) {
  const rows = new Map();
  for (const v of runs) {
    for (const a of v.attempts) {
      if (!a) continue;
      for (const c of a.calls.values()) {
        if (c.endedAt === undefined) continue;
        const key = c.wire ?? NOT_RECORDED;
        if (!rows.has(key)) rows.set(key, { wire: key, runs: new Set(), calls: 0, noUsage: 0, input: 0, output: 0, cached: 0, cachedInput: 0, cachedCalls: 0, cacheWrite: 0, cacheWriteCalls: 0, meterMicro: 0, latencies: [] });
        const r = rows.get(key);
        r.runs.add(v.run);
        r.calls += 1;
        r.meterMicro += c.costMicro ?? 0;
        const u = c.usage;
        if (!u || !known(u.input)) r.noUsage += 1;
        else {
          r.input += u.input;
          r.output += known(u.output) ? u.output : 0;
          if (known(u.cached)) {
            r.cached += u.cached;
            r.cachedInput += u.input;
            r.cachedCalls += 1;
          }
          if (known(u.cacheWrite)) {
            r.cacheWrite += u.cacheWrite;
            r.cacheWriteCalls += 1;
          }
        }
        const start = timeMs(c.startedAt);
        const end = timeMs(c.endedAt);
        if (start !== null && end !== null && end >= start) r.latencies.push(end - start);
      }
    }
  }
  const order = [...WIRES, NOT_RECORDED];
  return [...rows.values()]
    .sort((x, y) => order.indexOf(x.wire) - order.indexOf(y.wire))
    .map((r) => {
      const withUsage = r.calls - r.noUsage;
      return {
        wire: r.wire,
        runs: r.runs.size,
        calls: r.calls,
        noUsage: r.noUsage,
        withUsage,
        input: r.input,
        output: r.output,
        cached: r.cachedCalls > 0 ? r.cached : null,
        cachedCalls: r.cachedCalls,
        hitRate: r.cachedCalls > 0 && r.cachedInput > 0 ? r.cached / r.cachedInput : r.cachedCalls > 0 ? 0 : null,
        cacheWrite: r.cacheWriteCalls > 0 ? r.cacheWrite : null,
        cacheWriteCalls: r.cacheWriteCalls,
        meterMicro: r.meterMicro,
        p50Ms: r.latencies.length ? median(r.latencies) : null,
        p95Ms: r.latencies.length ? percentile(r.latencies, 95) : null,
      };
    });
}

const seconds = (ms) => (ms === null ? 'n/a' : `${(ms / 1000).toFixed(1)} s`);
const pct = (x) => `${(x * 100).toFixed(1)}%`;
/** `n of m calls report it`, said only when some do not. */
const partial = (n, m) => (n < m ? ` (${n} of ${m} calls report it)` : '');

/**
 * The cells of `byWire` rows. `pricesByWire` is the configuration's price table of each wire: without the cached-input
 * price of a wire its cost is `unknown`, never $0. A call whose wire did not report a cached number was priced as
 * uncached, and the cost says so.
 */
export function wireTableRows(rows, pricesByWire) {
  return rows.map((r) => {
    const priced = pricesByWire && Object.hasOwn(pricesByWire, r.wire) && known(pricesByWire[r.wire]?.cachedInput);
    const unpriced = r.withUsage - r.cachedCalls;
    let cost = priced ? formatUSD(r.meterMicro) : 'unknown (no cached-input price configured)';
    if (priced && unpriced > 0) cost += ` (${unpriced} of ${r.withUsage} calls did not report cached tokens: charged as uncached)`;
    return [
      r.wire,
      r.runs,
      r.calls,
      r.input,
      r.cached === null ? 'unknown (not reported)' : `${r.cached}${partial(r.cachedCalls, r.withUsage)}`,
      r.hitRate === null ? 'unknown' : `${pct(r.hitRate)}${partial(r.cachedCalls, r.withUsage)}`,
      r.cacheWrite === null ? 'unknown (not reported)' : `${r.cacheWrite}${partial(r.cacheWriteCalls, r.withUsage)}`,
      r.output,
      cost,
      seconds(r.p50Ms),
      seconds(r.p95Ms),
      r.noUsage,
    ];
  });
}

export const WIRE_HEADER = ['Wire', 'Runs', 'Calls', 'Input tokens', 'Cached input tokens', 'Cache hit rate', 'Cache write tokens', 'Output tokens', 'Cost', 'Latency p50', 'Latency p95', 'Calls without usage'];
