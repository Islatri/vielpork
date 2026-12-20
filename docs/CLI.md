# vielpork-cli

`vielpork-cli` is built with the `cli` feature (enabled by default).

## Commands

```text
vielpork-cli <URL> [OPTIONS]
vielpork-cli download <URL> [OPTIONS]
vielpork-cli config show
vielpork-cli config get <KEY>
vielpork-cli config set <KEY> <VALUE>
vielpork-cli config reset
```

`vielpork-cli <URL>` is shorthand for `vielpork-cli download <URL>`.
Running the binary with no command and no URL prints a short usage hint.

## Download options

| Option | Meaning |
| --- | --- |
| `-s, --save-dir <PATH>` | Directory to save the downloaded file |
| `-c, --concurrency <NUM>` | Number of resources downloaded concurrently (must be at least 1) |
| `-t, --timeout <SECONDS>` | Timeout for the whole download operation (must be at least 1) |
| `-r, --retries <NUM>` | Number of retries after a failed download attempt |
| `-u, --user-agent <USER_AGENT>` | User-Agent header for requests |
| `-v, --verbose` | Print extra progress information |
| `--resume` | Resume an existing partial file using Range requests (requires server Range support) |
| `--no-range` | Disable all Range requests; this also disables `--resume` and chunked downloads. Cannot be combined with `--resume` |
| `--chunk-size <BYTES>` | Range chunk size for parallel downloads; `0` uses the automatic rule |
| `--rate-limit <BYTES_PER_SEC>` | Global byte-per-second limit for the download; `0` means unlimited |
| `--per-connection-rate-limit <BYTES_PER_SEC>` | Per-connection byte-per-second limit; `0` means unlimited |
| `--retry-base-delay-ms <MS>` | Base delay for exponential retry backoff (default 100) |
| `--retry-max-delay-ms <MS>` | Maximum delay for exponential retry backoff (default 5000) |

The CLI timeout bounds the whole operation and is also passed to the library as
the per-request connect/read-idle timeout. If the download fails or times out,
the process returns a non-zero exit status.

A URL without `://` gets `https://` prepended. URLs with an explicit scheme
are passed through unchanged.

## Configuration

`vielpork-cli config` reads and writes `vielpork/config.toml` under the
platform config directory reported by `dirs::config_dir()` (for example
`~/.config` on Linux, `%APPDATA%` on Windows, and `~/Library/Application
Support` on macOS).

| Key | Default | Notes |
| --- | --- | --- |
| `download_dir` | `downloads` | Default save directory |
| `concurrency` | `4` | Must be at least 1 |
| `timeout` | `30` | Whole-operation timeout in seconds; must be at least 1 |
| `max_retries` | `3` | Retries after a failed attempt |
| `user_agent` | unset | Optional custom User-Agent |

Command-line options override values from the config file, which override the
built-in defaults. `config set` rejects unknown keys and invalid numeric
values. `config get` exits with a non-zero status for an unknown key.
