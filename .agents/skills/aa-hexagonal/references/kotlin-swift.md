# Kotlin and Swift: thin platform adapters

A plugin implements one Rust port with one platform API. Rust calls it and gets a report
back. It holds no rule, no network call and no storage of its own. Rust generates its argument
and report types.

```kotlin
@TauriPlugin
class PdfViewPlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun show(invoke: Invoke) {
    val args = invoke.parseArgs(ShowArgs::class.java) // generated from Rust
    PdfSheet.open(activity, args.path, args.page)     // the platform draws
    invoke.resolve()
  }
}
```

```swift
class PdfViewPlugin: Plugin {
  @objc public func show(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(ShowArgs.self) // generated from Rust
    PdfSheet.open(path: args.path, page: args.page)
    invoke.resolve()
  }
}
```

Checks:

```yaml
# detekt.yml
style:
  ForbiddenImport:
    active: true
    forbiddenImports:
      - value: 'java.net.*'
        reason: 'Rust calls the network'
      - value: 'okhttp3.*'
        reason: 'Rust calls the network'
      - value: 'android.database.*'
        reason: 'Rust stores state'
```

In Swift, a SwiftLint custom rule bans `URLSession` and `UserDefaults` (*unverified*).
A clamp, a limit or a state machine found in a plugin moves to Rust. A platform renderer
(Android `PdfRenderer`) is one adapter of the port, chosen by a cargo feature on mobile.
