# The three lanes

A frame is 16.7 ms. Work that can cost more than one frame never runs where the frame is drawn.

| Lane | Does | Never does | Budget |
|---|---|---|---|
| Web view | Lays out and draws; moves layers with `transform` and `opacity` | Parse, decode, compute, wait on Rust | 8 ms of script, style and layout a frame |
| Rust, CPU | Parses, renders, encodes, searches, runs local inference on a worker pool | Touch the DOM | Off the frame; a draft within one frame |
| GPU | Scales, tiles, composites, converts colour, draws vectors | Hold the only copy of a result | 4 ms a pass |

## The web view

- Lists and pages are virtual: only what is in view, plus a margin, is in the DOM.
- Panels use `content-visibility: auto` and `contain`. No layout read inside a loop.
- `createImageBitmap` decodes pictures off the main thread.
- CSS or the compositor moves things. Script never animates layout.

## The pool

- The page asks for what is in view. A newer ask replaces an older one.
- A cache keeps results, keyed by the input's hash and the ask.
- Desktop and phone use threads. The web build runs the Rust wasm module in a Web Worker.
- Async code hands CPU work to the pool and awaits the answer. It never runs it inline.

## The GPU

Start with what is cheap to prove: drafts while zooming, tile compositing, scaling. Move a
job to the GPU only when a benchmark beats the CPU.
