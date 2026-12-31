# Vendored TinyASR

`tinyasr/` contains the upstream Rust source and Apache 2.0 license from
[dkaraush/tinyasr](https://github.com/dkaraush/tinyasr) at commit
`c2e03f26442ab2e4b9e14c3919a85eede2f86d84`. Each downloaded file was checked
against its Git blob hash. Model weights are excluded. DYNAMO downloads the
selected model assets separately at first use.

The local path avoids fetching the upstream repository's large collection of
model weights during every fresh Cargo checkout. The upstream source and
license remain in `tinyasr/`.
