# Port, facade and builder in Rust

```rust
pub trait RenderPdf: Send + Sync {          // the port; callers hold only this
    fn render(&self, ask: &Ask, stop: &Cancel) -> Result<Frame, RenderError>;
}

pub struct RenderPdfFacade<C, P, G> { cache: C, cpu: P, gpu: Option<G> }

impl<C: Cache, P: RenderPdf, G: RenderPdf + Fits> RenderPdf for RenderPdfFacade<C, P, G> {
    #[tracing::instrument(name = "render_pdf.render", skip_all)]
    fn render(&self, ask: &Ask, stop: &Cancel) -> Result<Frame, RenderError> {
        if let Some(hit) = self.cache.get(ask) { return Ok(hit); }
        stop.check()?;
        let frame = match &self.gpu {
            Some(gpu) if gpu.fits(ask) => gpu.render(ask, stop)?,
            _ => self.cpu.render(ask, stop)?,
        };
        self.cache.put(ask, &frame);
        Ok(frame)
    }
}
```

The builder sits beside the facade. Only the root calls it:

```toml
[features]
pdfium = ["dep:pdfium-adapter"]      # desktop and web
android-renderer = []                # mobile: the platform renderer, behind the plugin
```

```rust
let pdf = RenderPdfFacade::builder(cache, cpu)
    .gpu_when(settings.gpu, GpuProbe::run) // adapter, limits, one test render
    .build();
```

Rules of thumb:

- Generics, a closed enum or a cargo feature pick the adapter. No runtime registry.
- `unsafe` lives only in a named FFI adapter crate (pdfium, wgpu); the rest forbids it.
- One adapter per cargo feature: `pdfium` on desktop and web, the platform renderer on mobile.
- The facade holds no rule: cache, choose, store.
- A port names no driver type: no `sqlx`, `reqwest` or `wgpu` type in its signature.
- An adapter maps its driver's errors into the port's error enum.
