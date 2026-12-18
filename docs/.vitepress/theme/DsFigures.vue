<script setup lang="ts">
// The three figures of the README, on the home page. Each is one <picture>: a phone gets the narrow variant.
import { withBase } from "vitepress";
const figures = [
  { name: "arch", caption: "Fig. 1. One server speaks A2A. The runtime saves every step. Each port is a trait with a test kit.", alt: "Architecture: clients, control plane, runtime and workers, agents, and four ports (store, model, notifier, code host)." },
  { name: "flow", caption: "Fig. 2. Worker A dies. The lease expires. Worker B resumes from the journal and runs nothing twice.", alt: "A run that survives a dead worker: claim, commit step 1, worker A dies, lease expires, worker B claims and finishes." },
  { name: "matrix", caption: "Table 1. The three state stores side by side. DATABASE_URL picks one.", alt: "PostgreSQL, MongoDB and SQLite compared on server need, one-file state, live wake-up, split roles and the conformance suite." },
];
const src = (name: string, variant: string) => withBase(`/brand/${name}${variant}.svg`);
</script>

<template>
  <section class="ds-figures" aria-label="Figures">
    <h2>How it works</h2>
    <figure v-for="f in figures" :key="f.name" style="margin: 0; display: grid; gap: 10px">
      <picture>
        <source media="(max-width: 600px) and (prefers-color-scheme: dark)" :srcset="src(f.name, '-narrow-dark')" />
        <source media="(max-width: 600px)" :srcset="src(f.name, '-narrow-light')" />
        <source media="(prefers-color-scheme: dark)" :srcset="src(f.name, '-dark')" />
        <img :alt="f.alt" :src="src(f.name, '-light')" loading="lazy" />
      </picture>
      <p>{{ f.caption }}</p>
    </figure>
  </section>
</template>
