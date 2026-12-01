# Security Policy

## Supported versions

| Version | Supported |
|---|---|
| 1.0.x | ✅ |
| < 1.0 | ❌ |

## Reporting a vulnerability

**Do not open a public GitHub issue for security problems.**

Use GitHub's **private vulnerability reporting** (Security → Advisories → "Report a vulnerability") on the RustScan repository. Include:

- Affected version and platform (`linux-x86_64`, `windows-x86_64`, …).
- A minimal reproduction (command, HTTP request or `config.yml`).
- Impact and any proof of concept.
- Whether the panel was reachable from loopback only or through a proxy/tunnel.

You will receive an acknowledgement within 72 hours. Please allow a reasonable disclosure window while a fix and release are prepared.

## Security model

RustScan's embedded web panel is a **single-tenant admin tool**, not a multi-user portal.

- **Disabled by default:** `metrics.enabled: false`; no HTTP listener is created.
- **Loopback by default:** `metrics.bind: 127.0.0.1`; remote access is expected through an SSH tunnel or a TLS reverse proxy.
- **No built-in TLS:** the listener speaks HTTP. Terminate TLS at Caddy/Nginx or use an SSH tunnel. Never expose `0.0.0.0` directly to the internet.
- **Fail-closed data API:** `/api/*` and `/metrics` return `401` when no `metrics.auth-token` is configured. A token is required to use them.
- **Bearer only:** credentials are accepted only as `Authorization: Bearer <token>`. Query-string tokens (`?token=`) are rejected to avoid leaks in URLs, proxy logs and `Referer`.
- **Public minimal health:** `/health` is a liveness endpoint; without a valid Bearer it returns only `status`, `engine` and `version`, never TPS/MSPT/watch counters or scan data.
- **Static shell:** `/` serves the dashboard HTML/JS without data; all scan data comes from authenticated `/api/*` calls.
- **Read-only API:** only `GET` and `HEAD` are implemented; there are no endpoints that modify worlds, players or files.
- **Host allowlist:** `Host` must be loopback or the configured bind, mitigating DNS rebinding (`421` otherwise).
- **Brute-force protection:** 20 failed auth attempts per minute per IP return `429` with `Retry-After`.
- **CSP:** `script-src 'self'` (external `/dashboard.js`), `object-src 'none'`, `base-uri 'none'`, `frame-ancestors 'none'`; `X-Frame-Options: DENY`, `nosniff`, `no-referrer`, `no-store`.
- **No telemetry:** the panel makes no outbound connections. Webhooks (`watch.webhook-url`) are opt-in and configured by the admin.

## Deployment checklist

1. Set a long random token:
   ```bash
   openssl rand -hex 32
   ```
2. Keep `metrics.bind: 127.0.0.1`.
3. Access via `ssh -L 9125:127.0.0.1:9125 user@server` or a TLS reverse proxy.
4. Do not share the token between operators; rotating it invalidates all sessions.
5. If you expose the panel through a proxy, add HSTS and restrict source IPs at the proxy/firewall.

## Out of scope

- Exposing the panel publicly without a token, TLS or firewall (operator misconfiguration).
- Attacks that require an already-compromised Minecraft server account with `rustscan.admin`.
- Denial of service against a server that already allows arbitrary local connections; the panel limits concurrency and read/write deadlines but is not a general-purpose WAF.
- Vulnerabilities in Paper/Folia, the JVM or Minecraft itself.

## Verification

The repository includes **45 deterministic attack tests** (`native/src/tests/attack_http_tests.rs` and `attack_web_tests.rs`) covering HTTP parsing, auth ambiguity, host validation, rate limiting, CSP, DOM XSS, CSV/JSON injection and data exposure. Run them with:

```bash
cd native
cargo test --locked --lib attack_
```
