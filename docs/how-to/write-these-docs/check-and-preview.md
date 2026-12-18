# Writing docs: check and preview

Part of [writing docs](../write-these-docs.md).

```sh
npm --prefix tools/docs-check ci          # once per clone
node tools/docs-check/check-docs.mjs      # diagrams, links, anchors, crate READMEs, skills, the split

npm --prefix docs ci                      # once per clone
npm --prefix docs run dev                 # the site with live reload
npm --prefix docs run build               # what CI builds; it fails on a dead link
```

The build lets through only links to source files outside `docs/`, which `check-docs.mjs` checks instead. A file
outside `docs/` cannot be included in a page (its relative links would resolve from the wrong place): link it.

The sidebar is built in `docs/.vitepress/config.ts`; a folder lists its pages by first heading. The seven sections are
in `docs/.vitepress/STRUCTURE.md`, shared with the other repositories' sites. A new guide must be in a sidebar group,
or the build fails.
