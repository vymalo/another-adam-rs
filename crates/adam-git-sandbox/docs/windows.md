# Windows

On Windows a path is also refused as `bad_directory` when it is relative, drive-relative (`C:work`), on a share or not below the
root. So is a path with a component that holds `..`, a separator, a wildcard or a colon (a drive or an alternate data stream).
So is a component that is a device name (`NUL`, `CON`, `COM1` ...) or ends in a dot or a space. The root is matched as text and case-sensitively. A client that spells the
root in another case is refused, which fails closed. The Windows `unsafe` is in `adam-beneath-root`; this crate stays
`forbid(unsafe_code)`.

## Windows
