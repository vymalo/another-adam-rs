# Environment variables (4)

`sqlite:///var/lib/adam/adam.sqlite` is an absolute path; `sqlite://adam.sqlite` and
`sqlite://./adam.sqlite` are relative to the process's working directory; `sqlite://` with no path
is exit 78. The file's `<path>.lock` refuses a second process, and a file stamped with a schema
version newer than the binary's is refused ([store adapters](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#sqlite)).
