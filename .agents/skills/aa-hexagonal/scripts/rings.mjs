#!/usr/bin/env node
// Checks the crate graph of a Rust workspace against its rings. Node standard library only.
//
//   cargo metadata --format-version 1 | node rings.mjs [--key K] [--allow RING=A,B]... [--deny RING=CRATE,..]...
//
// Every workspace member names its ring in Cargo.toml, under [package.metadata.<K>] (default
// key: hexagonal): ring = "domain" | "ports" | "usecase" | "adapter" | "root", or any ring an
// --allow names. A member fails when it has no ring, when its tree (normal and build
// dependencies, not dev) holds a member of a ring it may not reach, or when its tree holds a
// crate its ring denies. Exit 1 on any problem.

import { readFileSync } from 'node:fs';

const allow = {
  domain: ['domain'],
  ports: ['domain', 'ports'],
  usecase: ['domain', 'ports', 'usecase'],
  adapter: ['domain', 'ports', 'adapter'],
  root: null, // reaches everything
};
const deny = {
  domain: ['tokio', 'async-std', 'reqwest', 'hyper', 'sqlx', 'redis', 'wgpu', 'rand', 'uuid'],
  ports: ['tokio', 'reqwest', 'hyper', 'sqlx', 'redis', 'wgpu'],
};
let key = 'hexagonal';

const args = process.argv.slice(2);
for (let i = 0; i < args.length; i += 1) {
  const [flag, value] = [args[i], args[i + 1]];
  if (flag === '--key') key = value;
  else if (flag === '--allow' || flag === '--deny') {
    const [ring, list] = value.split('=');
    (flag === '--allow' ? allow : deny)[ring] = list ? list.split(',').filter(Boolean) : [];
  } else {
    console.error(`unknown argument ${flag}`);
    process.exit(2);
  }
  i += 1;
}

const meta = JSON.parse(readFileSync(0, 'utf8'));
const members = new Set(meta.workspace_members);
const pkg = new Map(meta.packages.map((p) => [p.id, p]));
const edges = new Map(
  meta.resolve.nodes.map((n) => [
    n.id,
    n.deps.filter((d) => d.dep_kinds.some((k) => k.kind !== 'dev')).map((d) => d.pkg),
  ]),
);
const ringOf = (id) => pkg.get(id)?.metadata?.[key]?.ring;

const problems = [];
for (const id of members) {
  const name = pkg.get(id).name;
  const ring = ringOf(id);
  if (!ring) {
    problems.push(`${name}: no ring (add [package.metadata.${key}] ring = "...")`);
    continue;
  }
  if (!(ring in allow)) {
    problems.push(`${name}: unknown ring "${ring}"`);
    continue;
  }
  const seen = new Set();
  const stack = [...(edges.get(id) ?? [])];
  while (stack.length > 0) {
    const dep = stack.pop();
    if (seen.has(dep)) continue;
    seen.add(dep);
    const depName = pkg.get(dep)?.name;
    if (members.has(dep)) {
      const depRing = ringOf(dep);
      if (allow[ring] && depRing && !allow[ring].includes(depRing)) {
        problems.push(`${name} (${ring}) reaches ${depName} (${depRing})`);
      }
    } else if ((deny[ring] ?? []).includes(depName)) {
      problems.push(`${name} (${ring}) reaches ${depName}, which a ${ring} crate may not hold`);
    }
    stack.push(...(edges.get(dep) ?? []));
  }
}

for (const p of [...new Set(problems)].sort()) console.log(p);
console.log(`rings: ${members.size} crate(s), ${new Set(problems).size} problem(s)`);
process.exit(problems.length > 0 ? 1 : 0);
