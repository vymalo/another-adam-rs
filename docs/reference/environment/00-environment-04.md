# Environment variables (4)

`sqlite:///var/lib/adam/adam.sqlite` is an absolute path; `sqlite://adam.sqlite` and
`sqlite://./adam.sqlite` are relative to the process's working directory; `sqlite://` with no path
is exit 78. The file's `<path>.lock` refuses a second process, and a file stamped with a schema
version newer than the binary's is refused (store adapters).
