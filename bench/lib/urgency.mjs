// Urgency and mechanism, as the bench knows them (ADR 0098, slice D9).
//
// adam names five mechanisms for a model call: `stream`, `background`, `tier`, `off_peak`, `batch`,
// and three urgencies: `interactive`, `deferred`, `bulk` (crates/adam-model/src/urgency.rs). adam's own
// per-call note (`UrgencyNote`) is in its in-process usage and a warn log, and `usage/v1` does not carry it,
// so the bench does not read it. What the bench can say honestly is two things:
//   * what the owner's configuration says the endpoint serves (`urgency.asked`, `urgency.mechanism`), and
//   * what its own meter sees on the wire: a call that streamed was served by `stream`, whatever was configured.
// A call served more immediately than asked carries a note shaped like adam's: { asked, served, mechanism, cause },
// with the cause `configured` (the configuration itself says so) or `observed` (the wire did).
import { formatUSD } from './cost.mjs';
import { median, percentile } from './stats.mjs';

export const URGENCIES = Object.freeze(['interactive', 'deferred', 'bulk']);
export const MECHANISMS = Object.freeze(['stream', 'background', 'tier', 'off_peak', 'batch']);
export const NOT_RECORDED = 'not recorded';

const URGENCY_OF = Object.freeze({ stream: 'interactive', background: 'deferred', tier: 'deferred', off_peak: 'deferred', batch: 'bulk' });
const rank = (u) => URGENCIES.indexOf(u);

export const urgencyOf = (mechanism) => URGENCY_OF[mechanism];
export const DEFAULT_URGENCY = Object.freeze({ asked: 'interactive', mechanism: 'stream' });

/**
 * What one call was served by. `cfg` is `config.urgency` (asked, mechanism); `streamed` is what the meter saw.
 * Returns { urgency, mechanism, note? }: `urgency` is what was asked, `note` is present only when the call was
 * served more immediately than that.
 */
export function servedBy(cfg, streamed) {
  const { asked, mechanism: configured } = cfg ?? DEFAULT_URGENCY;
  const mechanism = streamed && configured !== 'stream' ? 'stream' : configured;
  const served = urgencyOf(mechanism);
  if (rank(served) >= rank(asked)) return { urgency: asked, mechanism };
  const cause = mechanism !== configured ? 'observed' : 'configured';
  return { urgency: asked, mechanism, note: { asked, served, mechanism, cause } };
}

const timeMs = (iso) => {
  const n = Date.parse(iso);
  return Number.isFinite(n) ? n : null;
};

/**
 * One row per mechanism, from the folded runs given (the caller passes the Done runs). Every attempt of a run counts,
 * as in the rest of the cost section. Only calls that ended count: a call still pending has no cost and no latency.
 * `meterMicro` is the meter's cost at the base prices; `costMicro` is that times the mechanism's multiplier, or null
 * (unknown) when the configuration gives the mechanism no price: never 0.
 * @param {Iterable<object>} runs  folded runs (`foldRecords`)
 * @param {Record<string, {multiplier: number}>} [mechanismPrices]
 */
export function byMechanism(runs, mechanismPrices = {}) {
  const rows = new Map();
  for (const v of runs) {
    for (const a of v.attempts) {
      if (!a) continue;
      for (const c of a.calls.values()) {
        if (c.endedAt === undefined) continue;
        const key = c.mechanism ?? NOT_RECORDED;
        if (!rows.has(key)) rows.set(key, { mechanism: key, urgencies: new Set(), runs: new Set(), calls: 0, input: 0, output: 0, meterMicro: 0, latencies: [], downgrades: 0 });
        const r = rows.get(key);
        r.runs.add(v.run);
        if (c.urgency !== undefined) r.urgencies.add(c.urgency);
        r.calls += 1;
        r.input += c.usage?.input ?? 0;
        r.output += c.usage?.output ?? 0;
        r.meterMicro += c.costMicro ?? 0;
        if (c.note) r.downgrades += 1;
        const start = timeMs(c.startedAt);
        const end = timeMs(c.endedAt);
        if (start !== null && end !== null && end >= start) r.latencies.push(end - start);
      }
    }
  }
  const order = [...MECHANISMS, NOT_RECORDED];
  return [...rows.values()]
    .sort((x, y) => order.indexOf(x.mechanism) - order.indexOf(y.mechanism))
    .map((r) => {
      const price = r.mechanism === 'stream' ? mechanismPrices.stream ?? { multiplier: 1 } : mechanismPrices[r.mechanism];
      return {
        mechanism: r.mechanism,
        urgencies: [...r.urgencies].sort((x, y) => rank(x) - rank(y)),
        runs: r.runs.size,
        calls: r.calls,
        input: r.input,
        output: r.output,
        downgrades: r.downgrades,
        meterMicro: r.meterMicro,
        costMicro: price ? Math.round(r.meterMicro * price.multiplier) : null,
        p50Ms: r.latencies.length ? median(r.latencies) : null,
        p95Ms: r.latencies.length ? percentile(r.latencies, 95) : null,
      };
    });
}

const seconds = (ms) => (ms === null ? 'n/a' : `${(ms / 1000).toFixed(1)} s`);

/** The cells of `byMechanism` rows, for the report's table. A mechanism with no price shows `unknown`, never $0. */
export function mechanismTableRows(rows) {
  return rows.map((r) => [
    r.mechanism,
    r.urgencies.join(', ') || NOT_RECORDED,
    r.runs,
    r.calls,
    r.input,
    r.output,
    formatUSD(r.meterMicro),
    r.costMicro === null ? 'unknown (no price configured)' : formatUSD(r.costMicro),
    seconds(r.p50Ms),
    seconds(r.p95Ms),
    r.downgrades,
  ]);
}

export const MECHANISM_HEADER = ['Mechanism', 'Urgency asked', 'Runs', 'Calls', 'Input tokens', 'Output tokens', 'Meter cost (base prices)', 'Cost (mechanism price)', 'Latency p50', 'Latency p95', 'Served more immediately than asked'];
