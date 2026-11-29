# Third-Party Licenses

**RustScan** is licensed under the MIT License (see `LICENSE`).

The compiled native library (`libscancore.so` / `scancore.dll` / `libscancore.dylib`)
statically links the following open-source Rust crates, all under permissive licenses:

| Crate | Version | License |
|---|---|---|
| `adler2` | 2.0.1 | `0BSD OR MIT OR Apache-2.0` |
| `bytes` | 1.12.2 | `MIT` |
| `cesu8` | 1.1.0 | `Apache-2.0 / MIT` |
| `cfg-if` | 1.0.5 | `MIT OR Apache-2.0` |
| `combine` | 4.6.9 | `MIT` |
| `crc32fast` | 1.5.6 | `MIT OR Apache-2.0` |
| `flate2` | 1.1.11 | `MIT OR Apache-2.0` |
| `jni` | 0.21.1 | `MIT / Apache-2.0` |
| `jni-sys` | 0.3.1 / 0.4.1 | `MIT OR Apache-2.0` |
| `log` | 0.4.35 | `MIT OR Apache-2.0` |
| `lz4_flex` | 0.11.7 | `MIT` |
| `memchr` | 2.8.3 | `Unlicense OR MIT` |
| `miniz_oxide` | 0.9.1 | `MIT OR Zlib OR Apache-2.0` |
| `same-file` | 1.0.6 | `Unlicense / MIT` |
| `simd-adler32` | 0.3.10 | `MIT` |
| `thiserror` | 1.0.69 | `MIT OR Apache-2.0` |
| `twox-hash` | 2.1.5 | `MIT` |
| `walkdir` | 2.5.1 | `Unlicense / MIT` |
| `winapi-util` *(Windows only)* | 0.1.11 | `Unlicense OR MIT` |
| `windows-sys` / `windows-targets` / `windows_x86_64_msvc` / `windows-link` *(Windows only)* | 0.45.0 / 0.42.2 / 0.42.2 / 0.61.2 / 0.2.1 | `MIT OR Apache-2.0` |

## Provided & Test-Only Java Dependencies (not redistributed in the JAR)

- `io.papermc.paper:paper-api` (`scope=provided` — supplied by the Paper/Folia server at runtime)
- `org.junit.jupiter:junit-jupiter` (`scope=test` — EPL-2.0)
- `org.mockito:mockito-core` (`scope=test` — MIT)
