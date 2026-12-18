# TypeScript: the page draws

Rust sends one stream of events. A page subscribes to the slices it draws and sends intents
with raw input. It parses nothing, decides nothing, and calls no API.

```tsx
export function PdfTab({ file }: { file: FileId }) {
  const pages = useSlice((s) => s.viewer.pages[file]); // the last value Rust sent
  return (
    <VirtualList
      items={pages}
      onRange={(first, last) => send({ ViewerPages: { file, first, last, widthPx: innerWidth } })}
      row={(p) => <img src={p.image} alt="" />}
    />
  );
}
```

Rust generates `FileId`, the slice and the intent. Never write them by hand.

Enforce it in `biome.json`:

```json
{ "linter": { "rules": { "style": {
  "noRestrictedGlobals": { "level": "error", "options": { "deniedGlobals": {
    "fetch": "Send an intent; Rust calls the network",
    "localStorage": "Rust stores state",
    "indexedDB": "Rust stores state" } } },
  "noRestrictedImports": { "level": "error", "options": { "paths": {
    "axios": "Send an intent", "pdfjs-dist": "Rust renders PDFs" } } }
} } } }
```

This holds for every web app. Sign-in and API clients move to a Rust core in wasm. Until
then, a page keeps one generated client and no rule of its own.
