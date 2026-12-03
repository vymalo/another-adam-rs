// Shared by the tests. Made-up values only: nothing here is a real endpoint, model, price or key.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

export const TEST_KEY = 'example-key-for-tests-0001';
export const MODEL_ID = 'example-model';

/** A per-test temporary directory, outside the repository. */
export function tmp(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'adam-bench-test-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return dir;
}

/** A raw (file-shaped) configuration. Prices in USD per million tokens. */
export function rawConfig(overrides = {}) {
  return {
    endpoint: 'https://models.example.test/v1',
    modelId: MODEL_ID,
    modelLabel: 'Example Model',
    prices: { inputPerMTok: 3, cachedInputPerMTok: 0.3, cacheWritePerMTok: 3.75, outputPerMTok: 15 },
    contextWindow: 131072,
    capUSD: 10,
    perRunBudgetUSD: 3,
    arms: { max: { reasoning_effort: 'high' }, off: { reasoning_effort: 'none' } },
    ...overrides,
  };
}

/** A made-up work tree: a directory with a `.git` entry. */
export function fakeRepo(t) {
  const dir = tmp(t);
  fs.mkdirSync(path.join(dir, '.git'));
  return dir;
}

const BENCH = path.join(path.dirname(new URL(import.meta.url).pathname), '..');

/** The bench's guide as one text: `bench/README.md`, then its pages in `bench/docs/`, by file name. */
export function benchDocs() {
  const dir = path.join(BENCH, 'docs');
  const pages = fs.existsSync(dir) ? fs.readdirSync(dir).filter((f) => f.endsWith('.md')).sort() : [];
  return [path.join(BENCH, 'README.md'), ...pages.map((f) => path.join(dir, f))].map((f) => fs.readFileSync(f, 'utf8')).join('\n');
}

/** The statements of ADR 0048 that the tests check, as one text: every string of `bench/decision-0048.json`. */
export function decision0048() {
  const strings = (v) => (typeof v === 'string' ? [v] : Object.values(v ?? {}).flatMap(strings));
  return strings(JSON.parse(fs.readFileSync(path.join(BENCH, 'decision-0048.json'), 'utf8'))).join('\n');
}
